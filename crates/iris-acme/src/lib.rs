//! `iris-acme` — certificates from an ACME authority such as Let's Encrypt, with
//! validation over DNS (spec 010 US3).

mod certificate;
mod cloudflare;
mod dns;
mod live;

pub use certificate::{describe, CertificateInfo};
pub use cloudflare::Cloudflare;
pub use dns::{DnsProvider, Propagation, TxtRecord};
pub use live::{
    AcmeClient, CertificateAuthority, IssuedCertificate, LETS_ENCRYPT, LETS_ENCRYPT_STAGING,
    UNKNOWN_ACCOUNT,
};
