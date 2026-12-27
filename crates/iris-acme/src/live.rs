//! Orders certificates from an ACME authority (RFC 8555) with DNS-01.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use async_trait::async_trait;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use http_body_util::BodyExt;
use instant_acme::{
    Account, AccountCredentials, AuthorizationStatus, BodyWrapper, BytesResponse, ChallengeType,
    Error, HttpClient, Identifier, NewAccount, NewOrder, Order, OrderStatus, RetryPolicy,
};
use iris_core::{DomainError, DomainResult};

use crate::certificate::describe;
use crate::dns::{DnsProvider, Propagation, TxtRecord};

pub const LETS_ENCRYPT: &str = "https://acme-v02.api.letsencrypt.org/directory";
/// For tests: its certificates are not trusted, and its limits are generous.
pub const LETS_ENCRYPT_STAGING: &str = "https://acme-staging-v02.api.letsencrypt.org/directory";

/// In the error if the authority does not know the account (RFC 8555, 6.7).
pub const UNKNOWN_ACCOUNT: &str = "accountDoesNotExist";

const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the authority may take to validate, and then to issue.
const POLL: RetryPolicy = RetryPolicy::new()
    .initial_delay(Duration::from_millis(500))
    .backoff(1.5)
    .timeout(Duration::from_secs(120));

/// A new certificate with its private key.
#[derive(Clone)]
pub struct IssuedCertificate {
    /// The full chain.
    pub cert_pem: String,
    pub key_pem: String,
    pub fingerprint: String,
    pub expires_at: DateTime<Utc>,
}

impl std::fmt::Debug for IssuedCertificate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IssuedCertificate")
            .field("fingerprint", &self.fingerprint)
            .field("expires_at", &self.expires_at)
            .finish_non_exhaustive()
    }
}

#[async_trait]
pub trait CertificateAuthority: Send + Sync {
    /// Open an account. Returns its credentials, which are secret.
    async fn register(&self, email: &str, directory_url: &str) -> DomainResult<String>;
    async fn issue(
        &self,
        credentials: &str,
        domain: &str,
        dns: &dyn DnsProvider,
    ) -> DomainResult<IssuedCertificate>;
}

/// A real authority.
#[derive(Debug, Clone)]
pub struct AcmeClient {
    http: reqwest::Client,
    propagation: Propagation,
}

impl AcmeClient {
    /// `extra_ca`: authorities to trust besides the public ones, as PEM.
    ///
    /// # Errors
    /// If `extra_ca` is not PEM.
    pub fn new(extra_ca: Option<&[u8]>, propagation: Propagation) -> DomainResult<Self> {
        let failed = |e| DomainError::validation(format!("extra authorities: {e}"));
        let mut builder = reqwest::Client::builder()
            .user_agent("iris")
            // The authority's answers name further URLs.
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .timeout(REQUEST_TIMEOUT);
        if let Some(pem) = extra_ca {
            for ca in reqwest::Certificate::from_pem_bundle(pem).map_err(failed)? {
                builder = builder.add_root_certificate(ca);
            }
        }
        Ok(Self {
            http: builder.build().map_err(failed)?,
            propagation,
        })
    }

    fn builder(&self) -> instant_acme::AccountBuilder {
        Account::builder_with_http(Box::new(Http(self.http.clone())))
    }

    async fn validate(
        &self,
        order: &mut Order,
        domain: &str,
        dns: &dyn DnsProvider,
        created: &mut Vec<TxtRecord>,
    ) -> DomainResult<()> {
        let mut authorizations = order.authorizations();
        while let Some(authorization) = authorizations.next().await {
            let mut authorization = authorization.map_err(refused)?;
            if authorization.status == AuthorizationStatus::Valid {
                continue;
            }
            // Otherwise it could have records created in other zones.
            if !authorization
                .identifier()
                .to_string()
                .eq_ignore_ascii_case(domain)
            {
                return Err(DomainError::upstream(
                    "the authority asked to validate another domain",
                ));
            }
            let name = format!("_acme-challenge.{domain}");
            let mut challenge = authorization
                .challenge(ChallengeType::Dns01)
                .ok_or_else(|| DomainError::upstream("the authority offers no DNS validation"))?;
            let value = challenge.key_authorization().dns_value();
            let record = dns.set_txt(&name, &value).await?;
            created.push(record.clone());
            self.propagation.wait(&record.zone, &name, &value).await?;
            challenge.set_ready().await.map_err(refused)?;
        }
        match order.poll_ready(&POLL).await.map_err(refused)? {
            OrderStatus::Ready | OrderStatus::Valid => Ok(()),
            _ => Err(rejection(order).await),
        }
    }
}

/// Why the authority did not accept the validation.
async fn rejection(order: &mut Order) -> DomainError {
    let mut authorizations = order.authorizations();
    while let Some(Ok(mut authorization)) = authorizations.next().await {
        if authorization.refresh().await.is_err() {
            break;
        }
        let problem = authorization
            .challenge(ChallengeType::Dns01)
            .and_then(|c| c.error.as_ref().map(ToString::to_string));
        if let Some(problem) = problem {
            return DomainError::upstream(format!("the authority refused: {problem}"));
        }
    }
    DomainError::upstream("the authority refused the validation without a reason")
}

fn refused(e: Error) -> DomainError {
    DomainError::upstream(format!("certificate authority: {e}"))
}

#[async_trait]
impl CertificateAuthority for AcmeClient {
    async fn register(&self, email: &str, directory_url: &str) -> DomainResult<String> {
        let contact = format!("mailto:{email}");
        let account = NewAccount {
            contact: &[&contact],
            terms_of_service_agreed: true,
            only_return_existing: false,
        };
        let (_, credentials) = self
            .builder()
            .create(&account, directory_url.to_string(), None)
            .await
            .map_err(refused)?;
        serde_json::to_string(&credentials)
            .map_err(|e| DomainError::internal(format!("account credentials: {e}")))
    }

    async fn issue(
        &self,
        credentials: &str,
        domain: &str,
        dns: &dyn DnsProvider,
    ) -> DomainResult<IssuedCertificate> {
        // The error could quote the credentials.
        let credentials: AccountCredentials = serde_json::from_str(credentials)
            .map_err(|_| DomainError::internal("unreadable account credentials"))?;
        let account = self
            .builder()
            .from_credentials(credentials)
            .await
            .map_err(refused)?;
        let names = [Identifier::Dns(domain.to_string())];
        let mut order = account
            .new_order(&NewOrder::new(&names))
            .await
            .map_err(refused)?;

        let mut created = Vec::new();
        let validated = self.validate(&mut order, domain, dns, &mut created).await;
        for record in created {
            if let Err(e) = dns.remove_txt(&record).await {
                tracing::warn!(domain, "cannot remove a validation record: {}", e.message);
            }
        }
        validated?;

        let key_pem = order.finalize().await.map_err(refused)?;
        let cert_pem = order.poll_certificate(&POLL).await.map_err(refused)?;
        let info = describe(&cert_pem)?;
        Ok(IssuedCertificate {
            cert_pem,
            key_pem,
            fingerprint: info.fingerprint,
            expires_at: info.expires_at,
        })
    }
}

/// `instant-acme` over reqwest, for the timeout and the extra authorities.
struct Http(reqwest::Client);

impl HttpClient for Http {
    fn request(
        &self,
        request: http::Request<BodyWrapper<Bytes>>,
    ) -> Pin<Box<dyn Future<Output = Result<BytesResponse, Error>> + Send>> {
        let client = self.0.clone();
        Box::pin(async move {
            let (parts, body) = request.into_parts();
            let body = match body.collect().await {
                Ok(body) => body.to_bytes(),
                Err(never) => match never {},
            };
            let request = reqwest::Request::try_from(http::Request::from_parts(parts, body))
                .map_err(|e| Error::Other(Box::new(e)))?;
            let response = client
                .execute(request)
                .await
                .map_err(|e| Error::Other(Box::new(e)))?;
            Ok(BytesResponse::from(http::Response::from(response)))
        })
    }
}
