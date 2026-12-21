//! US1 contract-test target. The individual suites live at their task paths
//! (`tests/contract/auth.rs`, `tests/contract/users.rs`) and are mounted here so
//! Cargo compiles them as one integration binary sharing the harness.

mod support;

#[path = "contract/auth.rs"]
mod auth;
#[path = "contract/users.rs"]
mod users;
#[path = "contract/outbound.rs"]
mod outbound;
#[path = "contract/observe.rs"]
mod observe;
#[path = "contract/deliverability.rs"]
mod deliverability;
#[path = "contract/inbound.rs"]
mod inbound;
#[path = "contract/monitoring.rs"]
mod monitoring;
#[path = "contract/operations.rs"]
mod operations;
#[path = "contract/injection.rs"]
mod injection;
#[path = "contract/security_leak.rs"]
mod security_leak;
#[path = "contract/negative.rs"]
mod negative;
