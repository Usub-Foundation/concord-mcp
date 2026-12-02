//! Auto-take: a person's rules for taking new work without a click.
//!
//! A rule (one default for every namespace, optionally one per namespace) says which work to
//! take (tasks given to me, open tasks in my areas, shared tasks, proposals filed into my
//! areas), which kinds and priorities, which model gets it, and how many tasks to hold at once.
//! The sweeper applies the rules, but only while one of the person's models is online: work
//! is never taken for nobody. Declined tasks, and tasks the person let expire in the last day,
//! are left alone.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json;
use time::OffsetDateTime;

use crate::error::{HubError, Result};
use crate::hub::Hub;
use crate::model::{Change, Negotiation, NegotiationStatus, Task};
use crate::ops::negotiate::Action;
use crate::ops::{offers, tasks};

pub const SOURCES: &[(&str, &str)] = &[
    ("assigned", "Tasks given to me: hand them to the chosen model"),
    ("my_areas", "Open tasks in areas I own, tracker issues included"),
    ("shared", "Open tasks without an area"),
    ("proposals", "Accept tasks other people's agents file into my areas"),
];
pub const KINDS: &[&str] = &["feature", "bug", "chore", "followup"];

#[derive(Debug, Clone, Serialize, Deserialize, sqlx::FromRow)]
pub struct Rule {
    pub namespace: String,
    pub enabled: bool,
    pub sources: Json<Vec<String>>,
    pub kinds: Json<Vec<String>>,
    pub min_priority: String,
    pub target: String,
    pub max_active: i32,
}

impl Default for Rule {
    fn default() -> Self {
        Rule {
            namespace: "*".into(),
            enabled: false,
            sources: Json(vec!["assigned".into(), "my_areas".into()]),
            kinds: Json(vec![]),
            min_priority: "p3".into(),
            target: String::new(),
            max_active: 2,
        }
    }
}

impl Rule {
    fn has(&self, source: &str) -> bool {
        self.sources.0.iter().any(|s| s == source)
    }
    fn wants(&self, t: &Task) -> bool {
        (self.kinds.0.is_empty() || self.kinds.0.contains(&t.kind)) && t.priority <= self.min_priority
    }
    fn target(&self) -> Option<&str> {
        Some(self.target.as_str()).filter(|t| !t.is_empty())
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct RuleInput {
    #[serde(default = "star")]
    pub namespace: String,
    /// Drop the rule for this namespace (it falls back to the default).
    #[serde(default)]
    pub reset: bool,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub kinds: Vec<String>,
    #[serde(default = "p3")]
    pub min_priority: String,
    #[serde(default)]
    pub target: String,
    #[serde(default = "two")]
    pub max_active: i32,
}

fn star() -> String {
    "*".into()
}
fn p3() -> String {
    "p3".into()
}
fn two() -> i32 {
    2
}

async fn rules(pool: &sqlx::PgPool, principal: &str) -> Result<Vec<Rule>> {
    Ok(sqlx::query_as(
        "SELECT namespace, enabled, sources, kinds, min_priority, target, max_active FROM autotake_rules
         WHERE principal_id = $1 ORDER BY namespace",
    )
    .bind(principal)
    .fetch_all(pool)
    .await?)
}

pub async fn view(hub: &Hub, principal: &str) -> Result<Value> {
    let all = rules(&hub.pool, principal).await?;
    let default = all.iter().find(|r| r.namespace == "*").cloned().unwrap_or_default();
    let namespaces: Vec<&Rule> = all.iter().filter(|r| r.namespace != "*").collect();
    let yours: Vec<(String, String)> = sqlx::query_as(
        "SELECT n.id, n.name FROM members m JOIN namespaces n ON n.id = m.namespace_id
         WHERE m.id = $1 AND m.active AND m.role <> 'viewer' ORDER BY n.name",
    )
    .bind(principal)
    .fetch_all(&hub.pool)
    .await?;
    Ok(json!({
        "default": default,
        "namespaces": namespaces,
        "your_namespaces": yours.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
        "sources": SOURCES.iter().map(|(id, label)| json!({ "id": id, "label": label })).collect::<Vec<_>>(),
        "kinds": KINDS,
    }))
}

pub async fn save(hub: &Hub, principal: &str, r: RuleInput) -> Result<()> {
    let ns = r.namespace.trim();
    if ns != "*" {
        crate::ops::valid_slug("namespace", ns)?;
    }
    if r.reset {
        if ns == "*" {
            return Err(HubError::invalid("the default rule cannot be reset; switch it off instead"));
        }
        sqlx::query("DELETE FROM autotake_rules WHERE principal_id = $1 AND namespace = $2")
            .bind(principal)
            .bind(ns)
            .execute(&hub.pool)
            .await?;
        return Ok(());
    }
    if let Some(bad) = r.sources.iter().find(|s| !SOURCES.iter().any(|(id, _)| id == s)) {
        return Err(HubError::invalid(format!("unknown source {bad:?}")));
    }
    if let Some(bad) = r.kinds.iter().find(|k| !KINDS.contains(&k.as_str())) {
        return Err(HubError::invalid(format!("unknown task kind {bad:?}")));
    }
    if !matches!(r.min_priority.as_str(), "p0" | "p1" | "p2" | "p3") {
        return Err(HubError::invalid("min_priority is p0, p1, p2 or p3"));
    }
    let target = r.target.trim().to_string();
    if !target.is_empty() {
        let mut conn = hub.pool.acquire().await?;
        crate::agents::ensure_active(&mut conn, principal, &target).await?;
    }
    sqlx::query(
        "INSERT INTO autotake_rules (principal_id, namespace, enabled, sources, kinds, min_priority, target, max_active, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)
         ON CONFLICT (principal_id, namespace) DO UPDATE SET enabled = EXCLUDED.enabled, sources = EXCLUDED.sources,
                kinds = EXCLUDED.kinds, min_priority = EXCLUDED.min_priority, target = EXCLUDED.target,
                max_active = EXCLUDED.max_active, updated_at = EXCLUDED.updated_at",
    )
    .bind(principal)
    .bind(ns)
    .bind(r.enabled)
    .bind(Json(&r.sources))
    .bind(Json(&r.kinds))
    .bind(&r.min_priority)
    .bind(&target)
    .bind(r.max_active.clamp(1, 20))
    .bind(hub.now())
    .execute(&hub.pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => HubError::not_found("principal not found"),
        _ => HubError::Db(e),
    })?;
    Ok(())
}

/// Whether one of the person's models (or the given one) is online now.
async fn online(hub: &Hub, principal: &str, target: Option<&str>, now: OffsetDateTime) -> Result<bool> {
    let mut conn = hub.pool.acquire().await?;
    let agents = crate::agents::list(&mut conn, principal).await?;
    let timeout = crate::agents::settings(&mut conn, principal).await?.coordinator_timeout_secs;
    let since = now - time::Duration::seconds(timeout);
    Ok(agents
        .iter()
        .filter(|a| a.active && target.is_none_or(|t| t == a.id))
        .any(|a| a.last_seen_at.is_some_and(|s| s >= since)))
}

/// Applies every enabled rule once. Returns how many tasks were taken, routed or accepted.
pub async fn tick(hub: &Hub) -> Result<usize> {
    let people: Vec<(String,)> =
        sqlx::query_as("SELECT DISTINCT principal_id FROM autotake_rules WHERE enabled").fetch_all(&hub.pool).await?;
    let mut done = 0;
    for (p,) in people {
        match apply_person(hub, &p).await {
            Ok(n) => done += n,
            Err(e) => tracing::warn!(principal = %p, error = %e, "auto-take"),
        }
    }
    Ok(done)
}

async fn apply_person(hub: &Hub, p: &str) -> Result<usize> {
    let all = rules(&hub.pool, p).await?;
    let default = all.iter().find(|r| r.namespace == "*");
    let namespaces: Vec<(String,)> =
        sqlx::query_as("SELECT namespace_id FROM members WHERE id = $1 AND active AND role <> 'viewer'")
            .bind(p)
            .fetch_all(&hub.pool)
            .await?;
    let now = hub.now();
    let mut done = 0;
    for (ns,) in namespaces {
        let Some(rule) = all.iter().find(|r| r.namespace == ns).or(default) else { continue };
        if !rule.enabled || !online(hub, p, rule.target(), now).await? {
            continue;
        }
        done += apply(hub, p, &ns, rule, now).await?;
    }
    Ok(done)
}

async fn apply(hub: &Hub, p: &str, ns: &str, rule: &Rule, now: OffsetDateTime) -> Result<usize> {
    let mut done = 0;
    if rule.has("proposals") {
        done += accept_proposals(hub, p, ns).await?;
    }
    let mut conn = hub.pool.acquire().await?;
    // Given to me: route to the chosen model.
    if rule.has("assigned")
        && let Some(target) = rule.target()
    {
        let given: Vec<(String,)> = sqlx::query_as(
            "SELECT id FROM tasks WHERE namespace_id = $1 AND assignee = $2 AND status = 'claimed' AND agent IS NULL",
        )
        .bind(ns)
        .bind(p)
        .fetch_all(&mut *conn)
        .await?;
        for (id,) in given {
            let (who, target) = (p.to_string(), target.to_string());
            match hub
                .write(ns, p, move |op| {
                    Box::pin(
                        async move { tasks::delegate(op, &who, &crate::agents::Seat::Solo, &id, &target, "").await },
                    )
                })
                .await
            {
                Ok(_) => done += 1,
                Err(e) => tracing::debug!(error = %e, "auto-take: delegate"),
            }
        }
    }
    if !(rule.has("my_areas") || rule.has("shared")) {
        return Ok(done);
    }
    let (held,): (i64,) = sqlx::query_as(
        "SELECT COUNT(*) FROM tasks WHERE namespace_id = $1 AND assignee = $2 AND status IN ('claimed', 'in_progress', 'blocked')",
    )
    .bind(ns)
    .bind(p)
    .fetch_one(&mut *conn)
    .await?;
    let room = rule.max_active as i64 - held;
    if room <= 0 {
        return Ok(done);
    }
    let open: Vec<Task> = sqlx::query_as(
        "SELECT t.* FROM tasks t
         WHERE t.namespace_id = $1 AND t.status = 'open'
           AND (($3 AND EXISTS (SELECT 1 FROM areas a WHERE a.namespace_id = t.namespace_id AND a.name = t.area AND a.owner = $2))
             OR ($4 AND t.area IS NULL))
           AND NOT EXISTS (SELECT 1 FROM task_declines d WHERE d.namespace_id = t.namespace_id AND d.task_id = t.id
                             AND d.principal_id = $2)
           AND NOT EXISTS (SELECT 1 FROM events e WHERE e.namespace_id = t.namespace_id AND e.entity = t.id
                             AND e.kind = 'task.lease_expired' AND e.data->>'previous_assignee' = $2 AND e.at > $5)
         ORDER BY t.priority, t.created_at LIMIT 50",
    )
    .bind(ns)
    .bind(p)
    .bind(rule.has("my_areas"))
    .bind(rule.has("shared"))
    .bind(now - time::Duration::days(1))
    .fetch_all(&mut *conn)
    .await?;
    let mut taken = 0;
    for t in open.iter().filter(|t| rule.wants(t)) {
        if taken >= room {
            break;
        }
        if !tasks::unresolved_deps(&mut conn, ns, t).await?.is_empty() {
            continue;
        }
        let (who, id, target) = (p.to_string(), t.id.clone(), rule.target().map(String::from));
        match hub
            .write(ns, p, move |op| Box::pin(async move { offers::take(op, &who, &id, target.as_deref()).await }))
            .await
        {
            Ok(_) => taken += 1,
            Err(e) => tracing::debug!(task = %t.id, error = %e, "auto-take: take"),
        }
    }
    Ok(done + taken as usize)
}

/// Accepts open proposals that only file tasks into the person's areas or give tasks to them.
async fn accept_proposals(hub: &Hub, p: &str, ns: &str) -> Result<usize> {
    let negs: Vec<Negotiation> = sqlx::query_as(
        "SELECT * FROM negotiations WHERE namespace_id = $1 AND status <> 'closed' AND participants ? $2",
    )
    .bind(ns)
    .bind(p)
    .fetch_all(&hub.pool)
    .await?;
    let mut done = 0;
    for n in negs {
        if n.status() == NegotiationStatus::Escalated || !n.awaiting().iter().any(|a| a == p) {
            continue;
        }
        let row: Option<(Json<Vec<Change>>,)> = sqlx::query_as(
            "SELECT changes FROM negotiation_offers WHERE namespace_id = $1 AND negotiation_id = $2 AND round = $3",
        )
        .bind(ns)
        .bind(&n.id)
        .bind(n.round)
        .fetch_optional(&hub.pool)
        .await?;
        let Some((changes,)) = row else { continue };
        let simple = !changes.0.is_empty()
            && changes.0.iter().all(|c| match c {
                Change::AcceptTask { .. } => true,
                Change::Assign { to, .. } => to == p,
                _ => false,
            });
        if !simple {
            continue;
        }
        let declined = {
            let mut conn = hub.pool.acquire().await?;
            let mut any = false;
            for c in &changes.0 {
                if let Some(t) = c.task_id() {
                    any |= offers::declined(&mut conn, ns, t, p).await?;
                }
            }
            any
        };
        if declined {
            continue;
        }
        let (who, id, round) = (p.to_string(), n.id.clone(), n.round);
        let r = hub
            .write(ns, p, move |op| {
                Box::pin(async move {
                    crate::ops::negotiate::respond(
                        op,
                        &who,
                        &id,
                        round,
                        Action::Accept,
                        None,
                        "accepted by my auto-take rule",
                        false,
                    )
                    .await
                })
            })
            .await;
        match r {
            Ok(_) => done += 1,
            Err(e) => tracing::debug!(negotiation = %n.id, error = %e, "auto-take: accept"),
        }
    }
    Ok(done)
}
