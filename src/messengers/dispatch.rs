//! From the event log to the messengers: who hears about what, delivery with retries, polling.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use sqlx::types::Json;
use time::OffsetDateTime;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::inbound::{self, Act};
use super::{BotRow, Button, OutMsg, Prefs, TError, Transport, effective, truncate};
use crate::clock::rfc3339;
use crate::error::Result;
use crate::hub::Hub;
use crate::model::{Negotiation, NegotiationStatus, Task, TaskStatus};

const BATCH: i64 = 200;
const ACTION_DAYS: i64 = 3;
const MAX_ATTEMPTS: i32 = 8;

#[derive(sqlx::FromRow)]
struct EventRow {
    seq: i64,
    actor: String,
    kind: String,
    entity: Option<String>,
    audience: Option<Json<Vec<String>>>,
    summary: String,
    data: Json<Value>,
}

#[derive(sqlx::FromRow)]
struct LinkRow {
    principal_id: String,
    bot_id: String,
    chat: String,
    human: bool,
}

#[derive(sqlx::FromRow)]
struct ChannelRow {
    bot_id: String,
    chat: String,
    events: Json<Vec<String>>,
}

struct Ctx {
    ns: String,
    ns_name: String,
    url: String,
    links: Vec<LinkRow>,
    prefs: HashMap<String, Prefs>,
    channels: Vec<ChannelRow>,
}

enum Actionable {
    Negotiation(Negotiation),
    Review(Task),
    Secret(String),
    /// New work for the person: take it (themselves or a model) or decline it. `held`: it is
    /// already theirs (given to them), so only routing to a model or declining makes sense.
    Offer {
        task: Task,
        held: bool,
    },
}

/// What one person gets for one event.
struct Note {
    category: &'static str,
    actionable: Option<Actionable>,
    extra: String,
    comment: Option<Value>,
}

fn untrusted_text(v: &Value) -> Option<String> {
    v["untrusted_text"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(|t| truncate(t, 500))
}

/// Turns new events of every namespace into messenger messages. Returns how many were queued.
/// Starts every namespace without a cursor at its current position: history is not replayed.
pub async fn init_cursors(pool: &sqlx::PgPool) -> Result<()> {
    sqlx::query(
        "INSERT INTO notify_cursors (namespace_id, seq) SELECT id, event_seq FROM namespaces ON CONFLICT DO NOTHING",
    )
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn dispatch(hub: &Hub) -> Result<usize> {
    init_cursors(&hub.pool).await?;
    let due: Vec<(String,)> = sqlx::query_as(
        "SELECT n.id FROM namespaces n JOIN notify_cursors c ON c.namespace_id = n.id WHERE n.event_seq > c.seq",
    )
    .fetch_all(&hub.pool)
    .await?;
    let mut n = 0;
    for (ns,) in due {
        loop {
            match dispatch_ns(hub, &ns).await {
                Ok((queued, more)) => {
                    n += queued;
                    if !more {
                        break;
                    }
                }
                Err(e) => {
                    tracing::warn!(namespace = %ns, error = %e, "messenger dispatch");
                    break;
                }
            }
        }
    }
    Ok(n)
}

async fn dispatch_ns(hub: &Hub, ns: &str) -> Result<(usize, bool)> {
    let mut tx = hub.pool.begin().await?;
    let cursor: Option<(i64,)> =
        sqlx::query_as("SELECT seq FROM notify_cursors WHERE namespace_id = $1 FOR UPDATE SKIP LOCKED")
            .bind(ns)
            .fetch_optional(&mut *tx)
            .await?;
    let Some((cursor,)) = cursor else { return Ok((0, false)) };
    let events: Vec<EventRow> = sqlx::query_as(
        "SELECT seq, actor, kind, entity, audience, summary, data FROM events
         WHERE namespace_id = $1 AND seq > $2 ORDER BY seq LIMIT $3",
    )
    .bind(ns)
    .bind(cursor)
    .bind(BATCH)
    .fetch_all(&mut *tx)
    .await?;
    let Some(last) = events.last().map(|e| e.seq) else { return Ok((0, false)) };
    let ctx = load_ctx(hub, &mut tx, ns).await?;
    let mut queued = 0;
    if !ctx.links.is_empty() || !ctx.channels.is_empty() {
        for e in &events {
            queued += fan_out(hub, &mut tx, &ctx, e).await?;
        }
    }
    sqlx::query("UPDATE notify_cursors SET seq = $2 WHERE namespace_id = $1")
        .bind(ns)
        .bind(last)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((queued, events.len() as i64 == BATCH))
}

async fn load_ctx(hub: &Hub, conn: &mut sqlx::PgConnection, ns: &str) -> Result<Ctx> {
    let (ns_name,): (String,) =
        sqlx::query_as("SELECT name FROM namespaces WHERE id = $1").bind(ns).fetch_one(&mut *conn).await?;
    let links: Vec<LinkRow> = sqlx::query_as(
        "SELECT l.principal_id, l.bot_id, l.chat, l.human FROM messenger_links l
         JOIN messenger_bots b ON b.id = l.bot_id
         JOIN members m ON m.namespace_id = $1 AND m.id = l.principal_id AND m.active
         WHERE b.enabled AND (b.namespace_id IS NULL OR b.namespace_id = $1)
         ORDER BY l.created_at",
    )
    .bind(ns)
    .fetch_all(&mut *conn)
    .await?;
    let people: Vec<String> =
        links.iter().map(|l| l.principal_id.clone()).collect::<HashSet<_>>().into_iter().collect();
    type PrefRow = (String, String, Json<Vec<String>>, bool, bool);
    let rows: Vec<PrefRow> = sqlx::query_as(
        "SELECT principal_id, namespace, events, allow_replies, muted FROM notification_prefs
         WHERE principal_id = ANY($1) AND namespace IN ('*', $2)",
    )
    .bind(&people)
    .bind(ns)
    .fetch_all(&mut *conn)
    .await?;
    let mut prefs = HashMap::new();
    for p in &people {
        let mine: Vec<(String, Prefs)> = rows
            .iter()
            .filter(|r| &r.0 == p)
            .map(|r| (r.1.clone(), Prefs { events: r.2.0.clone(), allow_replies: r.3, muted: r.4 }))
            .collect();
        prefs.insert(p.clone(), effective(&mine, ns));
    }
    let channels: Vec<ChannelRow> = sqlx::query_as(
        "SELECT c.bot_id, c.chat, c.events FROM messenger_channels c JOIN messenger_bots b ON b.id = c.bot_id
         WHERE c.namespace_id = $1 AND c.enabled AND b.enabled",
    )
    .bind(ns)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Ctx {
        ns: ns.to_string(),
        ns_name,
        url: hub.public_url().trim_end_matches('/').to_string(),
        links,
        prefs,
        channels,
    })
}

async fn load_negotiation(conn: &mut sqlx::PgConnection, ns: &str, id: &str) -> Result<Option<Negotiation>> {
    Ok(sqlx::query_as("SELECT * FROM negotiations WHERE namespace_id = $1 AND id = $2")
        .bind(ns)
        .bind(id)
        .fetch_optional(conn)
        .await?)
}

async fn load_task(conn: &mut sqlx::PgConnection, ns: &str, id: &str) -> Result<Option<Task>> {
    Ok(sqlx::query_as("SELECT * FROM tasks WHERE namespace_id = $1 AND id = $2")
        .bind(ns)
        .bind(id)
        .fetch_optional(conn)
        .await?)
}

async fn area_owner(conn: &mut sqlx::PgConnection, ns: &str, area: Option<&str>) -> Result<Option<String>> {
    let Some(area) = area else { return Ok(None) };
    let row: Option<(Option<String>,)> =
        sqlx::query_as("SELECT owner FROM areas WHERE namespace_id = $1 AND name = $2")
            .bind(ns)
            .bind(area)
            .fetch_optional(conn)
            .await?;
    Ok(row.and_then(|r| r.0))
}

/// Facts about the event's subject, loaded once per event.
struct Subject {
    negotiation: Option<Negotiation>,
    /// Tasks a negotiation is about: (id, title).
    titles: Vec<(String, String)>,
    task: Option<Task>,
    task_owner: Option<String>,
    secret_rationale: Option<String>,
    secret_pending: bool,
    /// People who declined the task.
    declined_by: Vec<String>,
    /// The tracker issue of the task: (key, url).
    tracker: Option<(String, String)>,
    /// Namespace admins, for escalations they can settle (loaded for those events only).
    admins: Vec<String>,
}

async fn subject(conn: &mut sqlx::PgConnection, ns: &str, e: &EventRow) -> Result<Subject> {
    let mut s = Subject {
        negotiation: None,
        titles: vec![],
        task: None,
        task_owner: None,
        secret_rationale: None,
        secret_pending: false,
        declined_by: vec![],
        tracker: None,
        admins: vec![],
    };
    let entity = e.entity.as_deref();
    if e.kind == "negotiation.escalated" {
        let rows: Vec<(String,)> =
            sqlx::query_as("SELECT id FROM members WHERE namespace_id = $1 AND active AND role = 'admin'")
                .bind(ns)
                .fetch_all(&mut *conn)
                .await?;
        s.admins = rows.into_iter().map(|(id,)| id).collect();
    }
    if e.kind.starts_with("negotiation.") || e.kind == "decision.recorded" {
        if let Some(id) = entity {
            s.negotiation = load_negotiation(&mut *conn, ns, id).await?;
        }
        if let Some(n) = &s.negotiation {
            let ids: Vec<String> =
                n.targets.0.iter().filter_map(|t| t.strip_prefix("task:")).map(String::from).collect();
            if !ids.is_empty() {
                s.titles =
                    sqlx::query_as("SELECT id, title FROM tasks WHERE namespace_id = $1 AND id = ANY($2) ORDER BY id")
                        .bind(ns)
                        .bind(&ids)
                        .fetch_all(&mut *conn)
                        .await?;
            }
        }
    } else if e.kind.starts_with("task.") {
        if let Some(id) = entity {
            s.task = load_task(&mut *conn, ns, id).await?;
            let area = s.task.as_ref().and_then(|t| t.area.clone());
            s.task_owner = area_owner(&mut *conn, ns, area.as_deref()).await?;
            if matches!(e.kind.as_str(), "task.imported" | "task.created" | "task.accepted" | "task.assigned") {
                let rows: Vec<(String,)> =
                    sqlx::query_as("SELECT principal_id FROM task_declines WHERE namespace_id = $1 AND task_id = $2")
                        .bind(ns)
                        .bind(id)
                        .fetch_all(&mut *conn)
                        .await?;
                s.declined_by = rows.into_iter().map(|(p,)| p).collect();
                s.tracker = crate::ops::offers::tracker_link(&mut *conn, ns, id).await?;
            }
        }
    } else if e.kind == "secret.update_requested"
        && let Some(id) = e.data["request_id"].as_str()
    {
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT status, rationale FROM secret_requests WHERE namespace_id = $1 AND id = $2")
                .bind(ns)
                .bind(id)
                .fetch_optional(conn)
                .await?;
        if let Some((status, rationale)) = row {
            s.secret_pending = status == "pending";
            s.secret_rationale = Some(truncate(&rationale, 500));
        }
    }
    Ok(s)
}

fn classify(e: &EventRow, s: &Subject, p: &str) -> Option<Note> {
    if let Some(aud) = &e.audience
        && !aud.0.iter().any(|a| a == p)
    {
        return None;
    }
    let own = e.actor == p;
    let other = |category: &'static str| {
        (!own).then_some(Note { category, actionable: None, extra: String::new(), comment: None })
    };
    let kind = e.kind.as_str();
    if let Some(n) = &s.negotiation
        && kind.starts_with("negotiation.")
    {
        let counter = e.data["action"] == "counter";
        let fresh = matches!(kind, "negotiation.opened" | "negotiation.escalated") || counter;
        let comment = json!({ "to": (n.proposer != p).then(|| n.proposer.clone()), "negotiation_id": n.id });
        if fresh && n.status() != NegotiationStatus::Closed && n.awaiting().iter().any(|a| a == p) {
            let mut extra = String::new();
            if !s.titles.is_empty() {
                let list: Vec<String> =
                    s.titles.iter().map(|(id, t)| format!("{id} \u{201c}{}\u{201d}", truncate(t, 120))).collect();
                extra.push_str(&format!("\nTasks: {}", list.join("; ")));
            }
            extra.push_str(&format!("\nRisk: {}. Answer by {}.", n.risk, rfc3339(n.deadline)));
            if n.status() == NegotiationStatus::Escalated {
                extra.push_str("\nEscalated: your agent waits for your own decision.");
            }
            if let Some(t) = untrusted_text(&e.data["rationale"]).or_else(|| untrusted_text(&e.data["note"])) {
                extra.push_str(&format!("\nWhy ({}): {t}", e.actor));
            }
            return Some(Note {
                category: "attention",
                actionable: Some(Actionable::Negotiation(n.clone())),
                extra,
                comment: Some(comment),
            });
        }
        let mine = n.proposer == p || n.participants.0.iter().any(|x| x == p);
        // Escalated between others (often AI accounts with no human to ask): admins can settle it.
        if kind == "negotiation.escalated" && !mine && s.admins.iter().any(|x| x == p) {
            return Some(Note {
                category: "attention",
                actionable: None,
                extra: format!(
                    "\nEscalated between {}. As a namespace admin you can settle it in Inbox: apply one round's offer, or keep things as they are.",
                    n.participants.0.join(", ")
                ),
                comment: None,
            });
        }
        return other(if mine { "my_tasks" } else { "everything" }).map(|mut note| {
            note.comment = mine.then_some(comment);
            note
        });
    }
    if let Some(t) = &s.task
        && let Some(held) = offer_for(e, t, s, p)
    {
        return Some(Note {
            category: "attention",
            actionable: Some(Actionable::Offer { task: t.clone(), held }),
            extra: task_text(t, s.tracker.as_ref()),
            comment: Some(json!({ "to": (e.actor != p).then(|| e.actor.clone()), "task_id": t.id })),
        });
    }
    if kind == "task.submit"
        && let Some(t) = &s.task
        && t.status() == TaskStatus::Review
        && t.assignee.as_deref() != Some(p)
        && (t.created_by == p || s.task_owner.as_deref() == Some(p))
    {
        let mut extra = "\nReview it: approve, or request changes.".to_string();
        if let Some(n) = untrusted_text(&e.data["note"]) {
            extra.push_str(&format!("\nNote ({}): {n}", e.actor));
        }
        let comment = json!({ "to": t.assignee, "task_id": t.id });
        return Some(Note {
            category: "attention",
            actionable: Some(Actionable::Review(t.clone())),
            extra,
            comment: Some(comment),
        });
    }
    if kind == "secret.update_requested" {
        let id = e.data["request_id"].as_str()?.to_string();
        let extra = s.secret_rationale.as_deref().map(|r| format!("\nWhy: {r}")).unwrap_or_default();
        return Some(Note {
            category: "attention",
            actionable: s.secret_pending.then_some(Actionable::Secret(id)),
            extra,
            comment: None,
        });
    }
    if kind == "secret.update_decided" {
        return Some(Note { category: "my_tasks", actionable: None, extra: String::new(), comment: None });
    }
    if kind == "message" {
        let mut note = other("messages")?;
        if let Some(t) = untrusted_text(&e.data["message"]) {
            note.extra = format!("\n{t}");
        }
        note.comment =
            Some(json!({ "to": e.actor, "task_id": e.data["task_id"], "negotiation_id": e.data["negotiation_id"] }));
        return Some(note);
    }
    if kind.starts_with("task.") {
        let t = s.task.as_ref();
        let mine = t.is_some_and(|t| t.assignee.as_deref() == Some(p) || t.created_by == p);
        let area = matches!(kind, "task.created" | "task.proposed" | "task.imported" | "task.accepted")
            && s.task_owner.as_deref() == Some(p);
        let mut note = other(if mine {
            "my_tasks"
        } else if area {
            "area"
        } else {
            "everything"
        })?;
        if let Some(n) = untrusted_text(&e.data["note"]) {
            note.extra = format!("\nNote ({}): {n}", e.actor);
        }
        if let Some(t) = t {
            let to = if e.actor != p { Some(e.actor.clone()) } else { t.assignee.clone() };
            note.comment = Some(json!({ "to": to, "task_id": t.id }));
        }
        return Some(note);
    }
    if kind.starts_with("plan.")
        || kind.starts_with("milestone.")
        || kind.starts_with("namespace.")
        || kind == "decision.recorded"
        || kind == "area.set"
    {
        return other("plan");
    }
    other("everything")
}

/// Whether this event offers `t` to `p`: new open work in their area (`Some(false)`), or work
/// just given to them (`Some(true)`). Declined tasks are not offered again.
fn offer_for(e: &EventRow, t: &Task, s: &Subject, p: &str) -> Option<bool> {
    if s.declined_by.iter().any(|d| d == p) {
        return None;
    }
    match e.kind.as_str() {
        "task.imported" | "task.created" | "task.accepted"
            if t.status() == TaskStatus::Open
                && s.task_owner.as_deref() == Some(p)
                && (e.actor != p || e.kind == "task.imported") =>
        {
            Some(false)
        }
        "task.assigned"
            if e.data["to"].as_str() == Some(p)
                && t.assignee.as_deref() == Some(p)
                && t.status() == TaskStatus::Claimed =>
        {
            Some(true)
        }
        _ => None,
    }
}

/// The task's own words for a notification (they were written by someone else).
fn task_text(t: &Task, tracker: Option<&(String, String)>) -> String {
    let mut out = format!("\n{} · {} · {}", t.kind, t.priority, t.area.as_deref().unwrap_or("shared"));
    if !t.description.trim().is_empty() {
        out.push_str(&format!("\n\n{}", truncate(t.description.trim(), 600)));
    }
    if !t.acceptance.trim().is_empty() {
        out.push_str(&format!("\n\nDone when: {}", truncate(t.acceptance.trim(), 300)));
    }
    if let Some((key, url)) = tracker {
        out.push_str(&format!("\n\nTracker: {key} {url}"));
    }
    out
}

fn channel_category(kind: &str) -> &'static str {
    if kind.starts_with("task.") {
        "tasks"
    } else if kind.starts_with("negotiation.") || kind == "decision.recorded" {
        "negotiations"
    } else if kind.starts_with("plan.")
        || kind.starts_with("milestone.")
        || kind.starts_with("namespace.")
        || kind == "area.set"
    {
        "plan"
    } else if kind == "message" {
        "messages"
    } else {
        "everything"
    }
}

fn link_for(ctx: &Ctx, e: &EventRow, attention: bool) -> String {
    let ns = &ctx.ns;
    if attention {
        return format!("{}/#/inbox", ctx.url);
    }
    match (e.kind.as_str(), e.entity.as_deref()) {
        (k, Some(id)) if k.starts_with("task.") => format!("{}/#/ns/{ns}/task/{id}", ctx.url),
        (k, Some(id)) if k.starts_with("negotiation.") || k == "decision.recorded" => {
            format!("{}/#/ns/{ns}/negotiations/{id}", ctx.url)
        }
        ("message", _) if e.data["task_id"].is_string() => {
            format!("{}/#/ns/{ns}/task/{}", ctx.url, e.data["task_id"].as_str().unwrap_or(""))
        }
        _ => format!("{}/#/ns/{ns}", ctx.url),
    }
}

/// Buttons for an actionable note: (button, needs a human-linked account).
async fn buttons(
    conn: &mut sqlx::PgConnection,
    ctx: &Ctx,
    p: &str,
    a: &Actionable,
    now: OffsetDateTime,
) -> Result<Vec<(Button, bool)>> {
    let group = inbound::new_id();
    let expires = now + time::Duration::days(ACTION_DAYS);
    let ns = ctx.ns.clone();
    let specs: Vec<(&str, &str, bool, Act, bool)> = match a {
        Actionable::Negotiation(n) => vec![
            (
                "Accept",
                "accept",
                false,
                Act::Negotiation { ns: ns.clone(), id: n.id.clone(), round: n.round, accept: true },
                false,
            ),
            ("Reject", "reject", true, Act::Negotiation { ns, id: n.id.clone(), round: n.round, accept: false }, false),
        ],
        Actionable::Review(t) => vec![
            ("Approve", "approve", false, Act::Review { ns: ns.clone(), task_id: t.id.clone(), approve: true }, false),
            ("Request changes", "changes", true, Act::Review { ns, task_id: t.id.clone(), approve: false }, false),
        ],
        Actionable::Secret(id) => vec![
            ("Approve", "approve", false, Act::Secret { ns: ns.clone(), request_id: id.clone(), approve: true }, true),
            ("Reject", "reject", true, Act::Secret { ns, request_id: id.clone(), approve: false }, false),
        ],
        Actionable::Offer { .. } => vec![],
    };
    let mut out = vec![];
    for (label, word, danger, act, human_only) in specs {
        let action = inbound::create_action(&mut *conn, p, &group, act, expires).await?;
        out.push((Button { label: label.into(), action, word: word.into(), danger }, human_only));
    }
    if let Actionable::Offer { task, held } = a {
        // With several models: "Auto" (the coordinating one) and each model; else just "Take".
        let models: Vec<(String, String)> = sqlx::query_as(
            "SELECT id, label FROM agents WHERE principal_id = $1 AND active ORDER BY priority, id LIMIT 3",
        )
        .bind(p)
        .fetch_all(&mut *conn)
        .await?;
        let take = |agent: Option<String>| Act::Take { ns: ctx.ns.clone(), task_id: task.id.clone(), agent };
        let mut specs: Vec<(String, String, Act, bool)> = vec![];
        if models.len() >= 2 {
            specs.push(("Auto".into(), "auto".into(), take(None), false));
            for (id, label) in &models {
                let name = if label.trim().is_empty() { id.clone() } else { truncate(label.trim(), 30) };
                specs.push((name, id.clone(), take(Some(id.clone())), false));
            }
        } else if !held {
            specs.push(("Take".into(), "take".into(), take(None), false));
        }
        specs.push((
            "Decline".into(),
            "decline".into(),
            Act::Decline { ns: ctx.ns.clone(), task_id: task.id.clone() },
            true,
        ));
        for (label, word, act, danger) in specs {
            let action = inbound::create_action(&mut *conn, p, &group, act, expires).await?;
            out.push((Button { label, action, word, danger }, false));
        }
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
async fn enqueue(
    conn: &mut sqlx::PgConnection,
    bot: &str,
    chat: &str,
    principal: Option<&str>,
    ns: &str,
    entity: Option<&str>,
    msg: &OutMsg,
    dedup: &str,
    now: OffsetDateTime,
) -> Result<u64> {
    let r = sqlx::query(
        "INSERT INTO messenger_outbox (bot_id, chat, principal_id, namespace_id, entity, message, dedup_key, next_attempt_at, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $8) ON CONFLICT (dedup_key) DO NOTHING",
    )
    .bind(bot)
    .bind(chat)
    .bind(principal)
    .bind(ns)
    .bind(entity)
    .bind(Json(msg))
    .bind(dedup)
    .bind(now)
    .execute(conn)
    .await?;
    Ok(r.rows_affected())
}

async fn fan_out(hub: &Hub, conn: &mut sqlx::PgConnection, ctx: &Ctx, e: &EventRow) -> Result<usize> {
    let now = hub.now();
    let s = subject(&mut *conn, &ctx.ns, e).await?;
    let mut queued = 0;
    let mut people: Vec<&str> = vec![];
    for l in &ctx.links {
        if !people.contains(&l.principal_id.as_str()) {
            people.push(&l.principal_id);
        }
    }
    for p in people {
        let prefs = ctx.prefs.get(p).cloned().unwrap_or_default();
        let Some(note) = classify(e, &s, p) else { continue };
        if !prefs.wants(note.category) {
            continue;
        }
        let attention = note.category == "attention";
        let mut text = format!("{}: {}{}", ctx.ns_name, e.summary, note.extra);
        let actions = match (&note.actionable, prefs.allow_replies) {
            (Some(a), true) => buttons(&mut *conn, ctx, p, a, now).await?,
            (Some(_), false) => {
                text.push_str("\n(Answer in concord, or turn on answering from the messenger in Settings.)");
                vec![]
            }
            _ => vec![],
        };
        for l in ctx.links.iter().filter(|l| l.principal_id == p) {
            let mine: Vec<Button> =
                actions.iter().filter(|(_, human)| !human || l.human).map(|(b, _)| b.clone()).collect();
            let mut reply = json!({});
            if prefs.allow_replies {
                if !mine.is_empty() {
                    reply["commands"] = json!(
                        mine.iter().map(|b| (b.word.clone(), json!(b.action))).collect::<serde_json::Map<_, _>>()
                    );
                }
                if let Some(c) = &note.comment {
                    reply["comment"] = c.clone();
                }
            }
            let msg = OutMsg {
                text: text.clone(),
                link: Some(link_for(ctx, e, attention)),
                buttons: mine,
                reply: (reply != json!({})).then_some(reply),
                force_reply: false,
            };
            let dedup = format!("{}:{}:{}:{}", ctx.ns, e.seq, l.bot_id, l.chat);
            queued += enqueue(&mut *conn, &l.bot_id, &l.chat, Some(p), &ctx.ns, e.entity.as_deref(), &msg, &dedup, now)
                .await? as usize;
        }
    }
    if e.audience.is_none() {
        let category = channel_category(&e.kind);
        for c in &ctx.channels {
            if !c.events.0.iter().any(|x| x == category || x == "everything") {
                continue;
            }
            let msg =
                OutMsg { text: truncate(&e.summary, 1500), link: Some(link_for(ctx, e, false)), ..Default::default() };
            let dedup = format!("{}:{}:{}:{}", ctx.ns, e.seq, c.bot_id, c.chat);
            queued += enqueue(&mut *conn, &c.bot_id, &c.chat, None, &ctx.ns, e.entity.as_deref(), &msg, &dedup, now)
                .await? as usize;
        }
    }
    Ok(queued)
}

// ---------- delivery ----------

#[derive(sqlx::FromRow)]
struct OutRow {
    id: i64,
    bot_id: String,
    chat: String,
    principal_id: Option<String>,
    namespace_id: String,
    entity: Option<String>,
    message: Json<OutMsg>,
    attempts: i32,
}

/// Sends what is due. Returns how many messages went out.
pub async fn deliver(hub: &Hub) -> Result<usize> {
    let now = hub.now();
    let rows: Vec<OutRow> = sqlx::query_as(
        "UPDATE messenger_outbox SET next_attempt_at = $1 + interval '5 minutes', attempts = attempts + 1
         WHERE id IN (SELECT id FROM messenger_outbox WHERE done_at IS NULL AND next_attempt_at <= $1
                      ORDER BY id LIMIT 100 FOR UPDATE SKIP LOCKED)
         RETURNING id, bot_id, chat, principal_id, namespace_id, entity, message, attempts",
    )
    .bind(now)
    .fetch_all(&hub.pool)
    .await?;
    let mut rows = rows;
    rows.sort_by_key(|r| r.id);
    let mut transports: HashMap<String, Option<Box<dyn Transport>>> = HashMap::new();
    let mut limited: HashMap<String, u64> = HashMap::new();
    let mut sent = 0;
    for r in rows {
        if !transports.contains_key(&r.bot_id) {
            let t = match super::load_bot(&hub.pool, &r.bot_id).await {
                Ok(b) if b.enabled => b.transport(hub).ok(),
                _ => None,
            };
            transports.insert(r.bot_id.clone(), t);
        }
        let Some(t) = transports.get(&r.bot_id).and_then(|t| t.as_ref()) else {
            finish(hub, r.id, Some("the bot is switched off or removed")).await?;
            continue;
        };
        if let Some(wait) = limited.get(&r.bot_id) {
            retry_in(hub, r.id, *wait, true).await?;
            continue;
        }
        match t.send(&r.chat, &r.message.0).await {
            Ok(message_id) => {
                sent += 1;
                finish(hub, r.id, None).await?;
                let reply = r.message.0.reply.clone().unwrap_or_else(|| json!({}));
                sqlx::query(
                    "INSERT INTO messenger_messages (bot_id, chat, message_id, principal_id, namespace_id, entity, reply, created_at)
                     VALUES ($1, $2, $3, $4, $5, $6, $7, $8) ON CONFLICT DO NOTHING",
                )
                .bind(&r.bot_id)
                .bind(&r.chat)
                .bind(&message_id)
                .bind(&r.principal_id)
                .bind(&r.namespace_id)
                .bind(&r.entity)
                .bind(Json(reply))
                .bind(now)
                .execute(&hub.pool)
                .await?;
                sqlx::query("UPDATE messenger_bots SET last_ok_at = $2 WHERE id = $1")
                    .bind(&r.bot_id)
                    .bind(now)
                    .execute(&hub.pool)
                    .await?;
            }
            Err(TError::RateLimited(s)) => {
                limited.insert(r.bot_id.clone(), s);
                retry_in(hub, r.id, s, true).await?;
            }
            Err(TError::Temporary(err)) if r.attempts < MAX_ATTEMPTS => {
                let wait = (15u64 << r.attempts.clamp(0, 8)).min(3600);
                sqlx::query("UPDATE messenger_outbox SET last_error = $2 WHERE id = $1")
                    .bind(r.id)
                    .bind(&err)
                    .execute(&hub.pool)
                    .await?;
                retry_in(hub, r.id, wait, false).await?;
            }
            Err(e) => {
                let err = e.to_string();
                tracing::warn!(bot = %r.bot_id, error = %err, "messenger delivery gave up");
                finish(hub, r.id, Some(&err)).await?;
                sqlx::query("UPDATE messenger_bots SET last_error = $2 WHERE id = $1")
                    .bind(&r.bot_id)
                    .bind(&err)
                    .execute(&hub.pool)
                    .await?;
            }
        }
    }
    Ok(sent)
}

async fn finish(hub: &Hub, id: i64, error: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE messenger_outbox SET done_at = $2, last_error = COALESCE($3, last_error) WHERE id = $1")
        .bind(id)
        .bind(hub.now())
        .bind(error)
        .execute(&hub.pool)
        .await?;
    Ok(())
}

/// `uncounted`: a rate limit is not a failed attempt.
async fn retry_in(hub: &Hub, id: i64, secs: u64, uncounted: bool) -> Result<()> {
    sqlx::query(
        "UPDATE messenger_outbox SET next_attempt_at = $2, attempts = attempts - CASE WHEN $3 THEN 1 ELSE 0 END WHERE id = $1",
    )
    .bind(id)
    .bind(hub.now() + time::Duration::seconds(secs as i64))
    .bind(uncounted)
    .execute(&hub.pool)
    .await?;
    Ok(())
}

// ---------- polling ----------

const LEASE_SECS: i64 = 90;

/// One long poll of a Telegram or Matrix bot, if this instance holds (or takes) its lease.
/// Returns false when another instance polls it.
pub async fn poll_once(hub: &Hub, bot_id: &str, instance: &str) -> Result<bool> {
    let now = hub.now();
    let bot: Option<BotRow> = sqlx::query_as(
        "UPDATE messenger_bots SET poll_owner = $2, poll_lease_until = $3
         WHERE id = $1 AND enabled AND kind IN ('telegram', 'matrix')
           AND (poll_owner IS NULL OR poll_owner = $2 OR poll_lease_until IS NULL OR poll_lease_until < $4)
         RETURNING *",
    )
    .bind(bot_id)
    .bind(instance)
    .bind(now + time::Duration::seconds(LEASE_SECS))
    .bind(now)
    .fetch_optional(&hub.pool)
    .await?;
    let Some(bot) = bot else { return Ok(false) };
    let t = bot.transport(hub)?;
    let timeout = bot.config().poll_timeout_secs.unwrap_or(25).clamp(0, 50);
    match t.poll(&bot.poll_state.0, timeout).await {
        Ok((updates, state)) => {
            for m in updates {
                inbound::process(hub, &bot, t.as_ref(), m).await;
            }
            sqlx::query(
                "UPDATE messenger_bots SET poll_state = $3, last_ok_at = $4, last_error = NULL WHERE id = $1 AND poll_owner = $2",
            )
            .bind(&bot.id)
            .bind(instance)
            .bind(Json(state))
            .bind(hub.now())
            .execute(&hub.pool)
            .await?;
        }
        Err(e) => {
            sqlx::query("UPDATE messenger_bots SET last_error = $2 WHERE id = $1")
                .bind(&bot.id)
                .bind(e.to_string())
                .execute(&hub.pool)
                .await?;
            if let TError::RateLimited(s) = e {
                tokio::time::sleep(Duration::from_secs(s.min(60))).await;
            } else {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
    Ok(true)
}

async fn release(hub: &Hub, bot_id: &str, instance: &str) {
    let _ = sqlx::query(
        "UPDATE messenger_bots SET poll_owner = NULL, poll_lease_until = NULL WHERE id = $1 AND poll_owner = $2",
    )
    .bind(bot_id)
    .bind(instance)
    .execute(&hub.pool)
    .await;
}

async fn poll_loop(hub: Arc<Hub>, bot_id: String, instance: String, cancel: CancellationToken) {
    loop {
        let res = tokio::select! {
            _ = cancel.cancelled() => break,
            r = poll_once(&hub, &bot_id, &instance) => r,
        };
        let pause = match res {
            Ok(true) => Duration::ZERO,
            Ok(false) => Duration::from_secs(15),
            Err(e) => {
                tracing::warn!(bot = %bot_id, error = %e, "messenger polling");
                Duration::from_secs(10)
            }
        };
        if !pause.is_zero() {
            tokio::select! {
                _ = cancel.cancelled() => break,
                _ = tokio::time::sleep(pause) => {}
            }
        }
    }
    release(&hub, &bot_id, &instance).await;
}

/// Drops what is no longer needed: used and expired buttons, old messages, delivered outbox rows.
pub async fn sweep(hub: &Hub) -> Result<()> {
    let now = hub.now();
    sqlx::query("DELETE FROM messenger_link_codes WHERE expires_at < $1").bind(now).execute(&hub.pool).await?;
    sqlx::query("DELETE FROM messenger_actions WHERE expires_at < $1")
        .bind(now - time::Duration::days(1))
        .execute(&hub.pool)
        .await?;
    sqlx::query("DELETE FROM messenger_messages WHERE created_at < $1")
        .bind(now - time::Duration::days(30))
        .execute(&hub.pool)
        .await?;
    sqlx::query("DELETE FROM messenger_outbox WHERE done_at < $1")
        .bind(now - time::Duration::days(7))
        .execute(&hub.pool)
        .await?;
    Ok(())
}

/// Background loop: dispatch and deliver every `every`, keep one poller per polling bot.
pub async fn run(hub: Arc<Hub>, every: Duration, cancel: CancellationToken) {
    let instance = format!("i_{}", inbound::new_id());
    let mut pollers: HashMap<String, (JoinHandle<()>, CancellationToken)> = HashMap::new();
    let mut ticks: u64 = 0;
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = tokio::time::sleep(every) => {}
        }
        if let Err(e) = dispatch(&hub).await {
            tracing::warn!(error = %e, "messenger dispatch loop");
        }
        if let Err(e) = deliver(&hub).await {
            tracing::warn!(error = %e, "messenger delivery loop");
        }
        let polling: Vec<(String,)> =
            sqlx::query_as("SELECT id FROM messenger_bots WHERE enabled AND kind IN ('telegram', 'matrix')")
                .fetch_all(&hub.pool)
                .await
                .unwrap_or_default();
        let want: HashSet<String> = polling.into_iter().map(|r| r.0).collect();
        pollers.retain(|id, (handle, token)| {
            let keep = want.contains(id) && !handle.is_finished();
            if !keep {
                token.cancel();
            }
            keep
        });
        for id in want {
            if let std::collections::hash_map::Entry::Vacant(slot) = pollers.entry(id) {
                let token = cancel.child_token();
                let handle = tokio::spawn(poll_loop(hub.clone(), slot.key().clone(), instance.clone(), token.clone()));
                slot.insert((handle, token));
            }
        }
        ticks += 1;
        if ticks % 300 == 1
            && let Err(e) = sweep(&hub).await
        {
            tracing::warn!(error = %e, "messenger sweep");
        }
    }
    for (_, (handle, token)) in pollers {
        token.cancel();
        let _ = handle.await;
    }
}
