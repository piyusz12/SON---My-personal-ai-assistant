//! OAuth 2.0 PKCE authorization flow manager and DPAPI token persistence (`Phase 4`).
//!
//! Security invariants:
//! - Generates CSPRNG state + PKCE S256 verifier/challenge pairs using UUID v4 entropy + SHA-256.
//! - Stores `OAuthTokenSet` exclusively inside `DpapiSecretVault` under `connector:<id>:oauth_token`.
//! - Never writes access tokens, refresh tokens, or client secrets into plain JSON connector settings or logs.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use parking_lot::Mutex;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use son_telemetry::scrub_sensitive_text;
use son_windows::DpapiSecretVault;
use std::collections::HashMap;
use std::time::Duration;
use thiserror::Error;
use url::Url;
use uuid::Uuid;

#[derive(Debug, Error)]
pub enum ConnectorError {
    #[error("Connector '{0}' not found or disabled.")]
    Unavailable(String),

    #[error("Connector '{0}' is set to read-only mode; write operation denied.")]
    ReadOnlyViolation(String),

    #[error("Credentials missing or expired for connector '{0}'.")]
    MissingCredentials(String),

    #[error("OAuth error for connector '{0}': {1}")]
    OAuthError(String, String),

    #[error("Connector '{connector}' HTTP error ({status}): {message}")]
    ApiError {
        connector: String,
        status: u16,
        message: String,
    },

    #[error("Connector '{connector}' network failure: {message}")]
    Network { connector: String, message: String },
}

pub fn connector_secret_key(connector_id: &str) -> String {
    format!("connector:{connector_id}:oauth_token")
}

/// Persisted strictly in `DpapiSecretVault` as serialized JSON.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthTokenSet {
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub token_type: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub expires_at_utc: Option<String>,
    #[serde(default)]
    pub account_label: Option<String>,
}

/// Pending authorization request state held in RAM until the redirect code arrives.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OAuthPkceRequest {
    pub connector_id: String,
    pub state: String,
    #[serde(skip_serializing)]
    pub code_verifier: String,
    pub code_challenge: String,
    pub redirect_uri: String,
    pub authorize_url: String,
    pub scopes: Vec<String>,
}

#[derive(Debug, Default)]
pub struct OAuthFlowManager {
    pending: Mutex<HashMap<String, OAuthPkceRequest>>,
}

impl OAuthFlowManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts an OAuth 2.0 Authorization Code + PKCE (S256) flow and returns the user consent URL.
    pub fn begin_pkce(
        &self,
        connector_id: &str,
        auth_endpoint: &str,
        client_id: &str,
        redirect_uri: &str,
        scopes: &[String],
    ) -> Result<OAuthPkceRequest, ConnectorError> {
        let mut parsed = Url::parse(auth_endpoint).map_err(|e| {
            ConnectorError::OAuthError(
                connector_id.to_string(),
                format!("Invalid authorize endpoint URL: {e}"),
            )
        })?;

        let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let challenge_bytes = Sha256::digest(verifier.as_bytes());
        let code_challenge = URL_SAFE_NO_PAD.encode(challenge_bytes);
        let state = Uuid::new_v4().simple().to_string();
        let scope_str = scopes.join(" ");

        {
            let mut q = parsed.query_pairs_mut();
            q.append_pair("response_type", "code");
            q.append_pair("client_id", client_id);
            q.append_pair("redirect_uri", redirect_uri);
            q.append_pair("state", &state);
            q.append_pair("code_challenge", &code_challenge);
            q.append_pair("code_challenge_method", "S256");
            if !scope_str.is_empty() {
                q.append_pair("scope", &scope_str);
            }
        }

        let req = OAuthPkceRequest {
            connector_id: connector_id.to_string(),
            state,
            code_verifier: verifier,
            code_challenge,
            redirect_uri: redirect_uri.to_string(),
            authorize_url: parsed.to_string(),
            scopes: scopes.to_vec(),
        };
        self.pending
            .lock()
            .insert(connector_id.to_string(), req.clone());
        Ok(req)
    }

    /// Validates CSRF state and exchanges the authorization code + PKCE verifier at `token_endpoint`.
    pub async fn exchange_code(
        &self,
        connector_id: &str,
        token_endpoint: &str,
        client_id: &str,
        code: &str,
        returned_state: &str,
        vault: &DpapiSecretVault,
    ) -> Result<OAuthTokenSet, ConnectorError> {
        let pending = self.pending.lock().remove(connector_id).ok_or_else(|| {
            ConnectorError::OAuthError(
                connector_id.to_string(),
                "No pending PKCE authorization session for this connector.".to_string(),
            )
        })?;

        if pending.state != returned_state {
            return Err(ConnectorError::OAuthError(
                connector_id.to_string(),
                "OAuth CSRF state mismatch.".to_string(),
            ));
        }

        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| ConnectorError::Network {
                connector: connector_id.to_string(),
                message: scrub_sensitive_text(&e.to_string()),
            })?;

        let params = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", pending.redirect_uri.as_str()),
            ("client_id", client_id),
            ("code_verifier", pending.code_verifier.as_str()),
        ];

        let encoded_form = {
            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            for (k, v) in params {
                ser.append_pair(k, v);
            }
            ser.finish()
        };

        let resp = http
            .post(token_endpoint)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(encoded_form)
            .send()
            .await
            .map_err(|e| ConnectorError::Network {
                connector: connector_id.to_string(),
                message: scrub_sensitive_text(&e.to_string()),
            })?;

        let status = resp.status().as_u16();
        let body_text = resp.text().await.unwrap_or_default();
        if status >= 400 {
            return Err(ConnectorError::OAuthError(
                connector_id.to_string(),
                format!(
                    "Token endpoint HTTP {status}: {}",
                    scrub_sensitive_text(&body_text)
                ),
            ));
        }

        let val: serde_json::Value = serde_json::from_str(&body_text).map_err(|e| {
            ConnectorError::OAuthError(
                connector_id.to_string(),
                format!("Invalid JSON token response: {e}"),
            )
        })?;
        let access_token = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ConnectorError::OAuthError(
                    connector_id.to_string(),
                    "Token endpoint response missing access_token.".to_string(),
                )
            })?
            .to_string();

        let expires_at_utc = val
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .map(|secs| (Utc::now() + ChronoDuration::seconds(secs)).to_rfc3339());

        let scope_vec = val
            .get("scope")
            .and_then(|v| v.as_str())
            .map(|s| {
                s.split([' ', ','])
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_else(|| pending.scopes.clone());

        let token_set = OAuthTokenSet {
            access_token,
            refresh_token: val
                .get("refresh_token")
                .and_then(|v| v.as_str())
                .map(str::to_string),
            token_type: val
                .get("token_type")
                .and_then(|v| v.as_str())
                .unwrap_or("Bearer")
                .to_string(),
            scopes: scope_vec,
            expires_at_utc,
            account_label: None,
        };

        store_token_set(connector_id, &token_set, vault)?;
        Ok(token_set)
    }

    /// Stores a direct personal access token (e.g., GitHub PAT) encrypted inside DPAPI vault.
    pub fn store_personal_token(
        &self,
        connector_id: &str,
        token: &str,
        scopes: Vec<String>,
        account_label: Option<String>,
        vault: &DpapiSecretVault,
    ) -> Result<(), ConnectorError> {
        let trimmed = token.trim();
        if trimmed.is_empty() {
            return Err(ConnectorError::MissingCredentials(connector_id.to_string()));
        }
        let token_set = OAuthTokenSet {
            access_token: trimmed.to_string(),
            refresh_token: None,
            token_type: "Bearer".to_string(),
            scopes,
            expires_at_utc: None,
            account_label,
        };
        store_token_set(connector_id, &token_set, vault)
    }

    pub fn load_token(
        &self,
        connector_id: &str,
        vault: &DpapiSecretVault,
    ) -> Result<OAuthTokenSet, ConnectorError> {
        let key = connector_secret_key(connector_id);
        let raw = vault
            .get_secret(&key)
            .map_err(|e| ConnectorError::OAuthError(connector_id.to_string(), e.to_string()))?
            .ok_or_else(|| ConnectorError::MissingCredentials(connector_id.to_string()))?;
        let ts: OAuthTokenSet = serde_json::from_str(&raw).map_err(|e| {
            ConnectorError::OAuthError(
                connector_id.to_string(),
                format!("Corrupted DPAPI OAuth token record: {e}"),
            )
        })?;
        if let Some(exp) = &ts.expires_at_utc {
            if let Ok(dt) = DateTime::parse_from_rfc3339(exp) {
                if dt.with_timezone(&Utc) <= Utc::now() {
                    return Err(ConnectorError::MissingCredentials(format!(
                        "{connector_id} (OAuth token expired)"
                    )));
                }
            }
        }
        Ok(ts)
    }

    pub fn revoke_local_token(
        &self,
        connector_id: &str,
        vault: &DpapiSecretVault,
    ) -> Result<bool, ConnectorError> {
        self.pending.lock().remove(connector_id);
        let key = connector_secret_key(connector_id);
        vault
            .delete_secret(&key)
            .map_err(|e| ConnectorError::OAuthError(connector_id.to_string(), e.to_string()))
    }
}

pub fn store_token_set(
    connector_id: &str,
    tokens: &OAuthTokenSet,
    vault: &DpapiSecretVault,
) -> Result<(), ConnectorError> {
    let key = connector_secret_key(connector_id);
    let payload = serde_json::to_string(tokens)
        .map_err(|e| ConnectorError::OAuthError(connector_id.to_string(), e.to_string()))?;
    vault
        .set_secret(&key, &payload)
        .map_err(|e| ConnectorError::OAuthError(connector_id.to_string(), e.to_string()))
}
