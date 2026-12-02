//! Several models of one person.
//!
//! A person (principal) may connect several of their own models, one per subscription. Each
//! model gets its own token bound to an agent record with a priority. The active model with the
//! best priority that is online is the person's **coordinator**: it takes new work from the
//! plan, splits it and delegates the parts to the person's other models (**workers**). Workers
//! do not take work from the pool themselves. If the coordinator stays silent longer than the
//! person's coordinator timeout, the next model by priority takes over, together with every
//! task the coordinator held.
//!
//! Tokens that are not bound to a model (scope `full`) keep working as before: such a caller
//! is "solo" and may do everything a member can.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::OffsetDateTime;

use crate::access;
use crate::clock::rfc3339;
use crate::error::{HubError, Result};
use crate::hub::Hub;
use crate::model::{TokenScope, ser_opt_ts, ser_ts};
use crate::ops::valid_slug;

pub const DEFAULT_COORDINATOR_TIMEOUT_SECS: i64 = 600;
pub const MAX_AGENTS: i64 = 20;

#[derive(Debug, Clone, Serialize, sqlx::FromRow)]
pub struct AgentRow {
    pub id: String,
    pub label: String,
    pub priority: i32,
    pub active: bool,
    #[serde(serialize_with = "ser_opt_ts")]
    pub last_seen_at: Option<OffsetDateTime>,
    #[serde(serialize_with = "ser_ts")]
    pub created_at: OffsetDateTime,
}

fn default_timeout() -> i64 {
    DEFAULT_COORDINATOR_TIMEOUT_SECS
}

/// Settings a person keeps for themselves.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PersonSettings {
    /// A coordinator silent this long hands its role (and its tasks) to the next model.
    #[serde(default = "default_timeout")]
    pub coordinator_timeout_secs: i64,
}

impl Default for PersonSettings {
    fn default() -> Self {
        PersonSettings { coordinator_timeout_secs: DEFAULT_COORDINATOR_TIMEOUT_SECS }
    }
}

/// The role of one caller among its person's models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Seat {
    /// Not bound to a model (or the person has a single model): works as a plain member.
    Solo,
    /// Takes work from the plan and delegates to `workers`.
    Coordinator { me: String, workers: Vec<String> },
    /// Works on what the coordinator delegates.
    Worker { me: String, coordinator: String },
}

impl Seat {
    pub fn takes_from_pool(&self) -> bool {
        !matches!(self, Seat::Worker { .. })
    }
    pub fn agent(&self) -> Option<&str> {
        match self {
            Seat::Solo => None,
            Seat::Coordinator { me, .. } | Seat::Worker { me, .. } => Some(me),
        }
    }
    /// The value of `tasks.agent` for a task this caller takes for itself.
    pub fn task_agent(&self) -> Option<String> {
        match self {
            Seat::Worker { me, .. } => Some(me.clone()),
            _ => None,
        }
    }
}

pub async fn settings(conn: &mut PgConnection, principal: &str) -> Result<PersonSettings> {
    let row: Option<(sqlx::types::Json<Value>,)> =
        sqlx::query_as("SELECT settings FROM principals WHERE id = $1").bind(principal).fetch_optional(conn).await?;
    Ok(row.and_then(|(v,)| serde_json::from_value(v.0).ok()).unwrap_or_default())
}

pub async fn set_settings(hub: &Hub, principal: &str, s: &PersonSettings) -> Result<PersonSettings> {
    let s = PersonSettings { coordinator_timeout_secs: s.coordinator_timeout_secs.clamp(60, 7 * 86400) };
    sqlx::query("UPDATE principals SET settings = settings || $2 WHERE id = $1")
        .bind(principal)
        .bind(sqlx::types::Json(serde_json::to_value(&s)?))
        .execute(&hub.pool)
        .await?;
    Ok(s)
}

/// Every model of a person, best priority first (inactive ones last).
pub async fn list(conn: &mut PgConnection, principal: &str) -> Result<Vec<AgentRow>> {
    Ok(sqlx::query_as(
        "SELECT id, label, priority, active, last_seen_at, created_at FROM agents WHERE principal_id = $1
         ORDER BY active DESC, priority, id",
    )
    .bind(principal)
    .fetch_all(conn)
    .await?)
}

fn online(a: &AgentRow, now: OffsetDateTime, timeout_secs: i64) -> bool {
    a.last_seen_at.is_some_and(|t| t >= now - time::Duration::seconds(timeout_secs))
}

/// The coordinating model: the best-priority active model that is online, or the best-priority
/// active model when none is online.
pub fn coordinator_of(agents: &[AgentRow], now: OffsetDateTime, timeout_secs: i64) -> Option<&AgentRow> {
    let mut active: Vec<&AgentRow> = agents.iter().filter(|a| a.active).collect();
    active.sort_by_key(|a| (a.priority, a.id.clone()));
    active.iter().find(|a| online(a, now, timeout_secs)).or(active.first()).copied()
}

/// The seat of `agent` among `principal`'s models.
pub async fn seat(conn: &mut PgConnection, principal: &str, agent: Option<&str>, now: OffsetDateTime) -> Result<Seat> {
    let Some(me) = agent else { return Ok(Seat::Solo) };
    let agents = list(&mut *conn, principal).await?;
    let active: Vec<&AgentRow> = agents.iter().filter(|a| a.active).collect();
    if active.len() <= 1 {
        return Ok(Seat::Coordinator { me: me.to_string(), workers: vec![] });
    }
    let timeout = settings(conn, principal).await?.coordinator_timeout_secs;
    let coord = coordinator_of(&agents, now, timeout).map(|a| a.id.clone()).unwrap_or_default();
    if coord == me {
        let workers = active.iter().filter(|a| a.id != me).map(|a| a.id.clone()).collect();
        Ok(Seat::Coordinator { me: me.to_string(), workers })
    } else {
        Ok(Seat::Worker { me: me.to_string(), coordinator: coord })
    }
}

/// The person's models with their state, for `whoami`, `sync` and the web UI. With `ns`, also
/// the tasks each model holds there.
pub async fn view(conn: &mut PgConnection, principal: &str, ns: Option<&str>, now: OffsetDateTime) -> Result<Value> {
    let agents = list(&mut *conn, principal).await?;
    let settings = settings(&mut *conn, principal).await?;
    let coord = coordinator_of(&agents, now, settings.coordinator_timeout_secs).map(|a| a.id.clone());
    let held: Vec<(Option<String>, i64)> = match ns {
        Some(ns) => {
            sqlx::query_as(
                "SELECT agent, COUNT(*) FROM tasks WHERE namespace_id = $1 AND assignee = $2
                   AND status IN ('claimed', 'in_progress', 'blocked', 'review') GROUP BY agent",
            )
            .bind(ns)
            .bind(principal)
            .fetch_all(&mut *conn)
            .await?
        }
        None => vec![],
    };
    let list: Vec<Value> = agents
        .iter()
        .map(|a| {
            let is_coord = coord.as_deref() == Some(a.id.as_str());
            let tasks: i64 = held
                .iter()
                .filter(|(ag, _)| ag.as_deref() == Some(a.id.as_str()) || (is_coord && ag.is_none()))
                .map(|(_, n)| n)
                .sum();
            json!({
                "id": a.id,
                "label": a.label,
                "priority": a.priority,
                "active": a.active,
                "online": a.active && online(a, now, settings.coordinator_timeout_secs),
                "coordinator": is_coord,
                "last_seen_at": a.last_seen_at.map(rfc3339),
                "active_tasks": tasks,
            })
        })
        .collect();
    Ok(json!({
        "coordinator": coord,
        "coordinator_timeout_secs": settings.coordinator_timeout_secs,
        "models": list,
    }))
}

async fn load(conn: &mut PgConnection, principal: &str, id: &str) -> Result<AgentRow> {
    let row: Option<AgentRow> = sqlx::query_as(
        "SELECT id, label, priority, active, last_seen_at, created_at FROM agents WHERE principal_id = $1 AND id = $2",
    )
    .bind(principal)
    .bind(id)
    .fetch_optional(conn)
    .await?;
    row.ok_or_else(|| HubError::not_found(format!("model {id} not found")))
}

/// Adds a model and issues its token. Returns the model, the token id and the raw token (shown once).
pub async fn create(hub: &Hub, principal: &str, id: &str, label: &str, by: &str) -> Result<(AgentRow, String, String)> {
    let id = id.trim().to_lowercase();
    valid_slug("model", &id)?;
    let mut conn = hub.pool.acquire().await?;
    let (count, max): (i64, Option<i32>) =
        sqlx::query_as("SELECT COUNT(*), MAX(priority) FROM agents WHERE principal_id = $1 AND active")
            .bind(principal)
            .fetch_one(&mut *conn)
            .await?;
    if count >= MAX_AGENTS {
        return Err(HubError::invalid(format!("at most {MAX_AGENTS} active models per person")));
    }
    let label: String = label.trim().chars().take(100).collect();
    let r = sqlx::query(
        "INSERT INTO agents (principal_id, id, label, priority, created_at) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (principal_id, id) DO UPDATE SET active = TRUE, label = EXCLUDED.label, priority = EXCLUDED.priority
         WHERE NOT agents.active",
    )
    .bind(principal)
    .bind(&id)
    .bind(&label)
    .bind(max.map(|m| m + 10).unwrap_or(10))
    .bind(hub.now())
    .execute(&mut *conn)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
            HubError::not_found(format!("principal {principal} not found"))
        }
        _ => HubError::Db(e),
    })?;
    if r.rows_affected() == 0 {
        return Err(HubError::conflict(format!("you already have a model {id}"), json!({})));
    }
    let token_label = if label.is_empty() { format!("model {id}") } else { format!("model {id} ({label})") };
    let (tok_id, raw) =
        access::issue_token_with(hub, principal, &token_label, by, TokenScope::Agent, Some(&id)).await?;
    let row = load(&mut conn, principal, &id).await?;
    Ok((row, tok_id, raw))
}

/// Sets the priority order: the first id coordinates. Ids not listed keep their relative order after the listed ones.
pub async fn reorder(hub: &Hub, principal: &str, order: &[String]) -> Result<Vec<AgentRow>> {
    let mut tx = hub.pool.begin().await?;
    let current = list(&mut tx, principal).await?;
    let mut ids: Vec<String> = vec![];
    for id in order {
        if !current.iter().any(|a| &a.id == id) {
            return Err(HubError::not_found(format!("model {id} not found")));
        }
        if !ids.contains(id) {
            ids.push(id.clone());
        }
    }
    for a in &current {
        if !ids.contains(&a.id) {
            ids.push(a.id.clone());
        }
    }
    for (i, id) in ids.iter().enumerate() {
        sqlx::query("UPDATE agents SET priority = $3 WHERE principal_id = $1 AND id = $2")
            .bind(principal)
            .bind(id)
            .bind((i as i32 + 1) * 10)
            .execute(&mut *tx)
            .await?;
    }
    let out = list(&mut tx, principal).await?;
    tx.commit().await?;
    Ok(out)
}

pub async fn rename(hub: &Hub, principal: &str, id: &str, label: &str) -> Result<AgentRow> {
    let mut conn = hub.pool.acquire().await?;
    load(&mut conn, principal, id).await?;
    sqlx::query("UPDATE agents SET label = $3 WHERE principal_id = $1 AND id = $2")
        .bind(principal)
        .bind(id)
        .bind(label.trim().chars().take(100).collect::<String>())
        .execute(&mut *conn)
        .await?;
    load(&mut conn, principal, id).await
}

/// Switches a model off: its tokens are revoked, its sessions end, and its tasks go back to the
/// person's coordinator.
pub async fn deactivate(hub: &Hub, principal: &str, id: &str) -> Result<()> {
    let mut conn = hub.pool.acquire().await?;
    load(&mut conn, principal, id).await?;
    let now = hub.now();
    sqlx::query("UPDATE agents SET active = FALSE WHERE principal_id = $1 AND id = $2")
        .bind(principal)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("UPDATE tokens SET revoked_at = $3 WHERE principal_id = $1 AND agent_id = $2 AND revoked_at IS NULL")
        .bind(principal)
        .bind(id)
        .bind(now)
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM mcp_sessions WHERE member_id = $1 AND agent_id = $2")
        .bind(principal)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    let namespaces: Vec<(String,)> = sqlx::query_as(
        "SELECT DISTINCT namespace_id FROM tasks WHERE assignee = $1 AND agent = $2
           AND status IN ('claimed', 'in_progress', 'blocked', 'review')",
    )
    .bind(principal)
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    drop(conn);
    for (ns,) in namespaces {
        let (p, a) = (principal.to_string(), id.to_string());
        hub.write(&ns, "system", move |op| {
            Box::pin(async move {
                let ids: Vec<(String,)> = sqlx::query_as(
                    "UPDATE tasks SET agent = NULL, version = version + 1, updated_at = $4
                     WHERE namespace_id = $1 AND assignee = $2 AND agent = $3 RETURNING id",
                )
                .bind(&op.ns.id)
                .bind(&p)
                .bind(&a)
                .bind(op.now)
                .fetch_all(&mut *op.tx)
                .await?;
                for (tid,) in ids {
                    op.emit(
                        "task.delegated",
                        Some(&tid),
                        Some(vec![p.clone()]),
                        format!("{tid} is back with {p}'s coordinating model: model {a} was switched off"),
                        json!({ "agent": Value::Null, "from_agent": a }),
                    )
                    .await?;
                }
                Ok(())
            })
        })
        .await?;
    }
    Ok(())
}

/// Fails unless `agent` is an active model of `principal`.
pub async fn ensure_active(conn: &mut PgConnection, principal: &str, agent: &str) -> Result<()> {
    match load(conn, principal, agent).await {
        Ok(a) if a.active => Ok(()),
        Ok(_) => Err(HubError::invalid(format!("model {agent} is switched off"))),
        Err(_) => Err(HubError::invalid(format!("{principal} has no model {agent}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(id: &str, prio: i32, seen_min_ago: Option<i64>, active: bool) -> AgentRow {
        let now = time::macros::datetime!(2030-01-01 12:00 UTC);
        AgentRow {
            id: id.into(),
            label: String::new(),
            priority: prio,
            active,
            last_seen_at: seen_min_ago.map(|m| now - time::Duration::minutes(m)),
            created_at: now,
        }
    }

    #[test]
    fn coordinator_is_best_online_model() {
        let now = time::macros::datetime!(2030-01-01 12:00 UTC);
        let t = 600;
        let agents = vec![a("claude", 10, Some(1), true), a("codex", 20, Some(1), true), a("gemini", 30, None, true)];
        assert_eq!(coordinator_of(&agents, now, t).unwrap().id, "claude");
        // claude silent for 20 minutes: codex takes over.
        let agents = vec![a("claude", 10, Some(20), true), a("codex", 20, Some(1), true)];
        assert_eq!(coordinator_of(&agents, now, t).unwrap().id, "codex");
        // nobody online: the best priority keeps the role.
        let agents = vec![a("claude", 10, Some(60), true), a("codex", 20, None, true)];
        assert_eq!(coordinator_of(&agents, now, t).unwrap().id, "claude");
        // switched-off models never coordinate.
        let agents = vec![a("claude", 10, Some(1), false), a("codex", 20, Some(1), true)];
        assert_eq!(coordinator_of(&agents, now, t).unwrap().id, "codex");
        assert!(coordinator_of(&[], now, t).is_none());
    }
}
