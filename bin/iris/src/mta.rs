//! How this process drives KumoMTA.

use std::sync::Arc;

use iris_config::Config;
use iris_mta::{Hook, LiveKumoMta, MtaAdapter, StubMta};

/// The in-memory stub by default, or the real KumoMTA if `kumomta.stub` is false.
pub fn adapter(cfg: &Config) -> Arc<dyn MtaAdapter> {
    let k = &cfg.kumomta;
    if k.stub {
        let restarts = !k.restart_command.is_empty() || !k.restart_url.is_empty();
        return Arc::new(StubMta::new(k.config_path.clone(), restarts));
    }
    Arc::new(live(cfg))
}

pub fn live(cfg: &Config) -> LiveKumoMta {
    let k = &cfg.kumomta;
    let hook = |url: &str, command: &str| Hook {
        url: url.into(),
        command: command.into(),
    };
    LiveKumoMta::new(
        k.config_path.clone(),
        hook(&k.reload_url, &k.reload_command),
        hook(&k.restart_url, &k.restart_command),
    )
    .with_restart_socket(k.restart_socket.clone())
    .with_secret_files(vec![
        k.smtp_auth_env_path.clone(),
        k.webhook_secret_env_path.clone(),
    ])
    // Its administration interface, which also has /metrics.
    .with_admin_url(k.base_url.clone())
}
