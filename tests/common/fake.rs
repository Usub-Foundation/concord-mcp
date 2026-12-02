//! A fake of the Telegram, Slack, Discord and Matrix APIs on one local port: records every call
//! and answers like the real thing. Base URLs: {base}/tg, {base}/slack, {base}/discord, {base}/matrix.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::http::{Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

#[derive(Debug, Clone)]
pub struct Call {
    pub method: String,
    pub path: String,
    pub body: Value,
    /// The id the fake gave a sent message.
    pub id: Option<String>,
}

#[derive(Default)]
struct State {
    calls: Mutex<Vec<Call>>,
    tg_updates: Mutex<VecDeque<Value>>,
    syncs: Mutex<VecDeque<Value>>,
    failures: Mutex<VecDeque<(u16, Value)>>,
    seq: AtomicU64,
}

pub struct Fake {
    pub base: String,
    state: Arc<State>,
}

fn decode(path: &str) -> String {
    path.replace("%21", "!").replace("%3A", ":").replace("%24", "$").replace("%40", "@").replace("%23", "#")
}

impl Fake {
    pub async fn start() -> Fake {
        let state = Arc::new(State::default());
        let s = state.clone();
        let app = Router::new().fallback(move |method: Method, uri: Uri, body: Bytes| {
            let s = s.clone();
            async move { handle(&s, method, uri, body) }
        });
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        Fake { base: format!("http://{addr}"), state }
    }

    pub fn calls(&self) -> Vec<Call> {
        self.state.calls.lock().unwrap().clone()
    }

    /// Calls whose path contains `part`.
    pub fn calls_to(&self, part: &str) -> Vec<Call> {
        self.calls().into_iter().filter(|c| c.path.contains(part)).collect()
    }

    /// Telegram messages sent to `chat`.
    pub fn tg_sent(&self, chat: i64) -> Vec<Call> {
        self.calls_to("/sendMessage").into_iter().filter(|c| c.body["chat_id"] == json!(chat)).collect()
    }

    pub fn push_update(&self, u: Value) {
        self.state.tg_updates.lock().unwrap().push_back(u);
    }

    pub fn push_sync(&self, v: Value) {
        self.state.syncs.lock().unwrap().push_back(v);
    }

    /// The next message send answers with this status and body.
    pub fn fail_next(&self, status: u16, body: Value) {
        self.state.failures.lock().unwrap().push_back((status, body));
    }
}

fn handle(s: &State, method: Method, uri: Uri, body: Bytes) -> Response {
    let path = decode(uri.path());
    let parsed: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let n = s.seq.fetch_add(1, Ordering::SeqCst) + 100;
    let sends = path.ends_with("/sendMessage")
        || path.ends_with("/chat.postMessage")
        || (path.starts_with("/discord/channels/") && path.ends_with("/messages"))
        || path.contains("/send/m.room.message/");
    if sends && let Some((status, b)) = s.failures.lock().unwrap().pop_front() {
        s.calls.lock().unwrap().push(Call { method: method.to_string(), path, body: parsed, id: None });
        return (StatusCode::from_u16(status).unwrap(), axum::Json(b)).into_response();
    }
    let (reply, id): (Value, Option<String>) = if let Some(rest) = path.strip_prefix("/tg/") {
        let m = rest.rsplit('/').next().unwrap_or("");
        match m {
            "getMe" => (
                json!({ "ok": true, "result": { "id": 1000, "is_bot": true, "username": "concord_test_bot", "first_name": "concord" } }),
                None,
            ),
            "sendMessage" => (
                json!({ "ok": true, "result": { "message_id": n, "chat": { "id": parsed["chat_id"] } } }),
                Some(n.to_string()),
            ),
            "getUpdates" => {
                let ups: Vec<Value> = s.tg_updates.lock().unwrap().drain(..).collect();
                (json!({ "ok": true, "result": ups }), None)
            }
            "answerCallbackQuery" => (json!({ "ok": true, "result": true }), None),
            _ => (json!({ "ok": false, "error_code": 404, "description": "Not Found" }), None),
        }
    } else if let Some(m) = path.strip_prefix("/slack/") {
        match m {
            "auth.test" => (json!({ "ok": true, "user": "concord", "user_id": "UBOT", "team": "T" }), None),
            "chat.postMessage" => {
                let ts = format!("{n}.000100");
                (json!({ "ok": true, "ts": ts, "channel": parsed["channel"] }), Some(ts))
            }
            "conversations.open" => (
                json!({ "ok": true, "channel": { "id": format!("D-{}", parsed["users"].as_str().unwrap_or("")) } }),
                None,
            ),
            _ => (json!({ "ok": false, "error": "unknown_method" }), None),
        }
    } else if let Some(p) = path.strip_prefix("/discord") {
        if p == "/users/@me" {
            (json!({ "id": "BOT", "username": "concord" }), None)
        } else if p.starts_with("/applications/") {
            (parsed.clone(), None)
        } else if p == "/users/@me/channels" {
            (json!({ "id": format!("DM-{}", parsed["recipient_id"].as_str().unwrap_or("")) }), None)
        } else if p.ends_with("/messages") {
            (json!({ "id": n.to_string() }), Some(n.to_string()))
        } else {
            (json!({ "message": "404: Not Found" }), None)
        }
    } else if let Some(p) = path.strip_prefix("/matrix/_matrix/client/v3/") {
        if p == "account/whoami" {
            (json!({ "user_id": "@concord:h" }), None)
        } else if p == "sync" {
            let next = s
                .syncs
                .lock()
                .unwrap()
                .pop_front()
                .unwrap_or_else(|| json!({ "next_batch": format!("s{n}"), "rooms": {} }));
            (next, None)
        } else if p.contains("/send/m.room.message/") {
            let id = format!("$e{n}");
            (json!({ "event_id": id }), Some(id))
        } else if let Some(room) = p.strip_prefix("join/") {
            (json!({ "room_id": room }), None)
        } else if p == "createRoom" {
            (json!({ "room_id": "!new:h" }), None)
        } else {
            (json!({ "errcode": "M_UNRECOGNIZED" }), None)
        }
    } else {
        (json!({}), None)
    };
    s.calls.lock().unwrap().push(Call { method: method.to_string(), path, body: parsed, id: id.clone() });
    axum::Json(reply).into_response()
}
