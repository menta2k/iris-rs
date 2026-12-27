//! Whether an integration is real, simulated or off (spec 010 D4).

use std::str::FromStr;

use serde::{Deserialize, Serialize};

/// What the operator configured.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IntegrationSetting {
    /// Simulated with a simulated mail server, otherwise live once set up.
    #[default]
    Auto,
    Live,
    Simulated,
    Disabled,
}

impl FromStr for IntegrationSetting {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "live" => Ok(Self::Live),
            "simulated" => Ok(Self::Simulated),
            "disabled" => Ok(Self::Disabled),
            other => Err(format!(
                "\"{other}\" is not auto, live, simulated or disabled"
            )),
        }
    }
}

/// What an integration actually does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum IntegrationMode {
    Live,
    Simulated,
    Disabled,
}

/// The mode, and why it is not live.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct IntegrationStatus {
    pub mode: IntegrationMode,
    pub reason: Option<String>,
}

impl IntegrationStatus {
    fn new(mode: IntegrationMode, reason: Option<&str>) -> Self {
        Self {
            mode,
            reason: reason.map(str::to_string),
        }
    }

    #[must_use]
    pub fn disabled(reason: &str) -> Self {
        Self::new(IntegrationMode::Disabled, Some(reason))
    }
}

impl IntegrationSetting {
    /// `missing` says what is not set up yet, if anything.
    #[must_use]
    pub fn resolve(self, mail_server_simulated: bool, missing: Option<&str>) -> IntegrationStatus {
        match self {
            Self::Auto if mail_server_simulated => IntegrationStatus::new(
                IntegrationMode::Simulated,
                Some("the mail server is simulated"),
            ),
            Self::Simulated => IntegrationStatus::new(
                IntegrationMode::Simulated,
                Some("simulated by the configuration file"),
            ),
            Self::Disabled => IntegrationStatus::disabled("turned off in the configuration file"),
            Self::Auto | Self::Live => match missing {
                Some(missing) => IntegrationStatus::disabled(missing),
                None => IntegrationStatus::new(IntegrationMode::Live, None),
            },
        }
    }
}

/// The settings of all integrations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IntegrationSettings {
    pub mail_server_simulated: bool,
    pub mailbox: IntegrationSetting,
    pub certificates: IntegrationSetting,
    pub notifications: IntegrationSetting,
}

impl IntegrationSettings {
    #[must_use]
    pub fn mailbox_status(&self) -> IntegrationStatus {
        self.mailbox.resolve(self.mail_server_simulated, None)
    }

    #[must_use]
    pub fn certificates_status(&self, has_account: bool, has_dns: bool) -> IntegrationStatus {
        let missing = match (has_account, has_dns) {
            (false, _) => Some("no ACME account configured"),
            (true, false) => Some("no DNS provider configured"),
            (true, true) => None,
        };
        self.certificates
            .resolve(self.mail_server_simulated, missing)
    }

    #[must_use]
    pub fn notifications_status(&self, has_channel: bool) -> IntegrationStatus {
        let missing = (!has_channel).then_some("no channel configured");
        self.notifications
            .resolve(self.mail_server_simulated, missing)
    }
}
