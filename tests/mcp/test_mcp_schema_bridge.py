# tests/mcp/test_mcp_schema_bridge.py — Tests for Dynamic Schema Conversion
import pytest
from pydantic import ValidationError
from core.mcp.schema_bridge import (
    SchemaBridge,
    make_namespaced_tool_name,
    parse_namespaced_tool_name,
)
from core.mcp.errors import MCPSchemaError


def test_tool_namespacing():
    ns = make_namespaced_tool_name("local-example", "read_file")
    assert ns == "mcp.local_example.read_file"

    parsed = parse_namespaced_tool_name(ns)
    assert parsed == ("local_example", "read_file")

    assert parse_namespaced_tool_name("not_mcp_tool") is None


def test_primitive_schema_to_pydantic():
    schema = {
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "Search query"},
            "count": {"type": "integer", "default": 10},
            "enabled": {"type": "boolean"},
            "score": {"type": "number"},
        },
        "required": ["query"],
    }

    model = SchemaBridge.json_schema_to_pydantic(schema, "SearchModel")
    inst = model(query="AI Assistant")
    assert inst.query == "AI Assistant"
    assert inst.count == 10
    assert inst.enabled is None
    assert inst.score is None

    # Missing required query raises ValidationError
    with pytest.raises(ValidationError):
        model()


def test_enum_schema():
    schema = {
        "type": "object",
        "properties": {
            "format": {"type": "string", "enum": ["json", "xml", "csv"]},
        },
        "required": ["format"],
    }

    model = SchemaBridge.json_schema_to_pydantic(schema, "EnumModel")
    inst = model(format="json")
    assert inst.format == "json"

    with pytest.raises(ValidationError):
        model(format="unsupported_format")


def test_array_schema():
    schema = {
        "type": "object",
        "properties": {
            "tags": {"type": "array", "items": {"type": "string"}},
        },
    }

    model = SchemaBridge.json_schema_to_pydantic(schema, "ArrayModel")
    inst = model(tags=["mcp", "son", "ai"])
    assert inst.tags == ["mcp", "son", "ai"]


def test_nested_object_schema():
    schema = {
        "type": "object",
        "properties": {
            "user": {
                "type": "object",
                "properties": {
                    "username": {"type": "string"},
                    "age": {"type": "integer"},
                },
                "required": ["username"],
            }
        },
        "required": ["user"],
    }

    model = SchemaBridge.json_schema_to_pydantic(schema, "NestedModel")
    inst = model(user={"username": "dad", "age": 45})
    assert inst.user.username == "dad"
    assert inst.user.age == 45


def test_excessive_depth_rejected():
    # Build deep recursive schema
    deep_schema = {"type": "object", "properties": {}}
    curr = deep_schema
    for _ in range(8):
        curr["properties"] = {"child": {"type": "object", "properties": {}}}
        curr = curr["properties"]["child"]

    with pytest.raises(MCPSchemaError) as exc_info:
        SchemaBridge.json_schema_to_pydantic(deep_schema, "DeepModel")
    assert "exceeds maximum allowed nesting depth" in str(exc_info.value)
