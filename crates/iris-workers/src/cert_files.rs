//! Puts the certificates on this node, where KumoMTA reads them (spec 010 US3).
//! KumoMTA notices replaced files by itself within five minutes, so nothing has to
//! be reloaded (research.md D6).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use iris_core::{
    certificate_paths, is_valid_domain, CertificateRepository, DomainError, DomainResult,
    StoredCertificate,
};
use iris_secrets::{write_key_file, Cipher};

use crate::{Worker, WorkerContext};

const INTERVAL: Duration = Duration::from_secs(30);

/// Runs on every node, so that one that was away catches up.
pub struct CertificateFiles {
    repo: Arc<dyn CertificateRepository>,
    cipher: Cipher,
    dir: PathBuf,
}

impl std::fmt::Debug for CertificateFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CertificateFiles")
            .field("dir", &self.dir)
            .finish_non_exhaustive()
    }
}

impl CertificateFiles {
    #[must_use]
    pub fn new(
        repo: Arc<dyn CertificateRepository>,
        cipher: Cipher,
        dir: impl Into<PathBuf>,
    ) -> Self {
        Self {
            repo,
            cipher,
            dir: dir.into(),
        }
    }

    /// Write what is missing or out of date. Returns how many were written. Files of
    /// deleted certificates stay, because a listener may still use them.
    ///
    /// # Errors
    /// The first problem, after trying all certificates.
    pub async fn sync(&self) -> DomainResult<usize> {
        let mut written = 0;
        let mut problem = None;
        for certificate in self.repo.active().await? {
            match self.install(&certificate) {
                Ok(true) => written += 1,
                Ok(false) => {}
                Err(e) => {
                    let text = format!("certificate for {}: {}", certificate.domain, e.message);
                    problem = problem.or(Some(DomainError::dependency(text)));
                }
            }
        }
        problem.map_or(Ok(written), Err)
    }

    fn install(&self, certificate: &StoredCertificate) -> DomainResult<bool> {
        // It becomes part of a path.
        if !is_valid_domain(&certificate.domain) {
            return Err(DomainError::validation("invalid domain"));
        }
        let (chain, key) = certificate_paths(&self.dir, &certificate.domain);
        let current = std::fs::read_to_string(&chain).unwrap_or_default();
        if key.is_file() && current == certificate.cert_pem {
            return Ok(false);
        }
        // The chain is written last, because it tells whether both are current.
        write_key_file(&self.cipher, &certificate.key_enc, &key)?;
        replace(&chain, &certificate.cert_pem)
            .map_err(|e| DomainError::dependency(format!("write {}: {e}", chain.display())))?;
        tracing::info!(domain = certificate.domain, "certificate installed");
        Ok(true)
    }
}

/// Replace a file so that nobody ever reads a part of it.
fn replace(path: &Path, content: &str) -> std::io::Result<()> {
    let next = path.with_extension("pem.tmp");
    let mut file = std::fs::File::create(&next)?;
    file.write_all(content.as_bytes())?;
    file.sync_all()?;
    std::fs::rename(&next, path)
}

#[async_trait]
impl Worker for CertificateFiles {
    fn name(&self) -> String {
        "certificate-files".into()
    }

    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            self.sync().await?;
            ctx.success();
            ctx.beat();
            tokio::time::sleep(INTERVAL).await;
        }
    }
}
