//! Models that work on their own through concord-agent: they answer proposals, review each
//! other's work and read messages to them; the planner plans when the plan runs dry; pauses
//! and daily limits stop them; admins set up AI accounts and settle their escalations.

mod common;

use common::{Env, NS};
use concord_mcp::access::{self, NewPrincipal};
use serde_json::{Value, json};
use sqlx::PgPool;

async fn next(env: &Env, token: &str) -> Value {
    let (status, v) = env.rest().call("POST", "/api/v1/runner/next?wait=0", token, None).await;
    assert_eq!(status, 200, "{v:#}");
    v
}

async fn finish(env: &Env, token: &str, run: &Value, code: i32) {
    let id = run["run_id"].as_i64().unwrap_or_else(|| panic!("no run in {run:#}"));
    let (status, v) =
        env.rest().call("POST", &format!("/api/v1/runner/runs/{id}/finish?exit_code={code}"), token, None).await;
    assert_eq!(status, 200, "{v:#}");
}

fn items(run: &Value) -> Vec<String> {
    run["items"].as_array().map(|a| a.iter().map(|x| x.as_str().unwrap().to_string()).collect()).unwrap_or_default()
}

fn task_id(v: &Value) -> String {
    v["task"]["id"].as_str().unwrap_or_else(|| panic!("no task in {v:#}")).to_string()
}

/// alice and bob each work only through one model: alice/claude and bob/kimi.
async fn two_models(pool: PgPool) -> Env {
    let mut env = Env::new(pool).await;
    env.add_model("alice", "claude").await;
    env.add_model("bob", "kimi").await;
    env
}

#[sqlx::test(migrations = "./migrations")]
async fn models_are_started_for_proposals_reviews_and_messages(pool: PgPool) {
    let env = two_models(pool).await;
    let (a, b) = (env.tokens["alice/claude"].clone(), env.tokens["bob/kimi"].clone());
    let bob = env.agent("bob/kimi").await;

    // bob files work into alice's area: a proposal alice has to answer.
    let r = bob.ok("create_task", json!({ "title": "Expose the score API", "area": "backend" })).await;
    let n = r["proposal"]["negotiation"]["id"].as_str().unwrap_or_else(|| panic!("{r:#}")).to_string();
    let run = next(&env, &a).await;
    assert_eq!(run["kind"], "attention", "{run:#}");
    assert_eq!(items(&run), [format!("neg:{n}:1")]);
    let prompt = run["prompt"].as_str().unwrap();
    assert!(prompt.contains(&format!("proposal {n} from bob")) && prompt.contains("<waiting>"), "{prompt}");
    assert!(next(&env, &b).await["run_id"].is_null(), "nothing waits for bob");
    finish(&env, &a, &run, 0).await;

    // Not answered: tried once more after a while, then left to the negotiation's own rules.
    assert!(next(&env, &a).await["run_id"].is_null());
    env.advance_minutes(21);
    let again = next(&env, &a).await;
    assert_eq!(items(&again), [format!("neg:{n}:1")], "{again:#}");
    finish(&env, &a, &again, 0).await;
    env.advance_minutes(21);
    assert!(next(&env, &a).await["run_id"].is_null(), "two tries per item");

    // bob's shared task waits for review (by anyone else), and a message comes for alice.
    let t = task_id(&bob.ok("create_task", json!({ "title": "Score screen", "claim": true })).await);
    bob.ok("set_task_status", json!({ "task_id": t, "action": "start" })).await;
    bob.ok("set_task_status", json!({ "task_id": t, "action": "submit", "note": "done, see screenshot" })).await;
    bob.ok("send_message", json!({ "to": "alice", "text": "Can you check the colours?", "task_id": t })).await;
    let run = next(&env, &a).await;
    let keys = items(&run);
    assert_eq!(keys.len(), 2, "{run:#}");
    assert!(keys[0].starts_with(&format!("review:{t}:")) && keys[1].starts_with("msg:"), "{keys:?}");
    let prompt = run["prompt"].as_str().unwrap();
    assert!(prompt.contains("Can you check the colours?") && prompt.contains("approve"), "{prompt}");
    assert!(next(&env, &b).await["run_id"].is_null(), "bob does not review his own work");
    finish(&env, &a, &run, 0).await;

    // Switched off: the model is only started for tasks.
    let (status, s) = env
        .rest()
        .call("PUT", "/api/v1/me/settings", &env.tokens["alice"], Some(json!({ "runner_attention": false })))
        .await;
    assert_eq!(status, 200, "{s:#}");
    assert_eq!(s["settings"]["runner_attention"], false);
    assert_eq!(s["settings"]["max_runs_per_day"], 40, "other settings keep their values");
    bob.ok("send_message", json!({ "to": "alice", "text": "ping" })).await;
    assert!(next(&env, &a).await["run_id"].is_null());
}

#[sqlx::test(migrations = "./migrations")]
async fn the_planner_plans_when_the_plan_runs_dry(pool: PgPool) {
    let env = two_models(pool.clone()).await;
    let (a, b) = (env.tokens["alice/claude"].clone(), env.tokens["bob/kimi"].clone());
    sqlx::query("UPDATE namespaces SET goal = 'A small 3D racing game' WHERE id = $1")
        .bind(NS)
        .execute(&pool)
        .await
        .unwrap();

    // No planner: nobody plans.
    assert!(next(&env, &a).await["run_id"].is_null());
    concord_mcp::runner::set_team_settings(&env.hub, NS, Some(Some("alice".into())), None).await.unwrap();
    let run = next(&env, &a).await;
    assert_eq!(run["kind"], "plan", "{run:#}");
    assert!(run["prompt"].as_str().unwrap().contains("the planner of namespace"), "{run:#}");
    assert!(next(&env, &b).await["run_id"].is_null(), "only the planner plans");
    assert!(next(&env, &a).await["run_id"].is_null(), "one planning run at a time");
    finish(&env, &a, &run, 0).await;

    // Nothing happened since: no new planning, however long it waits.
    env.advance_minutes(45);
    assert!(next(&env, &a).await["run_id"].is_null());

    // A ready task means there is work: no planning while it is open.
    let bob = env.agent("bob/kimi").await;
    let t = task_id(&bob.ok("create_task", json!({ "title": "Track layout", "area": "frontend" })).await);
    assert!(next(&env, &a).await["run_id"].is_null());
    // Done: the plan is dry again and something happened, so it plans again.
    bob.ok("claim_task", json!({ "task_id": t })).await;
    bob.ok("set_task_status", json!({ "task_id": t, "action": "done", "note": "laid out" })).await;
    let again = next(&env, &a).await;
    assert_eq!(again["kind"], "plan", "{again:#}");
}

#[sqlx::test(migrations = "./migrations")]
async fn pauses_and_the_daily_limit_hold_models_back(pool: PgPool) {
    let env = two_models(pool).await;
    let a = env.tokens["alice/claude"].clone();
    let alice = env.agent("alice/claude").await;
    let rest = env.rest();
    let t =
        task_id(&alice.ok("create_task", json!({ "title": "Car physics", "area": "backend", "claim": true })).await);
    env.advance_minutes(1);

    let (_, _) =
        rest.call("PUT", "/api/v1/me/settings", &env.tokens["alice"], Some(json!({ "max_runs_per_day": 1 }))).await;
    let run = next(&env, &a).await;
    assert_eq!(run["task"]["id"], t.as_str(), "{run:#}");
    finish(&env, &a, &run, 1).await;
    let held = next(&env, &a).await;
    assert!(held["run_id"].is_null());
    assert!(held["held"].as_str().unwrap().contains("daily limit"), "{held:#}");

    rest.call(
        "PUT",
        "/api/v1/me/settings",
        &env.tokens["alice"],
        Some(json!({ "max_runs_per_day": 40, "runner_paused": true })),
    )
    .await;
    assert!(next(&env, &a).await["held"].as_str().unwrap().contains("paused"));

    // Unpaused, but the namespace's admin paused every model there.
    rest.call("PUT", "/api/v1/me/settings", &env.tokens["alice"], Some(json!({ "runner_paused": false }))).await;
    concord_mcp::runner::set_team_settings(&env.hub, NS, None, Some(true)).await.unwrap();
    let v = next(&env, &a).await;
    assert!(v["run_id"].is_null() && v["held"].is_null(), "{v:#}");
    concord_mcp::runner::set_team_settings(&env.hub, NS, None, Some(false)).await.unwrap();
    assert_eq!(next(&env, &a).await["task"]["id"], t.as_str());

    // A model token cannot change the limits.
    let (status, _) = rest.call("PUT", "/api/v1/me/settings", &a, Some(json!({ "runner_paused": false }))).await;
    assert_eq!(status, 403);
}

#[sqlx::test(migrations = "./migrations")]
async fn admins_set_up_ai_accounts_and_settle_their_escalations(pool: PgPool) {
    let env = two_models(pool).await;
    let rest = env.rest();
    access::create_principal(
        &env.hub,
        &NewPrincipal {
            id: "root".into(),
            display_name: "root".into(),
            human: String::new(),
            is_admin: true,
            grants: vec![],
        },
    )
    .await
    .unwrap();
    let root = access::issue_token(&env.hub, "root", "t", "t").await.unwrap().1;

    // The admin adds a second model to bob's account and sets its automation, without bob.
    let (status, v) = rest
        .call(
            "POST",
            "/api/v1/principals/bob/models",
            &root,
            Some(json!({ "tool": "claude-code", "model": "claude-sonnet-5-5" })),
        )
        .await;
    assert_eq!(status, 200, "{v:#}");
    assert!(v["token"].as_str().unwrap().starts_with("cnc_"));
    assert!(v["connections"].as_array().is_some_and(|c| !c.is_empty()), "{v:#}");
    let (_, list) = rest.call("GET", "/api/v1/principals/bob/models", &root, None).await;
    assert_eq!(list["principal"], "bob");
    assert_eq!(list["models"].as_array().unwrap().len(), 2, "{list:#}");
    let (status, at) = rest
        .call(
            "PUT",
            "/api/v1/principals/bob/autotake",
            &root,
            Some(json!({ "namespace": "*", "enabled": true, "sources": ["assigned", "my_areas", "shared"] })),
        )
        .await;
    assert_eq!(status, 200, "{at:#}");
    assert_eq!(at["default"]["enabled"], true);
    let (status, s) =
        rest.call("PUT", "/api/v1/principals/bob/settings", &root, Some(json!({ "max_runs_per_day": 12 }))).await;
    assert_eq!((status, s["settings"]["max_runs_per_day"].as_i64()), (200, Some(12)));

    // Others cannot: alice does not manage bob, and a model token manages nobody.
    let (status, _) = rest.call("GET", "/api/v1/principals/bob/models", &env.tokens["alice"], None).await;
    assert_eq!(status, 404);
    let (status, _) = rest
        .call("POST", "/api/v1/principals/bob/models", &env.tokens["alice/claude"], Some(json!({ "tool": "codex" })))
        .await;
    assert_eq!(status, 403);

    // The namespace's planner and pause go through the namespace settings.
    let (status, v) =
        rest.call("PATCH", &format!("/api/v1/namespaces/{NS}"), &root, Some(json!({ "planner": "nobody-here" }))).await;
    assert_eq!(status, 400, "{v:#}");
    rest.call(
        "PATCH",
        &format!("/api/v1/namespaces/{NS}"),
        &root,
        Some(json!({ "planner": "alice", "agents_paused": true })),
    )
    .await;
    let (_, ns) = rest.call("GET", &format!("/api/v1/namespaces/{NS}"), &root, None).await;
    assert_eq!(ns["automation"], json!({ "planner": "alice", "agents_paused": true }));
    assert!(ns["team"].is_array(), "the team list keeps its name");

    // Two models disagree on a destructive change and nobody answers: the admin sees it.
    let alice = env.agent("alice/claude").await;
    let bob = env.agent("bob/kimi").await;
    let t =
        task_id(&alice.ok("create_task", json!({ "title": "Night track", "area": "backend", "claim": true })).await);
    let r =
        bob.ok("propose", json!({ "changes": [{ "op": "cancel_task", "task_id": t, "reason": "too dark" }] })).await;
    let n = r["negotiation"]["id"].as_str().unwrap().to_string();
    env.advance_minutes(31);
    env.tick().await;
    let (_, inbox) = rest.call("GET", "/api/v1/inbox", &root, None).await;
    let esc = inbox["escalated_to_admins"].as_array().unwrap();
    assert_eq!(esc.len(), 1, "{inbox:#}");
    assert_eq!(esc[0]["id"], n.as_str());
    assert_eq!(esc[0]["namespace"], NS);
    let (_, alice_inbox) = rest.call("GET", "/api/v1/inbox", &env.tokens["alice"], None).await;
    assert!(alice_inbox["escalated_to_admins"].as_array().unwrap().is_empty(), "alice is not an admin");
    let (status, v) = rest
        .call(
            "POST",
            &format!("/api/v1/namespaces/{NS}/negotiations/{n}/resolve"),
            &root,
            Some(json!({ "round": null, "note": "keep it" })),
        )
        .await;
    assert_eq!(status, 200, "{v:#}");
    let (_, inbox) = rest.call("GET", "/api/v1/inbox", &root, None).await;
    assert!(inbox["escalated_to_admins"].as_array().unwrap().is_empty());
}

/// An account given access to a namespace becomes a member there when its runner first asks for
/// work, even if its model never opened MCP: otherwise nothing would ever reach it.
#[sqlx::test(migrations = "./migrations")]
async fn a_runner_enrols_its_account_in_granted_namespaces(pool: PgPool) {
    let env = Env::new(pool.clone()).await;
    access::create_principal(
        &env.hub,
        &NewPrincipal {
            id: "kimi-bot".into(),
            display_name: "Kimi".into(),
            human: "alice".into(),
            is_admin: false,
            grants: vec![access::Grant { namespace: NS.into(), role: concord_mcp::model::Role::Member }],
        },
    )
    .await
    .unwrap();
    let n = concord_mcp::agents::NewAgent { tool: "kimi".into(), ..Default::default() };
    let (_, _, raw) = concord_mcp::agents::create(&env.hub, "kimi-bot", n, "test").await.unwrap();
    let member = || async {
        sqlx::query_as::<_, (String,)>(
            "SELECT role FROM members WHERE namespace_id = $1 AND id = 'kimi-bot' AND active",
        )
        .bind(NS)
        .fetch_optional(&pool)
        .await
        .unwrap()
    };
    assert!(member().await.is_none());
    assert!(next(&env, &raw).await["run_id"].is_null());
    assert_eq!(member().await.map(|r| r.0).as_deref(), Some("member"));
    concord_mcp::runner::set_team_settings(&env.hub, NS, Some(Some("kimi-bot".into())), None).await.unwrap();
}
