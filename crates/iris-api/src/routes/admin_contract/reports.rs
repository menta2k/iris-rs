//! Searchable reports and monitoring evidence.
use super::*;

pub(super) fn document(doc: &mut OpenApi) {
    logs(doc);
    mail(doc);
    dmarc(doc);
    probes(doc);
    monitor(doc);
}

fn logs(doc: &mut OpenApi) {
    page(
        doc,
        "/audit",
        "audit:read",
        object([
            ("id", string()),
            ("occurred_at", string()),
            ("actor_email", nullable()),
            ("action", string()),
            ("target_type", nullable()),
            ("target_id", nullable()),
            ("success", boolean()),
            ("detail", json_value()),
        ]),
    );
    page(
        doc,
        "/worker-errors",
        "worker-logs:read",
        object([
            ("id", string()),
            ("occurred_at", string()),
            ("worker", string()),
            ("error", string()),
            ("context", json_value()),
        ]),
    );
    page(
        doc,
        "/rspamd-results",
        "rspamd:read",
        object([
            ("id", string()),
            ("message_id", string()),
            ("score", Object::with_type(Type::Number).into()),
            ("action", string()),
            ("symbols", json_value()),
            ("occurred_at", string()),
        ]),
    );
}

fn mail(doc: &mut OpenApi) {
    page(
        doc,
        "/bounces",
        "mail:read",
        object([
            ("id", string()),
            ("recipient", nullable()),
            ("domain", nullable()),
            ("classification", nullable()),
            ("response", nullable()),
            ("occurred_at", string()),
        ]),
    );
    page(
        doc,
        "/dsn-messages",
        "mail:read",
        object([
            ("id", string()),
            ("recipient", nullable()),
            ("verp", nullable()),
            ("classification", nullable()),
            ("diagnostic", nullable()),
            ("occurred_at", string()),
        ]),
    );
    page(
        doc,
        "/feedback-reports",
        "mail:read",
        object([
            ("id", string()),
            ("feedback_type", nullable()),
            ("original_rcpt", nullable()),
            ("user_agent", nullable()),
            ("verified", boolean()),
            ("occurred_at", string()),
        ]),
    );
}

fn dmarc(doc: &mut OpenApi) {
    let record = object([
        ("source_ip", nullable()),
        ("count", integer()),
        ("disposition", nullable()),
        ("dkim_result", nullable()),
        ("spf_result", nullable()),
    ]);
    page(
        doc,
        "/dmarc/reports",
        "mail:read",
        object([
            ("id", string()),
            ("org_name", nullable()),
            ("report_id", nullable()),
            ("domain", nullable()),
            ("received_at", string()),
            ("date_begin", nullable()),
            ("date_end", nullable()),
            ("policy_p", nullable()),
            ("policy_pct", json_value()),
            ("records", Array::new(record).into()),
        ]),
    );
    add(
        doc,
        Get,
        "/dmarc/domains",
        operation("mail:read").response(
            "200",
            data(Array::new(object([
                ("domain", string()),
                ("reports", integer()),
            ]))),
        ),
    );
}

fn probes(doc: &mut OpenApi) {
    page(
        doc,
        "/monitoring/probes",
        "monitoring:read",
        object([
            ("id", string()),
            ("account_id", string()),
            ("subject", string()),
            ("token", string()),
            ("status", string()),
            ("placement", nullable()),
            ("sent_at", string()),
            ("fetched_at", nullable()),
            ("reason", nullable()),
        ]),
    );
    add(
        doc,
        Get,
        "/monitoring/probes/{id}/raw",
        operation("monitoring:read").response("200", data(object([("raw", nullable())]))),
    );
    let event = object([
        ("id", string()),
        ("event", string()),
        ("detail", json_value()),
        ("occurred_at", string()),
    ]);
    add(
        doc,
        Get,
        "/monitoring/probes/{id}/events",
        operation("monitoring:read").response("200", data(Array::new(event))),
    );
}

fn monitor(doc: &mut OpenApi) {
    let settings = || {
        object([("enabled", boolean()), ("notify_email", string())])
            .property("thresholds", Object::new())
    };
    let reply = data(settings().required("thresholds")).build();
    add(
        doc,
        Get,
        "/system-monitor",
        operation("settings:read").response("200", reply.clone()),
    );
    add(
        doc,
        Put,
        "/system-monitor",
        operation("settings:write")
            .request_body(input(settings()))
            .response("200", reply)
            .response("400", error("Invalid monitor settings")),
    );
    add(
        doc,
        Post,
        "/system-monitor/test",
        operation("settings:write")
            .operation_id(Some("test_all"))
            .response(
                "200",
                data(object([("summary", string())]).property("simulated", boolean())),
            )
            .response("409", error("Notifications disabled or no enabled channel"))
            .response("502", error("Delivery failed on at least one channel")),
    );
}
