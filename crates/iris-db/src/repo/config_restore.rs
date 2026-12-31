//! Writes a restored configuration into the catalog (spec 011 FR-009). Existing
//! entries are updated by id, missing ones come back with their old id.

use iris_core::{
    DomainError, DomainResult, InboundRouteEntry, Listener, RestoreChange, RoutingRule,
    TlsPolicyEntry, Vmta, VmtaGroup,
};
use sqlx::postgres::PgArguments;
use sqlx::query::Query;
use sqlx::{PgConnection, Postgres};
use uuid::Uuid;

use super::map_sqlx;

/// All of `change`, in an order that satisfies the foreign keys.
pub(super) async fn write(tx: &mut PgConnection, change: &RestoreChange) -> DomainResult<()> {
    free_names(
        tx,
        "listeners",
        change.listeners.iter().map(|l| l.id).collect(),
    )
    .await?;
    free_names(tx, "vmtas", change.vmtas.iter().map(|v| v.id).collect()).await?;
    free_names(
        tx,
        "vmta_groups",
        change.vmta_groups.iter().map(|g| g.id).collect(),
    )
    .await?;
    for l in &change.listeners {
        listener(tx, l).await?;
    }
    for v in &change.vmtas {
        vmta(tx, v).await?;
    }
    for g in &change.vmta_groups {
        group(tx, g).await?;
    }
    for r in &change.routing_rules {
        rule(tx, r).await?;
    }
    for (domain, enabled) in &change.dkim {
        let q = sqlx::query(
            "UPDATE dkim_domains SET enabled = $2, updated_at = now() WHERE domain = $1",
        );
        existing(tx, q.bind(domain).bind(enabled), domain).await?;
    }
    for p in &change.tls_policies {
        tls(tx, p).await?;
    }
    for domain in &change.removed_tls_policies {
        run(
            tx,
            sqlx::query("DELETE FROM tls_policies WHERE domain = $1").bind(domain),
        )
        .await?;
    }
    for (r, enabled) in &change.inbound_routes {
        inbound(tx, r, *enabled).await?;
    }
    Ok(())
}

async fn run(tx: &mut PgConnection, query: Query<'_, Postgres, PgArguments>) -> DomainResult<u64> {
    let done = query.execute(tx).await.map_err(map_sqlx)?;
    Ok(done.rows_affected())
}

async fn existing(
    tx: &mut PgConnection,
    query: Query<'_, Postgres, PgArguments>,
    name: &str,
) -> DomainResult<()> {
    match run(tx, query).await? {
        0 => Err(DomainError::conflict(format!("{name} no longer exists"))),
        _ => Ok(()),
    }
}

/// Names are unique, and two entries may have swapped theirs.
async fn free_names(tx: &mut PgConnection, table: &str, ids: Vec<Uuid>) -> DomainResult<()> {
    let sql = format!("UPDATE {table} SET name = 'restoring ' || id WHERE id = ANY($1)");
    run(tx, sqlx::query(&sql).bind(ids)).await.map(drop)
}

async fn listener(tx: &mut PgConnection, l: &Listener) -> DomainResult<()> {
    let q = sqlx::query(
        "INSERT INTO listeners (id, name, kind, bind, port, hostname, relay_allowlist,
             tls_enabled, tls_cert_path, tls_key_path, require_auth, max_message_size,
             allowed_from_domains, node_id, enabled)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,$15)
         ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, kind = EXCLUDED.kind,
             bind = EXCLUDED.bind, port = EXCLUDED.port, hostname = EXCLUDED.hostname,
             relay_allowlist = EXCLUDED.relay_allowlist, tls_enabled = EXCLUDED.tls_enabled,
             tls_cert_path = EXCLUDED.tls_cert_path, tls_key_path = EXCLUDED.tls_key_path,
             require_auth = EXCLUDED.require_auth, max_message_size = EXCLUDED.max_message_size,
             allowed_from_domains = EXCLUDED.allowed_from_domains, node_id = EXCLUDED.node_id,
             enabled = EXCLUDED.enabled, updated_at = now()",
    )
    .bind(l.id)
    .bind(&l.name)
    .bind(&l.kind)
    .bind(&l.bind)
    .bind(l.port)
    .bind(&l.hostname)
    .bind(&l.relay_allowlist)
    .bind(l.tls_enabled)
    .bind(&l.tls_cert_path)
    .bind(&l.tls_key_path)
    .bind(l.require_auth)
    .bind(l.max_message_size)
    .bind(&l.allowed_from_domains)
    .bind(&l.node_id)
    .bind(l.enabled);
    run(tx, q).await.map(drop)
}

async fn vmta(tx: &mut PgConnection, v: &Vmta) -> DomainResult<()> {
    let q = sqlx::query(
        "INSERT INTO vmtas (id, name, ip_address, ehlo_domain, tls_mode, egress_identity,
             proxy_server, owner_node, enabled)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9)
         ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, ip_address = EXCLUDED.ip_address,
             ehlo_domain = EXCLUDED.ehlo_domain, tls_mode = EXCLUDED.tls_mode,
             egress_identity = EXCLUDED.egress_identity, proxy_server = EXCLUDED.proxy_server,
             owner_node = EXCLUDED.owner_node, enabled = EXCLUDED.enabled, updated_at = now()",
    )
    .bind(v.id)
    .bind(&v.name)
    .bind(&v.ip_address)
    .bind(&v.ehlo_domain)
    .bind(&v.tls_mode)
    .bind(&v.egress_identity)
    .bind(&v.proxy_server)
    .bind(&v.owner_node)
    .bind(v.enabled);
    run(tx, q).await.map(drop)
}

async fn group(tx: &mut PgConnection, g: &VmtaGroup) -> DomainResult<()> {
    let q = sqlx::query(
        "INSERT INTO vmta_groups (id, name, enabled) VALUES ($1,$2,$3)
         ON CONFLICT (id) DO UPDATE SET name = EXCLUDED.name, enabled = EXCLUDED.enabled,
             updated_at = now()",
    );
    run(tx, q.bind(g.id).bind(&g.name).bind(g.enabled)).await?;
    let clear = sqlx::query("DELETE FROM vmta_group_members WHERE group_id = $1");
    run(tx, clear.bind(g.id)).await?;
    for m in &g.members {
        let add = sqlx::query(
            "INSERT INTO vmta_group_members (group_id, vmta_id, weight) VALUES ($1,$2,$3)",
        );
        run(tx, add.bind(g.id).bind(m.vmta_id).bind(m.weight)).await?;
    }
    Ok(())
}

async fn rule(tx: &mut PgConnection, r: &RoutingRule) -> DomainResult<()> {
    let q = sqlx::query(
        "INSERT INTO routing_rules (id, priority, match_type, match_header, match_conditions,
             match_recipient, match_sender_ip, mailclass, egress_pool, enabled, name,
             match_sender_domain)
         VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12)
         ON CONFLICT (id) DO UPDATE SET priority = EXCLUDED.priority,
             match_type = EXCLUDED.match_type, match_header = EXCLUDED.match_header,
             match_conditions = EXCLUDED.match_conditions,
             match_recipient = EXCLUDED.match_recipient,
             match_sender_ip = EXCLUDED.match_sender_ip, mailclass = EXCLUDED.mailclass,
             egress_pool = EXCLUDED.egress_pool, enabled = EXCLUDED.enabled,
             name = EXCLUDED.name, match_sender_domain = EXCLUDED.match_sender_domain,
             updated_at = now()",
    )
    .bind(r.id)
    .bind(r.priority)
    .bind(&r.match_type)
    .bind(&r.match_header)
    .bind(&r.match_conditions)
    .bind(&r.match_recipient)
    .bind(&r.match_sender_ip)
    .bind(&r.mailclass)
    .bind(&r.egress_pool)
    .bind(r.enabled)
    .bind(&r.name)
    .bind(&r.match_sender_domain);
    run(tx, q).await.map(drop)
}

async fn tls(tx: &mut PgConnection, p: &TlsPolicyEntry) -> DomainResult<()> {
    let q = sqlx::query(
        "INSERT INTO tls_policies (domain, mode) VALUES ($1,$2)
         ON CONFLICT (domain) DO UPDATE SET mode = EXCLUDED.mode, updated_at = now()",
    );
    run(tx, q.bind(&p.domain).bind(&p.mode)).await.map(drop)
}

/// The signing secret of an existing route is kept.
async fn inbound(tx: &mut PgConnection, r: &InboundRouteEntry, enabled: bool) -> DomainResult<()> {
    let q = sqlx::query(
        "INSERT INTO inbound_routes (domain, type, destination, spam_scan, match_kind,
             webhook_sign, enabled)
         VALUES ($1,$2,$3,$4,$5,$6,$7)
         ON CONFLICT (domain) DO UPDATE SET type = EXCLUDED.type,
             destination = EXCLUDED.destination, spam_scan = EXCLUDED.spam_scan,
             match_kind = EXCLUDED.match_kind, webhook_sign = EXCLUDED.webhook_sign,
             enabled = EXCLUDED.enabled, updated_at = now()",
    )
    .bind(&r.domain)
    .bind(&r.kind)
    .bind(&r.destination)
    .bind(&r.spam_scan)
    .bind(if r.match_kind.is_empty() {
        "domain"
    } else {
        &r.match_kind
    })
    .bind(r.webhook_sign)
    .bind(enabled);
    run(tx, q).await.map(drop)
}
