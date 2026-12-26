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
use std::sync::Arc;
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;
use url::Url;
use uuid::Uuid;

const REFRESH_SKEW_SECS: i64 = 60;
const PKCE_DEFAULT_TIMEOUT_SECS: u64 = 180;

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
    #[serde(default)]
    pub session_id: String,
    pub state: String,
    #[serde(skip_serializing)]
    pub code_verifier: String,
    pub code_challenge: String,
    pub redirect_uri: String,
    pub authorize_url: String,
    pub scopes: Vec<String>,
    #[serde(default)]
    pub expires_at_epoch: i64,
}

/// Live status of an ephemeral desktop loopback OAuth session (`127.0.0.1:<port>/oauth/callback`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum LoopbackOAuthStatus {
    Waiting {
        session_id: String,
        connector_id: String,
        redirect_uri: String,
        expires_at_epoch: i64,
    },
    Completed {
        session_id: String,
        connector_id: String,
        scopes: Vec<String>,
        account_label: Option<String>,
    },
    Failed {
        session_id: String,
        connector_id: String,
        error: String,
        reauth_required: bool,
    },
    Expired {
        session_id: String,
        connector_id: String,
    },
    NotFound,
}

#[derive(Debug, Default)]
pub struct OAuthFlowManager {
    pending: Arc<Mutex<HashMap<String, OAuthPkceRequest>>>,
    loopback_statuses: Arc<Mutex<HashMap<String, LoopbackOAuthStatus>>>,
    refresh_locks: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
}

impl OAuthFlowManager {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts an OAuth 2.0 Authorization Code + PKCE (S256) flow using an explicit redirect URI.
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
        let session_id = format!("oauth_{}", Uuid::new_v4().simple());
        let scope_str = scopes.join(" ");
        let expires_at_epoch = Utc::now().timestamp() + PKCE_DEFAULT_TIMEOUT_SECS as i64;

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
            session_id,
            state,
            code_verifier: verifier,
            code_challenge,
            redirect_uri: redirect_uri.to_string(),
            authorize_url: parsed.to_string(),
            scopes: scopes.to_vec(),
            expires_at_epoch,
        };
        self.pending
            .lock()
            .insert(connector_id.to_string(), req.clone());
        Ok(req)
    }

    /// Starts an ephemeral loopback HTTP listener on `127.0.0.1:0` and completes PKCE code
    /// exchange automatically upon browser redirect without manual code copy/paste.
    #[allow(clippy::too_many_arguments)]
    pub async fn begin_loopback_pkce<F>(
        &self,
        connector_id: &str,
        auth_endpoint: &str,
        token_endpoint: &str,
        client_id: &str,
        scopes: &[String],
        timeout_secs: u64,
        vault: Arc<DpapiSecretVault>,
        on_complete: F,
    ) -> Result<OAuthPkceRequest, ConnectorError>
    where
        F: FnOnce(Result<OAuthTokenSet, ConnectorError>) + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| {
            ConnectorError::OAuthError(
                connector_id.to_string(),
                format!("Failed binding loopback OAuth callback listener: {e}"),
            )
        })?;
        let port = listener
            .local_addr()
            .map_err(|e| ConnectorError::OAuthError(connector_id.to_string(), e.to_string()))?
            .port();
        let redirect_uri = format!("http://127.0.0.1:{port}/oauth/callback");

        let mut req = self.begin_pkce(
            connector_id,
            auth_endpoint,
            client_id,
            &redirect_uri,
            scopes,
        )?;
        let bounded_timeout = timeout_secs.clamp(5, 600);
        req.expires_at_epoch = Utc::now().timestamp() + bounded_timeout as i64;
        self.pending
            .lock()
            .insert(connector_id.to_string(), req.clone());

        let sid = req.session_id.clone();
        let cid = connector_id.to_string();
        let expected_state = req.state.clone();
        let token_ep = token_endpoint.to_string();
        let cid_client = client_id.to_string();
        let pending_map = Arc::clone(&self.pending);
        let status_map = Arc::clone(&self.loopback_statuses);

        status_map.lock().insert(
            sid.clone(),
            LoopbackOAuthStatus::Waiting {
                session_id: sid.clone(),
                connector_id: cid.clone(),
                redirect_uri: redirect_uri.clone(),
                expires_at_epoch: req.expires_at_epoch,
            },
        );

        tokio::spawn(async move {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(bounded_timeout);
            let mut on_done = Some(on_complete);

            loop {
                let accept_res = tokio::select! {
                    _ = tokio::time::sleep_until(deadline) => {
                        pending_map.lock().remove(&cid);
                        status_map.lock().insert(
                            sid.clone(),
                            LoopbackOAuthStatus::Expired {
                                session_id: sid.clone(),
                                connector_id: cid.clone(),
                            },
                        );
                        if let Some(cb) = on_done.take() {
                            cb(Err(ConnectorError::OAuthError(
                                cid.clone(),
                                "Loopback OAuth authorization timed out before callback received.".to_string(),
                            )));
                        }
                        break;
                    }
                    r = listener.accept() => r,
                };

                let Ok((mut stream, _peer)) = accept_res else {
                    continue;
                };

                let mut buf = [0u8; 8192];
                let n = tokio::time::timeout(Duration::from_secs(5), stream.read(&mut buf))
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let raw_req = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw_req.lines().next().unwrap_or("");
                let target = first_line.split_whitespace().nth(1).unwrap_or("/");
                let parsed = Url::parse(&format!("http://127.0.0.1{target}"));
                let Ok(url) = parsed else {
                    let _ = write_http_html(
                        &mut stream,
                        400,
                        "Invalid OAuth Callback",
                        "Malformed request URI.",
                    )
                    .await;
                    continue;
                };

                if url.path() != "/oauth/callback" {
                    let _ = write_http_html(
                        &mut stream,
                        404,
                        "Not Found",
                        "Unknown callback endpoint.",
                    )
                    .await;
                    continue;
                }

                let mut code_param: Option<String> = None;
                let mut state_param: Option<String> = None;
                let mut err_param: Option<String> = None;
                for (k, v) in url.query_pairs() {
                    match k.as_ref() {
                        "code" => code_param = Some(v.into_owned()),
                        "state" => state_param = Some(v.into_owned()),
                        "error" => err_param = Some(v.into_owned()),
                        _ => {}
                    }
                }

                if let Some(err_str) = err_param {
                    pending_map.lock().remove(&cid);
                    let safe_msg = format!(
                        "Authorization rejected by provider: {}",
                        escape_html(&err_str)
                    );
                    let _ =
                        write_http_html(&mut stream, 400, "Authorization Failed", &safe_msg).await;
                    status_map.lock().insert(
                        sid.clone(),
                        LoopbackOAuthStatus::Failed {
                            session_id: sid.clone(),
                            connector_id: cid.clone(),
                            error: err_str.clone(),
                            reauth_required: true,
                        },
                    );
                    if let Some(cb) = on_done.take() {
                        cb(Err(ConnectorError::OAuthError(cid.clone(), err_str)));
                    }
                    break;
                }

                let (Some(code), Some(ret_state)) = (code_param, state_param) else {
                    let _ = write_http_html(
                        &mut stream,
                        400,
                        "Invalid Callback",
                        "Missing OAuth code or state parameter.",
                    )
                    .await;
                    continue;
                };

                if ret_state != expected_state {
                    let _ = write_http_html(
                        &mut stream,
                        400,
                        "CSRF Validation Failed",
                        "State mismatch. This callback was rejected.",
                    )
                    .await;
                    continue;
                }

                // Single-use PKCE session consumption prevents replay attacks on duplicate callbacks.
                let pending = pending_map.lock().remove(&cid);
                let exchange_res = match pending {
                    Some(p) if p.state == ret_state => {
                        exchange_code_with_pending(&cid, &token_ep, &cid_client, &code, &p, &vault)
                            .await
                    }
                    _ => Err(ConnectorError::OAuthError(
                        cid.clone(),
                        "OAuth session already consumed or invalid.".to_string(),
                    )),
                };

                match exchange_res {
                    Ok(ts) => {
                        let _ = write_http_html(
                            &mut stream,
                            200,
                            "SON Connected",
                            "Authorization completed securely. You may close this browser tab and return to SON.",
                        )
                        .await;
                        status_map.lock().insert(
                            sid.clone(),
                            LoopbackOAuthStatus::Completed {
                                session_id: sid.clone(),
                                connector_id: cid.clone(),
                                scopes: ts.scopes.clone(),
                                account_label: ts.account_label.clone(),
                            },
                        );
                        if let Some(cb) = on_done.take() {
                            cb(Ok(ts));
                        }
                    }
                    Err(e) => {
                        let _ = write_http_html(
                            &mut stream,
                            500,
                            "Token Exchange Failed",
                            &escape_html(&e.to_string()),
                        )
                        .await;
                        status_map.lock().insert(
                            sid.clone(),
                            LoopbackOAuthStatus::Failed {
                                session_id: sid.clone(),
                                connector_id: cid.clone(),
                                error: e.to_string(),
                                reauth_required: true,
                            },
                        );
                        if let Some(cb) = on_done.take() {
                            cb(Err(e));
                        }
                    }
                }
                break;
            }
        });

        Ok(req)
    }

    pub fn loopback_status(&self, session_id: &str) -> LoopbackOAuthStatus {
        self.loopback_statuses
            .lock()
            .get(session_id)
            .cloned()
            .unwrap_or(LoopbackOAuthStatus::NotFound)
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

        if Utc::now().timestamp() > pending.expires_at_epoch {
            return Err(ConnectorError::OAuthError(
                connector_id.to_string(),
                "PKCE authorization session expired before code exchange.".to_string(),
            ));
        }

        if pending.state != returned_state {
            return Err(ConnectorError::OAuthError(
                connector_id.to_string(),
                "OAuth CSRF state mismatch.".to_string(),
            ));
        }

        exchange_code_with_pending(
            connector_id,
            token_endpoint,
            client_id,
            code,
            &pending,
            vault,
        )
        .await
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

    pub fn load_token_raw(
        &self,
        connector_id: &str,
        vault: &DpapiSecretVault,
    ) -> Result<OAuthTokenSet, ConnectorError> {
        let key = connector_secret_key(connector_id);
        let raw = vault
            .get_secret(&key)
            .map_err(|e| ConnectorError::OAuthError(connector_id.to_string(), e.to_string()))?
            .ok_or_else(|| ConnectorError::MissingCredentials(connector_id.to_string()))?;
        serde_json::from_str::<OAuthTokenSet>(&raw).map_err(|e| {
            ConnectorError::OAuthError(
                connector_id.to_string(),
                format!("Corrupted DPAPI OAuth token record: {e}"),
            )
        })
    }

    pub fn load_token(
        &self,
        connector_id: &str,
        vault: &DpapiSecretVault,
    ) -> Result<OAuthTokenSet, ConnectorError> {
        let ts = self.load_token_raw(connector_id, vault)?;
        if is_token_expired(&ts, 0) {
            return Err(ConnectorError::MissingCredentials(format!(
                "{connector_id} (OAuth token expired)"
            )));
        }
        Ok(ts)
    }

    /// Loads an active token, automatically executing a concurrency-safe single-flight OAuth refresh
    /// + refresh-token rotation when expired or near expiry (`REFRESH_SKEW_SECS`).
    pub async fn load_valid_token(
        &self,
        connector_id: &str,
        token_endpoint: &str,
        client_id: &str,
        vault: &DpapiSecretVault,
    ) -> Result<OAuthTokenSet, ConnectorError> {
        let ts = self.load_token_raw(connector_id, vault)?;
        if !is_token_expired(&ts, REFRESH_SKEW_SECS) {
            return Ok(ts);
        }
        if ts.refresh_token.as_deref().unwrap_or("").is_empty() {
            return Err(ConnectorError::MissingCredentials(format!(
                "{connector_id} (OAuth token expired; reauth_required)"
            )));
        }
        self.refresh_access_token(connector_id, token_endpoint, client_id, vault)
            .await
    }

    /// Single-flight OAuth 2.0 refresh token exchange & rotation per connector.
    pub async fn refresh_access_token(
        &self,
        connector_id: &str,
        token_endpoint: &str,
        client_id: &str,
        vault: &DpapiSecretVault,
    ) -> Result<OAuthTokenSet, ConnectorError> {
        let lock = {
            let mut map = self.refresh_locks.lock();
            Arc::clone(
                map.entry(connector_id.to_string())
                    .or_insert_with(|| Arc::new(AsyncMutex::new(()))),
            )
        };
        let _guard = lock.lock().await;

        let current = self.load_token_raw(connector_id, vault)?;
        if !is_token_expired(&current, REFRESH_SKEW_SECS) {
            return Ok(current);
        }
        let Some(refresh_tok) = current
            .refresh_token
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        else {
            return Err(ConnectorError::MissingCredentials(format!(
                "{connector_id} (missing refresh_token; reauth_required)"
            )));
        };

        let http = Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| ConnectorError::Network {
                connector: connector_id.to_string(),
                message: scrub_sensitive_text(&e.to_string()),
            })?;

        let encoded = {
            let mut ser = url::form_urlencoded::Serializer::new(String::new());
            ser.append_pair("grant_type", "refresh_token");
            ser.append_pair("refresh_token", refresh_tok);
            if !client_id.trim().is_empty() {
                ser.append_pair("client_id", client_id.trim());
            }
            ser.finish()
        };

        let resp = http
            .post(token_endpoint)
            .header("Accept", "application/json")
            .header("Content-Type", "application/x-www-form-urlencoded")
            .body(encoded)
            .send()
            .await
            .map_err(|e| ConnectorError::Network {
                connector: connector_id.to_string(),
                message: scrub_sensitive_text(&e.to_string()),
            })?;

        let status = resp.status().as_u16();
        let body_text = resp.text().await.unwrap_or_default();
        if status == 400 || status == 401 {
            return Err(ConnectorError::OAuthError(
                connector_id.to_string(),
                format!(
                    "reauth_required: refresh token rejected (HTTP {status}): {}",
                    scrub_sensitive_text(&body_text)
                ),
            ));
        }
        if status >= 400 {
            return Err(ConnectorError::ApiError {
                connector: connector_id.to_string(),
                status,
                message: scrub_sensitive_text(&body_text),
            });
        }

        let val: serde_json::Value = serde_json::from_str(&body_text).map_err(|e| {
            ConnectorError::OAuthError(
                connector_id.to_string(),
                format!("Invalid JSON refresh response: {e}"),
            )
        })?;
        let access_token = val
            .get("access_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                ConnectorError::OAuthError(
                    connector_id.to_string(),
                    "Refresh response missing access_token.".to_string(),
                )
            })?
            .to_string();

        let expires_at_utc = val
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .map(|secs| (Utc::now() + ChronoDuration::seconds(secs)).to_rfc3339());
        let rotated_refresh = val
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_string)
            .or_else(|| current.refresh_token.clone());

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
            .unwrap_or_else(|| current.scopes.clone());

        let updated = OAuthTokenSet {
            access_token,
            refresh_token: rotated_refresh,
            token_type: val
                .get("token_type")
                .and_then(|v| v.as_str())
                .unwrap_or(&current.token_type)
                .to_string(),
            scopes: scope_vec,
            expires_at_utc,
            account_label: current.account_label,
        };
        store_token_set(connector_id, &updated, vault)?;
        Ok(updated)
    }

    /// Best-effort upstream revocation followed by unconditional local DPAPI wipe.
    pub async fn revoke_remote_and_local(
        &self,
        connector_id: &str,
        revocation_endpoint: Option<&str>,
        vault: &DpapiSecretVault,
    ) -> Result<bool, ConnectorError> {
        if let Some(ep) = revocation_endpoint.map(str::trim).filter(|s| !s.is_empty()) {
            if let Ok(ts) = self.load_token_raw(connector_id, vault) {
                let target_tok = ts
                    .refresh_token
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&ts.access_token);
                if let Ok(http) = Client::builder()
                    .timeout(Duration::from_secs(10))
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                {
                    let encoded = {
                        let mut ser = url::form_urlencoded::Serializer::new(String::new());
                        ser.append_pair("token", target_tok);
                        ser.finish()
                    };
                    let _ = http
                        .post(ep)
                        .header("Content-Type", "application/x-www-form-urlencoded")
                        .body(encoded)
                        .send()
                        .await;
                }
            }
        }
        self.revoke_local_token(connector_id, vault)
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

pub fn is_token_expired(ts: &OAuthTokenSet, skew_secs: i64) -> bool {
    let Some(exp) = &ts.expires_at_utc else {
        return false;
    };
    if let Ok(dt) = DateTime::parse_from_rfc3339(exp) {
        dt.with_timezone(&Utc) <= Utc::now() + ChronoDuration::seconds(skew_secs)
    } else {
        true
    }
}

async fn exchange_code_with_pending(
    connector_id: &str,
    token_endpoint: &str,
    client_id: &str,
    code: &str,
    pending: &OAuthPkceRequest,
    vault: &DpapiSecretVault,
) -> Result<OAuthTokenSet, ConnectorError> {
    let http = Client::builder()
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|e| ConnectorError::Network {
            connector: connector_id.to_string(),
            message: scrub_sensitive_text(&e.to_string()),
        })?;

    let encoded_form = {
        let mut ser = url::form_urlencoded::Serializer::new(String::new());
        ser.append_pair("grant_type", "authorization_code");
        ser.append_pair("code", code);
        ser.append_pair("redirect_uri", pending.redirect_uri.as_str());
        ser.append_pair("client_id", client_id);
        ser.append_pair("code_verifier", pending.code_verifier.as_str());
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

async fn write_http_html(
    stream: &mut tokio::net::TcpStream,
    code: u16,
    title: &str,
    message: &str,
) -> std::io::Result<()> {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        404 => "Not Found",
        _ => "Internal Server Error",
    };
    let html = format!(
        "<!doctype html><html><head><meta charset='utf-8'><title>{title}</title></head>\
        <body style='font-family:Segoe UI,sans-serif;padding:40px;background:#0f172a;color:#e2e8f0;'>\
        <h2>{title}</h2><p>{message}</p></body></html>"
    );
    let resp = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        html.len(),
        html
    );
    stream.write_all(resp.as_bytes()).await?;
    stream.flush().await
}

fn escape_html(raw: &str) -> String {
    raw.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Safe read-only HTTP GET with bounded jittered exponential backoff for `429` / `5xx` / transient
/// network errors. Never retries on `401`/`403`/`404` or `4xx` client failures.
pub(crate) async fn get_json_with_retry(
    http: &Client,
    connector_id: &str,
    url: &str,
    token: &str,
    extra_headers: &[(&str, &str)],
) -> Result<serde_json::Value, ConnectorError> {
    let delays_ms = [0u64, 50, 150];
    let mut last_err: Option<ConnectorError> = None;

    for (attempt, base_ms) in delays_ms.iter().enumerate() {
        if attempt > 0 {
            let jitter = (attempt as u64 * 17) % 30;
            tokio::time::sleep(Duration::from_millis(*base_ms + jitter)).await;
        }
        let mut req = http.get(url).bearer_auth(token);
        for (k, v) in extra_headers {
            req = req.header(*k, *v);
        }
        match req.send().await {
            Ok(resp) => {
                let status = resp.status().as_u16();
                let retry_after_ms = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .map(|secs| secs.min(2) * 1000);
                let text = resp.text().await.unwrap_or_default();
                if status < 400 {
                    return serde_json::from_str(&text).map_err(|e| ConnectorError::ApiError {
                        connector: connector_id.to_string(),
                        status,
                        message: format!("Invalid JSON response from '{connector_id}': {e}"),
                    });
                }
                let retryable = status == 429 || status >= 500;
                let err = ConnectorError::ApiError {
                    connector: connector_id.to_string(),
                    status,
                    message: scrub_sensitive_text(&text),
                };
                if !retryable || attempt + 1 >= delays_ms.len() {
                    return Err(err);
                }
                if let Some(ra_ms) = retry_after_ms {
                    tokio::time::sleep(Duration::from_millis(ra_ms)).await;
                }
                last_err = Some(err);
            }
            Err(e) => {
                let err = ConnectorError::Network {
                    connector: connector_id.to_string(),
                    message: scrub_sensitive_text(&e.to_string()),
                };
                if attempt + 1 >= delays_ms.len() {
                    return Err(err);
                }
                last_err = Some(err);
            }
        }
    }

    Err(last_err.unwrap_or_else(|| ConnectorError::Network {
        connector: connector_id.to_string(),
        message: "GET failed after bounded retries.".to_string(),
    }))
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
