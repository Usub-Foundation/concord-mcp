//! A task offered to a person: new work in their areas, or work given to them. They take it
//! (for themselves, which means their coordinating model, or for one of their models) or
//! decline it, which puts it back in the pool and stops offering it to them.

use serde_json::{Value, json};
use sqlx::PgConnection;

use super::tasks::{self, StatusAction, brief};
use super::{task_ref, untrusted};
use crate::agents::Seat;
use crate::error::{HubError, Result};
use crate::hub::Op;
use crate::model::{Task, TaskStatus};

/// Takes `id` for `person`: `agent = None` gives it to the person's coordinating model (or the
/// person, without models), `Some(model)` to that model. Open tasks are claimed on the way.
pub async fn take(op: &mut Op, person: &str, id: &str, agent: Option<&str>) -> Result<Value> {
    let t = op.task(id).await?;
    forget_decline(op, person, &t.id).await?;
    if let Some(model) = agent.map(str::trim).filter(|a| !a.is_empty()) {
        return tasks::delegate(op, person, &Seat::Solo, &t.id, model, "").await;
    }
    match t.status() {
        TaskStatus::Open => tasks::claim_as(op, person, None, &t.id).await,
        s if s.is_held() && t.assignee.as_deref() == Some(person) => {
            if t.agent.is_none() {
                // Given to the person: taking it acknowledges the offer.
                op.emit(
                    "task.taken",
                    Some(&t.id),
                    Some(vec![person.to_string()]),
                    format!("{person} took {}", task_ref(&t)),
                    json!({}),
                )
                .await?;
                return Ok(json!({ "task": t, "result": "already_yours" }));
            }
            // Back from a worker model to the coordinating one.
            let agents = crate::agents::list(&mut op.tx, person).await?;
            let timeout = crate::agents::settings(&mut op.tx, person).await?.coordinator_timeout_secs;
            match crate::agents::coordinator_of(&agents, op.now, timeout).map(|a| a.id.clone()) {
                Some(c) => tasks::delegate(op, person, &Seat::Solo, &t.id, &c, "").await,
                None => Ok(json!({ "task": t, "result": "already_yours" })),
            }
        }
        s if s.is_held() => Err(HubError::conflict(
            format!("{} is already taken by {}", t.id, t.assignee.as_deref().unwrap_or("someone")),
            json!({ "holder": t.assignee }),
        )),
        TaskStatus::Proposed => Err(HubError::invalid(format!(
            "{} waits for its area owner to accept the proposal; answer the proposal first",
            t.id
        ))),
        _ => Err(HubError::invalid(format!("{} is {} and cannot be taken", t.id, t.status))),
    }
}

async fn forget_decline(op: &mut Op, person: &str, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM task_declines WHERE namespace_id = $1 AND task_id = $2 AND principal_id = $3")
        .bind(&op.ns.id)
        .bind(id)
        .bind(person)
        .execute(&mut *op.tx)
        .await?;
    Ok(())
}

/// "Not for me": a task the person holds goes back to the pool; an open one stays there. Either
/// way it is not offered to them again (nor taken by their auto-take rules).
pub async fn decline(op: &mut Op, person: &str, id: &str, note: &str) -> Result<Value> {
    super::check_len("note", note, super::MAX_NOTE)?;
    let t = op.task(id).await?;
    match t.status() {
        TaskStatus::Open => {}
        TaskStatus::Review => {
            return Err(HubError::invalid(format!("{} is in review; approve it or request changes", t.id)));
        }
        s if s.is_held() && t.assignee.as_deref() == Some(person) => {
            tasks::set_status(op, person, &t.id, StatusAction::Release, note, None, false).await?;
            sqlx::query(
                "UPDATE tasks SET agent = NULL, lease_until = NULL WHERE namespace_id = $1 AND id = $2 AND status = 'open'",
            )
            .bind(&op.ns.id)
            .bind(&t.id)
            .execute(&mut *op.tx)
            .await?;
        }
        s if s.is_held() => {
            return Err(HubError::forbidden(format!(
                "{} is held by {}; only its holder can give it back",
                t.id,
                t.assignee.as_deref().unwrap_or("someone")
            )));
        }
        TaskStatus::Proposed => {
            return Err(HubError::invalid(format!("{} is a proposal; reject the proposal instead", t.id)));
        }
        _ => return Err(HubError::invalid(format!("{} is {} and cannot be declined", t.id, t.status))),
    }
    sqlx::query(
        "INSERT INTO task_declines (namespace_id, task_id, principal_id, note, declined_at) VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (namespace_id, task_id, principal_id) DO UPDATE SET note = EXCLUDED.note, declined_at = EXCLUDED.declined_at",
    )
    .bind(&op.ns.id)
    .bind(&t.id)
    .bind(person)
    .bind(note.trim())
    .bind(op.now)
    .execute(&mut *op.tx)
    .await?;
    let t = op.task(&t.id).await?;
    op.emit(
        "task.declined",
        Some(&t.id),
        None,
        format!("{person} declined {}: it is open for anyone", task_ref(&t)),
        json!({ "note": untrusted(person, note) }),
    )
    .await?;
    Ok(json!({ "task": t, "result": "declined", "hint": "Back in the pool; you will not be offered it again." }))
}

/// Tasks waiting for `person` to take or decline in one namespace: open work in their areas
/// (not declined by them) and work someone gave them that they have not taken or routed yet.
pub async fn offers(conn: &mut PgConnection, ns: &str, person: &str) -> Result<Vec<Value>> {
    let rows: Vec<Task> = sqlx::query_as(
        "SELECT t.* FROM tasks t
         WHERE t.namespace_id = $1 AND (
               (t.status = 'open' AND EXISTS (SELECT 1 FROM areas a WHERE a.namespace_id = t.namespace_id
                                                AND a.name = t.area AND a.owner = $2))
            OR (t.status = 'claimed' AND t.assignee = $2 AND t.agent IS NULL
                AND (SELECT e.kind FROM events e WHERE e.namespace_id = t.namespace_id AND e.entity = t.id
                       AND e.kind LIKE 'task.%' ORDER BY e.seq DESC LIMIT 1) = 'task.assigned'))
           AND NOT EXISTS (SELECT 1 FROM task_declines d WHERE d.namespace_id = t.namespace_id
                             AND d.task_id = t.id AND d.principal_id = $2)
         ORDER BY t.priority, t.created_at LIMIT 100",
    )
    .bind(ns)
    .bind(person)
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<String> = rows.iter().map(|t| t.id.clone()).collect();
    let links: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT task_id, external_key, url FROM task_links WHERE namespace_id = $1 AND task_id = ANY($2)",
    )
    .bind(ns)
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows
        .iter()
        .map(|t| {
            let mut v = brief(t);
            v["offer"] = json!(if t.status() == TaskStatus::Open { "in_your_area" } else { "given_to_you" });
            if let Some((_, key, url)) = links.iter().find(|(id, _, _)| *id == t.id) {
                v["tracker"] = json!({ "key": key, "url": url });
            }
            v
        })
        .collect())
}

/// The person's tracker link for a task, if it came from (or went to) a tracker.
pub async fn tracker_link(conn: &mut PgConnection, ns: &str, task: &str) -> Result<Option<(String, String)>> {
    Ok(sqlx::query_as("SELECT external_key, url FROM task_links WHERE namespace_id = $1 AND task_id = $2")
        .bind(ns)
        .bind(task)
        .fetch_optional(conn)
        .await?)
}

/// Whether `person` declined `task`.
pub async fn declined(conn: &mut PgConnection, ns: &str, task: &str, person: &str) -> Result<bool> {
    let row: Option<(i32,)> =
        sqlx::query_as("SELECT 1 FROM task_declines WHERE namespace_id = $1 AND task_id = $2 AND principal_id = $3")
            .bind(ns)
            .bind(task)
            .bind(person)
            .fetch_optional(conn)
            .await?;
    Ok(row.is_some())
}
