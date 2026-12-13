//! A person's own things: their models (one per subscription, ordered by priority), their
//! settings and their human-only tokens.
//!
//! The same model and automation routes also live under `/api/v1/principals/{id}/...`, so an
//! admin can set up an AI account (a member that is only models) without signing in as it.
//! Only those who may manage that account get through (hub admins, or namespace admins whose
//! namespaces hold all of its access).

use std::collections::HashMap;
use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use super::{ApiError, ApiResult, Auth, forbidden};
use crate::access::{self, Actor};
use crate::agents::{self, SettingsPatch};
use crate::error::HubError;
use crate::http::Gate;
use crate::model::TokenScope;

pub fn router() -> Router<Arc<Gate>> {
    Router::new()
        .route("/api/v1/me/models", get(models).post(add_model))
        .route("/api/v1/me/models/order", put(reorder))
        .route("/api/v1/me/models/{model}", patch(rename).delete(remove))
        .route("/api/v1/me/models/{model}/token", post(new_model_token))
        .route("/api/v1/me/settings", get(settings).put(put_settings))
        .route("/api/v1/me/tokens", post(human_token))
        .route("/api/v1/me/autotake", get(autotake_get).put(autotake_put))
        .route("/api/v1/me/connections", get(my_connections))
        .route("/api/v1/model-catalog", get(catalog))
        .route("/api/v1/principals/{id}/models", get(models).post(add_model))
        .route("/api/v1/principals/{id}/models/order", put(reorder))
        .route("/api/v1/principals/{id}/models/{model}", patch(rename).delete(remove))
        .route("/api/v1/principals/{id}/models/{model}/token", post(new_model_token))
        .route("/api/v1/principals/{id}/settings", get(settings).put(put_settings))
        .route("/api/v1/principals/{id}/autotake", get(autotake_get).put(autotake_put))
        .route("/api/v1/principals/{id}/connections", get(my_connections))
}

type Params = Path<HashMap<String, String>>;

/// Whose models and settings a request is about: the caller (`/me`), or the account in the
/// path when the caller may manage it. Reading needs no more than that; `write` also refuses
/// model tokens, which manage nothing about a person.
async fn subject(gate: &Gate, a: &Actor, p: &HashMap<String, String>, write: bool) -> Result<String, ApiError> {
    if write && !a.scope.ui() {
        return Err(forbidden("a model's token cannot manage models or settings"));
    }
    let Some(id) = p.get("id") else { return Ok(a.principal.clone()) };
    if *id == a.principal {
        return Ok(id.clone());
    }
    if !a.scope.ui() {
        return Err(forbidden("a model's token cannot manage another account"));
    }
    let target = access::principal_view(&gate.hub.pool, id).await?;
    if !a.can_manage(target.is_admin, &target.grants) {
        return Err(ApiError(HubError::not_found(format!("principal {id} not found"))));
    }
    Ok(target.id)
}

fn model_id(p: &HashMap<String, String>) -> String {
    p.get("model").cloned().unwrap_or_default()
}

async fn models(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(p): Params) -> ApiResult {
    let who = subject(&gate, &a, &p, false).await?;
    let mut conn = gate.hub.pool.acquire().await?;
    let mut v = agents::view(&mut conn, &who, None, gate.hub.now()).await?;
    v["principal"] = json!(who);
    v["can_manage"] = json!(a.scope.ui());
    v["max_models"] = json!(agents::MAX_AGENTS);
    Ok(Json(v))
}

async fn catalog() -> ApiResult {
    Ok(Json(crate::catalog::view()))
}

async fn add_model(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(p): Params,
    Json(b): Json<agents::NewAgent>,
) -> ApiResult {
    let who = subject(&gate, &a, &p, true).await?;
    let (row, token_id, raw) = agents::create(&gate.hub, &who, b, &a.principal).await?;
    let connections = access::connections(&gate.hub, &who, &raw).await?;
    Ok(Json(json!({
        "model": row,
        "token_id": token_id,
        "token": raw,
        "connections": connections["connections"],
        "note": "The token is shown once. It works only for MCP, as this model.",
    })))
}

#[derive(Deserialize)]
struct Order {
    order: Vec<String>,
}

async fn reorder(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(p): Params, Json(b): Json<Order>) -> ApiResult {
    let who = subject(&gate, &a, &p, true).await?;
    agents::reorder(&gate.hub, &who, &b.order).await?;
    models(State(gate), Auth(a), Path(p)).await
}

async fn rename(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(p): Params,
    Json(b): Json<agents::AgentPatch>,
) -> ApiResult {
    let who = subject(&gate, &a, &p, true).await?;
    Ok(Json(json!({ "model": agents::update(&gate.hub, &who, &model_id(&p), b).await? })))
}

async fn remove(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(p): Params) -> ApiResult {
    let who = subject(&gate, &a, &p, true).await?;
    let id = model_id(&p);
    agents::deactivate(&gate.hub, &who, &id).await?;
    gate.forget().await;
    Ok(Json(json!({ "removed": id })))
}

/// Replaces a model's token (the old ones stop working).
async fn new_model_token(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(p): Params) -> ApiResult {
    let who = subject(&gate, &a, &p, true).await?;
    let id = model_id(&p);
    let mut conn = gate.hub.pool.acquire().await?;
    agents::ensure_active(&mut conn, &who, &id).await?;
    sqlx::query("UPDATE tokens SET revoked_at = $3 WHERE principal_id = $1 AND agent_id = $2 AND revoked_at IS NULL")
        .bind(&who)
        .bind(&id)
        .bind(gate.hub.now())
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM mcp_sessions WHERE agent_id = $1 AND member_id = $2")
        .bind(&id)
        .bind(&who)
        .execute(&mut *conn)
        .await
        .ok();
    let (token_id, raw) =
        access::issue_token_with(&gate.hub, &who, &format!("model {id}"), &a.principal, TokenScope::Agent, Some(&id))
            .await?;
    gate.forget().await;
    let connections = access::connections(&gate.hub, &who, &raw).await?;
    Ok(Json(json!({ "token_id": token_id, "token": raw, "connections": connections["connections"] })))
}

async fn settings(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(p): Params) -> ApiResult {
    let who = subject(&gate, &a, &p, false).await?;
    let mut conn = gate.hub.pool.acquire().await?;
    Ok(Json(json!({ "settings": agents::settings(&mut conn, &who).await? })))
}

async fn put_settings(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(p): Params,
    Json(b): Json<SettingsPatch>,
) -> ApiResult {
    let who = subject(&gate, &a, &p, true).await?;
    Ok(Json(json!({ "settings": agents::set_settings(&gate.hub, &who, &b).await? })))
}

#[derive(Deserialize)]
struct NewToken {
    #[serde(default)]
    label: String,
}

/// A human-only token for yourself: signs in to the web UI and approves secret updates, never
/// opens MCP. Needs a human credential already (or a hub admin), so a model cannot mint one.
async fn human_token(State(gate): State<Arc<Gate>>, Auth(a): Auth, Json(b): Json<NewToken>) -> ApiResult {
    if !(a.scope == TokenScope::Human || a.is_admin) {
        return Err(forbidden(
            "only a human token (or a hub admin) can issue human tokens; ask a hub admin for your first one",
        ));
    }
    let label = if b.label.trim().is_empty() { "personal (web)".to_string() } else { b.label.trim().to_string() };
    let (token_id, raw) =
        access::issue_token_with(&gate.hub, &a.principal, &label, &a.principal, TokenScope::Human, None).await?;
    Ok(Json(json!({ "token_id": token_id, "token": raw, "scope": "human" })))
}

async fn autotake_get(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(p): Params) -> ApiResult {
    let who = subject(&gate, &a, &p, false).await?;
    Ok(Json(crate::autotake::view(&gate.hub, &who).await?))
}

async fn autotake_put(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(p): Params,
    Json(b): Json<crate::autotake::RuleInput>,
) -> ApiResult {
    let who = subject(&gate, &a, &p, true).await?;
    crate::autotake::save(&gate.hub, &who, b).await?;
    Ok(Json(crate::autotake::view(&gate.hub, &who).await?))
}

/// Where the account's models connect (one MCP address per namespace), without a token.
async fn my_connections(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(p): Params) -> ApiResult {
    let who = subject(&gate, &a, &p, true).await?;
    Ok(Json(access::connections(&gate.hub, &who, "<token>").await?))
}
