//! What the DMARC aggregate reports say together: how much mail receivers saw in the name
//! of the domains, how much of it passed, and who sent it.

use chrono::{DateTime, Utc};
use serde::Serialize;

/// Which reports are counted. `None` counts all.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DmarcFilter {
    /// The domain the report is about, lower case and without a final dot.
    pub domain: Option<String>,
    /// The organisation that sent the report.
    pub reporter: Option<String>,
    /// Reports whose period began at or after this.
    pub from: Option<DateTime<Utc>>,
}

/// Messages by what the receiver did with them: `none`, `quarantine` or `reject`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DmarcCount {
    pub label: String,
    pub count: i64,
}

/// Messages from one address. `pass`: DKIM or SPF passed in the name of the domain.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DmarcSource {
    pub ip: String,
    pub total: i64,
    pub pass: i64,
    pub fail: i64,
}

/// Messages of one domain, one reporter or one day (`YYYY-MM-DD`, UTC).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DmarcShare {
    pub name: String,
    pub messages: i64,
    pub pass: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct DmarcStats {
    pub total_messages: i64,
    /// DKIM or SPF passed in the name of the domain.
    pub dmarc_pass: i64,
    pub spf_pass: i64,
    pub dkim_pass: i64,
    pub dispositions: Vec<DmarcCount>,
    /// The addresses with the most messages.
    pub top_sources: Vec<DmarcSource>,
    pub domains: Vec<DmarcShare>,
    /// Not narrowed by the reporter of the filter, so that another can be chosen.
    pub reporters: Vec<DmarcShare>,
    /// By the day the report's period began, oldest first.
    pub series: Vec<DmarcShare>,
}
