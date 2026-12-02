//! What waits for a person, and answering it from the web UI: negotiations that need their
//! answer (escalated ones included), tasks waiting for their review, secret updates their
//! models asked for. A decision made through a UI session counts as the human's own
//! (`human_confirmed`); one made with a model's token never does.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiError, ApiResult, Auth, forbidden, need_read, reader};
use crate::access;
use crate::error::HubError;
use crate::http::Gate;
use crate::model::Task;
use crate::ops::negotiate::{Action, NegotiationFilter};
use crate::ops::tasks::StatusAction;
use crate::ops::{self};

pub fn router() -> Router<Arc<Gate>> {
    Router::new()
        .route("/api/v1/inbox", get(inbox))
        .route("/api/v1/namespaces/{ns}/negotiations/{id}/respond", post(respond))
        .route("/api/v1/namespaces/{ns}/tasks/{id}", get(get_task))
        .route("/api/v1/namespaces/{ns}/tasks/{id}/status", post(set_status))
        .route("/api/v1/namespaces/{ns}/tasks/{id}/push", post(push_task))
}

#[derive(Deserialize, Default)]
struct PushBody {
    #[serde(default)]
    connector_id: Option<String>,
}

/// Creates a tracker issue for the task.
async fn push_task(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
    body: Option<Json<PushBody>>,
) -> ApiResult {
    need_read(&a, &ns)?;
    let caller = gate.enter(&a, &ns).await?;
    if !caller.role.can_write() {
        return Err(forbidden("you are a viewer in this namespace (read-only)"));
    }
    let b = body.map(|b| b.0).unwrap_or_default();
    Ok(Json(crate::connectors::engine::push(&gate.hub, &ns, b.connector_id.as_deref(), &id, &caller.member).await?))
}

/// Everything waiting for this person across their namespaces.
pub async fn items(gate: &Gate, a: &access::Actor) -> Result<Value, ApiError> {
    let namespaces = access::namespaces_of(&gate.hub.pool, a).await?;
    let mut conn = gate.hub.pool.acquire().await?;
    let mut negotiations = vec![];
    for n in &namespaces {
        let v =
            ops::negotiate::list(&mut conn, &n.id, &a.principal, None, NegotiationFilter::Active, true, 100).await?;
        for mut neg in v["negotiations"].as_array().cloned().unwrap_or_default() {
            if neg["you_must_answer"] == json!(true) {
                neg["namespace"] = json!(n.id);
                neg["namespace_name"] = json!(n.name);
                negotiations.push(neg);
            }
        }
    }
    let mut reviews: Vec<Value> = vec![];
    for n in &namespaces {
        let rows: Vec<Task> = sqlx::query_as(
            "SELECT t.* FROM tasks t
             WHERE t.namespace_id = $1 AND t.status = 'review' AND t.assignee IS DISTINCT FROM $2
               AND (t.created_by = $2 OR EXISTS (SELECT 1 FROM areas a WHERE a.namespace_id = t.namespace_id
                                                                         AND a.name = t.area AND a.owner = $2))
             ORDER BY t.updated_at LIMIT 100",
        )
        .bind(&n.id)
        .bind(&a.principal)
        .fetch_all(&mut *conn)
        .await?;
        reviews.extend(rows.iter().map(|t| {
            let mut v = ops::tasks::brief(t);
            v["namespace"] = json!(n.id);
            v["namespace_name"] = json!(n.name);
            v
        }));
    }
    let secrets = crate::secrets::pending_for(&mut conn, &a.principal).await?;
    let total = negotiations.len() + reviews.len() + secrets.len();
    Ok(json!({
        "negotiations": negotiations,
        "reviews": reviews,
        "secret_requests": secrets,
        "total": total,
        "human_present": a.human_present(),
    }))
}

async fn inbox(State(gate): State<Arc<Gate>>, Auth(a): Auth) -> ApiResult {
    Ok(Json(items(&gate, &a).await?))
}

#[derive(Deserialize)]
struct RespondBody {
    round: i32,
    action: Action,
    #[serde(default)]
    note: String,
}

async fn respond(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
    Json(b): Json<RespondBody>,
) -> ApiResult {
    need_read(&a, &ns)?;
    if b.action == Action::Counter {
        return Err(ApiError(HubError::invalid(
            "a counter-offer is made by your agent (respond with action=counter); here you can accept, reject or withdraw",
        )));
    }
    let caller = gate.enter(&a, &ns).await?;
    if !caller.role.can_write() {
        return Err(forbidden("you are a viewer in this namespace (read-only)"));
    }
    // Only a person (UI session or human token) answers for the human; a model's token through
    // the REST API is still an agent.
    let human = a.human_present();
    let me = caller.member.clone();
    let v = gate
        .hub
        .write_by(&caller, move |op| {
            Box::pin(
                async move { ops::negotiate::respond(op, &me, &id, b.round, b.action, None, &b.note, human).await },
            )
        })
        .await?;
    Ok(Json(v))
}

async fn get_task(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path((ns, id)): Path<(String, String)>) -> ApiResult {
    need_read(&a, &ns)?;
    let mut conn = gate.hub.pool.acquire().await?;
    let mut v = ops::tasks::get(&mut conn, &ns, &a.principal, &id).await?;
    let caller = reader(&a, &ns)?;
    v["your_actions"] = json!(actions_for(&v["task"], &caller.member, caller.role.can_write()));
    Ok(Json(v))
}

/// Status actions that make sense for this person on this task (the hub still checks them).
fn actions_for(t: &Value, me: &str, can_write: bool) -> Vec<&'static str> {
    if !can_write {
        return vec![];
    }
    let mine = t["assignee"].as_str() == Some(me);
    match (t["status"].as_str().unwrap_or(""), mine) {
        ("claimed", true) => vec!["start", "done", "release"],
        ("in_progress", true) => vec!["progress", "submit", "done", "block", "release"],
        ("blocked", true) => vec!["unblock", "release"],
        ("review", false) => vec!["approve", "request_changes"],
        ("review", true) => vec!["progress"],
        ("blocked", false) => vec!["unblock"],
        ("done", _) => vec!["reopen"],
        _ => vec![],
    }
}

#[derive(Deserialize)]
struct StatusBody {
    action: StatusAction,
    #[serde(default)]
    note: String,
    #[serde(default)]
    expected_version: Option<i64>,
}

async fn set_status(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
    Json(b): Json<StatusBody>,
) -> ApiResult {
    need_read(&a, &ns)?;
    let caller = gate.enter(&a, &ns).await?;
    if !caller.role.can_write() {
        return Err(forbidden("you are a viewer in this namespace (read-only)"));
    }
    let me = caller.member.clone();
    let v = gate
        .hub
        .write_by(&caller, move |op| {
            Box::pin(
                async move { ops::tasks::set_status(op, &me, &id, b.action, &b.note, b.expected_version, false).await },
            )
        })
        .await?;
    Ok(Json(v))
}
