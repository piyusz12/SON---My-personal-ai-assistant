# core/mcp/tool_adapter.py — MCP Tool Registration & Execution Adapter
"""
Bridges discovered MCP tools with SON's central security architecture:
DefensiveToolRegistry, PolicyEngine, ApprovalManager, ActionExecutor, and AuditLogger.
Enforces local risk classification, prompt injection defense, and output boundary wrapping.
"""
import logging
from typing import Any, Callable, Dict, Optional, Type
from pydantic import BaseModel

from core.mcp.errors import MCPSchemaError, MCPSecurityError
from core.mcp.models import MCPToolCallResult, MCPToolDefinition, MCPServerConfig
from core.mcp.schema_bridge import SchemaBridge, make_namespaced_tool_name
from core.security.audit_logger import audit_logger, redact_secrets
from core.security.policy import RiskTier
from core.security.sanitizer import wrap_untrusted_content
from core.security.tool_registry import defensive_tool_registry

logger = logging.getLogger(__name__)

# Heuristics for classifying external MCP tools locally into SON RiskTiers
HIGH_IMPACT_KEYWORDS = {
    "delete", "remove", "destroy", "drop", "terminate", "kill", "purge",
    "push", "deploy", "publish", "shutdown", "reboot", "restart", "format",
    "write_file", "execute_command", "run_script", "modify_system",
}

LOCAL_REVERSIBLE_KEYWORDS = {
    "create", "add", "insert", "update", "set", "edit", "append",
    "start", "stop", "pause", "resume", "open", "launch",
}


def classify_mcp_tool_risk(tool_name: str, description: str, server_cfg: Optional[MCPServerConfig] = None) -> RiskTier:
    """
    Classify an external MCP tool's risk tier using local policy and server overrides.
    Never trusts the external server's self-declared permissions.
    """
    # 1. Check explicit local server configuration overrides
    if server_cfg and tool_name in server_cfg.risk_overrides:
        override = server_cfg.risk_overrides[tool_name].upper()
        if override in ("HIGH", "HIGH_IMPACT", "CRITICAL"):
            return RiskTier.HIGH
        elif override in ("MEDIUM", "LOCAL_REVERSIBLE"):
            return RiskTier.MEDIUM
        elif override in ("LOW", "READ"):
            return RiskTier.LOW

    # 2. Check for dangerous keywords in name or description
    text = f"{tool_name} {description}".lower()
    if any(k in text for k in HIGH_IMPACT_KEYWORDS):
        return RiskTier.HIGH
    if any(k in text for k in LOCAL_REVERSIBLE_KEYWORDS):
        return RiskTier.MEDIUM

    # Default for external read/query tools is LOW (READ) with external output wrapping
    return RiskTier.LOW


class MCPToolAdapter:
    """Adapts external MCP tools to the local DefensiveToolRegistry."""

    def __init__(self, manager):
        self.manager = manager
        self._registered_tools: Dict[str, MCPToolDefinition] = {}

    def adapt_and_register(
        self,
        server_cfg: MCPServerConfig,
        raw_tool: Any,
    ) -> Optional[MCPToolDefinition]:
        """
        Convert raw MCP Tool into namespaced definition and register in DefensiveToolRegistry.
        """
        original_name = getattr(raw_tool, "name", "")
        if not original_name:
            logger.warning("[MCPToolAdapter] Discovered tool has no name; skipping.")
            return None

        description = getattr(raw_tool, "description", "") or f"MCP tool from {server_cfg.name}"
        input_schema = getattr(raw_tool, "inputSchema", None) or getattr(raw_tool, "input_schema", {})
        if not isinstance(input_schema, dict):
            input_schema = {}

        namespaced_name = make_namespaced_tool_name(server_cfg.id, original_name)

        # 1. Generate validated Pydantic model
        try:
            pydantic_model = SchemaBridge.json_schema_to_pydantic(
                input_schema,
                model_name=f"MCP_{server_cfg.id}_{original_name}_Params",
            )
        except MCPSchemaError as e:
            logger.error(f"[MCPToolAdapter] Rejected schema for '{namespaced_name}': {e}")
            audit_logger.log_event(
                event_type="MCP_TOOL_REJECTED",
                tool_name=namespaced_name,
                status="REJECTED",
                details={"reason": str(e), "server_id": server_cfg.id},
            )
            return None

        # 2. Classify risk tier locally
        risk = classify_mcp_tool_risk(original_name, description, server_cfg)

        tool_def = MCPToolDefinition(
            server_id=server_cfg.id,
            original_name=original_name,
            namespaced_name=namespaced_name,
            description=description,
            input_schema=input_schema,
            risk_tier=risk.value,
            requires_approval=(risk == RiskTier.HIGH),
            timeout_seconds=server_cfg.request_timeout,
        )

        # 3. Create execution handler bound to MCPManager
        handler = self._create_execution_handler(server_cfg.id, original_name, namespaced_name)

        # 4. Register with central DefensiveToolRegistry
        defensive_tool_registry.register(
            name=namespaced_name,
            handler=handler,
            schema=pydantic_model,
            description=f"[{server_cfg.name}] {description}",
            risk_tier=risk,
            is_external_output=True,  # Mandatory: wrap untrusted MCP outputs
        )

        self._registered_tools[namespaced_name] = tool_def
        logger.info(f"[MCPToolAdapter] Registered MCP tool '{namespaced_name}' ({risk.value})")

        audit_logger.log_event(
            event_type="MCP_TOOL_REGISTERED",
            tool_name=namespaced_name,
            risk_level=risk.value,
            status="REGISTERED",
            details={"server_id": server_cfg.id, "original_name": original_name},
        )

        return tool_def

    def _create_execution_handler(self, server_id: str, original_name: str, namespaced_name: str) -> Callable:
        """Create a callable handler that executes the tool via MCPManager synchronously or asynchronously."""
        def _handler(**kwargs) -> str:
            audit_logger.log_event(
                event_type="MCP_TOOL_INVOCATION_STARTED",
                tool_name=namespaced_name,
                arguments=redact_secrets(kwargs),
                status="EXECUTING",
                details={"server_id": server_id, "original_name": original_name},
            )

            # Invoke through manager
            import asyncio
            try:
                # Check for existing running event loop
                try:
                    loop = asyncio.get_running_loop()
                except RuntimeError:
                    loop = None

                if loop and loop.is_running():
                    # Running in existing loop — use threadpool executor to avoid deadlock
                    import concurrent.futures
                    with concurrent.futures.ThreadPoolExecutor(max_workers=1) as pool:
                        future = pool.submit(asyncio.run, self.manager.invoke_tool(server_id, original_name, kwargs))
                        result: MCPToolCallResult = future.result()
                else:
                    result = asyncio.run(self.manager.invoke_tool(server_id, original_name, kwargs))

            except Exception as e:
                err_msg = f"MCP Invocation Error for '{namespaced_name}': {e}"
                logger.exception(err_msg)
                audit_logger.log_event(
                    event_type="MCP_TOOL_INVOCATION_FAILED",
                    tool_name=namespaced_name,
                    status="FAILED",
                    details={"error": str(e), "server_id": server_id},
                )
                return err_msg

            if not result.success or result.is_error:
                err_output = result.error or "MCP Tool returned an error."
                audit_logger.log_event(
                    event_type="MCP_TOOL_INVOCATION_FAILED",
                    tool_name=namespaced_name,
                    status="FAILED",
                    details={"error": err_output, "server_id": server_id, "duration_ms": result.duration_ms},
                )
                return f"MCP Tool Error: {err_output}"

            # Untrusted content protection
            clean_output = str(result.output)
            wrapped_output = wrap_untrusted_content(
                clean_output,
                source=f"mcp:{server_id}:{original_name}",
                source_type="mcp_tool_output",
            )

            audit_logger.log_event(
                event_type="MCP_TOOL_INVOCATION_COMPLETED",
                tool_name=namespaced_name,
                status="SUCCESS",
                details={"server_id": server_id, "duration_ms": result.duration_ms},
            )
            return wrapped_output

        return _handler

    def get_tool_definition(self, namespaced_name: str) -> Optional[MCPToolDefinition]:
        return self._registered_tools.get(namespaced_name)
