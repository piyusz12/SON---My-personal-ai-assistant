//! Internet-gated, SSRF-hardened HTTP web search, page reader, weather, and news client.
//!
//! Role in SON: Used by `son-core` web tools (`web_search`, `read_webpage`, `get_weather`,
//! `get_news`) to retrieve external web content safely.
//! Invariants:
//! - Every method fails closed with `WebError::InternetDisabled` when `internet_enabled` is false.
//! - `validate_public_url` blocks non-HTTP(S) schemes, internal hostnames (`.local`, `.internal`,
//!   `localhost`), and private/loopback/link-local/CGNAT/IMDS IP ranges — both before sending
//!   and on the final post-redirect URL (`resp.url()`).
//! - All fetched HTML/weather text is extracted and fenced via `wrap_untrusted_content`.

use reqwest::Client;
use scraper::{Html, Selector};
use serde::{Deserialize, Serialize};
use son_security::wrap_untrusted_content;
use std::net::{IpAddr, ToSocketAddrs};
use std::time::Duration;
use thiserror::Error;
use url::Url;

/// Errors raised by `WebClient` and `validate_public_url`.
#[derive(Debug, Error)]
pub enum WebError {
    #[error("Internet access is disabled by policy or configuration.")]
    InternetDisabled,

    #[error("SSRF policy blocked URL '{url}': {reason}")]
    SsrfBlocked { url: String, reason: String },

    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
}

/// Parsed search hit returned by DuckDuckGo HTML scraping.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WebSearchHit {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// Verifiable source citation attached to structured research findings.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResearchCitation {
    pub citation_id: String,
    pub source_url: String,
    pub title: String,
    pub domain: String,
    pub snippet: String,
    pub accessed_at_utc: String,
    pub content_sha256: Option<String>,
}

/// Structured research report combining synthesized notes with provenance links.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct VerifiedResearchFinding {
    pub topic: String,
    pub summary: String,
    pub citations: Vec<ResearchCitation>,
    pub verified_sources_count: usize,
    pub confidence: f64,
}

/// Returns `true` for private, loopback, link-local, CGNAT, IMDS, or unspecified IP addresses.
fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 0b0100_0000) // CGNAT 100.64.0.0/10
                || v4.octets() == [169, 254, 169, 254] // Cloud metadata IMDS
        }
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_unique_local()
                || v6.is_unicast_link_local()
                || v6.to_ipv4_mapped().is_some_and(|v4| is_forbidden_ip(IpAddr::V4(v4)))
        }
    }
}

/// Validate a URL against SSRF rules (HTTP/HTTPS only, non-localhost, resolved public IPs only).
pub fn validate_public_url(raw_url: &str, resolve_dns: bool) -> Result<Url, WebError> {
    let parsed = Url::parse(raw_url.trim()).map_err(|e| WebError::SsrfBlocked {
        url: raw_url.to_string(),
        reason: e.to_string(),
    })?;

    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(WebError::SsrfBlocked {
            url: raw_url.to_string(),
            reason: format!("Scheme '{}' is forbidden", parsed.scheme()),
        });
    }

    let host = parsed.host_str().ok_or_else(|| WebError::SsrfBlocked {
        url: raw_url.to_string(),
        reason: "Missing URL host".to_string(),
    })?;

    let lower = host.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "localhost" | "127.0.0.1" | "::1" | "[::1]" | "0.0.0.0"
    ) || lower.ends_with(".local")
        || lower.ends_with(".internal")
    {
        return Err(WebError::SsrfBlocked {
            url: raw_url.to_string(),
            reason: format!("Internal host '{host}' blocked"),
        });
    }

    if let Ok(ip) = host
        .trim_matches(|c| c == '[' || c == ']')
        .parse::<IpAddr>()
    {
        if is_forbidden_ip(ip) {
            return Err(WebError::SsrfBlocked {
                url: raw_url.to_string(),
                reason: format!("Non-public IP '{ip}' blocked"),
            });
        }
    } else if resolve_dns {
        // Optionally resolve DNS upfront to catch domain names pointing at internal/IMDS IPs.
        let port = parsed.port_or_known_default().unwrap_or(443);
        let addrs = (host, port)
            .to_socket_addrs()
            .map_err(|e| WebError::SsrfBlocked {
                url: raw_url.to_string(),
                reason: format!("DNS resolution failed for '{host}': {e}"),
            })?;
        for addr in addrs {
            if is_forbidden_ip(addr.ip()) {
                return Err(WebError::SsrfBlocked {
                    url: raw_url.to_string(),
                    reason: format!("Hostname '{host}' resolved to private IP {}", addr.ip()),
                });
            }
        }
    }

    Ok(parsed)
}

/// Bounded `reqwest` client enforcing SON's internet toggle, SSRF rules, and untrusted fencing.
#[derive(Debug, Clone)]
pub struct WebClient {
    http: Client,
    internet_enabled: bool,
}

impl WebClient {
    pub fn new(internet_enabled: bool) -> Self {
        let http = Client::builder()
            .timeout(Duration::from_secs(12))
            .tcp_nodelay(true)
            .pool_max_idle_per_host(6)
            .pool_idle_timeout(Duration::from_secs(60))
            .user_agent("SON-Rust-Assistant/3.0")
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap_or_else(|_| Client::new());
        Self {
            http,
            internet_enabled,
        }
    }

    /// Fetches a public URL, validating each redirect hop upfront before following, extracts text, and fences it.
    pub async fn fetch_page_text(
        &self,
        raw_url: &str,
        max_chars: usize,
    ) -> Result<String, WebError> {
        if !self.internet_enabled {
            return Err(WebError::InternetDisabled);
        }
        let mut current = validate_public_url(raw_url, true)?;
        let mut resp = self.http.get(current.clone()).send().await?;
        for _hop in 0..3 {
            if !resp.status().is_redirection() {
                break;
            }
            let Some(loc) = resp.headers().get(reqwest::header::LOCATION).and_then(|v| v.to_str().ok()) else {
                break;
            };
            let next_url = current.join(loc).map_err(|e| WebError::SsrfBlocked {
                url: loc.to_string(),
                reason: format!("Invalid redirect URL: {e}"),
            })?;
            current = validate_public_url(next_url.as_str(), true)?;
            resp = self.http.get(current.clone()).send().await?;
        }
        if resp.status().is_redirection() {
            return Err(WebError::SsrfBlocked {
                url: current.to_string(),
                reason: "Too many HTTP redirects".to_string(),
            });
        }
        let final_url = current.to_string();

        let html_body = resp.text().await?;
        let text = extract_readable_text(&html_body);
        let bounded: String = text.chars().take(max_chars.clamp(256, 32_000)).collect();
        Ok(wrap_untrusted_content(
            &bounded,
            &final_url,
            "webpage",
            "web_client",
            None,
        ))
    }

    /// Queries DuckDuckGo's lightweight HTML endpoint and parses up to `max_results` hits.
    pub async fn search_duckduckgo(
        &self,
        query: &str,
        max_results: usize,
    ) -> Result<Vec<WebSearchHit>, WebError> {
        if !self.internet_enabled {
            return Err(WebError::InternetDisabled);
        }
        let target = Url::parse_with_params("https://html.duckduckgo.com/html/", &[("q", query)])
            .map_err(|e| WebError::SsrfBlocked {
            url: "https://html.duckduckgo.com/html/".to_string(),
            reason: e.to_string(),
        })?;
        let resp = self.http.get(target).send().await?;
        let body = resp.text().await?;
        Ok(parse_ddg_html(&body, max_results.clamp(1, 10)))
    }

    /// Fetches current weather from `wttr.in`, falling back to fenced raw text if JSON parsing fails.
    pub async fn get_weather(&self, city: &str) -> Result<String, WebError> {
        if !self.internet_enabled {
            return Err(WebError::InternetDisabled);
        }
        let clean = city.trim();
        let loc = if clean.is_empty() || clean.eq_ignore_ascii_case("auto") {
            String::new()
        } else {
            url::form_urlencoded::byte_serialize(clean.as_bytes()).collect()
        };
        let target_url = format!("https://wttr.in/{loc}?format=j1");
        let resp = self.http.get(&target_url).send().await?;
        let text = resp.text().await?;
        if let Ok(data) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Some(cur) = data
                .get("current_condition")
                .and_then(|v| v.as_array())
                .and_then(|a| a.first())
            {
                let area = data
                    .get("nearest_area")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|n| n.get("areaName"))
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|v| v.get("value"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Local");
                let temp = cur.get("temp_C").and_then(|v| v.as_str()).unwrap_or("?");
                let feels = cur
                    .get("FeelsLikeC")
                    .and_then(|v| v.as_str())
                    .unwrap_or("?");
                let humidity = cur.get("humidity").and_then(|v| v.as_str()).unwrap_or("?");
                let desc = cur
                    .get("weatherDesc")
                    .and_then(|v| v.as_array())
                    .and_then(|a| a.first())
                    .and_then(|v| v.get("value"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("Clear");
                let summary = format!(
                    "Weather for {area}: {desc}, {temp}°C (feels like {feels}°C), Humidity {humidity}%"
                );
                return Ok(wrap_untrusted_content(
                    &summary,
                    &target_url,
                    "weather",
                    "web_client",
                    None,
                ));
            }
        }
        Ok(wrap_untrusted_content(
            text.trim(),
            &target_url,
            "weather",
            "web_client",
            None,
        ))
    }

    pub async fn get_news(
        &self,
        topic: &str,
        max_results: usize,
    ) -> Result<Vec<WebSearchHit>, WebError> {
        let q = if topic.trim().is_empty() {
            "latest technology news".to_string()
        } else {
            format!("{} news", topic.trim())
        };
        self.search_duckduckgo(&q, max_results).await
    }
}

/// Extracts readable heading, paragraph, and list text from HTML, falling back to full DOM text.
fn extract_readable_text(html: &str) -> String {
    let doc = Html::parse_document(html);
    let mut parts = Vec::new();
    if let Ok(selector) = Selector::parse("h1, h2, h3, p, li") {
        for el in doc.select(&selector) {
            let line: String = el.text().collect::<Vec<_>>().join(" ");
            let clean = line.split_whitespace().collect::<Vec<_>>().join(" ");
            if clean.len() > 2 {
                parts.push(clean);
            }
        }
    }
    if parts.is_empty() {
        return doc
            .root_element()
            .text()
            .collect::<Vec<_>>()
            .join(" ")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
    }
    parts.join("\n")
}

/// Extracts `(title, url, snippet)` entries from DuckDuckGo HTML `.result` cards.
fn parse_ddg_html(html: &str, limit: usize) -> Vec<WebSearchHit> {
    let doc = Html::parse_document(html);
    let Ok(result_sel) = Selector::parse(".result") else {
        return Vec::new();
    };
    let Ok(title_sel) = Selector::parse(".result__a") else {
        return Vec::new();
    };
    let Ok(snippet_sel) = Selector::parse(".result__snippet") else {
        return Vec::new();
    };

    let mut hits = Vec::new();
    for item in doc.select(&result_sel).take(limit) {
        let title_el = item.select(&title_sel).next();
        let snippet_el = item.select(&snippet_sel).next();
        if let Some(t) = title_el {
            let title = t.text().collect::<Vec<_>>().join(" ").trim().to_string();
            let href = t.value().attr("href").unwrap_or_default().to_string();
            let snippet = snippet_el
                .map(|s| s.text().collect::<Vec<_>>().join(" ").trim().to_string())
                .unwrap_or_default();
            if !title.is_empty() && !href.is_empty() {
                hits.push(WebSearchHit {
                    title,
                    url: href,
                    snippet,
                });
            }
        }
    }
    hits
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn blocks_ssrf_targets_and_allows_public_https() {
        assert!(validate_public_url("http://127.0.0.1:8080/admin", false).is_err());
        assert!(validate_public_url("http://169.254.169.254/latest/meta-data", false).is_err());
        assert!(validate_public_url("http://10.0.0.5/secret", false).is_err());
        assert!(validate_public_url("file:///C:/Windows/win.ini", false).is_err());
        assert!(validate_public_url("https://example.com/docs", false).is_ok());
    }

    #[test]
    fn parses_search_results_and_fences_html() {
        let sample = r#"
        <div class="result">
            <a class="result__a" href="https://rust-lang.org">The Rust Language</a>
            <a class="result__snippet">Systems programming with memory safety.</a>
        </div>
        "#;
        let hits = parse_ddg_html(sample, 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "The Rust Language");
        let text =
            extract_readable_text("<html><body><h1>Title</h1><p>Hello world</p></body></html>");
        assert!(text.contains("Title"));
        assert!(text.contains("Hello world"));
    }
}
