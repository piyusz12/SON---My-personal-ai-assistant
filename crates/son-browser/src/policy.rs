use crate::error::BrowserError;
use regex::Regex;
use serde::{Deserialize, Serialize};
use son_security::audit::{AuditEventInput, SecurityAuditLogger};
use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, ToSocketAddrs};
use std::sync::LazyLock;
use url::Url;

static CAPTCHA_MFA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(recaptcha|hcaptcha|turnstile|verify you are human|are you a robot|two[- ]factor|2fa verification|multi[- ]factor|one[- ]time passcode|enter otp|authenticator code)\b")
        .unwrap_or_else(|_| unreachable!())
});

const FORBIDDEN_SCHEMES: &[&str] = &[
    "file",
    "javascript",
    "data",
    "chrome",
    "edge",
    "brave",
    "about",
    "vbscript",
    "blob",
    "filesystem",
    "ws",
    "wss",
    "ftp",
];

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct BrowserNetworkPolicy {
    /// Narrowly scoped `host:port` local development origins explicitly permitted (e.g. `127.0.0.1:45123`).
    #[serde(default)]
    pub allowed_local_origins: HashSet<String>,
    /// Optional explicit public domain allowlist (if non-empty, host must match one entry or subdomain).
    #[serde(default)]
    pub allowed_domains: Vec<String>,
    /// Explicit domain denylist checked fail-closed before resolution.
    #[serde(default)]
    pub denied_domains: Vec<String>,
    /// Whether cross-domain redirects during navigation are blocked unless allowlisted.
    #[serde(default = "default_true")]
    pub block_unexpected_cross_domain_redirects: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone)]
pub struct ValidatedNavigationTarget {
    pub url: Url,
    pub host: String,
    pub port: u16,
    pub is_explicit_local_dev: bool,
    pub resolved_ips: Vec<IpAddr>,
}

impl BrowserNetworkPolicy {
    pub fn with_local_dev_origin(mut self, host_port: impl Into<String>) -> Self {
        self.allowed_local_origins
            .insert(host_port.into().trim().to_ascii_lowercase());
        self
    }

    /// Strict validation blocking dangerous schemes, embedded credentials, loopback/private/IMDS IPs,
    /// DNS-rebinding private resolution, and denied hosts.
    pub fn validate_navigation_url(
        &self,
        raw_url: &str,
        resolve_dns: bool,
        audit: Option<&SecurityAuditLogger>,
    ) -> Result<ValidatedNavigationTarget, BrowserError> {
        let trimmed = raw_url.trim();
        let parsed = Url::parse(trimmed).map_err(|e| BrowserError::PolicyBlocked {
            url: trimmed.to_string(),
            reason: format!("Malformed URL: {e}"),
        })?;

        let scheme = parsed.scheme().to_ascii_lowercase();
        if FORBIDDEN_SCHEMES.contains(&scheme.as_str())
            || !matches!(scheme.as_str(), "http" | "https")
        {
            self.log_policy_decision(
                trimmed,
                "DENIED",
                &format!("Forbidden scheme '{scheme}'"),
                audit,
            );
            return Err(BrowserError::PolicyBlocked {
                url: trimmed.to_string(),
                reason: format!("Dangerous or unsupported URL scheme '{scheme}:' is blocked."),
            });
        }

        if !parsed.username().is_empty() || parsed.password().is_some() {
            self.log_policy_decision(
                trimmed,
                "DENIED",
                "Embedded URL credentials forbidden",
                audit,
            );
            return Err(BrowserError::PolicyBlocked {
                url: trimmed.to_string(),
                reason: "Embedded URL credentials are forbidden.".to_string(),
            });
        }

        let host = parsed
            .host_str()
            .map(str::to_ascii_lowercase)
            .filter(|h| !h.is_empty())
            .ok_or_else(|| BrowserError::PolicyBlocked {
                url: trimmed.to_string(),
                reason: "URL must specify a valid host.".to_string(),
            })?;

        let port = parsed.port_or_known_default().unwrap_or(80);
        let origin_key = format!("{host}:{port}");
        let is_explicit_local_dev = self.allowed_local_origins.contains(&origin_key);

        if host_matches_list(&host, &self.denied_domains) {
            self.log_policy_decision(trimmed, "DENIED", "Host is in explicit denylist", audit);
            return Err(BrowserError::PolicyBlocked {
                url: trimmed.to_string(),
                reason: format!("Host '{host}' is blocked by denylist."),
            });
        }

        if !self.allowed_domains.is_empty()
            && !is_explicit_local_dev
            && !host_matches_list(&host, &self.allowed_domains)
        {
            self.log_policy_decision(trimmed, "DENIED", "Host not in domain allowlist", audit);
            return Err(BrowserError::PolicyBlocked {
                url: trimmed.to_string(),
                reason: format!("Host '{host}' is not in the permitted domain allowlist."),
            });
        }

        if (host == "localhost"
            || host.ends_with(".localhost")
            || host.ends_with(".local")
            || host.ends_with(".internal"))
            && !is_explicit_local_dev
        {
            self.log_policy_decision(trimmed, "DENIED", "Localhost/internal host blocked", audit);
            return Err(BrowserError::PolicyBlocked {
                url: trimmed.to_string(),
                reason: format!(
                    "Localhost or internal destination '{host}' is blocked by default."
                ),
            });
        }

        if let Ok(ip) = host
            .trim_matches(|c| c == '[' || c == ']')
            .parse::<IpAddr>()
        {
            if is_forbidden_ip(ip) {
                if is_explicit_local_dev && ip.is_loopback() {
                    self.log_policy_decision(
                        trimmed,
                        "ALLOWED_LOCAL_DEV",
                        "Narrow loopback dev origin",
                        audit,
                    );
                    return Ok(ValidatedNavigationTarget {
                        url: parsed,
                        host,
                        port,
                        is_explicit_local_dev: true,
                        resolved_ips: vec![ip],
                    });
                }
                self.log_policy_decision(
                    trimmed,
                    "DENIED",
                    &format!("Private/loopback/IMDS IP {ip}"),
                    audit,
                );
                return Err(BrowserError::PolicyBlocked {
                    url: trimmed.to_string(),
                    reason: format!(
                        "Private, loopback, link-local, or reserved IP '{ip}' is blocked."
                    ),
                });
            }
            return Ok(ValidatedNavigationTarget {
                url: parsed,
                host,
                port,
                is_explicit_local_dev: false,
                resolved_ips: vec![ip],
            });
        }

        let mut resolved_ips = Vec::new();
        if resolve_dns {
            let addrs: Vec<_> = (host.as_str(), port)
                .to_socket_addrs()
                .map_err(|e| BrowserError::PolicyBlocked {
                    url: trimmed.to_string(),
                    reason: format!("DNS resolution failed for '{host}': {e}"),
                })?
                .collect();
            if addrs.is_empty() {
                return Err(BrowserError::PolicyBlocked {
                    url: trimmed.to_string(),
                    reason: format!("DNS resolution returned no addresses for '{host}'."),
                });
            }
            for addr in addrs {
                let ip = addr.ip();
                if is_forbidden_ip(ip) {
                    if is_explicit_local_dev && ip.is_loopback() {
                        resolved_ips.push(ip);
                        continue;
                    }
                    self.log_policy_decision(
                        trimmed,
                        "DENIED",
                        &format!("DNS resolved to forbidden IP {ip}"),
                        audit,
                    );
                    return Err(BrowserError::PolicyBlocked {
                        url: trimmed.to_string(),
                        reason: format!(
                            "Hostname '{host}' resolved to restricted address '{ip}' (SSRF / DNS rebinding protection)."
                        ),
                    });
                }
                resolved_ips.push(ip);
            }
        }

        self.log_policy_decision(trimmed, "ALLOWED", "Validated navigation target", audit);
        Ok(ValidatedNavigationTarget {
            url: parsed,
            host,
            port,
            is_explicit_local_dev,
            resolved_ips,
        })
    }

    /// Revalidate redirect hops including DNS rebinding checks and cross-domain redirect guards.
    pub fn validate_redirect(
        &self,
        original_url: &str,
        redirect_url: &str,
        allow_cross_domain: bool,
        resolve_dns: bool,
        audit: Option<&SecurityAuditLogger>,
    ) -> Result<ValidatedNavigationTarget, BrowserError> {
        let orig = Url::parse(original_url).map_err(|e| BrowserError::RedirectBlocked {
            from: original_url.to_string(),
            to: redirect_url.to_string(),
            reason: e.to_string(),
        })?;
        let target = self
            .validate_navigation_url(redirect_url, resolve_dns, audit)
            .map_err(|e| BrowserError::RedirectBlocked {
                from: original_url.to_string(),
                to: redirect_url.to_string(),
                reason: e.to_string(),
            })?;

        if self.block_unexpected_cross_domain_redirects && !allow_cross_domain {
            let orig_host = orig.host_str().unwrap_or_default().to_ascii_lowercase();
            let same_site = orig_host == target.host
                || target.host.ends_with(&format!(".{orig_host}"))
                || orig_host.ends_with(&format!(".{}", target.host));
            if !same_site {
                self.log_policy_decision(
                    redirect_url,
                    "DENIED_REDIRECT",
                    &format!("Cross-domain redirect from {orig_host} to {}", target.host),
                    audit,
                );
                return Err(BrowserError::RedirectBlocked {
                    from: original_url.to_string(),
                    to: redirect_url.to_string(),
                    reason: format!(
                        "Unexpected cross-domain redirect from '{orig_host}' to '{}' blocked.",
                        target.host
                    ),
                });
            }
        }

        Ok(target)
    }

    fn log_policy_decision(
        &self,
        url: &str,
        status: &str,
        reason: &str,
        audit: Option<&SecurityAuditLogger>,
    ) {
        if let Some(log) = audit {
            let safe_url = sanitize_url_for_audit(url);
            let mut details = BTreeMap::new();
            details.insert("target".to_string(), serde_json::Value::String(safe_url));
            details.insert(
                "reason".to_string(),
                serde_json::Value::String(reason.to_string()),
            );
            log.log_event(AuditEventInput {
                event_type: "BROWSER_NETWORK_POLICY",
                actor: "browser_policy",
                session_id: "",
                request_id: None,
                tool_name: Some("browser.navigate"),
                arguments: None,
                risk_level: Some(if status.starts_with("DENIED") {
                    "HIGH"
                } else {
                    "LOW"
                }),
                approval_id: None,
                status,
                details,
            });
        }
    }
}

pub fn sanitize_url_for_audit(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(u) => format!(
            "{}://{}{}{}",
            u.scheme(),
            u.host_str().unwrap_or(""),
            u.port().map(|p| format!(":{p}")).unwrap_or_default(),
            u.path()
        ),
        Err(_) => "<invalid-url>".to_string(),
    }
}

pub fn detect_captcha_or_mfa_indicators(
    title: &str,
    url: &str,
    visible_text: &str,
) -> Option<String> {
    let combined = format!(
        "{title}\n{url}\n{}",
        visible_text.chars().take(4000).collect::<String>()
    );
    CAPTCHA_MFA_RE
        .find(&combined)
        .map(|m| m.as_str().to_string())
}

fn host_matches_list(host: &str, list: &[String]) -> bool {
    list.iter().any(|entry| {
        let pat = entry.trim().to_ascii_lowercase();
        !pat.is_empty() && (host == pat || host.ends_with(&format!(".{pat}")))
    })
}

pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 0b0100_0000)
                || v4.octets() == [169, 254, 169, 254]
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(mapped));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.is_multicast()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_dangerous_schemes_localhost_private_ips_and_cross_domain_redirects() {
        let policy = BrowserNetworkPolicy::default();
        for bad in [
            "file:///C:/Windows/System32/drivers/etc/hosts",
            "javascript:alert(1)",
            "data:text/html,<script>alert(1)</script>",
            "chrome://settings",
            "edge://settings",
            "http://localhost:8080/",
            "http://127.0.0.1:11434/api/tags",
            "http://10.0.0.1/admin",
            "http://172.16.5.1/",
            "http://192.168.1.1/",
            "http://169.254.169.254/latest/meta-data/",
            "http://[::1]:8080/",
            "http://[::ffff:127.0.0.1]/",
        ] {
            assert!(
                policy.validate_navigation_url(bad, false, None).is_err(),
                "Expected URL '{bad}' to be blocked"
            );
        }

        // Narrow loopback dev origin allowed ONLY for exact host:port
        let dev_policy = BrowserNetworkPolicy::default().with_local_dev_origin("127.0.0.1:45555");
        assert!(dev_policy
            .validate_navigation_url("http://127.0.0.1:45555/test.html", true, None)
            .is_ok());
        assert!(dev_policy
            .validate_navigation_url("http://127.0.0.1:45556/test.html", true, None)
            .is_err());

        // Cross-domain redirect blocked
        let redir_err = dev_policy.validate_redirect(
            "http://127.0.0.1:45555/start",
            "http://192.168.1.50/steal",
            false,
            false,
            None,
        );
        assert!(matches!(
            redir_err,
            Err(BrowserError::RedirectBlocked { .. })
        ));
    }
}
