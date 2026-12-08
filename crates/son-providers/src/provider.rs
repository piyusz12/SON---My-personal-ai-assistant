//! Unified `AIProvider` trait and error classifications (`Phase 3` & `Phase 12`).

use crate::types::{
    ModelCapabilities, ProviderHealthReport, ProviderKind, ProviderModelInfo, StreamDelta,
    StreamEvent, UnifiedChatRequest, UnifiedChatResponse,
};
use serde_json::Value;
use son_telemetry::OperationErrorClass;
use std::future::Future;
use std::pin::Pin;
use thiserror::Error;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

pub type BoxProviderFuture<'a, T> =
    Pin<Box<dyn Future<Output = Result<T, ProviderError>> + Send + 'a>>;

/// Structured error classifications returned by local and cloud `AIProvider` implementations.
#[derive(Debug, Error)]
pub enum ProviderError {
    #[error("Provider '{0}' not configured or disabled.")]
    Unavailable(String),

    #[error("Invalid or missing credentials for provider '{provider}': {reason}")]
    InvalidCredentials { provider: String, reason: String },

    #[error("Rate limited by provider '{provider}': {reason}")]
    RateLimited { provider: String, reason: String },

    #[error(
        "Capability '{capability}' is not supported by provider '{provider}' / model '{model}'."
    )]
    UnsupportedCapability {
        provider: String,
        model: String,
        capability: String,
    },

    #[error("Local-only operating mode blocked cloud inference to provider '{0}'.")]
    BlockedByLocalOnlyMode(String),

    #[error("Privacy policy blocked transmitting {category} to cloud provider '{provider}'.")]
    BlockedByPrivacyPolicy { provider: String, category: String },

    #[error("Cloud confirmation required before sending request to '{provider}'.")]
    CloudConfirmationRequired {
        provider: String,
        preview_json: Value,
    },

    #[error("Usage or budget limit exceeded for provider '{provider}': {reason}")]
    BudgetExceeded { provider: String, reason: String },

    #[error("Circuit breaker open for provider '{0}'.")]
    CircuitOpen(String),

    #[error("Request timed out for provider '{0}'.")]
    Timeout(String),

    #[error("Request cancelled for provider '{0}'.")]
    Cancelled(String),

    #[error("Provider '{provider}' returned HTTP/API error ({status}): {message}")]
    ApiError {
        provider: String,
        status: u16,
        message: String,
    },

    #[error("Provider network error ({provider}): {message}")]
    Network { provider: String, message: String },
}

impl ProviderError {
    pub fn error_class(&self) -> OperationErrorClass {
        match self {
            Self::InvalidCredentials { .. } => OperationErrorClass::Authentication,
            Self::BlockedByLocalOnlyMode(_)
            | Self::BlockedByPrivacyPolicy { .. }
            | Self::CloudConfirmationRequired { .. }
            | Self::BudgetExceeded { .. } => OperationErrorClass::UserInterventionRequired,
            Self::UnsupportedCapability { .. } => OperationErrorClass::Configuration,
            Self::Unavailable(_) | Self::CircuitOpen(_) => OperationErrorClass::MissingDependency,
            Self::Timeout(_) | Self::Cancelled(_) => OperationErrorClass::ProcessTerminated,
            Self::RateLimited { .. } | Self::Network { .. } => OperationErrorClass::Transient,
            Self::ApiError { status, .. } => {
                if *status == 401 || *status == 403 {
                    OperationErrorClass::Authentication
                } else if *status == 400 || *status == 404 {
                    OperationErrorClass::Permanent
                } else {
                    OperationErrorClass::Transient
                }
            }
        }
    }

    /// True if fallback to a healthy backup provider makes sense (false for user policy blocks).
    pub fn is_fallback_eligible(&self) -> bool {
        !matches!(
            self,
            Self::BlockedByLocalOnlyMode(_)
                | Self::BlockedByPrivacyPolicy { .. }
                | Self::CloudConfirmationRequired { .. }
                | Self::BudgetExceeded { .. }
                | Self::Cancelled(_)
        )
    }
}

/// Unified asynchronous contract implemented by Ollama, Local OpenAI-Compatible, OpenAI,
/// Anthropic, Gemini, and Generic OpenAI-Compatible adapters.
pub trait AIProvider: Send + Sync + std::fmt::Debug {
    fn provider_id(&self) -> &str;
    fn kind(&self) -> ProviderKind;
    fn is_local(&self) -> bool;
    fn capabilities(&self) -> ModelCapabilities;

    fn list_models<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<ProviderModelInfo>>;

    fn get_model_info<'a>(
        &'a self,
        model_id: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderModelInfo>;

    fn generate<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse>;

    fn stream<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, (UnifiedChatResponse, Vec<StreamDelta>)>;

    /// Genuine incremental streaming emitting typed `StreamEvent`s in real time over `tx`.
    fn stream_events<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        tx: mpsc::Sender<StreamEvent>,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse>;

    fn generate_structured<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        schema: &'a Value,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Value>;

    fn run_tool_exchange<'a>(
        &'a self,
        req: &'a UnifiedChatRequest,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, UnifiedChatResponse>;

    fn embed<'a>(
        &'a self,
        model: &'a str,
        input: &'a str,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, Vec<f32>>;

    fn check_health<'a>(
        &'a self,
        cancel: &'a CancellationToken,
    ) -> BoxProviderFuture<'a, ProviderHealthReport>;
}
