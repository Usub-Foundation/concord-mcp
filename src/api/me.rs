//! A person's own things: their models (one per subscription, ordered by priority), their
//! settings and their human-only tokens.

use std::sync::Arc;

use axum::extract::{Path, State};
use axum::routing::{get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use super::{ApiResult, Auth, forbidden};
use crate::access::{self, Actor};
use crate::agents::{self, PersonSettings};
use crate::http::Gate;
use crate::model::TokenScope;

pub fn router() -> Router<Arc<Gate>> {
    Router::new()
        .route("/api/v1/me/models", get(models).post(add_model))
        .route("/api/v1/me/models/order", put(reorder))
        .route("/api/v1/me/models/{id}", patch(rename).delete(remove))
        .route("/api/v1/me/models/{id}/token", post(new_model_token))
        .route("/api/v1/me/settings", get(settings).put(put_settings))
        .route("/api/v1/me/tokens", post(human_token))
        .route("/api/v1/me/autotake", get(autotake_get).put(autotake_put))
        .route("/api/v1/model-catalog", get(catalog))
        .route("/api/v1/me/connections", get(my_connections))
}

/// Model tokens manage nothing about the person: that needs the person's own credential.
fn personal(a: &Actor) -> Result<(), super::ApiError> {
    if a.scope.ui() { Ok(()) } else { Err(forbidden("a model's token cannot manage your models or settings")) }
}

async fn models(State(gate): State<Arc<Gate>>, Auth(a): Auth) -> ApiResult {
    let mut conn = gate.hub.pool.acquire().await?;
    let mut v = agents::view(&mut conn, &a.principal, None, gate.hub.now()).await?;
    v["can_manage"] = json!(a.scope.ui());
    v["max_models"] = json!(agents::MAX_AGENTS);
    Ok(Json(v))
}

async fn catalog() -> ApiResult {
    Ok(Json(crate::catalog::view()))
}

async fn add_model(State(gate): State<Arc<Gate>>, Auth(a): Auth, Json(b): Json<agents::NewAgent>) -> ApiResult {
    personal(&a)?;
    let (row, token_id, raw) = agents::create(&gate.hub, &a.principal, b, &a.principal).await?;
    let connections = access::connections(&gate.hub, &a.principal, &raw).await?;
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

async fn reorder(State(gate): State<Arc<Gate>>, Auth(a): Auth, Json(b): Json<Order>) -> ApiResult {
    personal(&a)?;
    agents::reorder(&gate.hub, &a.principal, &b.order).await?;
    models(State(gate), Auth(a)).await
}

async fn rename(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(id): Path<String>,
    Json(b): Json<agents::AgentPatch>,
) -> ApiResult {
    personal(&a)?;
    Ok(Json(json!({ "model": agents::update(&gate.hub, &a.principal, &id, b).await? })))
}

async fn remove(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(id): Path<String>) -> ApiResult {
    personal(&a)?;
    agents::deactivate(&gate.hub, &a.principal, &id).await?;
    gate.forget().await;
    Ok(Json(json!({ "removed": id })))
}

/// Replaces a model's token (the old ones stop working).
async fn new_model_token(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(id): Path<String>) -> ApiResult {
    personal(&a)?;
    let mut conn = gate.hub.pool.acquire().await?;
    agents::ensure_active(&mut conn, &a.principal, &id).await?;
    sqlx::query("UPDATE tokens SET revoked_at = $3 WHERE principal_id = $1 AND agent_id = $2 AND revoked_at IS NULL")
        .bind(&a.principal)
        .bind(&id)
        .bind(gate.hub.now())
        .execute(&mut *conn)
        .await?;
    sqlx::query("DELETE FROM mcp_sessions WHERE agent_id = $1 AND member_id = $2")
        .bind(&id)
        .bind(&a.principal)
        .execute(&mut *conn)
        .await
        .ok();
    let (token_id, raw) = access::issue_token_with(
        &gate.hub,
        &a.principal,
        &format!("model {id}"),
        &a.principal,
        TokenScope::Agent,
        Some(&id),
    )
    .await?;
    gate.forget().await;
    let connections = access::connections(&gate.hub, &a.principal, &raw).await?;
    Ok(Json(json!({ "token_id": token_id, "token": raw, "connections": connections["connections"] })))
}

async fn settings(State(gate): State<Arc<Gate>>, Auth(a): Auth) -> ApiResult {
    let mut conn = gate.hub.pool.acquire().await?;
    Ok(Json(json!({ "settings": agents::settings(&mut conn, &a.principal).await? })))
}

async fn put_settings(State(gate): State<Arc<Gate>>, Auth(a): Auth, Json(b): Json<PersonSettings>) -> ApiResult {
    personal(&a)?;
    Ok(Json(json!({ "settings": agents::set_settings(&gate.hub, &a.principal, &b).await? })))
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

async fn autotake_get(State(gate): State<Arc<Gate>>, Auth(a): Auth) -> ApiResult {
    Ok(Json(crate::autotake::view(&gate.hub, &a.principal).await?))
}

async fn autotake_put(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Json(b): Json<crate::autotake::RuleInput>,
) -> ApiResult {
    personal(&a)?;
    crate::autotake::save(&gate.hub, &a.principal, b).await?;
    Ok(Json(crate::autotake::view(&gate.hub, &a.principal).await?))
}

/// Where the person's models connect (one MCP address per namespace), without a token.
async fn my_connections(State(gate): State<Arc<Gate>>, Auth(a): Auth) -> ApiResult {
    personal(&a)?;
    Ok(Json(access::connections(&gate.hub, &a.principal, "<token>").await?))
}
