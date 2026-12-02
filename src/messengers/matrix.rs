//! Matrix client-server API: messages to rooms, long polling with /sync, joining rooms the bot
//! is invited to. Matrix has no buttons: messages list reply commands ("accept", "reject <reason>").

use std::time::Duration;

use async_trait::async_trait;
use serde_json::{Value, json};
use zeroize::Zeroizing;

use super::{BotConfig, Inbound, InboundKind, OutMsg, TError, TResult, Transport, status_error};

pub struct Matrix {
    base: String,
    user_id: Option<String>,
    token: Zeroizing<String>,
    http: reqwest::Client,
}

impl Matrix {
    pub fn new(cfg: BotConfig, token: Zeroizing<String>, http: reqwest::Client) -> Matrix {
        Matrix { base: cfg.base(""), user_id: cfg.user_id.clone(), token, http }
    }

    fn url(&self, segments: &[&str]) -> TResult<reqwest::Url> {
        let mut u = reqwest::Url::parse(&format!("{}/_matrix/client/v3", self.base))
            .map_err(|_| TError::Permanent("the homeserver URL is invalid".into()))?;
        u.path_segments_mut().map_err(|_| TError::Permanent("the homeserver URL is invalid".into()))?.extend(segments);
        Ok(u)
    }

    async fn call(
        &self,
        method: reqwest::Method,
        url: reqwest::Url,
        body: Option<Value>,
        timeout: Option<Duration>,
    ) -> TResult<Value> {
        let mut req = self.http.request(method, url).bearer_auth(self.token.as_str());
        if let Some(b) = body {
            req = req.json(&b);
        }
        if let Some(t) = timeout {
            req = req.timeout(t);
        }
        let resp = req.send().await?;
        let status = resp.status().as_u16();
        let text = resp.text().await.map_err(TError::from)?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if (200..300).contains(&status) {
            return Ok(v);
        }
        let retry = v["retry_after_ms"].as_u64().map(|ms| ms.div_ceil(1000));
        let msg = format!("{} {}", v["errcode"].as_str().unwrap_or(""), v["error"].as_str().unwrap_or(&text));
        Err(status_error(status, msg.trim(), retry))
    }

    async fn me(&self) -> TResult<String> {
        if let Some(u) = &self.user_id {
            return Ok(u.clone());
        }
        let v = self.call(reqwest::Method::GET, self.url(&["account", "whoami"])?, None, None).await?;
        v["user_id"].as_str().map(String::from).ok_or_else(|| TError::Permanent("whoami returned no user".into()))
    }
}

fn txn_id() -> String {
    crate::token::generate()[4..24].to_string()
}

#[async_trait]
impl Transport for Matrix {
    async fn check(&self) -> TResult<Value> {
        let v = self.call(reqwest::Method::GET, self.url(&["account", "whoami"])?, None, None).await?;
        Ok(json!({ "user_id": v["user_id"], "username": v["user_id"] }))
    }

    async fn send(&self, chat: &str, msg: &OutMsg) -> TResult<String> {
        let url = self.url(&["rooms", chat, "send", "m.room.message", &txn_id()])?;
        let body = json!({ "msgtype": "m.notice", "body": msg.plain(true) });
        let v = self.call(reqwest::Method::PUT, url, Some(body), None).await?;
        v["event_id"].as_str().map(String::from).ok_or_else(|| TError::Temporary("no event id".into()))
    }

    async fn open_dm(&self, user: &str) -> TResult<String> {
        let body = json!({ "is_direct": true, "invite": [user], "preset": "trusted_private_chat" });
        let v = self.call(reqwest::Method::POST, self.url(&["createRoom"])?, Some(body), None).await?;
        v["room_id"].as_str().map(String::from).ok_or_else(|| TError::Permanent("no room id".into()))
    }

    async fn poll(&self, state: &Value, timeout_secs: u64) -> TResult<(Vec<Inbound>, Value)> {
        let me = self.me().await?;
        let since = state["since"].as_str();
        let mut url = self.url(&["sync"])?;
        {
            let mut q = url.query_pairs_mut();
            let filter = json!({ "room": { "timeline": { "types": ["m.room.message"], "limit": 50 },
                                           "state": { "lazy_load_members": true } },
                                 "presence": { "types": [] }, "account_data": { "types": [] } });
            q.append_pair("filter", &filter.to_string());
            match since {
                Some(s) => {
                    q.append_pair("since", s);
                    q.append_pair("timeout", &(timeout_secs * 1000).to_string());
                }
                // The first sync only takes the position: history is not replayed.
                None => {
                    q.append_pair("timeout", "0");
                }
            }
        }
        let v = self.call(reqwest::Method::GET, url, None, Some(Duration::from_secs(timeout_secs + 15))).await?;
        let next = v["next_batch"]
            .as_str()
            .map(String::from)
            .ok_or_else(|| TError::Temporary("sync without next_batch".into()))?;
        // Accept invites, so a person can open a direct chat with the bot.
        if let Some(invites) = v["rooms"]["invite"].as_object() {
            for room in invites.keys() {
                let _ = self.call(reqwest::Method::POST, self.url(&["join", room])?, Some(json!({})), None).await;
            }
        }
        let mut out = vec![];
        if since.is_some() {
            out = parse_sync(&v, &me);
        }
        Ok((out, json!({ "since": next })))
    }
}

/// Removes the quoted fallback a client puts above a reply ("> <@a:b> text").
fn strip_reply_fallback(body: &str) -> String {
    body.lines().skip_while(|l| l.starts_with('>')).skip_while(|l| l.trim().is_empty()).collect::<Vec<_>>().join("\n")
}

pub fn parse_sync(v: &Value, me: &str) -> Vec<Inbound> {
    let mut out = vec![];
    let Some(rooms) = v["rooms"]["join"].as_object() else { return out };
    for (room, r) in rooms {
        for e in r["timeline"]["events"].as_array().cloned().unwrap_or_default() {
            if e["type"] != "m.room.message" || e["sender"].as_str() == Some(me) {
                continue;
            }
            let Some(sender) = e["sender"].as_str() else { continue };
            let Some(body) = e["content"]["body"].as_str() else { continue };
            let reply_to = e["content"]["m.relates_to"]["m.in_reply_to"]["event_id"].as_str().map(String::from);
            let text = if reply_to.is_some() { strip_reply_fallback(body) } else { body.to_string() };
            out.push(Inbound {
                user: sender.to_string(),
                display: sender.to_string(),
                chat: room.clone(),
                kind: InboundKind::Text { text, reply_to },
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_payloads() {
        let v = json!({ "next_batch": "s2", "rooms": { "join": { "!r:h": { "timeline": { "events": [
            { "type": "m.room.message", "sender": "@bot:h", "content": { "body": "mine" } },
            { "type": "m.room.message", "sender": "@bob:h", "content": { "body": "> <@bot:h> question\n\nreject too big",
              "m.relates_to": { "m.in_reply_to": { "event_id": "$e1" } } } },
        ] } } } } });
        let m = parse_sync(&v, "@bot:h");
        assert_eq!(m.len(), 1);
        assert_eq!(m[0].chat, "!r:h");
        assert_eq!(m[0].kind, InboundKind::Text { text: "reject too big".into(), reply_to: Some("$e1".into()) });
    }
}
