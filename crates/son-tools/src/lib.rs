//! SON defensive tool catalog and safe domain adapters (`son-tools`).
//!
//! Modules:
//! - `registry` (`DefensiveToolRegistry`): stores tool schemas, loads skill manifests,
//!   caches Ollama function-calling definitions, validates arguments, and dispatches handlers.
//! - `adapters`: constrained `DockerAdapter`, `GitAdapter`, and `VscodeAdapter` routed
//!   strictly through `ControlledShellRunner` and `SafeFilesystem`.
//! - `web` (`WebClient`): internet-gated, SSRF-hardened web fetch/search/weather client
//!   that wraps fetched content inside `<untrusted_external_content>`.

pub mod adapters;
pub mod registry;
pub mod web;

pub use adapters::{DockerAdapter, GitAdapter, VscodeAdapter};
pub use registry::{
    DefensiveToolRegistry, SkillManifest, ToolCapabilityDescriptor, ToolCategory, ToolDefinition,
    ToolHandler, ToolParameterSpec, ToolRegistryError,
};
pub use web::{validate_public_url, WebClient, WebError, WebSearchHit};
