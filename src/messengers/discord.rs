//! Discord: messages with buttons over REST; linking (/link), button presses and reason forms
//! arrive as interactions at /hooks/discord/{bot}, signed with the application's ed25519 key.
//! Discord delivers typed messages only over its gateway, so answers go through buttons and forms.

use async_trait::async_trait;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{BotConfig, Inbound, InboundKind, OutMsg, TError, TResult, Transport, status_error};

pub const DEFAULT_BASE: &str = "https://discord.com/api/v10";

pub struct Discord {
    base: String,
    application_id: Option<String>,
    token: Zeroizing<String>,
    http: reqwest::Client,
}

impl Discord {
    pub fn new(cfg: BotConfig, token: Zeroizing<String>, http: reqwest::Client) -> Discord {
        Discord { base: cfg.base(DEFAULT_BASE), application_id: cfg.application_id.clone(), token, http }
    }

    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> TResult<Value> {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("authorization", format!("Bot {}", self.token.as_str()));
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let header_retry: Option<f64> =
            resp.headers().get("retry-after").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok());
        let text = resp.text().await.map_err(TError::from)?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(v);
        }
        let retry = v["retry_after"].as_f64().or(header_retry).map(|s| s.ceil() as u64);
        Err(status_error(status, v["message"].as_str().unwrap_or(&text), retry))
    }
}

pub fn components(msg: &OutMsg) -> Value {
    if msg.buttons.is_empty() {
        return json!([]);
    }
    let buttons: Vec<Value> = msg
        .buttons
        .iter()
        .take(5)
        .map(|b| {
            json!({
                "type": 2, "style": if b.danger { 4 } else { 1 }, "label": super::truncate(&b.label, 80),
                "custom_id": format!("a:{}", b.action),
            })
        })
        .collect();
    json!([{ "type": 1, "components": buttons }])
}

#[async_trait]
impl Transport for Discord {
    async fn check(&self) -> TResult<Value> {
        let me = self.call(reqwest::Method::GET, "/users/@me", None).await?;
        let mut out = json!({ "username": me["username"], "user_id": me["id"] });
        if let Some(app) = &self.application_id {
            let cmd = json!([{
                "name": "link", "type": 1, "description": "Link your concord account",
                "options": [{ "type": 3, "name": "code", "description": "The code from concord (Settings → Messengers)", "required": true }],
            }]);
            self.call(reqwest::Method::PUT, &format!("/applications/{app}/commands"), Some(cmd)).await?;
            out["commands"] = json!(["/link"]);
        }
        Ok(out)
    }

    async fn send(&self, chat: &str, msg: &OutMsg) -> TResult<String> {
        let v = self
            .call(
                reqwest::Method::POST,
                &format!("/channels/{chat}/messages"),
                Some(json!({
                    "content": super::truncate(&msg.plain(false), 1900),
                    "allowed_mentions": { "parse": [] },
                    "components": components(msg),
                    "flags": 4,
                })),
            )
            .await?;
        v["id"].as_str().map(String::from).ok_or_else(|| TError::Temporary("Discord returned no message id".into()))
    }

    async fn open_dm(&self, user: &str) -> TResult<String> {
        let v = self.call(reqwest::Method::POST, "/users/@me/channels", Some(json!({ "recipient_id": user }))).await?;
        v["id"].as_str().map(String::from).ok_or_else(|| TError::Permanent("Discord opened no DM".into()))
    }
}

/// Checks `X-Signature-Ed25519` over timestamp + body.
pub fn verify(public_key_hex: &str, signature_hex: &str, timestamp: &str, body: &[u8]) -> bool {
    let Ok(key) = hex::decode(public_key_hex.trim()) else { return false };
    let Ok(key) = <[u8; 32]>::try_from(key.as_slice()) else { return false };
    let Ok(key) = VerifyingKey::from_bytes(&key) else { return false };
    let Ok(sig) = hex::decode(signature_hex.trim()) else { return false };
    let Ok(sig) = <[u8; 64]>::try_from(sig.as_slice()) else { return false };
    let mut msg = timestamp.as_bytes().to_vec();
    msg.extend_from_slice(body);
    key.verify(&msg, &Signature::from_bytes(&sig)).is_ok()
}

pub enum Interaction {
    Ping,
    Link { user: String, display: String, chat: String, code: String },
    Inbound(Inbound),
    Other,
}

pub fn parse(i: &Value) -> Interaction {
    let user = if i["member"]["user"].is_object() { &i["member"]["user"] } else { &i["user"] };
    let (Some(uid), Some(chat)) = (user["id"].as_str(), i["channel_id"].as_str()) else {
        return if i["type"] == 1 { Interaction::Ping } else { Interaction::Other };
    };
    let display = user["global_name"].as_str().or_else(|| user["username"].as_str()).unwrap_or("").to_string();
    let inbound =
        |kind| Interaction::Inbound(Inbound { user: uid.into(), display: display.clone(), chat: chat.into(), kind });
    match i["type"].as_u64() {
        Some(1) => Interaction::Ping,
        Some(2) if i["data"]["name"] == "link" => {
            let code = i["data"]["options"]
                .as_array()
                .and_then(|o| o.iter().find(|x| x["name"] == "code"))
                .and_then(|x| x["value"].as_str())
                .unwrap_or("")
                .to_string();
            Interaction::Link { user: uid.into(), display, chat: chat.into(), code }
        }
        Some(3) => match i["data"]["custom_id"].as_str().and_then(|c| c.strip_prefix("a:")) {
            Some(a) => inbound(InboundKind::Button { action: a.to_string(), ack: None }),
            None => Interaction::Other,
        },
        Some(5) => {
            let Some(action) = i["data"]["custom_id"].as_str().and_then(|c| c.strip_prefix("n:")) else {
                return Interaction::Other;
            };
            let text = i["data"]["components"][0]["components"][0]["value"].as_str().unwrap_or("").to_string();
            inbound(InboundKind::Note { action: action.to_string(), text })
        }
        _ => Interaction::Other,
    }
}

/// An ephemeral reply only the person sees.
pub fn say(text: &str) -> Value {
    json!({ "type": 4, "data": { "content": super::truncate(text, 1900), "flags": 64, "allowed_mentions": { "parse": [] } } })
}

/// A form asking for the reason (rejecting, requesting changes).
pub fn ask_note(action: &str, title: &str) -> Value {
    json!({ "type": 9, "data": {
        "custom_id": format!("n:{action}"),
        "title": super::truncate(title, 45),
        "components": [{ "type": 1, "components": [{
            "type": 4, "custom_id": "note", "style": 2, "label": "Reason", "required": true, "max_length": 1000,
        }] }],
    } })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::{Signer, SigningKey};

    #[test]
    fn signatures_and_interactions() {
        let key = SigningKey::from_bytes(&[7u8; 32]);
        let public = hex::encode(key.verifying_key().to_bytes());
        let body = br#"{"type":1}"#;
        let sig = hex::encode(key.sign(&[b"123".as_slice(), body].concat()).to_bytes());
        assert!(verify(&public, &sig, "123", body));
        assert!(!verify(&public, &sig, "124", body));
        assert!(!verify(&public, "00", "123", body));
        assert!(matches!(parse(&json!({ "type": 1 })), Interaction::Ping));
        let l = parse(&json!({ "type": 2, "channel_id": "C1", "user": { "id": "U1", "username": "bob" },
            "data": { "name": "link", "options": [{ "name": "code", "value": "ABC" }] } }));
        assert!(matches!(l, Interaction::Link { ref code, .. } if code == "ABC"));
        let b = parse(
            &json!({ "type": 3, "channel_id": "C1", "member": { "user": { "id": "U1" } }, "data": { "custom_id": "a:x" } }),
        );
        assert!(matches!(b, Interaction::Inbound(Inbound { kind: InboundKind::Button { .. }, .. })));
        let n = parse(&json!({ "type": 5, "channel_id": "C1", "user": { "id": "U1" }, "data": { "custom_id": "n:x",
            "components": [{ "type": 1, "components": [{ "type": 4, "custom_id": "note", "value": "why" }] }] } }));
        assert!(
            matches!(n, Interaction::Inbound(Inbound { kind: InboundKind::Note { ref text, .. }, .. }) if text == "why")
        );
    }
}
