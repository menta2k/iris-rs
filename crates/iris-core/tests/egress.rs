//! Spec 004 US2 (SC-004): egress-source pinning is deterministic per message,
//! honors weights, and is a no-op for single/empty pools.

use iris_core::pin_egress_source;

fn pool(names: &[(&str, u32)]) -> Vec<(String, u32)> {
    names.iter().map(|(n, w)| ((*n).to_string(), *w)).collect()
}

#[test]
fn same_message_pins_same_source_across_calls() {
    let sources = pool(&[("ip-a", 1), ("ip-b", 1), ("ip-c", 1)]);
    let first = pin_egress_source("msg-stable-123", &sources)
        .unwrap()
        .to_string();
    for _ in 0..50 {
        assert_eq!(
            pin_egress_source("msg-stable-123", &sources).unwrap(),
            first,
            "pin must be stable across retries"
        );
    }
}

#[test]
fn single_or_empty_pool_is_a_noop() {
    assert_eq!(pin_egress_source("m", &pool(&[("only", 5)])), Some("only"));
    assert_eq!(pin_egress_source("m", &pool(&[])), None);
    // All-zero weights participate as none.
    assert_eq!(pin_egress_source("m", &pool(&[("a", 0), ("b", 0)])), None);
    // One positively-weighted source among zero-weighted ones → that one.
    assert_eq!(
        pin_egress_source("m", &pool(&[("a", 0), ("b", 3)])),
        Some("b")
    );
}

#[test]
fn distribution_honors_weights() {
    // ip-h has 9x the weight of ip-l; over many message ids it should win ~90%.
    let sources = pool(&[("ip-l", 1), ("ip-h", 9)]);
    let mut high = 0;
    let n = 10_000;
    for i in 0..n {
        if pin_egress_source(&format!("msg-{i}"), &sources) == Some("ip-h") {
            high += 1;
        }
    }
    let frac = f64::from(high) / f64::from(n);
    assert!(
        (0.85..=0.95).contains(&frac),
        "weighted selection off: ip-h got {frac:.3}, expected ~0.90"
    );
}

#[test]
fn every_message_selects_a_weighted_source() {
    let sources = pool(&[("a", 2), ("b", 3), ("c", 5)]);
    let names = ["a", "b", "c"];
    for i in 0..1000 {
        let got = pin_egress_source(&format!("id-{i}"), &sources).unwrap();
        assert!(names.contains(&got), "selected unknown source {got}");
    }
}
