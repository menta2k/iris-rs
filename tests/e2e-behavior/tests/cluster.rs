//! Cluster pass runner (spec 005). Runs the cluster-tagged scenarios against the active
//! provider; all require MultiNode, so they skip unless the provider is a multi-node topology.

fn main() {
    e2e_behavior::run_pass(e2e_behavior::registry::Pass::Cluster);
}
