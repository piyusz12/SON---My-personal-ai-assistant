//! Zero-trust security core for SON V3.
//!
//! Single authoritative policy, identity, session, HMAC cryptographic approval,
//! prompt-injection sanitization, result validation, and append-only audit engine.

pub mod approval;
pub mod audit;
pub mod context;
pub mod identity;
pub mod policy;
pub mod policy_engine;
pub mod sanitizer;
pub mod session;
pub mod validator;

pub use approval::{ApprovalManager, ApprovalRequest, ApprovalStatus};
pub use audit::{canonical_args_hash, redact_secrets, AuditRecord, SecurityAuditLogger};
pub use context::{
    create_trusted_context, SecurityContext, SecurityContextError, VALID_INTERFACE_IDENTIFIERS,
};
pub use identity::{IdentityManager, UserProfile, UserRole};
pub use policy::{
    classify_risk, is_denied_operation, validate_safe_path_basic, OperationPermission, RiskTier,
    DENIED_OPERATIONS, DESTRUCTIVE_PATTERNS, DESTRUCTIVE_TOOLS, POLICY_VERSION,
    SYSTEM_INSTRUCTIONS_POLICY,
};
pub use policy_engine::{PolicyDecision, SecurityPolicyEngine};
pub use sanitizer::{detect_prompt_injection, escape_untrusted_delimiters, wrap_untrusted_content};
pub use session::{SessionManager, SessionRecord, SessionStatus};
pub use validator::{ResultValidator, ToolValidationResult, MAX_TOOL_OUTPUT_BYTES};
