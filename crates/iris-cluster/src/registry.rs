//! Node-identity registration (spec 003 US2, FR-015/016, research D5).
//!
//! The leader is the single writer of the node registry. A node self-declares its
//! identity (listeners, hostname, spool paths, owned egress IPs, proxy endpoint)
//! and proposes it; the leader validates and persists the **facts** only. Egress-IP
//! ownership is globally unique: if a node claims an IP another node already owns,
//! the registration is recorded but flagged `conflict` rather than silently
//! letting two nodes bind the same address.
//!
//! Operator *intent* (which pool an IP serves, routing) is deliberately NOT part
//! of registration, so a node re-registering its facts can never rewrite intent.
//! Leader-only enforcement lives in the API handler (it holds the leadership view);
//! this module is the storage-side validation so it is unit-testable in isolation.

use iris_core::{DomainResult, NodeRegistration, NodeRegistryRepository};

/// The result of validating + persisting a node registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegisterOutcome {
    /// Facts recorded; the node is `catching_up` until it adopts the current epoch.
    Registered,
    /// An owned egress IP is already owned by another node. The node's facts were
    /// recorded but it is flagged `conflict` and must be reconciled by the operator.
    Conflict {
        /// The contested egress IP.
        ip: String,
        /// The node that already owns it.
        owner: String,
    },
}

/// Validate and persist a node registration against the registry (facts only).
///
/// Checks global egress-IP uniqueness first: if any claimed IP is already owned by
/// a different node, records the facts and flags the node `conflict`. Otherwise
/// upserts the facts (which never resets the node's adopted epoch/checksum).
///
/// # Errors
/// Propagates repository errors (e.g. Postgres unreachable).
pub async fn validate_and_register(
    registry: &dyn NodeRegistryRepository,
    reg: &NodeRegistration,
) -> DomainResult<RegisterOutcome> {
    for ip in &reg.owned_egress_ips {
        if let Some(owner) = registry.owner_of_ip(ip, &reg.node_id).await? {
            registry.upsert_identity(reg).await?;
            registry.set_status(&reg.node_id, "conflict").await?;
            return Ok(RegisterOutcome::Conflict {
                ip: ip.clone(),
                owner,
            });
        }
    }
    registry.upsert_identity(reg).await?;
    Ok(RegisterOutcome::Registered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use iris_core::entity::ClusterNode;
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeRegistry {
        // node_id -> owned ips
        owners: Mutex<Vec<(String, Vec<String>)>>,
        statuses: Mutex<Vec<(String, String)>>,
    }
    #[async_trait]
    impl NodeRegistryRepository for FakeRegistry {
        async fn upsert_identity(&self, reg: &NodeRegistration) -> DomainResult<()> {
            let mut g = self.owners.lock().unwrap();
            g.retain(|(id, _)| id != &reg.node_id);
            g.push((reg.node_id.clone(), reg.owned_egress_ips.clone()));
            Ok(())
        }
        async fn list(&self) -> DomainResult<Vec<ClusterNode>> {
            Ok(vec![])
        }
        async fn get(&self, _: &str) -> DomainResult<Option<ClusterNode>> {
            Ok(None)
        }
        async fn set_adopted(&self, _: &str, _: i64, _: &str, _: &str) -> DomainResult<()> {
            Ok(())
        }
        async fn set_status(&self, id: &str, status: &str) -> DomainResult<()> {
            self.statuses
                .lock()
                .unwrap()
                .push((id.into(), status.into()));
            Ok(())
        }
        async fn set_listeners(
            &self,
            _: &str,
            _: &[iris_core::entity::Listener],
        ) -> DomainResult<()> {
            Ok(())
        }
        async fn set_egress(&self, id: &str, ips: &[String], _: Option<&str>) -> DomainResult<()> {
            let mut g = self.owners.lock().unwrap();
            g.retain(|(nid, _)| nid != id);
            g.push((id.into(), ips.to_vec()));
            Ok(())
        }
        async fn owner_of_ip(&self, ip: &str, exclude: &str) -> DomainResult<Option<String>> {
            Ok(self
                .owners
                .lock()
                .unwrap()
                .iter()
                .find(|(id, ips)| id != exclude && ips.iter().any(|x| x == ip))
                .map(|(id, _)| id.clone()))
        }
    }

    fn reg(node_id: &str, ips: &[&str]) -> NodeRegistration {
        NodeRegistration {
            node_id: node_id.into(),
            listeners: vec![],
            hostname: format!("{node_id}.example.com"),
            spool_data_path: "/var/spool/data".into(),
            spool_meta_path: "/var/spool/meta".into(),
            owned_egress_ips: ips.iter().map(|s| (*s).to_string()).collect(),
            proxy_endpoint: Some("10.0.0.1:5000".into()),
            policy_format_supported: 1,
        }
    }

    #[tokio::test]
    async fn first_claim_registers() {
        let r = FakeRegistry::default();
        let out = validate_and_register(&r, &reg("iris-1", &["203.0.113.5"]))
            .await
            .unwrap();
        assert_eq!(out, RegisterOutcome::Registered);
    }

    #[tokio::test]
    async fn second_node_claiming_owned_ip_conflicts() {
        let r = FakeRegistry::default();
        validate_and_register(&r, &reg("iris-1", &["203.0.113.5"]))
            .await
            .unwrap();
        let out = validate_and_register(&r, &reg("iris-2", &["203.0.113.5"]))
            .await
            .unwrap();
        assert_eq!(
            out,
            RegisterOutcome::Conflict {
                ip: "203.0.113.5".into(),
                owner: "iris-1".into()
            }
        );
        // The conflicted node was flagged.
        assert!(r
            .statuses
            .lock()
            .unwrap()
            .iter()
            .any(|(id, s)| id == "iris-2" && s == "conflict"));
    }

    #[tokio::test]
    async fn re_registering_same_node_is_not_a_self_conflict() {
        let r = FakeRegistry::default();
        validate_and_register(&r, &reg("iris-1", &["203.0.113.5"]))
            .await
            .unwrap();
        // Same node, same IP again → excluded from the conflict check.
        let out = validate_and_register(&r, &reg("iris-1", &["203.0.113.5"]))
            .await
            .unwrap();
        assert_eq!(out, RegisterOutcome::Registered);
    }
}
