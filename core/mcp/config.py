# core/mcp/config.py — MCP Server Configuration & Secret Resolution
"""
Configuration management for MCP servers in SON V3.
Loads, validates, and persists server configurations to JSON.
Resolves credentials via environment variables or Windows DPAPI / Credential references
without persisting plaintext secrets.
"""
import json
import logging
import os
from pathlib import Path
from typing import Any, Dict, List, Optional

from core.mcp.models import MCPServerConfig, TransportType
from core.mcp.errors import MCPSecurityError

logger = logging.getLogger(__name__)

DEFAULT_CONFIG_PATH = Path("C:/AI/SON/config/mcp_servers.json")

# Standard allowlisted environment variables safe to pass to child MCP subprocesses
SAFE_CHILD_ENV_VARS = {
    "PATH",
    "PATHEXT",
    "SYSTEMROOT",
    "WINDIR",
    "TEMP",
    "TMP",
    "LOCALAPPDATA",
    "APPDATA",
    "USERPROFILE",
    "HOMEDRIVE",
    "HOMEPATH",
    "COMSPEC",
    "PYTHONPATH",
    "NODE_PATH",
    "LANG",
    "LC_ALL",
}


class MCPConfigManager:
    """Manages MCP server specifications, persistence, and credential resolution."""

    def __init__(self, config_file: Optional[Path] = None):
        self.config_file = config_file or DEFAULT_CONFIG_PATH
        self._servers: Dict[str, MCPServerConfig] = {}
        self.load()

    def load(self):
        """Load and validate server configurations from disk."""
        if not self.config_file.exists():
            self._servers = {}
            return

        try:
            with open(self.config_file, "r", encoding="utf-8") as f:
                data = json.load(f)

            server_list = data.get("servers", [])
            loaded = {}
            for item in server_list:
                try:
                    cfg = MCPServerConfig.model_validate(item)
                    loaded[cfg.id] = cfg
                except Exception as e:
                    logger.warning(f"[MCPConfig] Skipping invalid server entry '{item.get('id', '?')}': {e}")

            self._servers = loaded
            logger.info(f"[MCPConfig] Loaded {len(self._servers)} configured MCP server(s).")
        except Exception as e:
            logger.error(f"[MCPConfig] Failed to load config from {self.config_file}: {e}")
            self._servers = {}

    def save(self):
        """Persist server configurations to disk."""
        try:
            self.config_file.parent.mkdir(parents=True, exist_ok=True)
            payload = {
                "version": "1.0",
                "servers": [s.model_dump(mode="json") for s in self._servers.values()],
            }
            with open(self.config_file, "w", encoding="utf-8") as f:
                json.dump(payload, f, indent=2)
            logger.info(f"[MCPConfig] Saved {len(self._servers)} server(s) to {self.config_file}")
        except Exception as e:
            logger.error(f"[MCPConfig] Failed to save config to {self.config_file}: {e}")

    def get_server(self, server_id: str) -> Optional[MCPServerConfig]:
        """Retrieve server config by ID."""
        return self._servers.get(server_id.lower())

    def list_servers(self, enabled_only: bool = False) -> List[MCPServerConfig]:
        """List all or enabled server configurations."""
        if enabled_only:
            return [s for s in self._servers.values() if s.enabled]
        return list(self._servers.values())

    def add_server(self, config: MCPServerConfig) -> bool:
        """Register or update an MCP server configuration."""
        self._servers[config.id.lower()] = config
        self.save()
        return True

    def upsert_server(self, config: MCPServerConfig) -> bool:
        """Alias for add_server."""
        return self.add_server(config)

    def remove_server(self, server_id: str) -> bool:
        """Remove a server configuration by ID."""
        clean_id = server_id.lower()
        if clean_id in self._servers:
            del self._servers[clean_id]
            self.save()
            return True
        return False

    def set_server_enabled(self, server_id: str, enabled: bool) -> bool:
        """Toggle an MCP server's enabled state."""
        clean_id = server_id.lower()
        if clean_id in self._servers:
            self._servers[clean_id].enabled = enabled
            self.save()
            return True
        return False

    # ── Security & Credential Resolution ────────────────────────────

    def resolve_credential(self, credential_ref: Optional[str]) -> Optional[str]:
        """
        Securely resolve a credential reference.
        Looks up environment variables without storing plaintext secrets in JSON config.
        """
        if not credential_ref:
            return None

        # 1. Environment variable lookup
        if credential_ref.startswith("env:"):
            env_var = credential_ref[4:]
            val = os.environ.get(env_var)
            if not val:
                logger.warning(f"[MCPConfig] Credential environment variable '{env_var}' is not set.")
            return val

        # Direct environment lookup
        val = os.environ.get(credential_ref)
        if val:
            return val

        # 2. Windows DPAPI / Credential Manager fallback can be queried here
        return None

    def build_child_env(self, server_cfg: MCPServerConfig) -> Dict[str, str]:
        """
        Assemble safe, sanitized environment dictionary for an stdio child subprocess.
        Prevents leaking host secrets or unapproved API keys.
        """
        sanitized_env: Dict[str, str] = {}

        # 1. Populate safe base system environment variables
        for var_name, var_val in os.environ.items():
            if var_name.upper() in SAFE_CHILD_ENV_VARS:
                sanitized_env[var_name] = var_val

        # 2. Add explicitly referenced environment variables
        for ref in server_cfg.environment_refs:
            if ref in os.environ:
                sanitized_env[ref] = os.environ[ref]

        return sanitized_env


# Global MCP Config Manager singleton
mcp_config = MCPConfigManager()
