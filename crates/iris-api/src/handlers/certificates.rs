//! Certificates from an ACME authority, its account and the DNS providers used for
//! validation (spec 010 US3).

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::Json;
use iris_acme::Cloudflare;
use iris_core::{
    certificate_paths, is_valid_domain, AcmeAccount, Certificate, DomainError, Email, Permission,
};
use serde::Deserialize;
use serde_json::{json, Value};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::audit::record_action;
use crate::auth::AuthUser;
use crate::error::ApiError;
use crate::handlers::integrations;
use crate::state::{AppState, Services};

const CLOUDFLARE: &str = "cloudflare";
const MAX_NAME_CHARS: usize = 64;
const MAX_TOKEN_CHARS: usize = 512;

fn id(s: &str) -> Result<Uuid, DomainError> {
    Uuid::parse_str(s).map_err(|_| DomainError::validation("invalid id"))
}

/// With the paths for a listener, which are the same on every node.
fn certificate_json(svc: &Services, certificate: &Certificate) -> Value {
    let (chain, key) = certificate_paths(&svc.certificate_dir, &certificate.domain);
    let mut data = json!(certificate);
    if let Some(fields) = data.as_object_mut() {
        fields.insert("cert_path".into(), json!(chain));
        fields.insert("key_path".into(), json!(key));
    }
    data
}

#[utoipa::path(get, path = "/api/v1/acme/certificates", responses(
    (status = 200, description = "Certificates with their status, last error and file paths"),
))]
pub async fn list(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let svc = s.services()?;
    let items = svc.certificates.list().await?;
    let data: Vec<_> = items.iter().map(|c| certificate_json(svc, c)).collect();
    Ok(Json(json!({ "data": data })))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct CertBody {
    pub domain: String,
    /// Where validation records are created. May be left out if there is only one.
    #[serde(default)]
    pub dns_provider_id: Option<Uuid>,
}

/// Request a certificate. It is issued in the background.
#[utoipa::path(post, path = "/api/v1/acme/certificates", request_body = CertBody, responses(
    (status = 202, description = "Status `pending`"),
    (status = 400, description = "Invalid domain or unknown DNS provider"),
    (status = 409, description = "The domain has a certificate, or certificates are off"),
))]
pub async fn request(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<CertBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let simulated = integrations::require_enabled(&integrations::certificates(svc).await?)?;
    let domain = b.domain.trim().trim_end_matches('.').to_ascii_lowercase();
    if !is_valid_domain(&domain) {
        return Err(DomainError::validation("invalid domain").into());
    }
    let provider = match (b.dns_provider_id, simulated) {
        (None, false) => match svc.certificates.dns_providers().await?.as_slice() {
            [only] => Some(only.id),
            _ => return Err(DomainError::validation("choose a DNS provider").into()),
        },
        (chosen, _) => chosen,
    };
    let certificate = svc.certificates.request(&domain, provider).await?;
    let detail = json!({ "domain": domain });
    let target = ("certificate", certificate.id.to_string());
    record_action(svc, &u, "certificate.request", target, true, detail).await;
    let data = integrations::mark_simulated(certificate_json(svc, &certificate), simulated);
    Ok((StatusCode::ACCEPTED, Json(json!({ "data": data }))))
}

/// Issue a certificate again now. The current one stays in use meanwhile.
#[utoipa::path(post, path = "/api/v1/acme/certificates/{id}/renew",
    params(("id" = Uuid, Path,)), responses(
    (status = 202, description = "Queued"),
    (status = 404, description = "Unknown certificate"),
    (status = 409, description = "Certificates are off"),
))]
pub async fn renew(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let simulated = integrations::require_enabled(&integrations::certificates(svc).await?)?;
    let certificate = svc.certificates.renew(id(&pid)?).await?;
    let detail = json!({ "domain": certificate.domain });
    record_action(
        svc,
        &u,
        "certificate.renew",
        ("certificate", pid),
        true,
        detail,
    )
    .await;
    let data = integrations::mark_simulated(certificate_json(svc, &certificate), simulated);
    Ok((StatusCode::ACCEPTED, Json(json!({ "data": data }))))
}

/// Forget a certificate. Files on the nodes stay, because a listener may use them.
#[utoipa::path(delete, path = "/api/v1/acme/certificates/{id}",
    params(("id" = Uuid, Path,)), responses((status = 204), (status = 404)))]
pub async fn delete(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    svc.certificates.delete(id(&pid)?).await?;
    record_action(
        svc,
        &u,
        "certificate.delete",
        ("certificate", pid),
        true,
        json!({}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

fn account_json(account: &AcmeAccount) -> Value {
    json!({
        "email": account.email, "directory_url": account.directory_url,
        "registered": account.credentials_enc.is_some(),
    })
}

#[utoipa::path(get, path = "/api/v1/acme/account", responses(
    (status = 200, description = "The account, or null if there is none"),
))]
pub async fn account(State(s): State<AppState>, u: AuthUser) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let account = s.services()?.certificates.account().await?;
    Ok(Json(json!({ "data": account.as_ref().map(account_json) })))
}

#[derive(Debug, Deserialize, ToSchema)]
pub struct AcmeAccountBody {
    /// The authority writes to it about problems with certificates.
    pub email: String,
    pub directory_url: String,
}

/// Set the account. It is opened at the authority with the first certificate, which
/// accepts the authority's terms of service.
#[utoipa::path(put, path = "/api/v1/acme/account", request_body = AcmeAccountBody, responses(
    (status = 200, description = "The account"),
    (status = 400, description = "Invalid email address or directory URL"),
))]
pub async fn save_account(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<AcmeAccountBody>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let email = Email::parse(b.email)?;
    let url = b.directory_url.trim();
    let valid = reqwest::Url::parse(url)
        .is_ok_and(|url| url.scheme() == "https" && url.has_host() && url.username().is_empty());
    if !valid {
        return Err(DomainError::validation("directory_url must be an https URL").into());
    }
    let svc = s.services()?;
    let account = svc.certificates.save_account(email.as_str(), url).await?;
    let detail = json!({ "directory_url": url });
    let target = ("acme_account", "default".to_string());
    record_action(svc, &u, "acme_account.save", target, true, detail).await;
    Ok(Json(json!({ "data": account_json(&account) })))
}

#[utoipa::path(get, path = "/api/v1/dns-providers", responses(
    (status = 200, description = "Providers without their tokens"),
))]
pub async fn dns_providers(
    State(s): State<AppState>,
    u: AuthUser,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsRead)?;
    let items = s.services()?.certificates.dns_providers().await?;
    Ok(Json(json!({ "data": items })))
}

#[derive(Deserialize, ToSchema)]
pub struct DnsProviderBody {
    pub name: String,
    /// `cloudflare`.
    pub driver: String,
    /// Needs `Zone:Read` and `DNS:Edit`. Never returned.
    pub api_token: String,
}

impl std::fmt::Debug for DnsProviderBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DnsProviderBody")
            .field("name", &self.name)
            .field("driver", &self.driver)
            .finish_non_exhaustive()
    }
}

#[utoipa::path(post, path = "/api/v1/dns-providers", request_body = DnsProviderBody, responses(
    (status = 201, description = "Created"),
    (status = 400, description = "Invalid name, driver or token"),
    (status = 409, description = "The name is taken"),
))]
pub async fn create_dns_provider(
    State(s): State<AppState>,
    u: AuthUser,
    Json(b): Json<DnsProviderBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    u.require(Permission::SettingsWrite)?;
    let (name, token) = (b.name.trim(), b.api_token.trim());
    if name.is_empty() || name.chars().count() > MAX_NAME_CHARS {
        return Err(DomainError::validation("name must have 1 to 64 characters").into());
    }
    if b.driver != CLOUDFLARE {
        return Err(DomainError::validation("driver must be cloudflare").into());
    }
    if token.is_empty() || token.len() > MAX_TOKEN_CHARS {
        return Err(DomainError::validation("api_token is missing or too long").into());
    }
    let svc = s.services()?;
    Cloudflare::new(&svc.cloudflare_api_url, token)?;
    let encrypted = svc.auth.cipher().encrypt_str(token)?;
    let provider = svc
        .certificates
        .create_dns_provider(name, CLOUDFLARE, &encrypted)
        .await?;
    let detail = json!({ "name": name, "driver": CLOUDFLARE });
    let target = ("dns_provider", provider.id.to_string());
    record_action(svc, &u, "dns_provider.create", target, true, detail).await;
    Ok((StatusCode::CREATED, Json(json!({ "data": provider }))))
}

#[utoipa::path(delete, path = "/api/v1/dns-providers/{id}",
    params(("id" = Uuid, Path,)), responses(
    (status = 204), (status = 404),
    (status = 409, description = "A certificate uses it"),
))]
pub async fn delete_dns_provider(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<StatusCode, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    svc.certificates.delete_dns_provider(id(&pid)?).await?;
    record_action(
        svc,
        &u,
        "dns_provider.delete",
        ("dns_provider", pid),
        true,
        json!({}),
    )
    .await;
    Ok(StatusCode::NO_CONTENT)
}

/// Ask the provider which zones the token can see.
#[utoipa::path(post, path = "/api/v1/dns-providers/{id}/test",
    params(("id" = Uuid, Path,)), responses(
    (status = 200, description = "`zones`"),
    (status = 404, description = "Unknown provider"),
    (status = 502, description = "The provider refused the token or cannot be reached"),
))]
pub async fn test_dns_provider(
    State(s): State<AppState>,
    u: AuthUser,
    Path(pid): Path<String>,
) -> Result<Json<Value>, ApiError> {
    u.require(Permission::SettingsWrite)?;
    let svc = s.services()?;
    let encrypted = svc.certificates.dns_provider_config(id(&pid)?).await?;
    let token = svc.auth.cipher().decrypt_str(&encrypted)?;
    let zones = Cloudflare::new(&svc.cloudflare_api_url, &token)?
        .zones()
        .await?;
    if zones.is_empty() {
        return Err(DomainError::upstream(
            "the token works but sees no zones; give it Zone:Read for the domain",
        )
        .into());
    }
    Ok(Json(json!({ "data": { "zones": zones } })))
}
