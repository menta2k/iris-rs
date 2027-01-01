//! Outbound configuration persistence (US2): listeners, VMTAs, groups, routing
//! rules, blueprints, automation rules.

use async_trait::async_trait;
use iris_core::entity::{
    AutomationRule, DeliveryBlueprint, Listener, RoutingRule, Vmta, VmtaGroup, VmtaGroupMember,
};
use iris_core::repo::{
    DefaultRoute, NewAutomationRule, NewBlueprint, NewListener, NewRoutingRule, NewVmta,
    NewVmtaGroup, OutboundRepository,
};
use iris_core::{DomainError, DomainResult};
use sqlx::{PgPool, Row};
use uuid::Uuid;

use super::map_sqlx;

#[derive(Debug, Clone)]
pub struct PgOutboundRepository {
    pool: PgPool,
}

impl PgOutboundRepository {
    #[must_use]
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

pub(super) fn row_to_listener(r: &sqlx::postgres::PgRow) -> Listener {
    Listener {
        id: r.get("id"),
        name: r.get("name"),
        kind: r.get("kind"),
        bind: r.get("bind"),
        port: r.get("port"),
        hostname: r.get("hostname"),
        relay_allowlist: r.get("relay_allowlist"),
        tls_enabled: r.get("tls_enabled"),
        tls_cert_path: r.get("tls_cert_path"),
        tls_key_path: r.get("tls_key_path"),
        require_auth: r.get("require_auth"),
        max_message_size: r.get("max_message_size"),
        allowed_from_domains: r.get("allowed_from_domains"),
        node_id: r.get("node_id"),
        enabled: r.get("enabled"),
    }
}

pub(super) fn row_to_vmta(r: &sqlx::postgres::PgRow) -> Vmta {
    Vmta {
        id: r.get("id"),
        name: r.get("name"),
        ip_address: r.get("ip_address"),
        ehlo_domain: r.get("ehlo_domain"),
        tls_mode: r.get("tls_mode"),
        egress_identity: r.get("egress_identity"),
        proxy_server: r.get("proxy_server"),
        owner_node: r.get("owner_node"),
        enabled: r.get("enabled"),
    }
}

pub(super) fn row_to_routing(r: &sqlx::postgres::PgRow) -> RoutingRule {
    RoutingRule {
        id: r.get("id"),
        name: r.get("name"),
        priority: r.get("priority"),
        match_type: r.get("match_type"),
        match_header: r.get("match_header"),
        match_conditions: r.get("match_conditions"),
        match_recipient: r.get("match_recipient"),
        match_sender_ip: r.get("match_sender_ip"),
        match_sender_domain: r.get("match_sender_domain"),
        mailclass: r.get("mailclass"),
        egress_pool: r.get("egress_pool"),
        enabled: r.get("enabled"),
    }
}

fn row_to_blueprint(r: &sqlx::postgres::PgRow) -> DeliveryBlueprint {
    DeliveryBlueprint {
        id: r.get("id"),
        name: r.get("name"),
        content: r.get("content"),
        status: r.get("status"),
    }
}

fn row_to_automation(r: &sqlx::postgres::PgRow) -> AutomationRule {
    AutomationRule {
        id: r.get("id"),
        name: r.get("name"),
        rule: r.get("rule"),
        status: r.get("status"),
    }
}

#[async_trait]
impl OutboundRepository for PgOutboundRepository {
    // ---- Listeners ----
    async fn list_listeners(&self) -> DomainResult<Vec<Listener>> {
        let rows = sqlx::query("SELECT * FROM listeners ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_listener).collect())
    }

    async fn create_listener(&self, n: NewListener) -> DomainResult<Listener> {
        let r = sqlx::query(
            "INSERT INTO listeners (name, kind, bind, port, hostname, relay_allowlist,
                 tls_enabled, tls_cert_path, tls_key_path, require_auth, max_message_size,
                 allowed_from_domains, node_id, enabled)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14) RETURNING *",
        )
        .bind(&n.name)
        .bind(&n.kind)
        .bind(&n.bind)
        .bind(n.port)
        .bind(&n.hostname)
        .bind(&n.relay_allowlist)
        .bind(n.tls_enabled)
        .bind(&n.tls_cert_path)
        .bind(&n.tls_key_path)
        .bind(n.require_auth)
        .bind(n.max_message_size)
        .bind(&n.allowed_from_domains)
        .bind(&n.node_id)
        .bind(n.enabled)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_listener(&r))
    }

    async fn update_listener(&self, id: Uuid, n: NewListener) -> DomainResult<Listener> {
        let r = sqlx::query(
            "UPDATE listeners SET name=$2, kind=$3, bind=$4, port=$5, hostname=$6,
             relay_allowlist=$7, tls_enabled=$8, tls_cert_path=$9, tls_key_path=$10,
             require_auth=$11, max_message_size=$12, allowed_from_domains=$13, node_id=$14,
             enabled=$15, updated_at=now()
             WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(&n.name)
        .bind(&n.kind)
        .bind(&n.bind)
        .bind(n.port)
        .bind(&n.hostname)
        .bind(&n.relay_allowlist)
        .bind(n.tls_enabled)
        .bind(&n.tls_cert_path)
        .bind(&n.tls_key_path)
        .bind(n.require_auth)
        .bind(n.max_message_size)
        .bind(&n.allowed_from_domains)
        .bind(&n.node_id)
        .bind(n.enabled)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("listener not found"))?;
        Ok(row_to_listener(&r))
    }

    // ---- VMTAs ----
    async fn list_vmtas(&self) -> DomainResult<Vec<Vmta>> {
        let rows = sqlx::query("SELECT * FROM vmtas ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_vmta).collect())
    }

    async fn create_vmta(&self, n: NewVmta) -> DomainResult<Vmta> {
        n.validate()?;
        let r = sqlx::query(
            "INSERT INTO vmtas (name, ip_address, ehlo_domain, tls_mode, egress_identity, proxy_server, owner_node, enabled)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8) RETURNING *",
        )
        .bind(&n.name)
        .bind(&n.ip_address)
        .bind(&n.ehlo_domain)
        .bind(&n.tls_mode)
        .bind(&n.egress_identity)
        .bind(&n.proxy_server)
        .bind(&n.owner_node)
        .bind(n.enabled)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_vmta(&r))
    }

    async fn update_vmta(&self, id: Uuid, n: NewVmta) -> DomainResult<Vmta> {
        n.validate()?;
        let r = sqlx::query(
            "UPDATE vmtas SET name=$2, ip_address=$3, ehlo_domain=$4, tls_mode=$5,
             egress_identity=$6, proxy_server=$7, owner_node=$8, enabled=$9, updated_at=now() WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(&n.name)
        .bind(&n.ip_address)
        .bind(&n.ehlo_domain)
        .bind(&n.tls_mode)
        .bind(&n.egress_identity)
        .bind(&n.proxy_server)
        .bind(&n.owner_node)
        .bind(n.enabled)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("vmta not found"))?;
        Ok(row_to_vmta(&r))
    }

    // ---- VMTA groups ----
    async fn list_vmta_groups(&self) -> DomainResult<Vec<VmtaGroup>> {
        let groups = sqlx::query("SELECT * FROM vmta_groups ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        let mut out = Vec::with_capacity(groups.len());
        for g in &groups {
            let id: Uuid = g.get("id");
            let members = sqlx::query(
                "SELECT m.vmta_id, m.weight, v.name AS vmta_name
                 FROM vmta_group_members m JOIN vmtas v ON v.id = m.vmta_id
                 WHERE m.group_id = $1 ORDER BY v.name",
            )
            .bind(id)
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
            out.push(VmtaGroup {
                id,
                name: g.get("name"),
                enabled: g.get("enabled"),
                members: members
                    .iter()
                    .map(|m| VmtaGroupMember {
                        vmta_id: m.get("vmta_id"),
                        vmta_name: m.get("vmta_name"),
                        weight: m.get("weight"),
                    })
                    .collect(),
            });
        }
        Ok(out)
    }

    async fn create_vmta_group(&self, n: NewVmtaGroup) -> DomainResult<VmtaGroup> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let row =
            sqlx::query("INSERT INTO vmta_groups (name, enabled) VALUES ($1,$2) RETURNING id")
                .bind(&n.name)
                .bind(n.enabled)
                .fetch_one(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        let id: Uuid = row.get("id");
        for (vmta_id, weight) in &n.members {
            sqlx::query(
                "INSERT INTO vmta_group_members (group_id, vmta_id, weight) VALUES ($1,$2,$3)",
            )
            .bind(id)
            .bind(vmta_id)
            .bind(weight)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        self.get_group(id).await
    }

    async fn update_vmta_group(&self, id: Uuid, n: NewVmtaGroup) -> DomainResult<VmtaGroup> {
        let mut tx = self.pool.begin().await.map_err(map_sqlx)?;
        let res =
            sqlx::query("UPDATE vmta_groups SET name=$2, enabled=$3, updated_at=now() WHERE id=$1")
                .bind(id)
                .bind(&n.name)
                .bind(n.enabled)
                .execute(&mut *tx)
                .await
                .map_err(map_sqlx)?;
        if res.rows_affected() == 0 {
            return Err(DomainError::not_found("vmta group not found"));
        }
        sqlx::query("DELETE FROM vmta_group_members WHERE group_id=$1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        for (vmta_id, weight) in &n.members {
            sqlx::query(
                "INSERT INTO vmta_group_members (group_id, vmta_id, weight) VALUES ($1,$2,$3)",
            )
            .bind(id)
            .bind(vmta_id)
            .bind(weight)
            .execute(&mut *tx)
            .await
            .map_err(map_sqlx)?;
        }
        tx.commit().await.map_err(map_sqlx)?;
        self.get_group(id).await
    }

    // ---- Routing rules ----
    async fn list_routing_rules(&self) -> DomainResult<Vec<RoutingRule>> {
        let rows = sqlx::query("SELECT * FROM routing_rules ORDER BY priority, id")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_routing).collect())
    }

    async fn create_routing_rule(&self, n: NewRoutingRule) -> DomainResult<RoutingRule> {
        let r = sqlx::query(
            "INSERT INTO routing_rules (priority, match_type, match_header, match_conditions,
             match_recipient, match_sender_ip, mailclass, egress_pool, enabled, name,
             match_sender_domain)
             VALUES ($1,$2,$3,$4,$5,$6,$7,$8,$9,coalesce($10, ''),$11) RETURNING *",
        )
        .bind(n.priority)
        .bind(&n.match_type)
        .bind(&n.match_header)
        .bind(&n.match_conditions)
        .bind(&n.match_recipient)
        .bind(&n.match_sender_ip)
        .bind(&n.mailclass)
        .bind(&n.egress_pool)
        .bind(n.enabled)
        .bind(&n.name)
        .bind(&n.match_sender_domain)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_routing(&r))
    }

    async fn update_routing_rule(&self, id: Uuid, n: NewRoutingRule) -> DomainResult<RoutingRule> {
        let r = sqlx::query(
            "UPDATE routing_rules SET priority=$2, match_type=$3, match_header=$4, match_conditions=$5,
             match_recipient=$6, match_sender_ip=$7, mailclass=$8, egress_pool=$9, enabled=$10,
             name=coalesce($11, name), match_sender_domain=$12, updated_at=now()
             WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(n.priority)
        .bind(&n.match_type)
        .bind(&n.match_header)
        .bind(&n.match_conditions)
        .bind(&n.match_recipient)
        .bind(&n.match_sender_ip)
        .bind(&n.mailclass)
        .bind(&n.egress_pool)
        .bind(n.enabled)
        .bind(&n.name)
        .bind(&n.match_sender_domain)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("routing rule not found"))?;
        Ok(row_to_routing(&r))
    }

    // ---- Blueprints ----
    async fn default_route(&self) -> DomainResult<Option<DefaultRoute>> {
        let row = sqlx::query(
            "SELECT COALESCE(g.id, v.id) AS id, COALESCE(g.name, v.name) AS name,
                    g.id IS NOT NULL AS is_group
             FROM global_settings s
             LEFT JOIN vmtas v ON v.id = s.default_vmta_id
             LEFT JOIN vmta_groups g ON g.id = s.default_vmta_group_id
             WHERE s.id = 1 AND COALESCE(g.id, v.id) IS NOT NULL",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row.map(|r| DefaultRoute {
            id: r.get("id"),
            name: r.get("name"),
            is_group: r.get("is_group"),
        }))
    }

    async fn set_default_route(&self, route: Option<&DefaultRoute>) -> DomainResult<()> {
        let id = |group: bool| route.filter(|r| r.is_group == group).map(|r| r.id);
        sqlx::query(
            "UPDATE global_settings SET default_vmta_id = $1, default_vmta_group_id = $2,
                 updated_at = now() WHERE id = 1",
        )
        .bind(id(false))
        .bind(id(true))
        .execute(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(())
    }

    async fn list_blueprints(&self) -> DomainResult<Vec<DeliveryBlueprint>> {
        let rows = sqlx::query("SELECT * FROM delivery_blueprints ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_blueprint).collect())
    }

    async fn create_blueprint(&self, n: NewBlueprint) -> DomainResult<DeliveryBlueprint> {
        let r = sqlx::query(
            "INSERT INTO delivery_blueprints (name, content, status) VALUES ($1,$2,$3) RETURNING *",
        )
        .bind(&n.name)
        .bind(&n.content)
        .bind(&n.status)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_blueprint(&r))
    }

    async fn update_blueprint(&self, id: Uuid, n: NewBlueprint) -> DomainResult<DeliveryBlueprint> {
        let r = sqlx::query(
            "UPDATE delivery_blueprints SET name=$2, content=$3, status=$4, updated_at=now()
             WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(&n.name)
        .bind(&n.content)
        .bind(&n.status)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("blueprint not found"))?;
        Ok(row_to_blueprint(&r))
    }

    // ---- Automation ----
    async fn list_automation(&self) -> DomainResult<Vec<AutomationRule>> {
        let rows = sqlx::query("SELECT * FROM automation_rules ORDER BY name")
            .fetch_all(&self.pool)
            .await
            .map_err(map_sqlx)?;
        Ok(rows.iter().map(row_to_automation).collect())
    }

    async fn create_automation(&self, n: NewAutomationRule) -> DomainResult<AutomationRule> {
        let r = sqlx::query(
            "INSERT INTO automation_rules (name, rule, status) VALUES ($1,$2,$3) RETURNING *",
        )
        .bind(&n.name)
        .bind(&n.rule)
        .bind(&n.status)
        .fetch_one(&self.pool)
        .await
        .map_err(map_sqlx)?;
        Ok(row_to_automation(&r))
    }

    async fn update_automation(
        &self,
        id: Uuid,
        n: NewAutomationRule,
    ) -> DomainResult<AutomationRule> {
        let r = sqlx::query(
            "UPDATE automation_rules SET name=$2, rule=$3, status=$4, updated_at=now()
             WHERE id=$1 RETURNING *",
        )
        .bind(id)
        .bind(&n.name)
        .bind(&n.rule)
        .bind(&n.status)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_sqlx)?
        .ok_or_else(|| DomainError::not_found("automation rule not found"))?;
        Ok(row_to_automation(&r))
    }
}

impl PgOutboundRepository {
    async fn get_group(&self, id: Uuid) -> DomainResult<VmtaGroup> {
        self.list_vmta_groups()
            .await?
            .into_iter()
            .find(|g| g.id == id)
            .ok_or_else(|| DomainError::internal("group vanished after write"))
    }
}
