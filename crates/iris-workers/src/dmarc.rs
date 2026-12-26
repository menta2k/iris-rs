//! The `dmarc` worker (spec FR-027): consume aggregate-report attachments,
//! decompress (gzip), parse the RUA XML, and upsert reports + rows.

use std::sync::Arc;

use async_trait::async_trait;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine as _;
use iris_core::{decompress_report, parse_dmarc_xml, DmarcRepository, DomainError, DomainResult};
use iris_redis::Consumer;

use crate::{Worker, WorkerContext};

/// Parses + persists a single DMARC aggregate report.
#[derive(Clone)]
pub struct DmarcIngestor {
    reports: Arc<dyn DmarcRepository>,
}

impl std::fmt::Debug for DmarcIngestor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DmarcIngestor").finish_non_exhaustive()
    }
}

impl DmarcIngestor {
    #[must_use]
    pub fn new(reports: Arc<dyn DmarcRepository>) -> Self {
        Self { reports }
    }

    /// Ingest raw (possibly gzipped) report bytes.
    ///
    /// # Errors
    /// Propagates decompression / parse / persistence errors.
    pub async fn ingest_bytes(&self, bytes: &[u8]) -> DomainResult<String> {
        let xml = decompress_report(bytes)?;
        let report = parse_dmarc_xml(&xml)?;
        let domain = report.domain.clone().unwrap_or_default();
        self.reports.upsert_report(&report).await?;
        Ok(domain)
    }

    /// Ingest a base64-encoded (gzipped) attachment, as carried on the stream.
    ///
    /// # Errors
    /// Returns a validation error on bad base64; otherwise as [`ingest_bytes`].
    pub async fn ingest_b64(&self, b64: &str) -> DomainResult<String> {
        let bytes = B64
            .decode(b64.trim())
            .map_err(|e| DomainError::validation(format!("dmarc base64: {e}")))?;
        self.ingest_bytes(&bytes).await
    }
}

/// Supervised DMARC stream worker. Entries carry a `report_b64` field.
pub struct DmarcWorker {
    consumer: Consumer,
    ingestor: DmarcIngestor,
}

impl std::fmt::Debug for DmarcWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DmarcWorker").finish_non_exhaustive()
    }
}

impl DmarcWorker {
    #[must_use]
    pub fn new(consumer: Consumer, ingestor: DmarcIngestor) -> Self {
        Self { consumer, ingestor }
    }
}

#[async_trait]
impl Worker for DmarcWorker {
    fn name(&self) -> String {
        "dmarc".to_string()
    }
    async fn run(&self, ctx: &WorkerContext) -> DomainResult<()> {
        loop {
            ctx.beat();
            let batch = self.consumer.read(16, 5_000).await?;
            // Ack-gating (US2 / research D2): ack only on success; a transient
            // failure (e.g. Postgres down) stays pending for redelivery.
            let mut done = Vec::with_capacity(batch.len());
            for msg in batch {
                match msg.fields.get("report_b64") {
                    Some(b64) => match self.ingestor.ingest_b64(b64).await {
                        Ok(_) => done.push(msg.id),
                        Err(e) => {
                            tracing::warn!(id = %msg.id, "dmarc ingest failed, leaving pending for retry: {e}")
                        }
                    },
                    None => done.push(msg.id), // no payload ⇒ nothing to persist
                }
            }
            if !done.is_empty() {
                self.consumer.ack(&done).await?;
            }
        }
    }
}
