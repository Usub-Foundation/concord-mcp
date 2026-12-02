//! Cache settings and the agent cache in the web UI.

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiResult, Auth, forbidden, need_admin, need_read, reader};
use crate::cache::{self, CacheSettings, Scope};
use crate::http::Gate;

pub fn router() -> Router<Arc<Gate>> {
    Router::new()
        .route("/api/v1/settings/cache", get(hub_defaults).put(put_hub_defaults))
        .route("/api/v1/namespaces/{ns}/cache", get(overview))
        .route("/api/v1/namespaces/{ns}/cache/settings", put(put_settings))
        .route("/api/v1/namespaces/{ns}/cache/{scope}/entry", get(get_entry).delete(delete_entry))
        .route("/api/v1/namespaces/{ns}/cache/{scope}/clear", post(clear))
}

async fn hub_defaults(State(gate): State<Arc<Gate>>, Auth(_): Auth) -> ApiResult {
    Ok(Json(json!({
        "defaults": cache::hub_defaults(&gate.hub).await?,
        "builtin": CacheSettings::default(),
        "backend": gate.hub.cache.backend(),
    })))
}

async fn put_hub_defaults(State(gate): State<Arc<Gate>>, Auth(a): Auth, Json(b): Json<CacheSettings>) -> ApiResult {
    if !a.is_admin {
        return Err(forbidden("only hub admins change the hub's cache defaults"));
    }
    let s = cache::set_hub_defaults(&gate.hub, &a.principal, b).await?;
    Ok(Json(json!({ "defaults": s })))
}

async fn overview(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(ns): Path<String>) -> ApiResult {
    need_read(&a, &ns)?;
    let caller = reader(&a, &ns)?;
    let settings = cache::namespace_view(&gate.hub, &ns).await?;
    let enabled = settings["effective"]["enabled"].as_bool().unwrap_or(false);
    let workspace =
        cache::list(&gate.hub, &ns, &caller.member, Scope::Workspace, None, 300).await.unwrap_or_else(|_| json!({}));
    let private =
        cache::list(&gate.hub, &ns, &caller.member, Scope::Private, None, 300).await.unwrap_or_else(|_| json!({}));
    Ok(Json(json!({
        "settings": settings,
        "enabled": enabled,
        "stats": cache::stats(&gate.hub, &ns).await?,
        "workspace": workspace,
        "private": private,
        "can_manage": a.can_admin(&ns),
        "can_write": caller.role.can_write(),
    })))
}

async fn put_settings(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(ns): Path<String>,
    Json(b): Json<Value>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    Ok(Json(cache::set_namespace_overrides(&gate.hub, &ns, &a.principal, b).await?))
}

fn scope_of(s: &str) -> Result<Scope, super::ApiError> {
    match s {
        "workspace" => Ok(Scope::Workspace),
        "private" => Ok(Scope::Private),
        _ => Err(super::ApiError(crate::error::HubError::invalid("scope is workspace or private"))),
    }
}

#[derive(Deserialize)]
struct KeyQuery {
    key: String,
}

async fn get_entry(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, scope)): Path<(String, String)>,
    Query(q): Query<KeyQuery>,
) -> ApiResult {
    need_read(&a, &ns)?;
    let caller = reader(&a, &ns)?;
    Ok(Json(cache::get(&gate.hub, &ns, &caller.member, scope_of(&scope)?, &q.key).await?))
}

async fn delete_entry(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, scope)): Path<(String, String)>,
    Query(q): Query<KeyQuery>,
) -> ApiResult {
    need_read(&a, &ns)?;
    let caller = reader(&a, &ns)?;
    let scope = scope_of(&scope)?;
    if scope == Scope::Workspace && !caller.role.can_write() {
        return Err(forbidden("you are a viewer in this namespace (read-only)"));
    }
    Ok(Json(cache::delete(&gate.hub, &ns, &caller.member, scope, &q.key).await?))
}

async fn clear(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path((ns, scope)): Path<(String, String)>) -> ApiResult {
    need_read(&a, &ns)?;
    let caller = reader(&a, &ns)?;
    let scope = scope_of(&scope)?;
    if scope == Scope::Workspace && !a.can_admin(&ns) {
        return Err(forbidden("only admins of this namespace clear the shared cache"));
    }
    Ok(Json(cache::clear(&gate.hub, &ns, &caller.member, scope).await?))
}
