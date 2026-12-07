//! MCP tool namespacing and bounded JSON Schema validation (`son-mcp`).
//!
//! Role in SON: Used by `MCPManager` during tool discovery to canonicalize names into
//! `mcp.<server>.<tool>` and prevent oversized or deeply nested remote JSON schemas from
//! exhausting memory or LLM context.
//! Invariants:
//! - Rejects schemas exceeding `MAX_SCHEMA_BYTES` (64 KB), `MAX_SCHEMA_DEPTH` (5), or
//!   `MAX_PROPERTIES_COUNT` (50).

use serde_json::Value;
use son_tools::ToolParameterSpec;
use std::collections::HashMap;
use thiserror::Error;

pub const MAX_SCHEMA_DEPTH: usize = 5;
pub const MAX_PROPERTIES_COUNT: usize = 50;
pub const MAX_SCHEMA_BYTES: usize = 64_000;

/// Validation errors returned when an MCP server publishes a malformed or oversized schema.
#[derive(Debug, Error)]
pub enum SchemaValidationError {
    #[error("Schema exceeds maximum nesting depth ({MAX_SCHEMA_DEPTH})")]
    MaxDepthExceeded,

    #[error("Schema exceeds maximum byte size ({MAX_SCHEMA_BYTES})")]
    MaxBytesExceeded,

    #[error("Schema exceeds maximum property count ({MAX_PROPERTIES_COUNT})")]
    MaxPropertiesExceeded,

    #[error("Invalid JSON Schema object")]
    InvalidObject,
}

/// Deterministic namespaced MCP tool name (`mcp.<server>.<tool>`).
pub fn make_namespaced_tool_name(server_id: &str, tool_name: &str) -> String {
    let clean = |s: &str| -> String {
        s.trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect::<String>()
            .trim_matches('_')
            .to_string()
    };
    format!("mcp.{}.{}", clean(server_id), clean(tool_name))
}

/// Splits a `mcp.<server>.<tool>` name back into `(server, tool)` components.
pub fn parse_namespaced_tool_name(namespaced: &str) -> Option<(String, String)> {
    let rest = namespaced.strip_prefix("mcp.")?;
    let (srv, tool) = rest.split_once('.')?;
    Some((srv.to_string(), tool.to_string()))
}

/// Validate MCP tool JSON schema with depth/size/property bounds and extract parameter specs.
pub fn validate_mcp_input_schema(
    schema: &Value,
) -> Result<(HashMap<String, ToolParameterSpec>, Vec<String>), SchemaValidationError> {
    if schema.is_null() {
        return Ok((HashMap::new(), Vec::new()));
    }
    let raw_bytes = serde_json::to_string(schema).map(|s| s.len()).unwrap_or(0);
    if raw_bytes > MAX_SCHEMA_BYTES {
        return Err(SchemaValidationError::MaxBytesExceeded);
    }

    check_depth(schema, 1)?;

    let Some(obj) = schema.as_object() else {
        return Err(SchemaValidationError::InvalidObject);
    };

    let mut params = HashMap::new();
    if let Some(props) = obj.get("properties").and_then(|v| v.as_object()) {
        if props.len() > MAX_PROPERTIES_COUNT {
            return Err(SchemaValidationError::MaxPropertiesExceeded);
        }
        for (k, v) in props {
            if let Some(po) = v.as_object() {
                let param_type = po
                    .get("type")
                    .and_then(|t| t.as_str())
                    .unwrap_or("string")
                    .to_string();
                let description = po
                    .get("description")
                    .and_then(|d| d.as_str())
                    .unwrap_or_default()
                    .to_string();
                let default = po.get("default").cloned();
                let enum_values = po.get("enum").and_then(|e| e.as_array()).cloned();
                let items = po.get("items").cloned();
                params.insert(
                    k.clone(),
                    ToolParameterSpec {
                        param_type,
                        description,
                        default,
                        enum_values,
                        items,
                    },
                );
            }
        }
    }

    let required = obj
        .get("required")
        .and_then(|r| r.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                .collect()
        })
        .unwrap_or_default();

    Ok((params, required))
}

/// Recursively verifies that nested schema objects stay within `MAX_SCHEMA_DEPTH`.
fn check_depth(val: &Value, depth: usize) -> Result<(), SchemaValidationError> {
    if depth > MAX_SCHEMA_DEPTH {
        return Err(SchemaValidationError::MaxDepthExceeded);
    }
    if let Some(obj) = val.as_object() {
        for (k, v) in obj {
            if matches!(k.as_str(), "properties" | "items" | "additionalProperties") {
                check_depth(v, depth + 1)?;
            } else if let Some(sub) = v.as_object() {
                let _ = sub;
                check_depth(v, depth + 1)?;
            }
        }
    }
    Ok(())
}
