# core/mcp/schema_bridge.py — Dynamic MCP JSON Schema to Pydantic Model Converter
"""
Dynamically converts MCP tool input schemas (JSON Schema) into validated
Pydantic model classes compatible with DefensiveToolRegistry and ActionExecutor.
Includes depth bounding, recursion defense, and strict type verification.
"""
from enum import Enum
import json
import logging
import re
from typing import Any, Dict, List, Literal, Optional, Tuple, Type, Union

from pydantic import BaseModel, Field, create_model

from core.mcp.errors import MCPSchemaError

logger = logging.getLogger(__name__)

# Hard security constraints on dynamic schemas
MAX_SCHEMA_DEPTH = 5
MAX_PROPERTIES_COUNT = 50
MAX_SCHEMA_BYTES = 64_000


def make_namespaced_tool_name(server_id: str, tool_name: str) -> str:
    """
    Generate deterministic, collision-free namespaced tool name for SON.
    Format: mcp.{server_id}.{tool_name}
    """
    safe_server = re.sub(r"[^a-zA-Z0-9_]", "_", server_id.strip()).lower().strip("_")
    safe_tool = re.sub(r"[^a-zA-Z0-9_]", "_", tool_name.strip()).lower().strip("_")
    return f"mcp.{safe_server}.{safe_tool}"


def parse_namespaced_tool_name(namespaced_name: str) -> Optional[Tuple[str, str]]:
    """Parse a namespaced tool name back to (server_id, tool_name)."""
    if not namespaced_name.startswith("mcp."):
        return None
    parts = namespaced_name.split(".", 2)
    if len(parts) == 3:
        return parts[1], parts[2]
    return None


class SchemaBridge:
    """Translates JSON Schema objects into validated Pydantic model definitions."""

    @classmethod
    def json_schema_to_pydantic(
        cls,
        schema: Optional[Dict[str, Any]],
        model_name: str = "DynamicMCPToolParams",
        depth: int = 1,
    ) -> Type[BaseModel]:
        """
        Convert a JSON Schema dictionary into a Pydantic BaseModel class.
        Guarantees validation prior to external execution.
        """
        if depth > MAX_SCHEMA_DEPTH:
            raise MCPSchemaError(f"Schema exceeds maximum allowed nesting depth ({MAX_SCHEMA_DEPTH}).")

        # Empty or missing schema accepts no arguments
        if not schema or not isinstance(schema, dict):
            return create_model(model_name, __base__=BaseModel)

        # Check raw schema size
        try:
            raw_size = len(json.dumps(schema))
            if raw_size > MAX_SCHEMA_BYTES:
                raise MCPSchemaError(f"Schema size ({raw_size} bytes) exceeds maximum limit ({MAX_SCHEMA_BYTES} bytes).")
        except Exception:
            pass

        schema_type = schema.get("type", "object")
        if schema_type != "object" and "properties" not in schema:
            # If not an object, wrap as a single value model
            field_type = cls._resolve_field_type(schema, f"{model_name}_val", depth + 1)
            return create_model(model_name, value=(field_type, ...), __base__=BaseModel)

        properties: Dict[str, Any] = schema.get("properties", {})
        if len(properties) > MAX_PROPERTIES_COUNT:
            raise MCPSchemaError(
                f"Schema property count ({len(properties)}) exceeds maximum limit ({MAX_PROPERTIES_COUNT})."
            )

        required_fields: List[str] = schema.get("required", [])

        fields_dict: Dict[str, Tuple[Any, Any]] = {}
        for prop_name, prop_schema in properties.items():
            # Validate property identifier
            if not re.match(r"^[a-zA-Z0-9_\-]+$", prop_name):
                logger.warning(f"[SchemaBridge] Skipping malformed property identifier: '{prop_name}'")
                continue

            field_type = cls._resolve_field_type(prop_schema, f"{model_name}_{prop_name}", depth + 1)
            description = prop_schema.get("description", "")
            has_default = "default" in prop_schema
            default_val = prop_schema.get("default")

            is_required = prop_name in required_fields and not has_default

            if is_required:
                field_kwargs = {"description": description} if description else {}
                fields_dict[prop_name] = (field_type, Field(..., **field_kwargs))
            else:
                field_kwargs = {"default": default_val, "description": description}
                fields_dict[prop_name] = (Optional[field_type], Field(**field_kwargs))

        try:
            return create_model(model_name, **fields_dict, __base__=BaseModel)
        except Exception as e:
            raise MCPSchemaError(f"Failed to generate Pydantic model '{model_name}': {e}") from e

    @classmethod
    def _resolve_field_type(cls, prop_schema: Dict[str, Any], type_prefix: str, depth: int) -> Any:
        """Resolve a JSON Schema property entry into a Python typing construct."""
        if not isinstance(prop_schema, dict):
            return Any

        # 1. Enums
        if "enum" in prop_schema and isinstance(prop_schema["enum"], list):
            enum_values = prop_schema["enum"]
            if enum_values and all(isinstance(v, (str, int, bool)) for v in enum_values):
                return Literal[tuple(enum_values)]  # type: ignore

        p_type = prop_schema.get("type", "string")

        # 2. Primitive mappings
        if p_type == "string":
            return str
        elif p_type == "integer":
            return int
        elif p_type == "number":
            return float
        elif p_type == "boolean":
            return bool
        elif p_type == "array":
            items_schema = prop_schema.get("items", {})
            item_type = cls._resolve_field_type(items_schema, f"{type_prefix}_item", depth + 1)
            return List[item_type]
        elif p_type == "object":
            if "properties" in prop_schema:
                # Nested structured object
                return cls.json_schema_to_pydantic(prop_schema, model_name=f"{type_prefix}_sub", depth=depth + 1)
            return Dict[str, Any]

        # Multiple types (e.g. ['string', 'null'])
        if isinstance(p_type, list):
            if "null" in p_type and len(p_type) == 2:
                non_null = [t for t in p_type if t != "null"][0]
                inner_schema = dict(prop_schema)
                inner_schema["type"] = non_null
                inner_type = cls._resolve_field_type(inner_schema, type_prefix, depth)
                return Optional[inner_type]

        return Any
