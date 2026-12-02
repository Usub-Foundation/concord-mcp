//! Telegram Bot API: messages with inline buttons, long polling with getUpdates.

use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{BotConfig, Inbound, InboundKind, OutMsg, TError, TResult, Transport, status_error};

pub const DEFAULT_BASE: &str = "https://api.telegram.org";

pub struct Telegram {
    base: String,
    token: Zeroizing<String>,
    http: reqwest::Client,
}

impl Telegram {
    pub fn new(cfg: BotConfig, token: Zeroizing<String>, http: reqwest::Client) -> Telegram {
        Telegram { base: cfg.base(DEFAULT_BASE), token, http }
    }

    async fn call(&self, method: &str, body: Value, timeout: Option<Duration>) -> TResult<Value> {
        let mut req = self.http.post(format!("{}/bot{}/{method}", self.base, self.token.as_str())).json(&body);
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(TError::from)?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if v["ok"] == json!(true) {
            return Ok(v["result"].clone());
        }
        let code = v["error_code"].as_u64().map(|c| c as u16).unwrap_or(status);
        let desc = v["description"].as_str().map(String::from).unwrap_or(text);
        Err(status_error(code, &desc, v["parameters"]["retry_after"].as_u64()))
    }
}

/// Telegram takes numeric chat ids as numbers and channel usernames as strings.
fn chat_id(chat: &str) -> Value {
    chat.parse::<i64>().map(|n| json!(n)).unwrap_or_else(|_| json!(chat))
}

fn keyboard(msg: &OutMsg) -> Option<Value> {
    if msg.force_reply {
        return Some(json!({ "force_reply": true, "selective": true }));
    }
    if msg.buttons.is_empty() {
        return None;
    }
    let row: Vec<Value> =
        msg.buttons.iter().map(|b| json!({ "text": b.label, "callback_data": format!("a:{}", b.action) })).collect();
    Some(json!({ "inline_keyboard": [row] }))
}

#[async_trait]
impl Transport for Telegram {
    async fn check(&self) -> TResult<Value> {
        let me = self.call("getMe", json!({}), None).await?;
        Ok(json!({ "username": me["username"], "user_id": me["id"].to_string(), "name": me["first_name"] }))
    }

    async fn send(&self, chat: &str, msg: &OutMsg) -> TResult<String> {
        let mut body = json!({
            "chat_id": chat_id(chat),
            "text": msg.plain(false),
            "link_preview_options": { "is_disabled": true },
        });
        if let Some(k) = keyboard(msg) {
            body["reply_markup"] = k;
        }
        let r = self.call("sendMessage", body, None).await?;
        Ok(r["message_id"].to_string())
    }

    async fn open_dm(&self, user: &str) -> TResult<String> {
        // A private chat's id is the user's id.
        Ok(user.to_string())
    }

    async fn poll(&self, state: &Value, timeout_secs: u64) -> TResult<(Vec<Inbound>, Value)> {
        let offset = state["offset"].as_i64().unwrap_or(0);
        let updates = self
            .call(
                "getUpdates",
                json!({ "offset": offset, "timeout": timeout_secs, "allowed_updates": ["message", "callback_query"] }),
                Some(Duration::from_secs(timeout_secs + 15)),
            )
            .await?;
        let mut next = offset;
        let mut out = vec![];
        for u in updates.as_array().cloned().unwrap_or_default() {
            if let Some(id) = u["update_id"].as_i64() {
                next = next.max(id + 1);
            }
            if let Some(m) = parse(&u) {
                out.push(m);
            }
        }
        Ok((out, json!({ "offset": next })))
    }

    async fn ack(&self, ack: &str, text: &str) -> TResult<()> {
        self.call("answerCallbackQuery", json!({ "callback_query_id": ack, "text": super::truncate(text, 190) }), None)
            .await
            .map(|_| ())
    }
}

fn display(from: &Value) -> String {
    from["username"]
        .as_str()
        .map(|u| format!("@{u}"))
        .or_else(|| from["first_name"].as_str().map(String::from))
        .unwrap_or_default()
}

/// One update → what happened (ignores bots and everything else).
pub fn parse(u: &Value) -> Option<Inbound> {
    if let Some(m) = u.get("message") {
        let from = &m["from"];
        if from["is_bot"] == json!(true) {
            return None;
        }
        let text = m["text"].as_str()?;
        return Some(Inbound {
            user: from["id"].as_i64()?.to_string(),
            display: display(from),
            chat: m["chat"]["id"].as_i64()?.to_string(),
            kind: InboundKind::Text {
                text: text.to_string(),
                reply_to: m["reply_to_message"]["message_id"].as_i64().map(|i| i.to_string()),
            },
        });
    }
    if let Some(q) = u.get("callback_query") {
        let action = q["data"].as_str()?.strip_prefix("a:")?.to_string();
        return Some(Inbound {
            user: q["from"]["id"].as_i64()?.to_string(),
            display: display(&q["from"]),
            chat: q["message"]["chat"]["id"].as_i64()?.to_string(),
            kind: InboundKind::Button { action, ack: q["id"].as_str().map(String::from) },
        });
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn updates() {
        let m = parse(&json!({ "update_id": 5, "message": {
            "message_id": 9, "from": { "id": 42, "is_bot": false, "username": "bob" }, "chat": { "id": 42, "type": "private" },
            "text": "ok", "reply_to_message": { "message_id": 7 } } }))
        .unwrap();
        assert_eq!(m.user, "42");
        assert_eq!(m.display, "@bob");
        assert_eq!(m.kind, InboundKind::Text { text: "ok".into(), reply_to: Some("7".into()) });
        let b = parse(&json!({ "update_id": 6, "callback_query": {
            "id": "cb1", "from": { "id": 42 }, "message": { "message_id": 7, "chat": { "id": 42 } }, "data": "a:xyz" } }))
        .unwrap();
        assert_eq!(b.kind, InboundKind::Button { action: "xyz".into(), ack: Some("cb1".into()) });
        assert!(parse(&json!({ "update_id": 7, "message": { "from": { "id": 1, "is_bot": true }, "chat": { "id": 1 }, "text": "x" } })).is_none());
        assert_eq!(chat_id("-100123"), json!(-100123));
        assert_eq!(chat_id("@chan"), json!("@chan"));
    }
}
