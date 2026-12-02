//! Vault connections, secret scopes and the audit log (namespace admins), and deciding on
//! secret change requests (the requester's own human, from a human channel only).

use std::sync::Arc;

use axum::extract::{Path, Query, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;

use super::{ApiError, ApiResult, Auth, forbidden, need_admin, need_read, reader};
use crate::access::Actor;
use crate::http::Gate;
use crate::model::{Caller, TokenScope};
use crate::secrets::{self, Channel, NewScope, NewVault, PatchVault};

pub fn router() -> Router<Arc<Gate>> {
    Router::new()
        .route("/api/v1/namespaces/{ns}/secrets", get(overview))
        .route("/api/v1/namespaces/{ns}/vaults", post(add_vault))
        .route("/api/v1/namespaces/{ns}/vaults/{id}", axum::routing::patch(patch_vault).delete(remove_vault))
        .route("/api/v1/namespaces/{ns}/vaults/{id}/test", post(test_vault))
        .route("/api/v1/namespaces/{ns}/secret-scopes", post(add_scope))
        .route("/api/v1/namespaces/{ns}/secret-scopes/{id}", delete(remove_scope))
        .route("/api/v1/namespaces/{ns}/secret-audit", get(audit))
        .route("/api/v1/namespaces/{ns}/secret-requests", get(requests))
        .route("/api/v1/namespaces/{ns}/secret-requests/{id}/approve", post(approve))
        .route("/api/v1/namespaces/{ns}/secret-requests/{id}/reject", post(reject))
}

/// What the person sees on the Secrets tab: requests (their own; all for admins), for admins
/// the vaults and scopes, for everyone else the paths open to them and whether a vault is set up.
async fn overview(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(ns): Path<String>) -> ApiResult {
    need_read(&a, &ns)?;
    let caller = reader(&a, &ns)?;
    let admin = a.can_admin(&ns);
    let mut v = if admin {
        secrets::admin_view(&gate.hub, &ns).await?
    } else {
        let c = Caller { namespace: ns.clone(), member: caller.member.clone(), role: caller.role, agent: None };
        let open = secrets::list(&gate.hub, &c, None, None).await?;
        let connected = secrets::vaults(&gate.hub.pool, &ns).await?.iter().any(|v| v.enabled);
        json!({ "open_to_you": open["scopes"], "vault_connected": connected })
    };
    let requests = secrets::status(&gate.hub, &ns, &caller.member, None, admin).await?;
    v["requests"] = requests["requests"].clone();
    v["can_manage"] = json!(admin);
    v["can_decide"] = json!(can_decide(&a));
    v["you"] = json!(caller.member);
    Ok(Json(v))
}

async fn add_vault(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(ns): Path<String>,
    Json(b): Json<NewVault>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    Ok(Json(json!({ "vault": secrets::create_vault(&gate.hub, &ns, &a.principal, b).await? })))
}

async fn patch_vault(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
    Json(b): Json<PatchVault>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    Ok(Json(json!({ "vault": secrets::update_vault(&gate.hub, &ns, &id, &a.principal, b).await? })))
}

async fn remove_vault(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    secrets::delete_vault(&gate.hub, &ns, &id, &a.principal).await?;
    Ok(Json(json!({ "removed": id })))
}

async fn test_vault(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path((ns, id)): Path<(String, String)>) -> ApiResult {
    need_admin(&a, &ns)?;
    Ok(Json(secrets::test_vault(&gate.hub, &ns, &id).await?))
}

async fn add_scope(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(ns): Path<String>,
    Json(b): Json<NewScope>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    Ok(Json(secrets::add_scope(&gate.hub, &ns, &a.principal, b).await?))
}

async fn remove_scope(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    secrets::delete_scope(&gate.hub, &ns, &id, &a.principal).await?;
    Ok(Json(json!({ "removed": id })))
}

#[derive(Deserialize, Default)]
struct Limit {
    #[serde(default)]
    limit: Option<i64>,
}

async fn audit(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(ns): Path<String>,
    Query(q): Query<Limit>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    Ok(Json(secrets::audit_log(&gate.hub.pool, &ns, q.limit.unwrap_or(100)).await?))
}

async fn requests(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(ns): Path<String>) -> ApiResult {
    need_read(&a, &ns)?;
    let caller = reader(&a, &ns)?;
    Ok(Json(secrets::status(&gate.hub, &ns, &caller.member, None, a.can_admin(&ns)).await?))
}

/// Only a human credential decides: a human token (web session or direct). Tokens that also
/// open MCP could be in a model's hands.
fn can_decide(a: &Actor) -> bool {
    a.scope == TokenScope::Human
}

fn need_human(a: &Actor) -> Result<(), ApiError> {
    if can_decide(a) {
        Ok(())
    } else {
        Err(forbidden(
            "secret changes are approved only with your personal human token (it cannot open MCP, so no model holds it). \
             Sign in with it, or ask a hub admin to issue one (People and tokens → human token)",
        ))
    }
}

#[derive(Deserialize, Default)]
struct DecisionBody {
    #[serde(default)]
    note: String,
}

async fn approve(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
    body: Option<Json<DecisionBody>>,
) -> ApiResult {
    need_read(&a, &ns)?;
    need_human(&a)?;
    let note = body.map(|b| b.0.note).unwrap_or_default();
    Ok(Json(secrets::decide(&gate.hub, &ns, &id, &a.principal, true, Channel::Web, &note).await?))
}

async fn reject(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
    body: Option<Json<DecisionBody>>,
) -> ApiResult {
    need_read(&a, &ns)?;
    // Rejecting is always safe: any credential of the person may do it.
    if !a.scope.ui() {
        return Err(forbidden("a model's token cannot decide on secret changes"));
    }
    let note = body.map(|b| b.0.note).unwrap_or_default();
    Ok(Json(secrets::decide(&gate.hub, &ns, &id, &a.principal, false, Channel::Web, &note).await?))
}
