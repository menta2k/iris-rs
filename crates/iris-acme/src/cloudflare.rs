//! The Cloudflare DNS API. The token needs `Zone:Read` and `DNS:Edit`.

use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainError, DomainResult};
use reqwest::header::{HeaderMap, HeaderValue, AUTHORIZATION};
use reqwest::{Client, Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::dns::{DnsProvider, TxtRecord};

/// Marks records that Iris may remove.
const COMMENT: &str = "managed by iris";
const TIMEOUT: Duration = Duration::from_secs(20);
/// The most that Cloudflare gives per page for both lists.
const PAGE_SIZE: usize = 50;
const MAX_PAGES: usize = 20;
/// The shortest that every Cloudflare plan allows.
const TTL_SECONDS: u32 = 60;

pub struct Cloudflare {
    client: Client,
    url: String,
}

impl std::fmt::Debug for Cloudflare {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cloudflare").finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    result: Value,
    #[serde(default)]
    errors: Vec<ReplyError>,
}

#[derive(Deserialize)]
struct ReplyError {
    message: String,
}

#[derive(Deserialize)]
struct Zone {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct Record {
    id: String,
    #[serde(default)]
    comment: Option<String>,
}

impl Cloudflare {
    /// `url` is the address of the API, without a slash at the end.
    ///
    /// # Errors
    /// If the token has characters that a token cannot have.
    pub fn new(url: &str, token: &str) -> DomainResult<Self> {
        let mut authorization = HeaderValue::from_str(&format!("Bearer {}", token.trim()))
            .map_err(|_| DomainError::validation("the API token has invalid characters"))?;
        authorization.set_sensitive(true);
        let client = Client::builder()
            .default_headers(HeaderMap::from_iter([(AUTHORIZATION, authorization)]))
            .redirect(reqwest::redirect::Policy::none())
            .timeout(TIMEOUT)
            .build()
            .map_err(|e| DomainError::internal(format!("HTTP client: {e}")))?;
        Ok(Self {
            client,
            url: url.trim_end_matches('/').to_string(),
        })
    }

    async fn call<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> DomainResult<(StatusCode, Option<T>)> {
        let failed = |e: reqwest::Error| {
            DomainError::upstream(format!("cannot reach Cloudflare: {}", e.without_url()))
        };
        let mut request = self
            .client
            .request(method, format!("{}{path}", self.url))
            .query(query);
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.map_err(failed)?;
        let status = response.status();
        let reply: Option<Reply> = response.json().await.ok();
        if status == StatusCode::NOT_FOUND {
            return Ok((status, None));
        }
        if !status.is_success() {
            let reason = reply
                .and_then(|r| r.errors.into_iter().next())
                .map_or_else(|| status.to_string(), |e| e.message);
            return Err(DomainError::upstream(match status {
                StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN | StatusCode::BAD_REQUEST => {
                    format!("Cloudflare refused the API token or request: {reason}")
                }
                StatusCode::TOO_MANY_REQUESTS => {
                    format!("Cloudflare allows no more requests for now: {reason}")
                }
                _ => format!("Cloudflare: {reason}"),
            }));
        }
        let result = reply.map(|r| r.result).unwrap_or_default();
        serde_json::from_value(result)
            .map(|r| (status, Some(r)))
            .map_err(|e| DomainError::upstream(format!("unexpected answer from Cloudflare: {e}")))
    }

    /// The domains that the token can see.
    ///
    /// # Errors
    /// If the token is refused or Cloudflare cannot be reached.
    pub async fn zones(&self) -> DomainResult<Vec<String>> {
        let mut names = Vec::new();
        for page in 1..=MAX_PAGES {
            let (page, size) = (page.to_string(), PAGE_SIZE.to_string());
            let query = [("page", page.as_str()), ("per_page", size.as_str())];
            let (_, zones) = self
                .call::<Vec<Zone>>(Method::GET, "/zones", &query, None)
                .await?;
            let zones = zones.unwrap_or_default();
            let last = zones.len() < PAGE_SIZE;
            names.extend(zones.into_iter().map(|z| z.name));
            if last {
                break;
            }
        }
        Ok(names)
    }

    /// The longest suffix of `name` that is a zone.
    async fn zone_of(&self, name: &str) -> DomainResult<Zone> {
        let labels: Vec<_> = name.trim_end_matches('.').split('.').collect();
        for start in 0..labels.len().saturating_sub(1) {
            let suffix = labels[start..].join(".");
            let query = [("name", suffix.as_str())];
            let (_, zones) = self
                .call::<Vec<Zone>>(Method::GET, "/zones", &query, None)
                .await?;
            if let Some(zone) = zones.into_iter().flatten().find(|z| z.name == suffix) {
                return Ok(zone);
            }
        }
        Err(DomainError::validation(format!(
            "the API token cannot see a zone for {name}"
        )))
    }

    async fn delete(&self, zone_id: &str, record_id: &str) -> DomainResult<()> {
        let path = format!("/zones/{zone_id}/dns_records/{record_id}");
        self.call::<Value>(Method::DELETE, &path, &[], None)
            .await
            .map(|_| ())
    }
}

#[async_trait]
impl DnsProvider for Cloudflare {
    async fn set_txt(&self, name: &str, value: &str) -> DomainResult<TxtRecord> {
        let zone = self.zone_of(name).await?;
        let path = format!("/zones/{}/dns_records", zone.id);
        // Left over from an attempt that was interrupted.
        let query = [("type", "TXT"), ("name", name)];
        let (_, old) = self
            .call::<Vec<Record>>(Method::GET, &path, &query, None)
            .await?;
        for record in old.into_iter().flatten() {
            if record.comment.as_deref() == Some(COMMENT) {
                self.delete(&zone.id, &record.id).await?;
            }
        }
        let body = json!({
            "type": "TXT", "name": name, "content": format!("\"{value}\""),
            "ttl": TTL_SECONDS, "comment": COMMENT,
        });
        let (_, record) = self
            .call::<Record>(Method::POST, &path, &[], Some(body))
            .await?;
        let record =
            record.ok_or_else(|| DomainError::upstream("Cloudflare no longer has the zone"))?;
        Ok(TxtRecord {
            zone_id: zone.id,
            zone: zone.name,
            record_id: record.id,
        })
    }

    async fn remove_txt(&self, record: &TxtRecord) -> DomainResult<()> {
        self.delete(&record.zone_id, &record.record_id).await
    }
}
