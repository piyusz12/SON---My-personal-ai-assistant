pub mod adapters;
pub mod registry;
pub mod web;

pub use adapters::{DockerAdapter, GitAdapter, VscodeAdapter};
pub use registry::{
    DefensiveToolRegistry, SkillManifest, ToolCategory, ToolDefinition, ToolHandler,
    ToolParameterSpec, ToolRegistryError,
};
pub use web::{validate_public_url, WebClient, WebError, WebSearchHit};
