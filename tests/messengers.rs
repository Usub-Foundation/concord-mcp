//! Messengers against fake Telegram, Slack, Discord and Matrix APIs: linking, notifications,
//! answering with buttons, reasons and replies, namespace channels, retries, polling leases.

mod common;

use common::fake::{Call, Fake};
use common::{Env, NS};
use concord_mcp::messengers::{self, dispatch};
use ed25519_dalek::{Signer, SigningKey};
use serde_json::{Value, json};
use sqlx::PgPool;

async fn add_bot(env: &Env, spec: Value) -> String {
    let v = messengers::create_bot(&env.hub, None, "operator", serde_json::from_value(spec).unwrap()).await.unwrap();
    let id = v["id"].as_str().unwrap().to_string();
    let t = messengers::test_bot(&env.hub, &id).await.unwrap();
    assert_eq!(t["ok"], true, "{t:#}");
    id
}

async fn pump(env: &Env) {
    dispatch::dispatch(&env.hub).await.unwrap();
    dispatch::deliver(&env.hub).await.unwrap();
}

async fn poll(env: &Env, bot: &str) {
    assert!(dispatch::poll_once(&env.hub, bot, "test").await.unwrap());
}

async fn session(env: &Env, who: &str) -> String {
    let (_, sid) = env.rest().login(&env.tokens[who]).await;
    format!("cookie:{}", sid.unwrap())
}

async fn code(env: &Env, cred: &str, bot: &str) -> Value {
    let (status, v) = env.rest().call("POST", "/api/v1/me/messengers/code", cred, Some(json!({ "bot_id": bot }))).await;
    assert_eq!(status, 200, "{v:#}");
    v
}

async fn replies_on(env: &Env, cred: &str) {
    let (status, v) =
        env.rest().call("PUT", "/api/v1/me/notifications", cred, Some(json!({ "allow_replies": true }))).await;
    assert_eq!(status, 200, "{v:#}");
}

fn tg_text(from: i64, text: &str, reply_to: Option<&str>) -> Value {
    let mut m = json!({ "message_id": 1, "from": { "id": from, "is_bot": false, "username": format!("u{from}") },
                        "chat": { "id": from, "type": "private" }, "text": text });
    if let Some(r) = reply_to {
        m["reply_to_message"] = json!({ "message_id": r.parse::<i64>().unwrap() });
    }
    json!({ "update_id": 1, "message": m })
}

fn tg_press(from: i64, data: &str) -> Value {
    json!({ "update_id": 1, "callback_query": { "id": format!("cb-{data}"), "from": { "id": from },
            "message": { "message_id": 1, "chat": { "id": from } }, "data": data } })
}

fn buttons(c: &Call) -> Vec<(String, String)> {
    c.body["reply_markup"]["inline_keyboard"][0]
        .as_array()
        .map(|row| {
            row.iter()
                .map(|b| (b["text"].as_str().unwrap().to_string(), b["callback_data"].as_str().unwrap().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

fn last(calls: Vec<Call>) -> Call {
    calls.last().cloned().expect("a message was sent")
}

async fn stance(pool: &PgPool, n: &str, who: &str) -> Value {
    let (v,): (Value,) =
        sqlx::query_as("SELECT stances FROM negotiations WHERE id = $1").bind(n).fetch_one(pool).await.unwrap();
    v[who].clone()
}

async fn task_status(pool: &PgPool, t: &str) -> String {
    let (s,): (String,) =
        sqlx::query_as("SELECT status FROM tasks WHERE id = $1").bind(t).fetch_one(pool).await.unwrap();
    s
}

fn negotiation_of(v: &Value) -> String {
    v["proposal"]["negotiation"]["id"].as_str().unwrap_or_else(|| panic!("no proposal in {v:#}")).to_string()
}

#[sqlx::test(migrations = "./migrations")]
async fn telegram_buttons_and_replies(pool: PgPool) {
    let mut env = Env::new(pool.clone()).await;
    let fake = Fake::start().await;
    let rest = env.rest();
    let bot = add_bot(
        &env,
        json!({ "kind": "telegram", "name": "tg", "config": { "api_base": format!("{}/tg", fake.base) }, "secret": { "token": "123:SECRET" } }),
    )
    .await;

    // Only hub admins see hub bots with their settings; people see what they need to link.
    let bob_ui = session(&env, "bob").await;
    assert_eq!(rest.call("GET", "/api/v1/messenger-bots", &bob_ui, None).await.0, 403);
    let (_, mine) = rest.call("GET", "/api/v1/me/messengers", &bob_ui, None).await;
    assert_eq!(mine["bots"][0]["username"], "concord_test_bot", "{mine:#}");
    assert!(!mine.to_string().contains("SECRET"));
    env.add_model("bob", "claude").await;
    let (status, _) = rest
        .call("POST", "/api/v1/me/messengers/code", &env.tokens["bob/claude"], Some(json!({ "bot_id": bot })))
        .await;
    assert_eq!(status, 403, "a model cannot link a messenger for its human");

    // bob links his Telegram account with the deep-link code; codes work once.
    let c = code(&env, &bob_ui, &bot).await;
    let code_str = c["code"].as_str().unwrap().to_string();
    assert_eq!(c["open"], format!("https://t.me/concord_test_bot?start={code_str}"));
    fake.push_update(tg_text(42, &format!("/start {code_str}"), None));
    poll(&env, &bot).await;
    let linked = last(fake.tg_sent(42));
    assert!(linked.body["text"].as_str().unwrap().contains("you are bob"), "{:#}", linked.body);
    fake.push_update(tg_text(77, &format!("/start {code_str}"), None));
    poll(&env, &bot).await;
    assert!(last(fake.tg_sent(77)).body["text"].as_str().unwrap().contains("unknown or expired"));

    // Replies off (the default): the proposal arrives without buttons.
    let alice = env.agent("alice").await;
    alice.ok("create_task", json!({ "title": "Fix navbar", "area": "frontend" })).await;
    pump(&env).await;
    let m = last(fake.tg_sent(42));
    assert!(m.body["text"].as_str().unwrap().contains("Answer in concord"), "{:#}", m.body);
    assert!(buttons(&m).is_empty());
    assert_eq!(
        fake.tg_sent(42).len(),
        2,
        "one message for the proposal (task.proposed is the area group, off by default)"
    );

    // With replies on, bob answers with the buttons.
    replies_on(&env, &bob_ui).await;
    let r = alice.ok("create_task", json!({ "title": "Dark mode", "area": "frontend" })).await;
    let (t2, n2) = (r["task"]["id"].as_str().unwrap().to_string(), negotiation_of(&r));
    pump(&env).await;
    let m = last(fake.tg_sent(42));
    let b = buttons(&m);
    assert_eq!(b.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Accept", "Reject"], "{:#}", m.body);
    assert!(m.body["text"].as_str().unwrap().contains("/#/inbox"));
    // Someone else presses bob's button.
    fake.push_update(tg_press(77, &b[0].1));
    poll(&env, &bot).await;
    let acks = fake.calls_to("/answerCallbackQuery");
    assert!(last(acks).body["text"].as_str().unwrap().contains("not linked"));
    // Reject asks for the reason; the next message completes it.
    fake.push_update(tg_press(42, &b[1].1));
    poll(&env, &bot).await;
    let ask = last(fake.tg_sent(42));
    assert_eq!(ask.body["reply_markup"]["force_reply"], true, "{:#}", ask.body);
    fake.push_update(tg_text(42, "out of scope for this release", None));
    poll(&env, &bot).await;
    assert!(last(fake.tg_sent(42)).body["text"].as_str().unwrap().starts_with(&format!("Rejected {n2}")));
    let s = stance(&pool, &n2, "bob").await;
    assert_eq!(s["stance"], "reject", "{s:#}");
    assert_eq!(s["human_confirmed"], true, "a messenger answer is the human's own");
    fake.push_update(tg_press(42, &b[0].1));
    poll(&env, &bot).await;
    assert_eq!(last(fake.calls_to("/answerCallbackQuery")).body["text"], "Already answered.");
    let _ = t2;

    // Reviews: alice links too; bob submits work in her area; she replies "changes ..." to the message.
    let alice_ui = session(&env, "alice").await;
    let c = code(&env, &alice_ui, &bot).await;
    fake.push_update(tg_text(43, &format!("/start {}", c["code"].as_str().unwrap()), None));
    poll(&env, &bot).await;
    replies_on(&env, &alice_ui).await;
    let bob = env.agent("bob").await;
    let t3 = alice.ok("create_task", json!({ "title": "Webhooks", "area": "backend" })).await["task"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    bob.ok("claim_task", json!({ "task_id": t3 })).await;
    bob.ok("set_task_status", json!({ "task_id": t3, "action": "start" })).await;
    bob.ok("set_task_status", json!({ "task_id": t3, "action": "submit", "note": "ready" })).await;
    pump(&env).await;
    let review = last(fake.tg_sent(43));
    assert_eq!(buttons(&review).iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Approve", "Request changes"]);
    assert!(review.body["text"].as_str().unwrap().contains("Note (bob): ready"), "{:#}", review.body);
    fake.push_update(tg_text(43, "changes add a test for retries", review.id.as_deref()));
    poll(&env, &bot).await;
    assert!(last(fake.tg_sent(43)).body["text"].as_str().unwrap().contains("back with your notes"));
    assert_eq!(task_status(&pool, &t3).await, "in_progress");

    // bob hears about it and replies with a comment: it reaches alice as a message.
    pump(&env).await;
    let back = last(fake.tg_sent(42));
    assert!(back.body["text"].as_str().unwrap().contains("requested changes"), "{:#}", back.body);
    fake.push_update(tg_text(42, "will do, today", back.id.as_deref()));
    poll(&env, &bot).await;
    assert_eq!(last(fake.tg_sent(42)).body["text"], "Sent to alice.");
    pump(&env).await;
    assert!(last(fake.tg_sent(43)).body["text"].as_str().unwrap().contains("will do, today"));
    let sync = alice.ok("sync", json!({})).await;
    assert!(sync.to_string().contains("will do, today"), "the agents see it too");

    // Muted: nothing more arrives.
    let (status, _) =
        rest.call("PUT", "/api/v1/me/notifications", &alice_ui, Some(json!({ "namespace": NS, "muted": true }))).await;
    assert_eq!(status, 200);
    let before = fake.tg_sent(43).len();
    bob.ok("send_message", json!({ "to": "alice", "text": "ping" })).await;
    pump(&env).await;
    assert_eq!(fake.tg_sent(43).len(), before);
}

#[sqlx::test(migrations = "./migrations")]
async fn channels_retries_and_leases(pool: PgPool) {
    let env = Env::new(pool.clone()).await;
    let fake = Fake::start().await;
    let bot = add_bot(
        &env,
        json!({ "kind": "telegram", "config": { "api_base": format!("{}/tg", fake.base) }, "secret": { "token": "1:X" } }),
    )
    .await;
    let rest = env.rest();
    let bob_ui = session(&env, "bob").await;
    let (status, _) = rest
        .call(
            "POST",
            &format!("/api/v1/namespaces/{NS}/messenger-channels"),
            &bob_ui,
            Some(json!({ "bot_id": bot, "chat": "-100500", "events": ["tasks"] })),
        )
        .await;
    assert_eq!(status, 403, "namespace admins manage channels");
    let ch = messengers::add_channel(
        &env.hub,
        NS,
        "alice",
        serde_json::from_value(json!({ "bot_id": bot, "chat": "-100500", "name": "team", "events": ["tasks"] }))
            .unwrap(),
    )
    .await
    .unwrap();
    assert_eq!(ch["test_message"], "sent");

    let bob = env.agent("bob").await;
    bob.ok("create_task", json!({ "title": "Settings page", "area": "frontend" })).await;
    bob.ok("send_message", json!({ "to": "alice", "text": "private note" })).await;
    pump(&env).await;
    let sent = fake.tg_sent(-100500);
    assert_eq!(sent.len(), 2, "test message and the new task: {sent:#?}");
    assert!(sent[1].body["text"].as_str().unwrap().contains("Settings page"));
    assert!(sent[1].body.get("reply_markup").is_none(), "no buttons in group chats");

    // Rate limited: retried after the time Telegram asks for, without counting as a failure.
    fake.fail_next(429, json!({ "ok": false, "error_code": 429, "description": "Too Many Requests", "parameters": { "retry_after": 7 } }));
    bob.ok("create_task", json!({ "title": "Profile page", "area": "frontend" })).await;
    pump(&env).await;
    pump(&env).await;
    assert_eq!(fake.tg_sent(-100500).iter().filter(|c| c.id.is_some()).count(), 2, "not yet");
    assert_eq!(fake.tg_sent(-100500).len(), 3, "one attempt, not two");
    env.advance_minutes(1);
    pump(&env).await;
    assert!(last(fake.tg_sent(-100500)).body["text"].as_str().unwrap().contains("Profile page"));
    // A permanent error stops retrying and shows on the bot.
    fake.fail_next(400, json!({ "ok": false, "error_code": 400, "description": "Bad Request: chat not found" }));
    bob.ok("create_task", json!({ "title": "Avatar", "area": "frontend" })).await;
    pump(&env).await;
    env.advance_minutes(60);
    pump(&env).await;
    let (err,): (Option<String>,) = sqlx::query_as("SELECT last_error FROM messenger_bots WHERE id = $1")
        .bind(&bot)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(err.unwrap().contains("chat not found"));
    assert!(
        !fake.tg_sent(-100500).iter().any(|c| c.body["text"].as_str().unwrap().contains("Avatar") && c.id.is_some())
    );

    // One instance polls a bot at a time.
    assert!(dispatch::poll_once(&env.hub, &bot, "one").await.unwrap());
    assert!(!dispatch::poll_once(&env.hub, &bot, "two").await.unwrap());
    env.advance_minutes(2);
    assert!(dispatch::poll_once(&env.hub, &bot, "two").await.unwrap(), "the lease ran out");
}

#[sqlx::test(migrations = "./migrations")]
async fn slack_webhooks(pool: PgPool) {
    let env = Env::new(pool.clone()).await;
    let fake = Fake::start().await;
    let bot = add_bot(
        &env,
        json!({ "kind": "slack", "config": { "api_base": format!("{}/slack", fake.base) },
                "secret": { "bot_token": "xoxb-1", "signing_secret": "sig-secret" } }),
    )
    .await;
    let http = concord_mcp::connectors::http_client();
    let url = format!("http://{}/hooks/slack/{bot}", env.addr);
    let post = |body: String, form: bool, secret: &'static str| {
        let (http, url) = (http.clone(), url.clone());
        async move {
            let ts = time::OffsetDateTime::now_utc().unix_timestamp();
            let sig = messengers::slack::sign(secret, ts, body.as_bytes());
            let r = http
                .post(url)
                .header("x-slack-request-timestamp", ts.to_string())
                .header("x-slack-signature", sig)
                .header("content-type", if form { "application/x-www-form-urlencoded" } else { "application/json" })
                .body(body)
                .send()
                .await
                .unwrap();
            let status = r.status().as_u16();
            (status, r.text().await.unwrap())
        }
    };
    let (status, body) =
        post(json!({ "type": "url_verification", "challenge": "c-1" }).to_string(), false, "sig-secret").await;
    assert_eq!((status, body.as_str()), (200, r#"{"challenge":"c-1"}"#));
    assert_eq!(post("{}".into(), false, "wrong").await.0, 401);

    let bob_ui = session(&env, "bob").await;
    let c = code(&env, &bob_ui, &bot).await;
    let event = |text: &str| {
        json!({ "type": "event_callback", "event": { "type": "message", "channel_type": "im", "user": "U1",
                "channel": "D-U1", "text": text, "ts": "1.0" } })
        .to_string()
    };
    assert_eq!(post(event(&format!("link {}", c["code"].as_str().unwrap())), false, "sig-secret").await.0, 200);
    assert_eq!(fake.calls_to("conversations.open")[0].body["users"], "U1");
    let linked = last(fake.calls_to("chat.postMessage"));
    assert_eq!(linked.body["channel"], "D-U1");
    assert!(linked.body["blocks"][0]["text"]["text"].as_str().unwrap().contains("you are bob"));
    replies_on(&env, &bob_ui).await;

    let alice = env.agent("alice").await;
    let r = alice.ok("create_task", json!({ "title": "Search <!channel>", "area": "frontend" })).await;
    let t = r["task"]["id"].as_str().unwrap().to_string();
    pump(&env).await;
    let m = last(fake.calls_to("chat.postMessage"));
    let shown = m.body["blocks"][0]["text"]["text"].as_str().unwrap();
    assert!(shown.contains(&format!("Tasks: {t} \u{201c}Search <!channel>\u{201d}")), "{shown}");
    assert!(
        m.body["text"].as_str().unwrap().contains("&lt;!channel&gt;")
            || !m.body["text"].as_str().unwrap().contains('<')
    );
    let accept = m.body["blocks"][1]["elements"][0]["action_id"].as_str().unwrap().to_string();
    let payload = json!({ "type": "block_actions", "user": { "id": "U1", "username": "bob" }, "channel": { "id": "D-U1" },
                          "actions": [{ "action_id": accept }] });
    let form = form_urlencoded::Serializer::new(String::new()).append_pair("payload", &payload.to_string()).finish();
    assert_eq!(post(form, true, "sig-secret").await.0, 200);
    assert!(
        last(fake.calls_to("chat.postMessage")).body["blocks"][0]["text"]["text"]
            .as_str()
            .unwrap()
            .starts_with("Accepted")
    );
    assert_eq!(task_status(&pool, &t).await, "open", "accepted into the plan");
}

#[sqlx::test(migrations = "./migrations")]
async fn discord_interactions(pool: PgPool) {
    let env = Env::new(pool.clone()).await;
    let fake = Fake::start().await;
    let key = SigningKey::from_bytes(&[9u8; 32]);
    let bot = add_bot(
        &env,
        json!({ "kind": "discord", "config": { "api_base": format!("{}/discord", fake.base), "application_id": "APP",
                "public_key": hex::encode(key.verifying_key().to_bytes()) }, "secret": { "bot_token": "dtok" } }),
    )
    .await;
    assert_eq!(fake.calls_to("/applications/APP/commands")[0].body[0]["name"], "link", "/link is registered");
    let http = concord_mcp::connectors::http_client();
    let url = format!("http://{}/hooks/discord/{bot}", env.addr);
    let post = |body: Value, good: bool| {
        let (http, url, key) = (http.clone(), url.clone(), key.clone());
        async move {
            let ts = time::OffsetDateTime::now_utc().unix_timestamp().to_string();
            let raw = body.to_string();
            let signer = if good { key } else { SigningKey::from_bytes(&[1u8; 32]) };
            let sig = hex::encode(signer.sign([ts.as_bytes(), raw.as_bytes()].concat().as_slice()).to_bytes());
            let r = http
                .post(url)
                .header("x-signature-ed25519", sig)
                .header("x-signature-timestamp", ts)
                .header("content-type", "application/json")
                .body(raw)
                .send()
                .await
                .unwrap();
            let status = r.status().as_u16();
            (status, serde_json::from_str::<Value>(&r.text().await.unwrap()).unwrap_or(Value::Null))
        }
    };
    assert_eq!(post(json!({ "type": 1 }), true).await, (200, json!({ "type": 1 })));
    assert_eq!(post(json!({ "type": 1 }), false).await.0, 401);

    let bob_ui = session(&env, "bob").await;
    let c = code(&env, &bob_ui, &bot).await;
    assert!(c["how"].as_str().unwrap().contains("/link"));
    let user = json!({ "id": "U1", "username": "bob" });
    let (_, v) = post(
        json!({ "type": 2, "channel_id": "G1", "member": { "user": user }, "data": { "name": "link",
                "options": [{ "name": "code", "value": c["code"] }] } }),
        true,
    )
    .await;
    assert_eq!(v["type"], 4);
    assert_eq!(v["data"]["flags"], 64, "only bob sees it");
    assert!(v["data"]["content"].as_str().unwrap().contains("you are bob"), "{v:#}");
    assert_eq!(fake.calls_to("/users/@me/channels")[0].body["recipient_id"], "U1");
    replies_on(&env, &bob_ui).await;

    let alice = env.agent("alice").await;
    let n = negotiation_of(&alice.ok("create_task", json!({ "title": "Footer", "area": "frontend" })).await);
    pump(&env).await;
    let m = last(fake.calls_to("/channels/DM-U1/messages"));
    assert_eq!(m.body["allowed_mentions"], json!({ "parse": [] }));
    let reject = m.body["components"][0]["components"][1]["custom_id"].as_str().unwrap().to_string();
    let (_, modal) =
        post(json!({ "type": 3, "channel_id": "DM-U1", "user": user, "data": { "custom_id": reject } }), true).await;
    assert_eq!(modal["type"], 9, "a form asks for the reason: {modal:#}");
    let form_id = modal["data"]["custom_id"].as_str().unwrap().to_string();
    let (_, done) = post(
        json!({ "type": 5, "channel_id": "DM-U1", "user": user, "data": { "custom_id": form_id,
                "components": [{ "type": 1, "components": [{ "type": 4, "custom_id": "note", "value": "duplicate of T-1" }] }] } }),
        true,
    )
    .await;
    assert!(done["data"]["content"].as_str().unwrap().starts_with(&format!("Rejected {n}")), "{done:#}");
    assert_eq!(stance(&pool, &n, "bob").await["stance"], "reject");
}

#[sqlx::test(migrations = "./migrations")]
async fn matrix_reply_commands(pool: PgPool) {
    let env = Env::new(pool.clone()).await;
    let fake = Fake::start().await;
    let bot = add_bot(
        &env,
        json!({ "kind": "matrix", "config": { "api_base": format!("{}/matrix", fake.base) }, "secret": { "access_token": "mtok" } }),
    )
    .await;
    // The first sync only takes the position and accepts invites.
    fake.push_sync(json!({ "next_batch": "s1", "rooms": { "invite": { "!dm:h": {} } } }));
    poll(&env, &bot).await;
    assert_eq!(fake.calls_to("/join/!dm:h").len(), 1);

    let msg = |body: &str, reply_to: Option<&str>| {
        let mut content = json!({ "msgtype": "m.text", "body": body });
        if let Some(r) = reply_to {
            content["m.relates_to"] = json!({ "m.in_reply_to": { "event_id": r } });
        }
        json!({ "next_batch": "s-next", "rooms": { "join": { "!dm:h": { "timeline": { "events": [
            { "type": "m.room.message", "sender": "@bob:h", "event_id": "$u", "content": content }] } } } } })
    };
    let bob_ui = session(&env, "bob").await;
    let c = code(&env, &bob_ui, &bot).await;
    fake.push_sync(msg(&format!("link {}", c["code"].as_str().unwrap()), None));
    poll(&env, &bot).await;
    let sent = |room: &str| fake.calls_to(&format!("/rooms/{room}/send/"));
    assert!(last(sent("!dm:h")).body["body"].as_str().unwrap().contains("you are bob"));
    replies_on(&env, &bob_ui).await;

    let alice = env.agent("alice").await;
    let n = negotiation_of(&alice.ok("create_task", json!({ "title": "Sidebar", "area": "frontend" })).await);
    pump(&env).await;
    let m = last(sent("!dm:h"));
    assert!(
        m.body["body"].as_str().unwrap().contains("Reply to this message with: accept | reject <reason>"),
        "{:#}",
        m.body
    );
    fake.push_sync(msg(&format!("> <@concord:h> {n}\n\nreject too big for now"), m.id.as_deref()));
    poll(&env, &bot).await;
    assert!(last(sent("!dm:h")).body["body"].as_str().unwrap().starts_with(&format!("Rejected {n}")));
    let s = stance(&pool, &n, "bob").await;
    assert_eq!(s["stance"], "reject", "{s:#}");
}
