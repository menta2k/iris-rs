//! The current warm-up limits, where the generated policy reads them (spec 016).

use std::time::Duration;

use async_trait::async_trait;
use iris_core::{DomainResult, WarmupLimits};
use uuid::Uuid;

use crate::{Cache, RedisHandle};

/// Limits are written again every minute. What nobody writes any more goes away.
const KEPT: Duration = Duration::from_secs(30 * 24 * 3_600);
/// What the policy understands as no limit.
const NO_LIMIT: &str = "none";

#[derive(Debug, Clone)]
pub struct RedisWarmupLimits {
    cache: Cache,
}

impl RedisWarmupLimits {
    #[must_use]
    pub fn new(redis: impl Into<RedisHandle>) -> Self {
        Self {
            cache: Cache::new(redis, "iris:warmup"),
        }
    }
}

#[async_trait]
impl WarmupLimits for RedisWarmupLimits {
    async fn set(&self, vmta_id: Uuid, ip: &str, limit: Option<&str>) -> DomainResult<()> {
        let value = limit.unwrap_or(NO_LIMIT);
        self.cache
            .set(&format!("{vmta_id}:{ip}"), value, Some(KEPT))
            .await
    }
}
