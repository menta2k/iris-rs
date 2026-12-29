//! The members of the Valkey cluster, as this node finds them, and when a main instance should
//! move to another server (spec 034).

use std::collections::{BTreeMap, BTreeSet};

/// Below this, the cluster cannot survive the loss of a server anyway.
const LEAST_SERVERS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValkeyMember {
    /// `ip:port`.
    pub address: String,
    /// Of a copy: the address of its main instance, or empty if that is not known.
    pub copy_of: Option<String>,
    /// How many of the hash slots it holds.
    pub slots: u32,
    /// Whether the other members reach it.
    pub up: bool,
    /// Of a copy: whether it receives what its main instance gets.
    pub follows: bool,
}

/// Why the loss of one server would stop the cluster.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValkeyRisk {
    /// Fewer than three servers.
    FewServers,
    /// This server has more than one main instance while another one has none.
    Crowded(String),
    /// This main instance has no working copy on another server.
    NoCopy(String),
}

impl ValkeyMember {
    /// Instances with the same IP address are on the same server.
    fn server(&self) -> &str {
        self.address
            .rsplit_once(':')
            .map_or(&self.address, |(ip, _)| ip)
    }

    /// A main instance without slots holds nothing, so losing it does no harm.
    fn is_main(&self) -> bool {
        self.copy_of.is_none() && self.slots > 0
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ValkeyState {
    /// Empty with a single Valkey, and before the first look.
    pub members: Vec<ValkeyMember>,
    /// Why the cluster takes no data.
    pub problem: Option<String>,
}

impl ValkeyState {
    fn mains_per_server(&self) -> BTreeMap<&str, usize> {
        let mut count = BTreeMap::new();
        // A member without a known address is on no server.
        for m in self.members.iter().filter(|m| !m.server().is_empty()) {
            *count.entry(m.server()).or_default() += usize::from(m.is_main());
        }
        count
    }

    /// The server with more than one main instance while another one has none.
    #[must_use]
    pub fn crowded(&self) -> Option<&str> {
        let count = self.mains_per_server();
        let balanced = count.len() < LEAST_SERVERS || !count.values().any(|n| *n == 0);
        if balanced {
            return None;
        }
        count.into_iter().find(|(_, n)| *n > 1).map(|(s, _)| s)
    }

    /// Whether a main instance could be lost without a loss for the cluster.
    #[must_use]
    pub fn has_copy(&self, main: &ValkeyMember) -> bool {
        self.members.iter().any(|m| {
            m.up && m.follows
                && m.copy_of.as_deref() == Some(main.address.as_str())
                && m.server() != main.server()
        })
    }

    /// The most important reason why the cluster would not survive the loss of a server.
    #[must_use]
    pub fn risk(&self) -> Option<ValkeyRisk> {
        if self.mains_per_server().len() < LEAST_SERVERS {
            return Some(ValkeyRisk::FewServers);
        }
        if let Some(server) = self.crowded() {
            return Some(ValkeyRisk::Crowded(server.into()));
        }
        let mut mains = self.members.iter().filter(|m| m.is_main());
        let alone = mains.find(|m| !self.has_copy(m))?;
        Some(ValkeyRisk::NoCopy(alone.address.clone()))
    }

    /// Whether every member answers and every copy follows.
    #[must_use]
    pub fn complete(&self) -> bool {
        self.problem.is_none() && self.members.iter().all(|m| m.up && m.follows)
    }

    /// The copy that should become a main instance, if that is safe now.
    #[must_use]
    pub fn to_move(&self) -> Option<&ValkeyMember> {
        if !self.complete() {
            return None;
        }
        let count = self.mains_per_server();
        if count.len() < LEAST_SERVERS {
            return None;
        }
        let crowded: BTreeSet<&str> = self
            .members
            .iter()
            .filter(|m| m.is_main() && count.get(m.server()).is_some_and(|n| *n > 1))
            .map(|m| m.address.as_str())
            .collect();
        self.members
            .iter()
            .filter(|m| count.get(m.server()) == Some(&0))
            .filter(|m| m.copy_of.as_deref().is_some_and(|of| crowded.contains(of)))
            .min_by(|a, b| a.address.cmp(&b.address))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn main(address: &str) -> ValkeyMember {
        ValkeyMember {
            address: address.into(),
            copy_of: None,
            slots: 5461,
            up: true,
            follows: true,
        }
    }

    fn copy(address: &str, of: &str) -> ValkeyMember {
        ValkeyMember {
            copy_of: Some(of.into()),
            slots: 0,
            ..main(address)
        }
    }

    /// Server 2 was away: server 3 has taken over its main instance.
    fn after_a_loss() -> ValkeyState {
        ValkeyState {
            members: vec![
                main("10.0.0.1:7379"),
                copy("10.0.0.1:7380", "10.0.0.3:7379"),
                copy("10.0.0.2:7380", "10.0.0.1:7379"),
                copy("10.0.0.2:7379", "10.0.0.3:7380"),
                main("10.0.0.3:7379"),
                main("10.0.0.3:7380"),
            ],
            problem: None,
        }
    }

    #[test]
    fn the_returned_server_gets_its_main_instance_back() {
        let state = after_a_loss();
        assert_eq!(state.crowded(), Some("10.0.0.3"));
        assert_eq!(state.to_move().unwrap().address, "10.0.0.2:7379");
    }

    #[test]
    fn a_balanced_cluster_stays_as_it_is() {
        let mut state = after_a_loss();
        state.members[3] = main("10.0.0.2:7379");
        state.members[5] = copy("10.0.0.3:7380", "10.0.0.2:7379");
        assert_eq!((state.crowded(), state.to_move()), (None, None));
        assert_eq!(ValkeyState::default().to_move(), None);
    }

    #[test]
    fn nothing_moves_while_something_is_wrong() {
        let mut down = after_a_loss();
        down.members[0].up = false;
        assert_eq!(down.to_move(), None);
        assert!(down.crowded().is_some(), "but it is shown");
        let mut behind = after_a_loss();
        behind.members[1].follows = false;
        assert_eq!(behind.to_move(), None, "another copy does not follow");
        let failing = ValkeyState {
            problem: Some("fail".into()),
            ..after_a_loss()
        };
        assert_eq!(failing.to_move(), None);
    }

    #[test]
    fn a_copy_of_another_main_instance_does_not_help() {
        let mut state = after_a_loss();
        state.members[3].copy_of = Some("10.0.0.1:7379".into());
        assert_eq!(state.to_move(), None);
        state.members[3].copy_of = Some(String::new());
        assert_eq!(state.to_move(), None);
    }

    #[test]
    fn why_the_loss_of_a_server_would_stop_it() {
        let mut state = after_a_loss();
        assert_eq!(state.risk(), Some(ValkeyRisk::Crowded("10.0.0.3".into())));
        state.members[3] = main("10.0.0.2:7379");
        state.members[5] = copy("10.0.0.3:7380", "10.0.0.2:7379");
        assert_eq!(state.risk(), None);
        let alone = Some(ValkeyRisk::NoCopy("10.0.0.2:7379".into()));
        state.members[5].follows = false;
        assert_eq!(state.risk(), alone, "it does not follow");
        state.members[5] = copy("10.0.0.2:7380", "10.0.0.2:7379");
        assert_eq!(state.risk(), alone, "it is on the same server");
        state.members.truncate(1);
        assert_eq!(state.risk(), Some(ValkeyRisk::FewServers));
    }

    #[test]
    fn a_member_without_an_address_is_no_server() {
        let mut state = after_a_loss();
        state.members.drain(2..4);
        state.members.push(ValkeyMember {
            slots: 0,
            up: false,
            ..main(":0")
        });
        assert_eq!((state.crowded(), state.to_move()), (None, None));
    }

    #[test]
    fn two_servers_or_one_cannot_be_balanced() {
        let two = ValkeyState {
            members: vec![
                main("10.0.0.1:1"),
                main("10.0.0.1:2"),
                main("10.0.0.1:3"),
                copy("10.0.0.2:1", "10.0.0.1:1"),
            ],
            problem: None,
        };
        assert_eq!((two.crowded(), two.to_move()), (None, None));
    }

    #[test]
    fn a_main_instance_without_slots_does_not_count() {
        let mut state = after_a_loss();
        state.members.push(ValkeyMember {
            slots: 0,
            ..main("10.0.0.2:7381")
        });
        assert_eq!(state.to_move().unwrap().address, "10.0.0.2:7379");
    }

    #[test]
    fn servers_with_ipv6_addresses() {
        assert_eq!(main("fd00::1:7379").server(), "fd00::1");
    }
}
