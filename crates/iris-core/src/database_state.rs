//! The servers that hold a copy of the database, as this node finds them (spec 032).

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ServerRole {
    /// Iris uses it.
    Primary,
    /// Acts as the primary, but Iris does not use it yet.
    Unconfirmed,
    Standby,
    /// Was the primary before a switch, and still acts as one. Iris ignores it.
    Outdated,
    Unreachable,
    /// Holds another database, not a copy of this one.
    Foreign,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DatabaseServer {
    pub address: String,
    pub role: ServerRole,
    /// Of a standby: for how long it has lacked something that the primary has.
    pub behind_secs: Option<i64>,
    pub behind_bytes: Option<i64>,
}

/// The automatic switch (spec 033).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AutoSwitch {
    pub on: bool,
    /// How often the database has moved by itself.
    pub switches: u64,
    /// The server to which it moves now.
    pub pending: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DatabaseState {
    /// Empty if Iris was given only one server.
    pub servers: Vec<DatabaseServer>,
    /// Why Iris uses none of them.
    pub problem: Option<String>,
    /// Only with three servers.
    pub auto: Option<AutoSwitch>,
}
