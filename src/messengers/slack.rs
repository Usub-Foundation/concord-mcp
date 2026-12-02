//! Slack Web API: messages with buttons (Block Kit), DMs; incoming direct messages (Events API)
//! and button presses (interactivity) arrive at /hooks/slack/{bot}, signed with the app's
//! signing secret.

use async_trait::async_trait;
use hmac::{Hmac, Mac};
use serde_json::{Value, json};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::{BotConfig, Inbound, InboundKind, OutMsg, TError, TResult, Transport, status_error};

pub const DEFAULT_BASE: &str = "https://slack.com/api";
/// Requests older than this are replays.
pub const MAX_SKEW_SECS: i64 = 300;

pub struct Slack {
    base: String,
    token: Zeroizing<String>,
    http: reqwest::Client,
}

impl Slack {
    pub fn new(cfg: BotConfig, token: Zeroizing<String>, http: reqwest::Client) -> Slack {
        Slack { base: cfg.base(DEFAULT_BASE), token, http }
    }

    async fn call(&self, method: &str, body: Value) -> TResult<Value> {
        let resp = self
            .http
            .post(format!("{}/{method}", self.base))
            .bearer_auth(self.token.as_str())
            .json(&body)
            .send()
            .await?;
        let status = resp.status().as_u16();
        let retry = resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        let text = resp.text().await.map_err(TError::from)?;
        if status != 200 {
            return Err(status_error(status, &text, retry));
        }
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if v["ok"] == json!(true) {
            return Ok(v);
        }
        let err = v["error"].as_str().unwrap_or("unknown error").to_string();
        Err(match err.as_str() {
            "ratelimited" => TError::RateLimited(retry.unwrap_or(5)),
            "internal_error" | "fatal_error" | "service_unavailable" | "request_timeout" => TError::Temporary(err),
            _ => TError::Permanent(err),
        })
    }
}

/// Slack treats &, < and > in `text` as markup.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

pub fn blocks(msg: &OutMsg) -> Value {
    let mut blocks = vec![json!({
        "type": "section",
        "text": { "type": "plain_text", "text": super::truncate(&msg.plain(false), 2900), "emoji": false },
    })];
    if !msg.buttons.is_empty() {
        let buttons: Vec<Value> = msg
            .buttons
            .iter()
            .map(|b| {
                let mut v = json!({
                    "type": "button",
                    "text": { "type": "plain_text", "text": b.label },
                    "action_id": format!("a:{}", b.action),
                    "value": b.action,
                });
                v["style"] = json!(if b.danger { "danger" } else { "primary" });
                v
            })
            .collect();
        blocks.push(json!({ "type": "actions", "elements": buttons }));
    }
    json!(blocks)
}

#[async_trait]
impl Transport for Slack {
    async fn check(&self) -> TResult<Value> {
        let v = self.call("auth.test", json!({})).await?;
        Ok(json!({ "username": v["user"], "user_id": v["user_id"], "team": v["team"] }))
    }

    async fn send(&self, chat: &str, msg: &OutMsg) -> TResult<String> {
        let v = self
            .call(
                "chat.postMessage",
                json!({
                    "channel": chat,
                    "text": escape(&super::truncate(&msg.text, 300)),
                    "blocks": blocks(msg),
                    "unfurl_links": false,
                    "unfurl_media": false,
                }),
            )
            .await?;
        v["ts"].as_str().map(String::from).ok_or_else(|| TError::Temporary("Slack returned no message ts".into()))
    }

    async fn open_dm(&self, user: &str) -> TResult<String> {
        let v = self.call("conversations.open", json!({ "users": user })).await?;
        v["channel"]["id"].as_str().map(String::from).ok_or_else(|| TError::Permanent("Slack opened no DM".into()))
    }
}

/// Checks `X-Slack-Signature` (v0 HMAC-SHA256 over "v0:{timestamp}:{body}").
pub fn verify(signing_secret: &str, timestamp: &str, body: &[u8], signature: &str, now: i64) -> bool {
    let Ok(ts) = timestamp.trim().parse::<i64>() else { return false };
    if (now - ts).abs() > MAX_SKEW_SECS {
        return false;
    }
    let Some(sig) = signature.trim().strip_prefix("v0=").and_then(|h| hex::decode(h).ok()) else { return false };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(signing_secret.as_bytes()) else { return false };
    mac.update(format!("v0:{ts}:").as_bytes());
    mac.update(body);
    mac.verify_slice(&sig).is_ok()
}

pub fn sign(signing_secret: &str, timestamp: i64, body: &[u8]) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(signing_secret.as_bytes()).expect("any key length");
    mac.update(format!("v0:{timestamp}:").as_bytes());
    mac.update(body);
    format!("v0={}", hex::encode(mac.finalize().into_bytes()))
}

/// An Events API callback: direct messages to the app (not from bots, not edits).
pub fn parse_event(body: &Value) -> Option<Inbound> {
    let e = &body["event"];
    if body["type"] != "event_callback" || e["type"] != "message" || e["channel_type"] != "im" {
        return None;
    }
    if e.get("bot_id").is_some_and(|b| !b.is_null()) || e.get("subtype").is_some_and(|s| !s.is_null()) {
        return None;
    }
    let ts = e["ts"].as_str();
    let thread = e["thread_ts"].as_str().filter(|t| Some(*t) != ts);
    Some(Inbound {
        user: e["user"].as_str()?.to_string(),
        display: String::new(),
        chat: e["channel"].as_str()?.to_string(),
        kind: InboundKind::Text { text: e["text"].as_str()?.to_string(), reply_to: thread.map(String::from) },
    })
}

/// An interactivity payload: a pressed button.
pub fn parse_interaction(p: &Value) -> Option<Inbound> {
    if p["type"] != "block_actions" {
        return None;
    }
    let action = p["actions"][0]["action_id"].as_str()?.strip_prefix("a:")?.to_string();
    let chat = p["channel"]["id"].as_str().or_else(|| p["container"]["channel_id"].as_str())?;
    Some(Inbound {
        user: p["user"]["id"].as_str()?.to_string(),
        display: p["user"]["username"].as_str().or_else(|| p["user"]["name"].as_str()).unwrap_or("").to_string(),
        chat: chat.to_string(),
        kind: InboundKind::Button { action, ack: None },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures_and_payloads() {
        let body = br#"{"type":"event_callback"}"#;
        let sig = sign("s3cret", 1000, body);
        assert!(verify("s3cret", "1000", body, &sig, 1100));
        assert!(!verify("s3cret", "1000", body, &sig, 1000 + MAX_SKEW_SECS + 1), "replayed");
        assert!(!verify("other", "1000", body, &sig, 1000));
        assert!(!verify("s3cret", "1000", b"tampered", &sig, 1000));
        let e = parse_event(&json!({ "type": "event_callback", "event": {
            "type": "message", "channel_type": "im", "user": "U1", "channel": "D1", "text": "hi", "ts": "2.0", "thread_ts": "1.0" } }))
        .unwrap();
        assert_eq!(e.kind, InboundKind::Text { text: "hi".into(), reply_to: Some("1.0".into()) });
        assert!(parse_event(&json!({ "type": "event_callback", "event": {
            "type": "message", "channel_type": "im", "bot_id": "B1", "user": "U1", "channel": "D1", "text": "x", "ts": "1" } }))
        .is_none());
        let b = parse_interaction(&json!({ "type": "block_actions", "user": { "id": "U1", "username": "bob" },
            "channel": { "id": "D1" }, "actions": [{ "action_id": "a:xyz", "value": "xyz" }] }))
        .unwrap();
        assert_eq!(b.kind, InboundKind::Button { action: "xyz".into(), ack: None });
        assert_eq!(escape("<!channel> & co"), "&lt;!channel&gt; &amp; co");
    }
}
