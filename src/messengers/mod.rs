//! Messengers: Telegram, Slack, Discord and Matrix.
//!
//! Hub admins add bots for the whole hub, namespace admins for their namespace. Each person links
//! their own messenger account with a one-time code from the web UI and picks what they want to
//! hear about. With replies switched on they also answer from the messenger: buttons (Telegram,
//! Slack, Discord) or reply commands (Matrix) accept or reject proposals, approve reviews and
//! secret changes, and a plain reply to a task message goes to the agents as a message. Namespace
//! admins can also post the namespace feed into a group chat, channel or room.
//!
//! The dispatcher turns new events into personal and channel messages (`dispatch`), delivery
//! retries with backoff, and incoming updates arrive by long polling (Telegram, Matrix: one hub
//! instance at a time, under a lease) or by signed webhooks (Slack, Discord).

pub mod discord;
pub mod dispatch;
pub mod inbound;
pub mod matrix;
pub mod slack;
pub mod telegram;

use std::collections::BTreeMap;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::types::Json;
use time::OffsetDateTime;
use zeroize::Zeroizing;

use crate::clock::rfc3339;
use crate::connectors::crypto;
use crate::error::{HubError, Result};
use crate::hub::Hub;

pub const LINK_CODE_MINUTES: i64 = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Telegram,
    Slack,
    Discord,
    Matrix,
}

impl Kind {
    pub fn parse(s: &str) -> Option<Kind> {
        serde_json::from_value(json!(s)).ok()
    }
    pub fn as_str(&self) -> &'static str {
        match self {
            Kind::Telegram => "telegram",
            Kind::Slack => "slack",
            Kind::Discord => "discord",
            Kind::Matrix => "matrix",
        }
    }
    /// Credentials each kind needs (sealed at rest).
    fn secret_fields(&self) -> &'static [&'static str] {
        match self {
            Kind::Telegram => &["token"],
            Kind::Slack => &["bot_token", "signing_secret"],
            Kind::Discord => &["bot_token"],
            Kind::Matrix => &["access_token"],
        }
    }
    /// Incoming updates by long polling (vs. webhooks).
    pub fn polls(&self) -> bool {
        matches!(self, Kind::Telegram | Kind::Matrix)
    }
    pub fn has_buttons(&self) -> bool {
        !matches!(self, Kind::Matrix)
    }
}

/// Non-secret bot settings.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BotConfig {
    /// API base URL: the Matrix homeserver (required for Matrix); otherwise only to override the
    /// default (a proxy, a test server).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_base: Option<String>,
    /// Discord: application id and public key (hex) from the developer portal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_key: Option<String>,
    /// Filled by "test": the bot's own username (Telegram deep links) or user id (Matrix).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
    /// Long poll wait, seconds (Telegram, Matrix).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_timeout_secs: Option<u64>,
}

impl BotConfig {
    fn validate(&self, kind: Kind) -> Result<()> {
        if let Some(b) = &self.api_base {
            let b = b.trim();
            if !(b.starts_with("https://") || b.starts_with("http://")) {
                return Err(HubError::invalid("api_base must be an http(s) URL"));
            }
        }
        match kind {
            Kind::Matrix if self.api_base.as_deref().is_none_or(|b| b.trim().is_empty()) => Err(HubError::invalid(
                "a Matrix bot needs api_base: the homeserver URL, e.g. https://matrix.example.org",
            )),
            Kind::Discord => {
                let key = self.public_key.as_deref().unwrap_or("").trim();
                if self.application_id.as_deref().is_none_or(|a| a.trim().is_empty())
                    || key.len() != 64
                    || hex::decode(key).is_err()
                {
                    return Err(HubError::invalid(
                        "a Discord bot needs application_id and public_key (64 hex characters) from the developer portal",
                    ));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    pub fn base(&self, default: &str) -> String {
        self.api_base
            .as_deref()
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .unwrap_or(default)
            .trim_end_matches('/')
            .to_string()
    }
}

// ---------- what transports do ----------

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Button {
    pub label: String,
    /// messenger_actions id.
    pub action: String,
    /// Reply command for messengers without buttons ("accept"); a danger button takes a reason.
    #[serde(default)]
    pub word: String,
    #[serde(default)]
    pub danger: bool,
}

/// A message to send. Plain text: no markup, so nothing in it can be interpreted.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct OutMsg {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buttons: Vec<Button>,
    /// Reply commands (word → action) for messengers without buttons, and the reply hint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<Value>,
    /// Ask the messenger client to open a reply (Telegram force_reply).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub force_reply: bool,
}

impl OutMsg {
    pub fn text(t: impl Into<String>) -> OutMsg {
        OutMsg { text: t.into(), ..Default::default() }
    }
    /// The text with the link and, for messengers without buttons, the reply commands.
    pub fn plain(&self, with_commands: bool) -> String {
        let mut s = self.text.clone();
        if with_commands && !self.buttons.is_empty() {
            let words: Vec<String> = self
                .buttons
                .iter()
                .map(|b| {
                    let w = if b.word.is_empty() { command_word(&b.label) } else { b.word.clone() };
                    if b.danger { format!("{w} <reason>") } else { w }
                })
                .collect();
            s.push_str(&format!("\n\nReply to this message with: {}", words.join(" | ")));
        }
        if let Some(l) = &self.link {
            s.push_str(&format!("\n{l}"));
        }
        truncate(&s, 3500)
    }
}

pub fn command_word(label: &str) -> String {
    label.split_whitespace().next().unwrap_or("").to_lowercase()
}

pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        return s.to_string();
    }
    let mut out: String = s.chars().take(max - 1).collect();
    out.push('…');
    out
}

#[derive(Debug, Clone, PartialEq)]
pub enum InboundKind {
    /// A typed message; `reply_to` is the message it answers (if any).
    Text { text: String, reply_to: Option<String> },
    /// A pressed button (`action` = messenger_actions id); `ack` answers the press (Telegram).
    Button { action: String, ack: Option<String> },
    /// A reason typed into a form (Discord modal).
    Note { action: String, text: String },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Inbound {
    pub user: String,
    pub display: String,
    pub chat: String,
    pub kind: InboundKind,
}

#[derive(Debug, thiserror::Error)]
pub enum TError {
    #[error("rate limited, retry in {0}s")]
    RateLimited(u64),
    #[error("{0}")]
    Temporary(String),
    #[error("{0}")]
    Permanent(String),
}

pub type TResult<T> = std::result::Result<T, TError>;

impl From<reqwest::Error> for TError {
    fn from(e: reqwest::Error) -> TError {
        // The URL can hold a token (Telegram puts it in the path).
        TError::Temporary(e.without_url().to_string())
    }
}

/// Maps an HTTP status from a messenger API.
pub fn status_error(status: u16, body: &str, retry_after: Option<u64>) -> TError {
    let body = truncate(body, 300);
    match status {
        429 => TError::RateLimited(retry_after.unwrap_or(5).clamp(1, 3600)),
        500..=599 => TError::Temporary(format!("HTTP {status}: {body}")),
        _ => TError::Permanent(format!("HTTP {status}: {body}")),
    }
}

#[async_trait]
pub trait Transport: Send + Sync {
    /// Who the bot is (and fills `username`/`user_id`).
    async fn check(&self) -> TResult<Value>;
    /// Sends a message; returns its id (for replies).
    async fn send(&self, chat: &str, msg: &OutMsg) -> TResult<String>;
    /// The direct chat with a user (Telegram: the user id; Slack, Discord: opens a DM).
    async fn open_dm(&self, user: &str) -> TResult<String>;
    /// Long polling: new updates and the next stream position.
    async fn poll(&self, _state: &Value, _timeout_secs: u64) -> TResult<(Vec<Inbound>, Value)> {
        Ok((vec![], json!({})))
    }
    /// Answers a button press (Telegram shows a short toast).
    async fn ack(&self, _ack: &str, _text: &str) -> TResult<()> {
        Ok(())
    }
}

// ---------- bots ----------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct BotRow {
    pub id: String,
    pub namespace_id: Option<String>,
    pub kind: String,
    pub name: String,
    pub config: Json<Value>,
    pub secret_enc: Vec<u8>,
    pub secret_hint: String,
    pub enabled: bool,
    pub poll_state: Json<Value>,
    pub poll_owner: Option<String>,
    pub poll_lease_until: Option<OffsetDateTime>,
    pub last_ok_at: Option<OffsetDateTime>,
    pub last_error: Option<String>,
    pub created_by: String,
    pub created_at: OffsetDateTime,
}

impl BotRow {
    pub fn kind(&self) -> Kind {
        Kind::parse(&self.kind).unwrap_or(Kind::Telegram)
    }
    pub fn config(&self) -> BotConfig {
        serde_json::from_value(self.config.0.clone()).unwrap_or_default()
    }
    pub fn view(&self) -> Value {
        json!({
            "id": self.id,
            "namespace": self.namespace_id,
            "kind": self.kind,
            "name": self.name,
            "config": self.config.0,
            "credentials": self.secret_hint,
            "enabled": self.enabled,
            "last_ok_at": self.last_ok_at.map(rfc3339),
            "last_error": self.last_error,
            "created_by": self.created_by,
            "created_at": rfc3339(self.created_at),
            "webhook": match self.kind() {
                Kind::Slack => Some(format!("/hooks/slack/{}", self.id)),
                Kind::Discord => Some(format!("/hooks/discord/{}", self.id)),
                _ => None,
            },
        })
    }
    /// What a person needs to link their account.
    pub fn public_view(&self) -> Value {
        json!({
            "id": self.id, "kind": self.kind, "name": self.name, "namespace": self.namespace_id,
            "username": self.config().username, "buttons": self.kind().has_buttons(),
        })
    }
    pub fn credentials(&self, hub: &Hub) -> Result<Credentials> {
        let plain = Zeroizing::new(hub.secrets.open(&self.secret_enc)?);
        let m: BTreeMap<String, String> =
            serde_json::from_str(&plain).map_err(|_| HubError::Internal("bot credentials are corrupt".into()))?;
        Ok(Credentials(m.into_iter().map(|(k, v)| (k, Zeroizing::new(v))).collect()))
    }
    pub fn transport(&self, hub: &Hub) -> Result<Box<dyn Transport>> {
        let cred = self.credentials(hub)?;
        let get = |k: &str| Zeroizing::new(cred.get(k).to_string());
        let cfg = self.config();
        let http = hub.http.clone();
        Ok(match self.kind() {
            Kind::Telegram => Box::new(telegram::Telegram::new(cfg, get("token"), http)),
            Kind::Slack => Box::new(slack::Slack::new(cfg, get("bot_token"), http)),
            Kind::Discord => Box::new(discord::Discord::new(cfg, get("bot_token"), http)),
            Kind::Matrix => Box::new(matrix::Matrix::new(cfg, get("access_token"), http)),
        })
    }
}

pub async fn load_bot(pool: &sqlx::PgPool, id: &str) -> Result<BotRow> {
    let row: Option<BotRow> =
        sqlx::query_as("SELECT * FROM messenger_bots WHERE id = $1").bind(id).fetch_optional(pool).await?;
    row.ok_or_else(|| HubError::not_found(format!("bot {id} not found")))
}

/// Bots of the hub (`ns = None`) or of one namespace.
pub async fn bots(pool: &sqlx::PgPool, ns: Option<&str>) -> Result<Vec<BotRow>> {
    Ok(sqlx::query_as("SELECT * FROM messenger_bots WHERE namespace_id IS NOT DISTINCT FROM $1 ORDER BY created_at")
        .bind(ns)
        .fetch_all(pool)
        .await?)
}

/// Bots a person can link: the hub's and those of their namespaces.
pub async fn bots_for(pool: &sqlx::PgPool, namespaces: &[String]) -> Result<Vec<BotRow>> {
    Ok(sqlx::query_as(
        "SELECT * FROM messenger_bots WHERE enabled AND (namespace_id IS NULL OR namespace_id = ANY($1))
         ORDER BY namespace_id NULLS FIRST, created_at",
    )
    .bind(namespaces)
    .fetch_all(pool)
    .await?)
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewBot {
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub config: BotConfig,
    /// Telegram {token}; Slack {bot_token, signing_secret}; Discord {bot_token}; Matrix {access_token}.
    pub secret: Map<String, Value>,
}

/// Decrypted bot credentials, wiped from memory when dropped.
pub struct Credentials(BTreeMap<String, Zeroizing<String>>);

impl Credentials {
    pub fn get(&self, k: &str) -> &str {
        self.0.get(k).map(|v| v.as_str()).unwrap_or("")
    }
}

fn sealed_secret(
    hub: &Hub,
    kind: Kind,
    secret: &Map<String, Value>,
    old: Option<&Credentials>,
) -> Result<(Vec<u8>, String)> {
    let mut out = Map::new();
    for f in kind.secret_fields() {
        let v = secret
            .get(*f)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|v| !v.is_empty())
            .map(String::from)
            .or_else(|| old.map(|o| o.get(f)).filter(|v| !v.is_empty()).map(String::from));
        match v {
            Some(v) if v.len() <= 4000 => {
                out.insert((*f).to_string(), json!(v));
            }
            Some(_) => return Err(HubError::invalid(format!("{f} is too long"))),
            None => {
                return Err(HubError::invalid(format!(
                    "a {} bot needs {} in `secret`",
                    kind.as_str(),
                    kind.secret_fields().join(" and ")
                )));
            }
        }
    }
    let main = out.get(kind.secret_fields()[0]).and_then(|v| v.as_str()).unwrap_or("");
    let plain = Zeroizing::new(serde_json::to_string(&out)?);
    Ok((hub.secrets.seal(&plain), crypto::hint(main)))
}

pub async fn create_bot(hub: &Hub, ns: Option<&str>, by: &str, n: NewBot) -> Result<Value> {
    let kind = Kind::parse(&n.kind).ok_or_else(|| HubError::invalid("kind is telegram, slack, discord or matrix"))?;
    n.config.validate(kind)?;
    let (enc, hint) = sealed_secret(hub, kind, &n.secret, None)?;
    let name = if n.name.trim().is_empty() { kind.as_str().to_string() } else { truncate(n.name.trim(), 80) };
    let id = format!("bot_{}", &crate::token::generate()[4..14]);
    sqlx::query(
        "INSERT INTO messenger_bots (id, namespace_id, kind, name, config, secret_enc, secret_hint, created_by, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(&id)
    .bind(ns)
    .bind(kind.as_str())
    .bind(&name)
    .bind(Json(serde_json::to_value(&n.config)?))
    .bind(enc)
    .bind(hint)
    .bind(by)
    .bind(hub.now())
    .execute(&hub.pool)
    .await?;
    dispatch::init_cursors(&hub.pool).await?;
    Ok(load_bot(&hub.pool, &id).await?.view())
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PatchBot {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub config: Option<BotConfig>,
    #[serde(default)]
    pub secret: Option<Map<String, Value>>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

pub async fn update_bot(hub: &Hub, id: &str, p: PatchBot) -> Result<Value> {
    let row = load_bot(&hub.pool, id).await?;
    let kind = row.kind();
    if let Some(c) = &p.config {
        c.validate(kind)?;
    }
    let sealed = match &p.secret {
        Some(s) if !s.is_empty() => Some(sealed_secret(hub, kind, s, Some(&row.credentials(hub)?))?),
        _ => None,
    };
    sqlx::query(
        "UPDATE messenger_bots SET name = COALESCE($2, name), config = COALESCE($3, config),
                secret_enc = COALESCE($4, secret_enc), secret_hint = COALESCE($5, secret_hint),
                enabled = COALESCE($6, enabled), last_error = NULL
         WHERE id = $1",
    )
    .bind(&row.id)
    .bind(p.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).map(|n| truncate(n, 80)))
    .bind(p.config.as_ref().map(serde_json::to_value).transpose()?.map(Json))
    .bind(sealed.as_ref().map(|s| s.0.clone()))
    .bind(sealed.as_ref().map(|s| s.1.clone()))
    .bind(p.enabled)
    .execute(&hub.pool)
    .await?;
    Ok(load_bot(&hub.pool, &row.id).await?.view())
}

pub async fn delete_bot(hub: &Hub, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM messenger_bots WHERE id = $1").bind(id).execute(&hub.pool).await?;
    Ok(())
}

/// Checks the credentials, remembers the bot's own name, and (Discord) registers /link.
pub async fn test_bot(hub: &Hub, id: &str) -> Result<Value> {
    let row = load_bot(&hub.pool, id).await?;
    let t = row.transport(hub)?;
    let res = t.check().await;
    let (ok, detail) = match &res {
        Ok(v) => (true, v.clone()),
        Err(e) => (false, json!(e.to_string())),
    };
    if let Ok(v) = &res {
        let mut cfg = row.config();
        if let Some(u) = v["username"].as_str() {
            cfg.username = Some(u.to_string());
        }
        if let Some(u) = v["user_id"].as_str() {
            cfg.user_id = Some(u.to_string());
        }
        sqlx::query("UPDATE messenger_bots SET config = $2, last_ok_at = $3, last_error = NULL WHERE id = $1")
            .bind(&row.id)
            .bind(Json(serde_json::to_value(&cfg)?))
            .bind(hub.now())
            .execute(&hub.pool)
            .await?;
    } else {
        sqlx::query("UPDATE messenger_bots SET last_error = $2 WHERE id = $1")
            .bind(&row.id)
            .bind(detail.as_str())
            .execute(&hub.pool)
            .await?;
    }
    Ok(json!({ "ok": ok, "detail": detail }))
}

// ---------- links ----------

const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

fn new_code() -> String {
    let mut bytes = [0u8; 10];
    getrandom::fill(&mut bytes).expect("OS random generator unavailable");
    bytes.iter().map(|b| CODE_ALPHABET[(*b as usize) % CODE_ALPHABET.len()] as char).collect()
}

/// A one-time code the person sends to the bot to link their account.
/// `human`: asked with a human token, so the linked account may approve secret changes.
pub async fn link_code(hub: &Hub, principal: &str, bot_id: &str, allowed: &[String], human: bool) -> Result<Value> {
    let bot = load_bot(&hub.pool, bot_id).await?;
    if !bot.enabled || bot.namespace_id.as_ref().is_some_and(|n| !allowed.contains(n)) {
        return Err(HubError::not_found(format!("bot {bot_id} not found")));
    }
    let code = new_code();
    let expires = hub.now() + time::Duration::minutes(LINK_CODE_MINUTES);
    sqlx::query("DELETE FROM messenger_link_codes WHERE principal_id = $1 AND bot_id = $2")
        .bind(principal)
        .bind(&bot.id)
        .execute(&hub.pool)
        .await?;
    sqlx::query(
        "INSERT INTO messenger_link_codes (code_hash, principal_id, bot_id, human, expires_at) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(crate::token::hash(&code))
    .bind(principal)
    .bind(&bot.id)
    .bind(human)
    .bind(expires)
        .execute(&hub.pool)
        .await?;
    let cfg = bot.config();
    let (how, open) = match bot.kind() {
        Kind::Telegram => (
            format!("Open the bot and press Start, or send it: /start {code}"),
            cfg.username.map(|u| format!("https://t.me/{u}?start={code}")),
        ),
        Kind::Slack => (format!("Send the app a direct message: link {code}"), None),
        Kind::Discord => (format!("Use the bot's slash command: /link code:{code}"), None),
        Kind::Matrix => (
            format!("Invite {} to a direct chat and send: link {code}", cfg.user_id.as_deref().unwrap_or("the bot")),
            cfg.user_id.map(|u| format!("https://matrix.to/#/{u}")),
        ),
    };
    Ok(json!({
        "code": code, "expires_at": rfc3339(expires), "how": how, "open": open, "bot": bot.public_view(),
        "can_approve_secrets": human,
    }))
}

/// Links the account that sent `code`; returns the principal.
pub async fn redeem_code(hub: &Hub, bot: &BotRow, code: &str, user: &str, chat: &str, display: &str) -> Result<String> {
    let row: Option<(String, bool)> = sqlx::query_as(
        "DELETE FROM messenger_link_codes WHERE code_hash = $1 AND bot_id = $2 AND expires_at > $3
         RETURNING principal_id, human",
    )
    .bind(crate::token::hash(&code.trim().to_uppercase()))
    .bind(&bot.id)
    .bind(hub.now())
    .fetch_optional(&hub.pool)
    .await?;
    let (principal, human) = row.ok_or_else(|| {
        HubError::invalid("this code is unknown or expired; get a new one in concord (Settings → Messengers)")
    })?;
    let mut tx = hub.pool.begin().await?;
    // One account per person per bot, and one person per account.
    sqlx::query("DELETE FROM messenger_links WHERE bot_id = $1 AND (principal_id = $2 OR external_user = $3)")
        .bind(&bot.id)
        .bind(&principal)
        .bind(user)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO messenger_links (id, principal_id, bot_id, external_user, chat, display, human, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(format!("lnk_{}", &crate::token::generate()[4..14]))
    .bind(&principal)
    .bind(&bot.id)
    .bind(user)
    .bind(chat)
    .bind(truncate(display, 120))
    .bind(human)
    .bind(hub.now())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    dispatch::init_cursors(&hub.pool).await?;
    Ok(principal)
}

pub async fn links_of(pool: &sqlx::PgPool, principal: &str) -> Result<Vec<Value>> {
    type LinkRow = (String, String, String, String, String, String, bool, OffsetDateTime);
    let rows: Vec<LinkRow> = sqlx::query_as(
        "SELECT l.id, l.bot_id, b.kind, b.name, l.display, l.external_user, l.human, l.created_at
         FROM messenger_links l JOIN messenger_bots b ON b.id = l.bot_id
         WHERE l.principal_id = $1 ORDER BY l.created_at",
    )
    .bind(principal)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, bot, kind, name, display, user, human, at)| {
            json!({
                "id": id, "bot_id": bot, "kind": kind, "bot": name,
                "account": if display.is_empty() { user } else { display },
                "can_approve_secrets": human, "linked_at": rfc3339(at),
            })
        })
        .collect())
}

pub async fn unlink(pool: &sqlx::PgPool, principal: &str, id: &str) -> Result<()> {
    let r = sqlx::query("DELETE FROM messenger_links WHERE principal_id = $1 AND id = $2")
        .bind(principal)
        .bind(id)
        .execute(pool)
        .await?;
    if r.rows_affected() == 0 {
        return Err(HubError::not_found(format!("link {id} not found")));
    }
    Ok(())
}

/// Sends a test message to one of the person's linked accounts.
pub async fn test_link(hub: &Hub, principal: &str, id: &str) -> Result<Value> {
    let row: Option<(String, String)> =
        sqlx::query_as("SELECT bot_id, chat FROM messenger_links WHERE principal_id = $1 AND id = $2")
            .bind(principal)
            .bind(id)
            .fetch_optional(&hub.pool)
            .await?;
    let (bot_id, chat) = row.ok_or_else(|| HubError::not_found(format!("link {id} not found")))?;
    let bot = load_bot(&hub.pool, &bot_id).await?;
    let msg = OutMsg::text(format!("concord: test message for {principal}. Notifications will arrive here."));
    match bot.transport(hub)?.send(&chat, &msg).await {
        Ok(_) => Ok(json!({ "ok": true })),
        Err(e) => Ok(json!({ "ok": false, "detail": e.to_string() })),
    }
}

// ---------- preferences ----------

/// Kinds of notifications a person can choose.
pub const PERSONAL_EVENTS: &[(&str, &str)] = &[
    (
        "attention",
        "Waiting for you: proposals to answer, reviews, secret changes your models ask for, new tasks in your areas and tasks given to you",
    ),
    ("my_tasks", "Changes to tasks you hold or created"),
    ("messages", "Messages addressed to you"),
    ("area", "New and proposed tasks in areas you own"),
    ("plan", "Goal, milestones and decisions"),
    ("everything", "Every event you can see"),
];

/// Kinds of events a namespace channel can carry.
pub const CHANNEL_EVENTS: &[(&str, &str)] = &[
    ("tasks", "Tasks: created, claimed, finished, blocked"),
    ("negotiations", "Proposals and decisions"),
    ("plan", "Goal and milestones"),
    ("messages", "Messages to everyone"),
    ("everything", "Every public event"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Prefs {
    pub events: Vec<String>,
    /// Answer from the messenger (buttons, reply commands, replies to task messages).
    pub allow_replies: bool,
    pub muted: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            events: vec!["attention".into(), "my_tasks".into(), "messages".into()],
            allow_replies: false,
            muted: false,
        }
    }
}

impl Prefs {
    pub fn wants(&self, category: &str) -> bool {
        !self.muted && (self.events.iter().any(|e| e == category) || self.events.iter().any(|e| e == "everything"))
    }
}

fn clean_events(events: &[String], allowed: &[(&str, &str)]) -> Result<Vec<String>> {
    let mut out = vec![];
    for e in events {
        let e = e.trim();
        if !allowed.iter().any(|(k, _)| *k == e) {
            let names: Vec<&str> = allowed.iter().map(|(k, _)| *k).collect();
            return Err(HubError::invalid(format!("unknown event group {e:?}; use {}", names.join(", "))));
        }
        if !out.iter().any(|x| x == e) {
            out.push(e.to_string());
        }
    }
    Ok(out)
}

/// The person's preferences: the default ('*') and per-namespace overrides.
pub async fn prefs_of(pool: &sqlx::PgPool, principal: &str) -> Result<Vec<(String, Prefs)>> {
    let rows: Vec<(String, Json<Vec<String>>, bool, bool)> = sqlx::query_as(
        "SELECT namespace, events, allow_replies, muted FROM notification_prefs WHERE principal_id = $1 ORDER BY namespace",
    )
    .bind(principal)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().map(|(ns, e, r, m)| (ns, Prefs { events: e.0, allow_replies: r, muted: m })).collect())
}

pub fn effective(prefs: &[(String, Prefs)], ns: &str) -> Prefs {
    prefs
        .iter()
        .find(|(n, _)| n == ns)
        .or_else(|| prefs.iter().find(|(n, _)| n == "*"))
        .map(|(_, p)| p.clone())
        .unwrap_or_default()
}

#[derive(Debug, Clone, Deserialize)]
pub struct SetPrefs {
    /// "*" (every namespace) or a namespace id.
    #[serde(default = "star")]
    pub namespace: String,
    #[serde(default)]
    pub events: Option<Vec<String>>,
    #[serde(default)]
    pub allow_replies: Option<bool>,
    #[serde(default)]
    pub muted: Option<bool>,
    /// Drop the namespace override (back to the default).
    #[serde(default)]
    pub reset: bool,
}

fn star() -> String {
    "*".into()
}

pub async fn set_prefs(hub: &Hub, principal: &str, s: SetPrefs) -> Result<Value> {
    let ns = s.namespace.trim();
    if s.reset {
        if ns == "*" {
            return Err(HubError::invalid("the default cannot be reset; change it instead"));
        }
        sqlx::query("DELETE FROM notification_prefs WHERE principal_id = $1 AND namespace = $2")
            .bind(principal)
            .bind(ns)
            .execute(&hub.pool)
            .await?;
        return Ok(json!({ "reset": ns }));
    }
    let all = prefs_of(&hub.pool, principal).await?;
    let mut p = effective(&all, ns);
    if let Some(e) = &s.events {
        p.events = clean_events(e, PERSONAL_EVENTS)?;
    }
    if let Some(r) = s.allow_replies {
        p.allow_replies = r;
    }
    if let Some(m) = s.muted {
        p.muted = m;
    }
    sqlx::query(
        "INSERT INTO notification_prefs (principal_id, namespace, events, allow_replies, muted, updated_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (principal_id, namespace) DO UPDATE
           SET events = EXCLUDED.events, allow_replies = EXCLUDED.allow_replies, muted = EXCLUDED.muted,
               updated_at = EXCLUDED.updated_at",
    )
    .bind(principal)
    .bind(ns)
    .bind(Json(&p.events))
    .bind(p.allow_replies)
    .bind(p.muted)
    .bind(hub.now())
    .execute(&hub.pool)
    .await?;
    Ok(json!({ "namespace": ns, "prefs": p }))
}

// ---------- channels ----------

#[derive(Debug, Clone, Deserialize)]
pub struct NewChannel {
    pub bot_id: String,
    /// Telegram chat id (e.g. -100…), Slack/Discord channel id, Matrix room id.
    pub chat: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_channel_events")]
    pub events: Vec<String>,
}

fn default_channel_events() -> Vec<String> {
    vec!["tasks".into(), "negotiations".into(), "plan".into()]
}

pub async fn channels(pool: &sqlx::PgPool, ns: &str) -> Result<Vec<Value>> {
    type ChannelRow = (String, String, String, String, String, Json<Vec<String>>, bool);
    let rows: Vec<ChannelRow> = sqlx::query_as(
        "SELECT c.id, c.bot_id, b.kind, c.chat, c.name, c.events, c.enabled
         FROM messenger_channels c JOIN messenger_bots b ON b.id = c.bot_id
         WHERE c.namespace_id = $1 ORDER BY c.created_at",
    )
    .bind(ns)
    .fetch_all(pool)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, bot, kind, chat, name, events, enabled)| {
            json!({ "id": id, "bot_id": bot, "kind": kind, "chat": chat, "name": name, "events": events.0, "enabled": enabled })
        })
        .collect())
}

pub async fn add_channel(hub: &Hub, ns: &str, by: &str, c: NewChannel) -> Result<Value> {
    let bot = load_bot(&hub.pool, &c.bot_id).await?;
    if bot.namespace_id.as_deref().is_some_and(|n| n != ns) {
        return Err(HubError::not_found(format!("bot {} not found", c.bot_id)));
    }
    let chat = c.chat.trim();
    if chat.is_empty() || chat.len() > 200 {
        return Err(HubError::invalid("chat is the chat, channel or room id"));
    }
    let events = clean_events(&c.events, CHANNEL_EVENTS)?;
    let id = format!("chn_{}", &crate::token::generate()[4..12]);
    sqlx::query(
        "INSERT INTO messenger_channels (id, namespace_id, bot_id, chat, name, events, created_by, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(&id)
    .bind(ns)
    .bind(&bot.id)
    .bind(chat)
    .bind(truncate(c.name.trim(), 80))
    .bind(Json(&events))
    .bind(by)
    .bind(hub.now())
    .execute(&hub.pool)
    .await?;
    dispatch::init_cursors(&hub.pool).await?;
    let res =
        bot.transport(hub)?.send(chat, &OutMsg::text(format!("concord: this chat now follows namespace {ns}."))).await;
    Ok(json!({ "id": id, "test_message": res.as_ref().map(|_| "sent".to_string()).unwrap_or_else(|e| e.to_string()) }))
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PatchChannel {
    #[serde(default)]
    pub events: Option<Vec<String>>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

pub async fn update_channel(hub: &Hub, ns: &str, id: &str, p: PatchChannel) -> Result<()> {
    let events = p.events.as_deref().map(|e| clean_events(e, CHANNEL_EVENTS)).transpose()?;
    let r = sqlx::query(
        "UPDATE messenger_channels SET events = COALESCE($3, events), enabled = COALESCE($4, enabled)
         WHERE namespace_id = $1 AND id = $2",
    )
    .bind(ns)
    .bind(id)
    .bind(events.map(Json))
    .bind(p.enabled)
    .execute(&hub.pool)
    .await?;
    if r.rows_affected() == 0 {
        return Err(HubError::not_found(format!("channel {id} not found")));
    }
    Ok(())
}

pub async fn delete_channel(hub: &Hub, ns: &str, id: &str) -> Result<()> {
    let r = sqlx::query("DELETE FROM messenger_channels WHERE namespace_id = $1 AND id = $2")
        .bind(ns)
        .bind(id)
        .execute(&hub.pool)
        .await?;
    if r.rows_affected() == 0 {
        return Err(HubError::not_found(format!("channel {id} not found")));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_and_text() {
        let c = new_code();
        assert_eq!(c.len(), 10);
        assert!(c.chars().all(|ch| CODE_ALPHABET.contains(&(ch as u8))));
        let m = OutMsg {
            text: "x".into(),
            link: Some("https://h/#/inbox".into()),
            buttons: vec![
                Button { label: "Accept".into(), action: "a".into(), word: String::new(), danger: false },
                Button { label: "Reject".into(), action: "b".into(), word: "reject".into(), danger: true },
            ],
            ..Default::default()
        };
        assert_eq!(m.plain(true), "x\n\nReply to this message with: accept | reject <reason>\nhttps://h/#/inbox");
        assert_eq!(m.plain(false), "x\nhttps://h/#/inbox");
        assert_eq!(truncate("abcdef", 4), "abc…");
        let p = Prefs::default();
        assert!(p.wants("attention") && !p.wants("plan"));
        assert!(!Prefs { muted: true, ..Prefs::default() }.wants("attention"));
    }
}
