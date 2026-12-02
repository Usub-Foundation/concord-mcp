//! What people send to the bots: link codes, button presses, reasons and replies.
//!
//! A button carries only an opaque action id. The action runs as the person it was made for,
//! and only when the account that pressed it is that person's linked account on this bot and
//! the person allows answering from the messenger. Buttons of one message are used once.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::types::Json;
use time::OffsetDateTime;

use super::{BotRow, Inbound, InboundKind, Kind, OutMsg, Transport, effective, prefs_of};
use crate::error::{HubError, Result};
use crate::hub::Hub;
use crate::model::Caller;
use crate::ops;
use crate::ops::negotiate::Action;
use crate::ops::tasks::StatusAction;

/// How long a "send the reason" prompt waits for a plain message.
const NOTE_WAIT_MINUTES: i64 = 10;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Act {
    /// Answer a negotiation (as the human: it counts as human_confirmed).
    Negotiation { ns: String, id: String, round: i32, accept: bool },
    /// Review a task someone submitted.
    Review { ns: String, task_id: String, approve: bool },
    /// Approve or reject a secret change one's own model asked for.
    Secret { ns: String, request_id: String, approve: bool },
    /// Take an offered task: for the person (their coordinating model) or one of their models.
    Take { ns: String, task_id: String, agent: Option<String> },
    /// Decline an offered task: back to the pool, not offered again.
    Decline { ns: String, task_id: String },
}

impl Act {
    pub fn needs_note(&self) -> bool {
        matches!(self, Act::Negotiation { accept: false, .. } | Act::Review { approve: false, .. })
    }
    fn ns(&self) -> &str {
        match self {
            Act::Negotiation { ns, .. }
            | Act::Review { ns, .. }
            | Act::Secret { ns, .. }
            | Act::Take { ns, .. }
            | Act::Decline { ns, .. } => ns,
        }
    }
    fn prompt(&self) -> &'static str {
        match self {
            Act::Negotiation { .. } => "Why do you reject it? Send the reason.",
            Act::Review { .. } => "What should change? Send it.",
            Act::Secret { .. } | Act::Take { .. } | Act::Decline { .. } => "Send a note.",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredAction {
    pub group: String,
    pub act: Act,
}

pub fn new_id() -> String {
    crate::token::generate()[4..20].to_string()
}

pub async fn create_action(
    conn: &mut sqlx::PgConnection,
    principal: &str,
    group: &str,
    act: Act,
    expires: OffsetDateTime,
) -> Result<String> {
    let id = new_id();
    let ns = act.ns().to_string();
    sqlx::query("INSERT INTO messenger_actions (id, principal_id, namespace_id, action, expires_at) VALUES ($1, $2, $3, $4, $5)")
        .bind(&id)
        .bind(principal)
        .bind(ns)
        .bind(Json(StoredAction { group: group.to_string(), act }))
        .bind(expires)
        .execute(conn)
        .await?;
    Ok(id)
}

/// What to answer the person with.
#[derive(Debug, Default)]
pub struct Reply {
    pub text: Option<String>,
    /// Ask for a reason for this action (then the next message, or a reply, completes it).
    pub ask_note: Option<String>,
    /// Who the prompt is for: (principal, namespace).
    pub note_for: Option<(String, String)>,
}

impl Reply {
    fn say(t: impl Into<String>) -> Reply {
        Reply { text: Some(t.into()), ..Default::default() }
    }
}

struct Linked {
    principal: String,
    human: bool,
}

async fn linked(hub: &Hub, bot: &BotRow, user: &str) -> Result<Option<Linked>> {
    let row: Option<(String, bool)> =
        sqlx::query_as("SELECT principal_id, human FROM messenger_links WHERE bot_id = $1 AND external_user = $2")
            .bind(&bot.id)
            .bind(user)
            .fetch_optional(&hub.pool)
            .await?;
    Ok(row.map(|(principal, human)| Linked { principal, human }))
}

fn link_command(text: &str) -> Option<&str> {
    let mut words = text.split_whitespace();
    let first = words.next()?.to_lowercase();
    let first = first.split('@').next().unwrap_or("");
    let code = words.next()?;
    matches!(first, "/start" | "/link" | "link" | "!link").then_some(code)
}

fn help(hub: &Hub, linked: bool) -> String {
    if linked {
        format!(
            "concord: press the buttons under a notification, or reply to it, to answer. Settings: {}/#/me/notifications",
            hub.public_url()
        )
    } else {
        format!(
            "concord: this account is not linked yet. Get a code in concord ({}/#/me/notifications) and send: link CODE",
            hub.public_url()
        )
    }
}

/// Handles one incoming update. Never fails: problems become a reply to the person.
pub async fn handle(hub: &Hub, bot: &BotRow, t: &dyn Transport, m: &Inbound) -> Reply {
    match handle_inner(hub, bot, t, m).await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(bot = %bot.id, error = %e, "messenger update");
            Reply::say(format!("Something went wrong: {e}"))
        }
    }
}

async fn handle_inner(hub: &Hub, bot: &BotRow, t: &dyn Transport, m: &Inbound) -> Result<Reply> {
    if let InboundKind::Text { text, .. } = &m.kind
        && let Some(code) = link_command(text)
    {
        return link(hub, bot, t, m, code).await;
    }
    let Some(me) = linked(hub, bot, &m.user).await? else {
        return Ok(Reply::say(help(hub, false)));
    };
    match &m.kind {
        InboundKind::Button { action, .. } => run(hub, bot, &me, action, None).await,
        InboundKind::Note { action, text } => run(hub, bot, &me, action, Some(text)).await,
        InboundKind::Text { text, reply_to } => {
            let text = text.trim();
            if text.is_empty() || matches!(text.to_lowercase().as_str(), "help" | "/help" | "/start" | "!help") {
                return Ok(Reply::say(help(hub, true)));
            }
            let target = match reply_to {
                Some(id) => message(hub, bot, &m.chat, id).await?,
                None => None,
            };
            let target = match target {
                Some(t) => Some(t),
                None => pending_prompt(hub, bot, &m.chat, &me.principal).await?,
            };
            let Some(rec) = target else {
                return Ok(Reply::say(format!(
                    "To answer, reply to a notification (or press its buttons). Everything else: {}",
                    hub.public_url()
                )));
            };
            if rec.principal.as_deref() != Some(me.principal.as_str()) {
                return Ok(Reply::say("That message was not sent to you."));
            }
            if let Some(a) = rec.reply["note_for"].as_str() {
                return run(hub, bot, &me, a, Some(text)).await;
            }
            let (word, rest) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
            if let Some(a) = rec.reply["commands"][word.to_lowercase()].as_str() {
                let rest = rest.trim();
                return run(hub, bot, &me, a, (!rest.is_empty()).then_some(rest)).await;
            }
            if rec.reply["comment"].is_object() {
                return comment(hub, &me, &rec, text).await;
            }
            Ok(Reply::say("Nothing to answer on that message."))
        }
    }
}

async fn link(hub: &Hub, bot: &BotRow, t: &dyn Transport, m: &Inbound, code: &str) -> Result<Reply> {
    // Personal notifications go to the direct chat, wherever the code was typed.
    let chat = if bot.kind() == Kind::Matrix {
        m.chat.clone()
    } else {
        match t.open_dm(&m.user).await {
            Ok(c) => c,
            Err(e) => return Ok(Reply::say(format!("Could not open a direct chat: {e}"))),
        }
    };
    let principal = match super::redeem_code(hub, bot, code, &m.user, &chat, &m.display).await {
        Ok(p) => p,
        Err(e) => return Ok(Reply::say(e.to_string())),
    };
    let prefs = effective(&prefs_of(&hub.pool, &principal).await?, "*");
    Ok(Reply::say(format!(
        "Linked: you are {principal} in concord. You will hear about: {}. Answering from here is {}. Change it in {}/#/me/notifications",
        prefs.events.join(", "),
        if prefs.allow_replies { "on" } else { "off" },
        hub.public_url()
    )))
}

struct MessageRec {
    principal: Option<String>,
    namespace: String,
    reply: Value,
}

async fn message(hub: &Hub, bot: &BotRow, chat: &str, id: &str) -> Result<Option<MessageRec>> {
    let row: Option<(Option<String>, String, Json<Value>)> = sqlx::query_as(
        "SELECT principal_id, namespace_id, reply FROM messenger_messages WHERE bot_id = $1 AND chat = $2 AND message_id = $3",
    )
    .bind(&bot.id)
    .bind(chat)
    .bind(id)
    .fetch_optional(&hub.pool)
    .await?;
    Ok(row.map(|(principal, namespace, reply)| MessageRec { principal, namespace, reply: reply.0 }))
}

async fn pending_prompt(hub: &Hub, bot: &BotRow, chat: &str, principal: &str) -> Result<Option<MessageRec>> {
    let row: Option<(Option<String>, String, Json<Value>)> = sqlx::query_as(
        "SELECT m.principal_id, m.namespace_id, m.reply FROM messenger_messages m
         JOIN messenger_actions a ON a.id = m.reply->>'note_for'
         WHERE m.bot_id = $1 AND m.chat = $2 AND m.principal_id = $3 AND m.created_at > $4 AND a.used_at IS NULL
         ORDER BY m.created_at DESC LIMIT 1",
    )
    .bind(&bot.id)
    .bind(chat)
    .bind(principal)
    .bind(hub.now() - time::Duration::minutes(NOTE_WAIT_MINUTES))
    .fetch_optional(&hub.pool)
    .await?;
    Ok(row.map(|(principal, namespace, reply)| MessageRec { principal, namespace, reply: reply.0 }))
}

/// The person as a member of `ns`, acting themselves (not through a model).
async fn caller_for(hub: &Hub, principal: &str, ns: &str) -> Result<Caller> {
    let actor = crate::access::actor_by_id(&hub.pool, principal)
        .await?
        .ok_or_else(|| HubError::forbidden("your concord account is switched off"))?;
    let caller = crate::access::enter(hub, &actor, ns).await?;
    if !caller.role.can_write() {
        return Err(HubError::forbidden("you are a viewer in this namespace (read-only)"));
    }
    Ok(caller)
}

async fn replies_on(hub: &Hub, principal: &str, ns: &str) -> Result<bool> {
    Ok(effective(&prefs_of(&hub.pool, principal).await?, ns).allow_replies)
}

fn replies_off(hub: &Hub) -> Reply {
    Reply::say(format!(
        "Answering from the messenger is off. Turn it on in concord: {}/#/me/notifications",
        hub.public_url()
    ))
}

async fn run(hub: &Hub, bot: &BotRow, me: &Linked, action: &str, note: Option<&str>) -> Result<Reply> {
    let now = hub.now();
    type ActionRow = (String, String, Json<StoredAction>, OffsetDateTime, Option<OffsetDateTime>);
    let row: Option<ActionRow> = sqlx::query_as(
        "SELECT principal_id, namespace_id, action, expires_at, used_at FROM messenger_actions WHERE id = $1",
    )
    .bind(action)
    .fetch_optional(&hub.pool)
    .await?;
    let Some((principal, ns, stored, expires, used)) = row else {
        return Ok(Reply::say("This button is no longer valid."));
    };
    let stored = stored.0;
    if principal != me.principal {
        return Ok(Reply::say("This button was sent to someone else."));
    }
    if used.is_some() {
        return Ok(Reply::say("Already answered."));
    }
    if expires <= now {
        return Ok(Reply::say(format!("This button has expired; answer in concord: {}/#/inbox", hub.public_url())));
    }
    if !replies_on(hub, &principal, &ns).await? {
        return Ok(replies_off(hub));
    }
    let note = note.map(str::trim).filter(|n| !n.is_empty());
    if stored.act.needs_note() && note.is_none() {
        return Ok(Reply {
            text: Some(stored.act.prompt().to_string()),
            ask_note: Some(action.to_string()),
            note_for: Some((principal, ns)),
        });
    }
    if matches!(stored.act, Act::Secret { approve: true, .. }) && !me.human {
        return Ok(Reply::say(format!(
            "Approving secret changes from a messenger needs an account linked with your human token. \
             Reject works here; approve in concord: {}/#/inbox",
            hub.public_url()
        )));
    }
    // Claim every button of the message, so only one answer counts.
    let claimed = sqlx::query(
        "UPDATE messenger_actions SET used_at = $3 WHERE principal_id = $1 AND action->>'group' = $2 AND used_at IS NULL",
    )
    .bind(&principal)
    .bind(&stored.group)
    .bind(now)
    .execute(&hub.pool)
    .await?;
    if claimed.rows_affected() == 0 {
        return Ok(Reply::say("Already answered."));
    }
    match execute(hub, bot, &principal, &stored.act, note.unwrap_or("")).await {
        Ok(text) => Ok(Reply::say(text)),
        Err(e) => {
            sqlx::query(
                "UPDATE messenger_actions SET used_at = NULL WHERE principal_id = $1 AND action->>'group' = $2 AND used_at = $3",
            )
            .bind(&principal)
            .bind(&stored.group)
            .bind(now)
            .execute(&hub.pool)
            .await?;
            Ok(Reply::say(format!("Not done: {e}")))
        }
    }
}

async fn execute(hub: &Hub, bot: &BotRow, principal: &str, act: &Act, note: &str) -> Result<String> {
    let note = note.to_string();
    match act.clone() {
        Act::Negotiation { ns, id, round, accept } => {
            let caller = caller_for(hub, principal, &ns).await?;
            let me = caller.member.clone();
            let action = if accept { Action::Accept } else { Action::Reject };
            let nid = id.clone();
            hub.write_by(&caller, move |op| {
                Box::pin(async move { ops::negotiate::respond(op, &me, &nid, round, action, None, &note, true).await })
            })
            .await?;
            Ok(format!("{} {id}.", if accept { "Accepted" } else { "Rejected" }))
        }
        Act::Review { ns, task_id, approve } => {
            let caller = caller_for(hub, principal, &ns).await?;
            let me = caller.member.clone();
            let action = if approve { StatusAction::Approve } else { StatusAction::RequestChanges };
            let tid = task_id.clone();
            hub.write_by(&caller, move |op| {
                Box::pin(async move { ops::tasks::set_status(op, &me, &tid, action, &note, None, false).await })
            })
            .await?;
            Ok(if approve {
                format!("Approved {task_id}: done.")
            } else {
                format!("Sent {task_id} back with your notes.")
            })
        }
        Act::Take { ns, task_id, agent } => {
            let caller = caller_for(hub, principal, &ns).await?;
            let me = caller.member.clone();
            let (tid, a) = (task_id.clone(), agent.clone());
            hub.write_by(&caller, move |op| {
                Box::pin(async move { ops::offers::take(op, &me, &tid, a.as_deref()).await })
            })
            .await?;
            Ok(match agent {
                Some(a) => format!("{task_id} went to your model {a}."),
                None => format!("{task_id} is yours; your coordinating model picks it up."),
            })
        }
        Act::Decline { ns, task_id } => {
            let caller = caller_for(hub, principal, &ns).await?;
            let me = caller.member.clone();
            let tid = task_id.clone();
            hub.write_by(&caller, move |op| Box::pin(async move { ops::offers::decline(op, &me, &tid, &note).await }))
                .await?;
            Ok(format!("Declined {task_id}: it is back in the pool."))
        }
        Act::Secret { ns, request_id, approve } => {
            caller_for(hub, principal, &ns).await?;
            let via = crate::secrets::Channel::Messenger(bot.kind().as_str());
            let v = crate::secrets::decide(hub, &ns, &request_id, principal, approve, via, &note).await?;
            Ok(match v["status"].as_str() {
                Some("applied") => format!("Secret change {request_id} approved and written."),
                Some("rejected") => format!("Secret change {request_id} rejected."),
                _ => format!("Secret change {request_id} failed: {}", v["error"].as_str().unwrap_or("unknown error")),
            })
        }
    }
}

/// A plain reply to a task or negotiation message goes to the agents as a message.
async fn comment(hub: &Hub, me: &Linked, rec: &MessageRec, text: &str) -> Result<Reply> {
    if !replies_on(hub, &me.principal, &rec.namespace).await? {
        return Ok(replies_off(hub));
    }
    let caller = caller_for(hub, &me.principal, &rec.namespace).await?;
    let c = &rec.reply["comment"];
    let to = c["to"].as_str().filter(|t| *t != caller.member).map(String::from);
    let task = c["task_id"].as_str().map(String::from);
    let negotiation = c["negotiation_id"].as_str().map(String::from);
    let (member, text_owned, to2) = (caller.member.clone(), text.to_string(), to.clone());
    hub.write_by(&caller, move |op| {
        Box::pin(async move {
            ops::sync::send_message(op, &member, to2.as_deref(), &text_owned, task.as_deref(), negotiation.as_deref())
                .await
        })
    })
    .await?;
    Ok(Reply::say(format!("Sent to {}.", to.as_deref().unwrap_or("everyone in the namespace"))))
}

/// For bots that answer by sending messages (Telegram, Slack, Matrix): handles the update and
/// replies in the same chat; a reason prompt is remembered so the next message completes it.
pub async fn process(hub: &Hub, bot: &BotRow, t: &dyn Transport, m: Inbound) {
    let r = handle(hub, bot, t, &m).await;
    if let InboundKind::Button { ack: Some(ack), .. } = &m.kind {
        let toast = r.text.as_deref().unwrap_or("OK");
        if let Err(e) = t.ack(ack, toast).await {
            tracing::debug!(error = %e, "answering a button press");
        }
    }
    let Some(text) = r.text else { return };
    let msg = OutMsg { text, force_reply: r.ask_note.is_some(), ..Default::default() };
    match t.send(&m.chat, &msg).await {
        Ok(id) => {
            if let (Some(action), Some((principal, ns))) = (r.ask_note, r.note_for) {
                let res = sqlx::query(
                    "INSERT INTO messenger_messages (bot_id, chat, message_id, principal_id, namespace_id, reply, created_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7) ON CONFLICT DO NOTHING",
                )
                .bind(&bot.id)
                .bind(&m.chat)
                .bind(&id)
                .bind(&principal)
                .bind(&ns)
                .bind(Json(json!({ "note_for": action })))
                .bind(hub.now())
                .execute(&hub.pool)
                .await;
                if let Err(e) = res {
                    tracing::warn!(error = %e, "remembering a reason prompt");
                }
            }
        }
        Err(e) => tracing::warn!(bot = %bot.id, error = %e, "replying in a messenger"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        assert_eq!(link_command("/start ABC"), Some("ABC"));
        assert_eq!(link_command("/link@concord_bot ABC"), Some("ABC"));
        assert_eq!(link_command("link  ABC"), Some("ABC"));
        assert_eq!(link_command("/start"), None);
        assert_eq!(link_command("accept"), None);
        assert!(Act::Negotiation { ns: "n".into(), id: "N-1".into(), round: 1, accept: false }.needs_note());
        assert!(!Act::Secret { ns: "n".into(), request_id: "SR-1".into(), approve: false }.needs_note());
    }
}
