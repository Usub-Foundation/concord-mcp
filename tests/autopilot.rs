//! Work offered to a person (take / give to a model / decline, on the web and in a messenger),
//! auto-take rules, the model catalog and `concord-agent run` on a person's machine.

mod common;

use common::fake::{Call, Fake};
use common::{Env, NS};
use concord_mcp::agents::NewAgent;
use concord_mcp::messengers::{self, dispatch};
use serde_json::{Value, json};
use sqlx::PgPool;

async fn session(env: &Env, who: &str) -> String {
    let (_, sid) = env.rest().login(&env.tokens[who]).await;
    format!("cookie:{}", sid.unwrap())
}

fn id(v: &Value) -> String {
    v["task"]["id"].as_str().unwrap_or_else(|| panic!("no task in {v:#}")).to_string()
}

async fn task_row(pool: &PgPool, t: &str) -> (String, Option<String>, Option<String>) {
    sqlx::query_as("SELECT status, assignee, agent FROM tasks WHERE id = $1").bind(t).fetch_one(pool).await.unwrap()
}

fn offer_ids(inbox: &Value) -> Vec<String> {
    inbox["offers"].as_array().unwrap().iter().map(|o| o["id"].as_str().unwrap().to_string()).collect()
}

#[sqlx::test(migrations = "./migrations")]
async fn take_and_decline_from_the_web(pool: PgPool) {
    let mut env = Env::new(pool.clone()).await;
    env.add_model("alice", "claude").await;
    env.add_model("alice", "codex").await;
    let rest = env.rest();
    let ui = session(&env, "alice").await;
    let alice = env.agent("alice").await;
    let t1 = id(&alice
        .ok(
            "create_task",
            json!({ "title": "Retry webhooks", "area": "backend", "description": "Webhooks fail on 502", "acceptance": "three retries" }),
        )
        .await);
    let t2 = id(&alice.ok("create_task", json!({ "title": "Drop the old table", "area": "backend" })).await);
    let t3 = id(&alice.ok("create_task", json!({ "title": "Log format", "area": "backend" })).await);

    let (status, inbox) = rest.call("GET", "/api/v1/inbox", &ui, None).await;
    assert_eq!(status, 200, "{inbox:#}");
    assert_eq!(offer_ids(&inbox), vec![t1.clone(), t2.clone(), t3.clone()]);
    assert_eq!(inbox["offers"][0]["offer"], "in_your_area");
    assert_eq!(inbox["offers"][0]["namespace"], NS);
    assert_eq!(inbox["your_models"].as_array().unwrap().len(), 2, "{inbox:#}");
    let bob_ui = session(&env, "bob").await;
    let (_, b) = rest.call("GET", "/api/v1/inbox", &bob_ui, None).await;
    assert!(offer_ids(&b).is_empty(), "work in alice's area is not offered to bob");

    // Give t1 to a model: claimed on the way.
    let (status, v) = rest
        .call("POST", &format!("/api/v1/namespaces/{NS}/tasks/{t1}/take"), &ui, Some(json!({ "agent": "codex" })))
        .await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(task_row(&pool, &t1).await, ("claimed".into(), Some("alice".into()), Some("codex".into())));

    // Decline an open task: it stays in the pool and is not offered again.
    let (status, v) = rest
        .call("POST", &format!("/api/v1/namespaces/{NS}/tasks/{t2}/decline"), &ui, Some(json!({ "note": "not mine" })))
        .await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(v["result"], "declined");
    assert_eq!(task_row(&pool, &t2).await.0, "open");
    let (_, task) = rest.call("GET", &format!("/api/v1/namespaces/{NS}/tasks/{t2}"), &ui, None).await;
    let acts: Vec<&str> = task["your_actions"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
    assert!(acts.contains(&"take") && !acts.contains(&"decline"), "{acts:?}");

    // Take t3 yourself, then decline it: back to the pool, nobody holds it.
    let (status, _) = rest.call("POST", &format!("/api/v1/namespaces/{NS}/tasks/{t3}/take"), &ui, None).await;
    assert_eq!(status, 200);
    assert_eq!(task_row(&pool, &t3).await, ("claimed".into(), Some("alice".into()), None));
    let (_, task) = rest.call("GET", &format!("/api/v1/namespaces/{NS}/tasks/{t3}"), &ui, None).await;
    let acts: Vec<&str> = task["your_actions"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
    assert!(acts.contains(&"give") && acts.contains(&"release"), "{acts:?}");
    let (status, _) = rest.call("POST", &format!("/api/v1/namespaces/{NS}/tasks/{t3}/decline"), &ui, None).await;
    assert_eq!(status, 200);
    assert_eq!(task_row(&pool, &t3).await, ("open".into(), None, None));
    let (_, inbox) = rest.call("GET", "/api/v1/inbox", &ui, None).await;
    assert!(offer_ids(&inbox).is_empty(), "{inbox:#}");

    // Others cannot decline what alice holds; models use their own tools.
    let (status, _) = rest.call("POST", &format!("/api/v1/namespaces/{NS}/tasks/{t1}/decline"), &bob_ui, None).await;
    assert_eq!(status, 403);
    let (status, _) =
        rest.call("POST", &format!("/api/v1/namespaces/{NS}/tasks/{t2}/take"), &env.tokens["alice/codex"], None).await;
    assert_eq!(status, 403);
    // Taking a declined task again forgets the decline.
    let (status, _) = rest.call("POST", &format!("/api/v1/namespaces/{NS}/tasks/{t2}/take"), &ui, None).await;
    assert_eq!(status, 200);
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM task_declines").fetch_one(&pool).await.unwrap();
    assert_eq!(n, 1, "only t3's decline is left");
}

fn tg_buttons(c: &Call) -> Vec<(String, String)> {
    c.body["reply_markup"]["inline_keyboard"]
        .as_array()
        .map(|rows| {
            rows.iter()
                .flat_map(|r| r.as_array().cloned().unwrap_or_default())
                .map(|b| (b["text"].as_str().unwrap().to_string(), b["callback_data"].as_str().unwrap().to_string()))
                .collect()
        })
        .unwrap_or_default()
}

async fn pump(env: &Env) {
    dispatch::dispatch(&env.hub).await.unwrap();
    dispatch::deliver(&env.hub).await.unwrap();
}

#[sqlx::test(migrations = "./migrations")]
async fn messenger_offers_with_model_buttons(pool: PgPool) {
    let mut env = Env::new(pool.clone()).await;
    env.add_model("alice", "claude").await;
    env.add_model("alice", "codex").await;
    let fake = Fake::start().await;
    let v = messengers::create_bot(
        &env.hub,
        None,
        "operator",
        serde_json::from_value(json!({ "kind": "telegram", "config": { "api_base": format!("{}/tg", fake.base) }, "secret": { "token": "1:X" } }))
            .unwrap(),
    )
    .await
    .unwrap();
    let bot = v["id"].as_str().unwrap().to_string();
    messengers::test_bot(&env.hub, &bot).await.unwrap();
    let rest = env.rest();
    let ui = session(&env, "alice").await;
    let (_, c) = rest.call("POST", "/api/v1/me/messengers/code", &ui, Some(json!({ "bot_id": bot }))).await;
    let code = c["code"].as_str().unwrap().to_string();
    fake.push_update(json!({ "update_id": 1, "message": { "message_id": 1, "from": { "id": 42, "is_bot": false },
        "chat": { "id": 42, "type": "private" }, "text": format!("/start {code}") } }));
    assert!(dispatch::poll_once(&env.hub, &bot, "test").await.unwrap());
    let (status, _) = rest.call("PUT", "/api/v1/me/notifications", &ui, Some(json!({ "allow_replies": true }))).await;
    assert_eq!(status, 200);

    // bob files two bugs into alice's area; silence accepts them into the plan.
    let bob = env.agent("bob").await;
    let b1 = id(&bob
        .ok(
            "create_task",
            json!({ "title": "Webhook 502", "kind": "bug", "area": "backend", "description": "Stripe gets 502 on retries", "acceptance": "no 502 in a day" }),
        )
        .await);
    let b2 = id(&bob.ok("create_task", json!({ "title": "Slow report", "kind": "bug", "area": "backend" })).await);
    env.advance_minutes(31);
    env.tick().await;
    pump(&env).await;
    let sent = fake.tg_sent(42);
    let offer = |t: &str| {
        sent.iter()
            .rev()
            .find(|m| m.body["text"].as_str().is_some_and(|x| x.contains(t) && x.contains("accepted into the plan")))
            .cloned()
            .unwrap_or_else(|| panic!("no offer for {t} in {sent:#?}"))
    };
    let m1 = offer(&b1);
    let text = m1.body["text"].as_str().unwrap();
    assert!(text.contains("Stripe gets 502") && text.contains("Done when: no 502 in a day"), "{text}");
    let labels: Vec<String> = tg_buttons(&m1).into_iter().map(|b| b.0).collect();
    assert_eq!(labels, vec!["Auto", "claude", "codex", "Decline"], "{:#}", m1.body);

    // "codex" gives b1 to that model; "Decline" puts b2 back for anyone.
    let press = |data: &str| {
        json!({ "update_id": 2, "callback_query": { "id": format!("cb-{data}"), "from": { "id": 42 },
                "message": { "message_id": 1, "chat": { "id": 42 } }, "data": data } })
    };
    let codex = tg_buttons(&m1).into_iter().find(|b| b.0 == "codex").unwrap().1;
    fake.push_update(press(&codex));
    assert!(dispatch::poll_once(&env.hub, &bot, "test").await.unwrap());
    assert_eq!(task_row(&pool, &b1).await, ("claimed".into(), Some("alice".into()), Some("codex".into())));
    let decline = tg_buttons(&offer(&b2)).into_iter().find(|b| b.0 == "Decline").unwrap().1;
    fake.push_update(press(&decline));
    assert!(dispatch::poll_once(&env.hub, &bot, "test").await.unwrap());
    pump(&env).await;
    assert_eq!(task_row(&pool, &b2).await, ("open".into(), None, None));
    let all = fake.calls();
    assert!(
        all.iter().any(|m| m.body["text"].as_str().is_some_and(|x| x.contains(&format!("Declined {b2}")))),
        "{all:#?}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn auto_take_rules(pool: PgPool) {
    let mut env = Env::new(pool.clone()).await;
    // claude coordinates (a task routed to it has no agent set); codex is a worker.
    env.add_model("alice", "claude").await;
    env.add_model("alice", "codex").await;
    let rest = env.rest();
    let ui = session(&env, "alice").await;
    let (status, v) = rest.call("GET", "/api/v1/me/autotake", &ui, None).await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(v["default"]["enabled"], false, "off until the person turns it on");
    let (status, v) = rest
        .call(
            "PUT",
            "/api/v1/me/autotake",
            &ui,
            Some(json!({ "enabled": true, "sources": ["my_areas"], "kinds": ["bug"], "min_priority": "p1", "target": "codex", "max_active": 1 })),
        )
        .await;
    assert_eq!(status, 200, "{v:#}");
    let (status, _) =
        rest.call("PUT", "/api/v1/me/autotake", &ui, Some(json!({ "enabled": true, "target": "nobody" }))).await;
    assert!(matches!(status, 400 | 404), "the target must be one of your models: {status}");

    let alice = env.agent("alice").await;
    let low = id(&alice
        .ok("create_task", json!({ "title": "Cosmetic", "kind": "bug", "priority": "p3", "area": "backend" }))
        .await);
    let feature = id(&alice
        .ok("create_task", json!({ "title": "New API", "kind": "feature", "priority": "p0", "area": "backend" }))
        .await);
    let declined = id(&alice
        .ok("create_task", json!({ "title": "Not me", "kind": "bug", "priority": "p0", "area": "backend" }))
        .await);
    let first = id(&alice
        .ok("create_task", json!({ "title": "Crash", "kind": "bug", "priority": "p1", "area": "backend" }))
        .await);
    let second = id(&alice
        .ok("create_task", json!({ "title": "Leak", "kind": "bug", "priority": "p1", "area": "backend" }))
        .await);
    rest.call("POST", &format!("/api/v1/namespaces/{NS}/tasks/{declined}/decline"), &ui, None).await;

    // No model online: nothing is taken.
    env.tick().await;
    assert_eq!(task_row(&pool, &first).await.0, "open");
    // codex shows up: the first matching task goes to it, up to max_active.
    env.agent("alice/claude").await.ok("sync", json!({})).await;
    env.agent("alice/codex").await.ok("sync", json!({})).await;
    env.tick().await;
    assert_eq!(task_row(&pool, &first).await, ("claimed".into(), Some("alice".into()), Some("codex".into())));
    for t in [&low, &feature, &declined, &second] {
        assert_eq!(task_row(&pool, t).await.0, "open", "{t}");
    }
    // A finished task makes room for the next.
    let codex = env.agent("alice/codex").await;
    codex.ok("set_task_status", json!({ "task_id": first, "action": "start" })).await;
    codex.ok("set_task_status", json!({ "task_id": first, "action": "done", "note": "fixed" })).await;
    env.tick().await;
    assert_eq!(task_row(&pool, &second).await.2.as_deref(), Some("codex"));
}

#[test]
fn catalog_builds_commands_safely() {
    use concord_mcp::catalog;
    assert_eq!(
        catalog::run_command("claude-code", "claude-sonnet-5-5").as_deref(),
        Some("claude -p \"$CONCORD_PROMPT\" --permission-mode auto --model claude-sonnet-5-5")
    );
    let unsafe_model = catalog::run_command("codex", "x; echo pwned").unwrap();
    assert!(!unsafe_model.contains("pwned"), "{unsafe_model}");
    assert!(catalog::run_command("copilot", "").is_none());
    assert_eq!(catalog::id_for("claude-code", "claude-opus-5-5"), "opus-5-5");
}

#[sqlx::test(migrations = "./migrations")]
async fn runner_runs_tasks_given_to_a_model(pool: PgPool) {
    let mut env = Env::new(pool.clone()).await;
    let (row, _, raw) = concord_mcp::agents::create(
        &env.hub,
        "alice",
        NewAgent { tool: "codex".into(), model: "gpt-5-codex".into(), ..Default::default() },
        "test",
    )
    .await
    .unwrap();
    env.tokens.insert("alice/codex".into(), raw.clone());
    let model = row.id.clone();
    let rest = env.rest();
    let alice = env.agent("alice").await;
    let t = id(&alice.ok("create_task", json!({ "title": "Retry webhooks", "area": "backend", "claim": true })).await);
    alice.ok("delegate_task", json!({ "task_id": t, "agent": model })).await;

    // Humans' tokens cannot run tasks; a just-claimed task waits a moment.
    let (status, _) = rest.call("POST", "/api/v1/runner/next?wait=0", &env.tokens["alice"], None).await;
    assert_eq!(status, 403);
    let (status, v) = rest.call("POST", "/api/v1/runner/next?wait=0", &raw, None).await;
    assert_eq!(status, 200, "{v:#}");
    assert!(v["run_id"].is_null(), "{v:#}");
    env.advance_minutes(1);
    let (_, v) = rest.call("POST", "/api/v1/runner/next?wait=0", &raw, None).await;
    let run = v["run_id"].as_i64().unwrap_or_else(|| panic!("{v:#}"));
    assert_eq!(v["task"]["id"], t.as_str());
    assert_eq!(v["command"], "codex exec --full-auto -m gpt-5-codex \"$CONCORD_PROMPT\"");
    let prompt = v["prompt"].as_str().unwrap();
    assert!(prompt.contains("Retry webhooks") && prompt.contains("set_task_status"), "{prompt}");
    let (_, again) = rest.call("POST", "/api/v1/runner/next?wait=0", &raw, None).await;
    assert!(again["run_id"].is_null(), "one run per task at a time");

    let (_, b) = rest.call("POST", &format!("/api/v1/runner/runs/{run}/beat"), &raw, None).await;
    assert_eq!(b["continue"], true, "{b:#}");
    // The tool stops without finishing: the person hears about it and the task starts again.
    let (_, f) = rest.call("POST", &format!("/api/v1/runner/runs/{run}/finish?exit_code=1"), &raw, None).await;
    assert_eq!(f["will_retry"], true, "{f:#}");
    let s = alice.ok("sync", json!({ "verbose": true })).await;
    let ended = s["events"].as_array().unwrap().iter().find(|e| e["kind"] == "task.run_ended").expect("run_ended");
    assert!(ended["summary"].as_str().unwrap().contains("starts again"));
    let (_, v) = rest.call("POST", "/api/v1/runner/next?wait=0", &raw, None).await;
    let run2 = v["run_id"].as_i64().unwrap_or_else(|| panic!("{v:#}"));
    assert!(v["prompt"].as_str().unwrap().contains("attempt 2 of 3"));

    // Given back by the person: the next heartbeat tells the script to stop the tool.
    alice.ok("set_task_status", json!({ "task_id": t, "action": "release" })).await;
    let (_, b) = rest.call("POST", &format!("/api/v1/runner/runs/{run2}/beat"), &raw, None).await;
    assert_eq!(b["continue"], false, "{b:#}");
    let (_, f) = rest.call("POST", &format!("/api/v1/runner/runs/{run2}/finish?exit_code=143"), &raw, None).await;
    assert!(f["task_stays"].is_null(), "{f:#}");

    // Brief sync events leave out data, except for messages.
    let brief = alice.ok("sync", json!({})).await;
    assert!(brief["events"].as_array().unwrap().iter().all(|e| e.get("data").is_none()), "{brief:#}");

    // The script is served with this hub's address.
    let (status, script) = rest.call("GET", "/agent.sh", "", None).await;
    assert_eq!(status, 200);
    let script = script.as_str().unwrap();
    assert!(script.starts_with("#!/bin/sh") && !script.contains("__CONCORD_HUB__"), "{}", &script[..200]);
}

/// Runs the real script with `args` (off the test's runtime, which serves the hub).
async fn run_script(env: &Env, token: &str, dir: &std::path::Path, path: &str, args: &[&str]) -> std::process::Output {
    let (hub, d, tok, path) = (format!("http://{}", env.addr), dir.to_path_buf(), token.to_string(), path.to_string());
    let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
    tokio::task::spawn_blocking(move || {
        std::process::Command::new("sh")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/concord-agent.sh"))
            .args(["run", "--once", "--hub", &hub, "--dir"])
            .arg(&d)
            .args(&args)
            .env("CONCORD_TOKEN", &tok)
            .env("PATH", path)
            .output()
            .unwrap()
    })
    .await
    .unwrap()
}

async fn last_run(pool: &PgPool, t: &str) -> (Option<i32>, bool, String) {
    sqlx::query_as(
        "SELECT exit_code, finished_at IS NOT NULL, detail FROM agent_runs WHERE task_id = $1 ORDER BY id DESC LIMIT 1",
    )
    .bind(t)
    .fetch_one(pool)
    .await
    .unwrap()
}

/// The real script against the hub: it fetches the task, builds the tool's command itself, runs
/// it with the prompt and reports the exit code and the output's tail.
#[sqlx::test(migrations = "./migrations")]
async fn agent_script_runs_a_task(pool: PgPool) {
    if std::process::Command::new("curl").arg("--version").output().is_err() {
        eprintln!("curl is not installed; skipping");
        return;
    }
    let mut env = Env::new(pool.clone()).await;
    let (row, _, raw) = concord_mcp::agents::create(
        &env.hub,
        "alice",
        NewAgent { tool: "codex".into(), model: "gpt-5-codex".into(), ..Default::default() },
        "test",
    )
    .await
    .unwrap();
    env.tokens.insert("alice/codex".into(), raw.clone());
    let alice = env.agent("alice").await;
    let t =
        id(&alice.ok("create_task", json!({ "title": "Write the changelog", "area": "backend", "claim": true })).await);
    alice.ok("delegate_task", json!({ "task_id": t, "agent": row.id })).await;
    env.advance_minutes(1);

    // A fake `codex` on PATH records how it was called.
    let dir = std::env::temp_dir().join(format!("concord-agent-{}", &concord_mcp::token::generate()[4..14]));
    let bin = dir.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("codex");
    std::fs::write(&fake, "#!/bin/sh\nprintf '%s\\n' \"$@\" > args.out\nprintf '%s' \"$CONCORD_TASK\" > task.out\necho marker-out\nexit 3\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&fake, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap_or_default());

    let out = run_script(&env, &raw, &dir, &path, &[]).await;
    let log = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{log}");
    assert_eq!(std::fs::read_to_string(dir.join("task.out")).unwrap(), t);
    let args = std::fs::read_to_string(dir.join("args.out")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(&args[..4], ["exec", "--full-auto", "-m", "gpt-5-codex"], "{args:?}");
    assert!(args[4..].join("\n").contains("Write the changelog"), "the prompt is the last argument");
    let (code, finished, detail) = last_run(&pool, &t).await;
    assert_eq!((code, finished), (Some(3), true));
    assert!(detail.contains("marker-out"), "the output's tail reaches the hub: {detail:?}");

    // --cmd runs a command of the person's own instead.
    env.advance_minutes(1);
    let out =
        run_script(&env, &raw, &dir, &path, &["--cmd", "printf '%s' \"$CONCORD_PROMPT\" > prompt.out; exit 5"]).await;
    assert_eq!(out.status.code(), Some(5), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(std::fs::read_to_string(dir.join("prompt.out")).unwrap().contains("attempt 2 of 3"));

    // A wrong token stops the script with a clear message instead of retrying forever.
    let out = run_script(&env, &env.tokens["alice"], &dir, &path, &[]).await;
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("refused the token"));
    let _ = std::fs::remove_dir_all(&dir);
}
