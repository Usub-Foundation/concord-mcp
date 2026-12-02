//! Messenger bots (hub admins for hub-wide bots, namespace admins for their own), namespace
//! channels, each person's linked accounts and notification settings, and the Slack and Discord
//! webhooks (public, verified by signature).

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, patch, post, put};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ApiError, ApiResult, Auth, forbidden, need_admin, need_read};
use crate::access::{self, Actor};
use crate::http::Gate;
use crate::messengers::{
    self, BotRow, CHANNEL_EVENTS, Kind, NewBot, NewChannel, PERSONAL_EVENTS, PatchBot, PatchChannel, SetPrefs, discord,
    inbound, slack,
};
use crate::model::TokenScope;

pub fn router() -> Router<Arc<Gate>> {
    Router::new()
        .route("/api/v1/messenger-bots", get(hub_bots).post(add_hub_bot))
        .route("/api/v1/messenger-bots/{id}", patch(patch_bot).delete(remove_bot))
        .route("/api/v1/messenger-bots/{id}/test", post(test_bot))
        .route("/api/v1/namespaces/{ns}/messengers", get(ns_view))
        .route("/api/v1/namespaces/{ns}/messenger-bots", post(add_ns_bot))
        .route("/api/v1/namespaces/{ns}/messenger-channels", post(add_channel))
        .route("/api/v1/namespaces/{ns}/messenger-channels/{id}", patch(patch_channel).delete(remove_channel))
        .route("/api/v1/me/messengers", get(mine))
        .route("/api/v1/me/messengers/code", post(code))
        .route("/api/v1/me/messengers/links/{id}", delete(unlink))
        .route("/api/v1/me/messengers/links/{id}/test", post(test_link))
        .route("/api/v1/me/notifications", put(set_prefs))
        .route("/hooks/slack/{bot}", post(slack_hook))
        .route("/hooks/discord/{bot}", post(discord_hook))
}

fn personal(a: &Actor) -> Result<(), ApiError> {
    if a.scope.ui() { Ok(()) } else { Err(forbidden("a model's token cannot change your messenger settings")) }
}

fn hub_admin(a: &Actor) -> Result<(), ApiError> {
    if a.is_admin { Ok(()) } else { Err(forbidden("only hub admins manage hub-wide bots")) }
}

/// May `a` manage this bot (hub admins: hub bots; namespace admins: their namespace's)?
async fn manage_bot(gate: &Gate, a: &Actor, id: &str) -> Result<BotRow, ApiError> {
    let bot = messengers::load_bot(&gate.hub.pool, id).await?;
    match &bot.namespace_id {
        None => hub_admin(a)?,
        Some(ns) => need_admin(a, ns)?,
    }
    Ok(bot)
}

fn kinds() -> Value {
    json!([
        { "kind": "telegram", "secret": ["token"], "config": [], "incoming": "polling" },
        { "kind": "slack", "secret": ["bot_token", "signing_secret"], "config": [], "incoming": "webhook" },
        { "kind": "discord", "secret": ["bot_token"], "config": ["application_id", "public_key"], "incoming": "webhook" },
        { "kind": "matrix", "secret": ["access_token"], "config": ["api_base"], "incoming": "polling" },
    ])
}

async fn hub_bots(State(gate): State<Arc<Gate>>, Auth(a): Auth) -> ApiResult {
    hub_admin(&a)?;
    let bots = messengers::bots(&gate.hub.pool, None).await?;
    Ok(Json(json!({ "bots": bots.iter().map(|b| b.view()).collect::<Vec<_>>(), "kinds": kinds() })))
}

async fn add_hub_bot(State(gate): State<Arc<Gate>>, Auth(a): Auth, Json(b): Json<NewBot>) -> ApiResult {
    hub_admin(&a)?;
    Ok(Json(json!({ "bot": messengers::create_bot(&gate.hub, None, &a.principal, b).await? })))
}

async fn add_ns_bot(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(ns): Path<String>,
    Json(b): Json<NewBot>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    Ok(Json(json!({ "bot": messengers::create_bot(&gate.hub, Some(&ns), &a.principal, b).await? })))
}

async fn patch_bot(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(id): Path<String>,
    Json(b): Json<PatchBot>,
) -> ApiResult {
    manage_bot(&gate, &a, &id).await?;
    Ok(Json(json!({ "bot": messengers::update_bot(&gate.hub, &id, b).await? })))
}

async fn remove_bot(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(id): Path<String>) -> ApiResult {
    manage_bot(&gate, &a, &id).await?;
    messengers::delete_bot(&gate.hub, &id).await?;
    Ok(Json(json!({ "removed": id })))
}

async fn test_bot(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(id): Path<String>) -> ApiResult {
    manage_bot(&gate, &a, &id).await?;
    Ok(Json(messengers::test_bot(&gate.hub, &id).await?))
}

async fn ns_view(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(ns): Path<String>) -> ApiResult {
    need_read(&a, &ns)?;
    let admin = a.can_admin(&ns);
    let bots = messengers::bots(&gate.hub.pool, Some(&ns)).await?;
    let mut v = json!({
        "bots": bots.iter().map(|b| if admin { b.view() } else { b.public_view() }).collect::<Vec<_>>(),
        "can_manage": admin,
        "kinds": kinds(),
        "channel_events": CHANNEL_EVENTS.iter().map(|(k, d)| json!({ "id": k, "label": d })).collect::<Vec<_>>(),
    });
    if admin {
        v["channels"] = json!(messengers::channels(&gate.hub.pool, &ns).await?);
        // Hub-wide bots can post into channels too.
        let hub = messengers::bots(&gate.hub.pool, None).await?;
        v["hub_bots"] = json!(hub.iter().filter(|b| b.enabled).map(|b| b.public_view()).collect::<Vec<_>>());
    }
    Ok(Json(v))
}

async fn add_channel(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(ns): Path<String>,
    Json(b): Json<NewChannel>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    Ok(Json(messengers::add_channel(&gate.hub, &ns, &a.principal, b).await?))
}

async fn patch_channel(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
    Json(b): Json<PatchChannel>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    messengers::update_channel(&gate.hub, &ns, &id, b).await?;
    Ok(Json(json!({ "updated": id })))
}

async fn remove_channel(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path((ns, id)): Path<(String, String)>,
) -> ApiResult {
    need_admin(&a, &ns)?;
    messengers::delete_channel(&gate.hub, &ns, &id).await?;
    Ok(Json(json!({ "removed": id })))
}

async fn my_namespaces(gate: &Gate, a: &Actor) -> Result<Vec<(String, String)>, ApiError> {
    Ok(access::namespaces_of(&gate.hub.pool, a).await?.into_iter().map(|n| (n.id, n.name)).collect())
}

async fn mine(State(gate): State<Arc<Gate>>, Auth(a): Auth) -> ApiResult {
    let namespaces = my_namespaces(&gate, &a).await?;
    let ids: Vec<String> = namespaces.iter().map(|n| n.0.clone()).collect();
    let bots = messengers::bots_for(&gate.hub.pool, &ids).await?;
    let prefs = messengers::prefs_of(&gate.hub.pool, &a.principal).await?;
    let overrides: Vec<Value> = prefs
        .iter()
        .filter(|(ns, _)| ns != "*")
        .map(|(ns, p)| json!({ "namespace": ns, "events": p.events, "allow_replies": p.allow_replies, "muted": p.muted }))
        .collect();
    Ok(Json(json!({
        "bots": bots.iter().map(|b| b.public_view()).collect::<Vec<_>>(),
        "links": messengers::links_of(&gate.hub.pool, &a.principal).await?,
        "default": messengers::effective(&prefs, "*"),
        "namespaces": overrides,
        "your_namespaces": namespaces.iter().map(|(id, name)| json!({ "id": id, "name": name })).collect::<Vec<_>>(),
        "events": PERSONAL_EVENTS.iter().map(|(k, d)| json!({ "id": k, "label": d })).collect::<Vec<_>>(),
        "can_manage": a.scope.ui(),
        "human_token": a.scope == TokenScope::Human,
    })))
}

#[derive(Deserialize)]
struct CodeBody {
    bot_id: String,
}

async fn code(State(gate): State<Arc<Gate>>, Auth(a): Auth, Json(b): Json<CodeBody>) -> ApiResult {
    personal(&a)?;
    let ids: Vec<String> = my_namespaces(&gate, &a).await?.into_iter().map(|n| n.0).collect();
    let human = a.scope == TokenScope::Human;
    Ok(Json(messengers::link_code(&gate.hub, &a.principal, &b.bot_id, &ids, human).await?))
}

async fn unlink(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(id): Path<String>) -> ApiResult {
    personal(&a)?;
    messengers::unlink(&gate.hub.pool, &a.principal, &id).await?;
    Ok(Json(json!({ "removed": id })))
}

async fn test_link(State(gate): State<Arc<Gate>>, Auth(a): Auth, Path(id): Path<String>) -> ApiResult {
    personal(&a)?;
    Ok(Json(messengers::test_link(&gate.hub, &a.principal, &id).await?))
}

async fn set_prefs(State(gate): State<Arc<Gate>>, Auth(a): Auth, Json(b): Json<SetPrefs>) -> ApiResult {
    personal(&a)?;
    if b.namespace != "*" {
        need_read(&a, &b.namespace)?;
    }
    Ok(Json(messengers::set_prefs(&gate.hub, &a.principal, b).await?))
}

// ---------- webhooks ----------

fn header<'a>(h: &'a HeaderMap, name: &str) -> &'a str {
    h.get(name).and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn unix_now() -> i64 {
    time::OffsetDateTime::now_utc().unix_timestamp()
}

async fn webhook_bot(gate: &Gate, id: &str, kind: Kind) -> Option<BotRow> {
    messengers::load_bot(&gate.hub.pool, id).await.ok().filter(|b| b.enabled && b.kind() == kind)
}

async fn slack_hook(
    State(gate): State<Arc<Gate>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(bot) = webhook_bot(&gate, &id, Kind::Slack).await else { return StatusCode::NOT_FOUND.into_response() };
    let Ok(cred) = bot.credentials(&gate.hub) else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    let secret = cred.get("signing_secret");
    let ts = header(&headers, "x-slack-request-timestamp");
    if !slack::verify(secret, ts, &body, header(&headers, "x-slack-signature"), unix_now()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    // Slack retries when we were slow; the first delivery is being handled.
    if headers.contains_key("x-slack-retry-num") {
        return StatusCode::OK.into_response();
    }
    let form_payload = form_urlencoded::parse(&body).find(|(k, _)| k == "payload").map(|(_, v)| v.into_owned());
    let (inbound, challenge) = match form_payload {
        Some(p) => (serde_json::from_str::<Value>(&p).ok().as_ref().and_then(slack::parse_interaction), None),
        None => {
            let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            if v["type"] == "url_verification" {
                (None, v["challenge"].as_str().map(String::from))
            } else {
                (slack::parse_event(&v), None)
            }
        }
    };
    if let Some(c) = challenge {
        return Json(json!({ "challenge": c })).into_response();
    }
    if let Some(m) = inbound {
        match bot.transport(&gate.hub) {
            Ok(t) => inbound::process(&gate.hub, &bot, t.as_ref(), m).await,
            Err(e) => tracing::warn!(bot = %bot.id, error = %e, "slack webhook"),
        }
    }
    StatusCode::OK.into_response()
}

async fn discord_hook(
    State(gate): State<Arc<Gate>>,
    Path(id): Path<String>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let Some(bot) = webhook_bot(&gate, &id, Kind::Discord).await else { return StatusCode::NOT_FOUND.into_response() };
    let key = bot.config().public_key.unwrap_or_default();
    let ts = header(&headers, "x-signature-timestamp");
    let fresh = ts.parse::<i64>().is_ok_and(|t| (unix_now() - t).abs() <= slack::MAX_SKEW_SECS);
    if !fresh || !discord::verify(&key, header(&headers, "x-signature-ed25519"), ts, &body) {
        return (StatusCode::UNAUTHORIZED, "invalid request signature").into_response();
    }
    let v: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let Ok(t) = bot.transport(&gate.hub) else { return StatusCode::INTERNAL_SERVER_ERROR.into_response() };
    let reply = match discord::parse(&v) {
        discord::Interaction::Ping => json!({ "type": 1 }),
        discord::Interaction::Link { user, display, chat, code } => {
            let m = messengers::Inbound {
                user,
                display,
                chat,
                kind: messengers::InboundKind::Text { text: format!("link {code}"), reply_to: None },
            };
            let r = inbound::handle(&gate.hub, &bot, t.as_ref(), &m).await;
            discord::say(r.text.as_deref().unwrap_or("OK"))
        }
        discord::Interaction::Inbound(m) => {
            let r = inbound::handle(&gate.hub, &bot, t.as_ref(), &m).await;
            match r.ask_note {
                Some(action) => discord::ask_note(&action, r.text.as_deref().unwrap_or("Reason")),
                None => discord::say(r.text.as_deref().unwrap_or("OK")),
            }
        }
        discord::Interaction::Other => discord::say("This bot answers concord notifications only."),
    };
    Json(reply).into_response()
}
