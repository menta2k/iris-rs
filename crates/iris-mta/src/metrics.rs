//! Parsing kumod's Prometheus metrics into per-route queue views.
//!
//! kumod exposes one gauge sample per scheduled queue on its `/metrics`
//! endpoint: `scheduled_count{queue="<name>"} <n>`, where `<name>` is the full
//! scheduled-queue name (`campaign:tenant@domain!routing_domain` and variants —
//! see <https://docs.kumomta.com/reference/queues/>). Because the queue name
//! carries the `tenant`, a route that assigns its own tenant/egress pool shows
//! up as its own queue here — which is exactly the per-route visibility iris
//! surfaces on the Operations console.
//!
//! We parse only the `scheduled_count` metric (messages waiting / deferred).
//! The ready-queue side (`ready_count`) is a separate per-egress buffer and is
//! not merged in: "does important mail wait behind deferred bulk mail?" is a
//! question about the *scheduled* queues, which is what this reports.

use crate::QueueInfo;

/// The exact metric name whose samples we read (must be followed by `{`).
const METRIC: &str = "scheduled_count";

/// The number of messages in KumoMTA, wherever they are.
#[must_use]
pub(crate) fn parse_message_count(metrics: &str) -> Option<u64> {
    metrics
        .lines()
        .find_map(|l| l.trim().strip_prefix("message_count "))
        .and_then(|v| v.split_whitespace().next()?.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v.round() as u64)
}

/// Parse kumod `/metrics` (Prometheus text exposition format) into one
/// [`QueueInfo`] per scheduled queue, sorted by depth (largest backlog first,
/// then name) for a stable, useful display order.
///
/// Lines that are comments (`# HELP` / `# TYPE`), blank, a different metric, or
/// an unlabeled aggregate (`scheduled_count 13`, no `queue` label) are skipped.
/// Every scheduled queue is reported with `status: "active"` — kumod's metrics
/// do not expose per-scheduled-queue suspension state, so suspension is not
/// inferred here (a known limitation; queue *control* is a separate path).
#[must_use]
pub(crate) fn parse_scheduled_queues(metrics: &str) -> Vec<QueueInfo> {
    let mut out: Vec<QueueInfo> = Vec::new();

    for raw in metrics.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        // Require the exact metric name immediately followed by `{` so that
        // neither the unlabeled aggregate (`scheduled_count 13`) nor a longer
        // metric name (`scheduled_count_total{...}`) matches.
        let Some(after_name) = line.strip_prefix(METRIC) else {
            continue;
        };
        let Some(after_brace) = after_name.strip_prefix('{') else {
            continue;
        };
        let Some(close) = after_brace.find('}') else {
            continue;
        };
        let labels = &after_brace[..close];
        let value_part = after_brace[close + 1..].trim();

        let Some(name) = extract_label(labels, "queue") else {
            continue;
        };
        // Value is a float (Prometheus gauge), optionally followed by a
        // timestamp; take the first whitespace-delimited token.
        let Some(tok) = value_part.split_whitespace().next() else {
            continue;
        };
        let messages = match tok.parse::<f64>() {
            Ok(v) if v.is_finite() && v >= 0.0 => v.round() as u64,
            _ => continue,
        };

        out.push(QueueInfo {
            name,
            messages,
            status: "active".to_string(),
        });
    }

    out.sort_by(|a, b| {
        b.messages
            .cmp(&a.messages)
            .then_with(|| a.name.cmp(&b.name))
    });
    out
}

/// Extract the value of label `key` from a Prometheus label set
/// (`name="value",name2="value2"`), honoring the three escape sequences the
/// exposition format defines inside a label value: `\"`, `\\`, `\n`. Matches
/// the label name exactly, so `queue` is not confused with `ready_queue`.
fn extract_label(labels: &str, key: &str) -> Option<String> {
    let mut chars = labels.chars().peekable();
    loop {
        // Skip separators (commas / whitespace) between label pairs.
        while matches!(chars.peek(), Some(c) if *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        chars.peek()?;
        // Read label name up to '='.
        let mut name = String::new();
        loop {
            match chars.next() {
                Some('=') => break,
                Some(c) => name.push(c),
                None => return None,
            }
        }
        // Expect the opening quote of the value.
        if chars.next() != Some('"') {
            return None;
        }
        // Read the (possibly escaped) value up to the closing quote.
        let mut value = String::new();
        loop {
            match chars.next() {
                Some('\\') => match chars.next() {
                    Some('"') => value.push('"'),
                    Some('\\') => value.push('\\'),
                    Some('n') => value.push('\n'),
                    Some(other) => {
                        value.push('\\');
                        value.push(other);
                    }
                    None => return None,
                },
                Some('"') => break,
                Some(c) => value.push(c),
                None => return None,
            }
        }
        if name.trim() == key {
            return Some(value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_all_messages() {
        let metrics = "# TYPE message_count gauge\nmessage_count_x 9\nmessage_count 5\n";
        assert_eq!(parse_message_count(metrics), Some(5));
        assert_eq!(parse_message_count("other 1"), None);
    }

    #[test]
    fn parses_per_route_queues_sorted_by_depth() {
        let metrics = "\
# HELP scheduled_count number of messages in the scheduled queue
# TYPE scheduled_count gauge
scheduled_count{queue=\"transactional@example.com\"} 2
scheduled_count{queue=\"iris-mass-mailing@example.com\"} 57
";
        let queues = parse_scheduled_queues(metrics);
        assert_eq!(queues.len(), 2);
        // Largest backlog first.
        assert_eq!(queues[0].name, "iris-mass-mailing@example.com");
        assert_eq!(queues[0].messages, 57);
        assert_eq!(queues[0].status, "active");
        assert_eq!(queues[1].name, "transactional@example.com");
        assert_eq!(queues[1].messages, 2);
    }

    #[test]
    fn keeps_full_tenant_campaign_name() {
        let metrics =
            "scheduled_count{queue=\"welcome:iris-mass-mailing@example.com!smtp.example.com\"} 4\n";
        let queues = parse_scheduled_queues(metrics);
        assert_eq!(queues.len(), 1);
        assert_eq!(
            queues[0].name,
            "welcome:iris-mass-mailing@example.com!smtp.example.com"
        );
    }

    #[test]
    fn finds_queue_label_among_others_and_ignores_similar_names() {
        // `queue` is the second label, and `ready_queue` must not be mistaken
        // for `queue`.
        let metrics =
            "scheduled_count{ready_queue=\"ignored\",queue=\"transactional@example.com\"} 9\n";
        let queues = parse_scheduled_queues(metrics);
        assert_eq!(queues.len(), 1);
        assert_eq!(queues[0].name, "transactional@example.com");
        assert_eq!(queues[0].messages, 9);
    }

    #[test]
    fn skips_comments_other_metrics_and_unlabeled_aggregate() {
        let metrics = "\
# TYPE scheduled_count gauge
ready_count{queue=\"transactional@example.com\"} 100
scheduled_count_total{queue=\"transactional@example.com\"} 100
scheduled_count 42
message_count 7
scheduled_count{queue=\"transactional@example.com\"} 3
";
        let queues = parse_scheduled_queues(metrics);
        assert_eq!(queues.len(), 1, "only the labeled scheduled_count sample");
        assert_eq!(queues[0].name, "transactional@example.com");
        assert_eq!(queues[0].messages, 3);
    }

    #[test]
    fn accepts_float_and_zero_values() {
        let metrics = "\
scheduled_count{queue=\"a@example.com\"} 3.0
scheduled_count{queue=\"b@example.com\"} 0
";
        let queues = parse_scheduled_queues(metrics);
        assert_eq!(queues.len(), 2);
        // Sorted by depth desc, so a (3) before b (0).
        assert_eq!(queues[0].name, "a@example.com");
        assert_eq!(queues[0].messages, 3);
        assert_eq!(queues[1].name, "b@example.com");
        assert_eq!(
            queues[1].messages, 0,
            "a route with 0 waiting is still shown"
        );
    }

    #[test]
    fn unescapes_quotes_in_queue_name() {
        let metrics = "scheduled_count{queue=\"odd\\\"name@example.com\"} 1\n";
        let queues = parse_scheduled_queues(metrics);
        assert_eq!(queues.len(), 1);
        assert_eq!(queues[0].name, "odd\"name@example.com");
    }

    #[test]
    fn empty_input_yields_no_queues() {
        assert!(parse_scheduled_queues("").is_empty());
        assert!(parse_scheduled_queues("# nothing here\n").is_empty());
    }

    #[test]
    fn ignores_malformed_value() {
        let metrics = "scheduled_count{queue=\"a@example.com\"} not-a-number\n";
        assert!(parse_scheduled_queues(metrics).is_empty());
    }
}
