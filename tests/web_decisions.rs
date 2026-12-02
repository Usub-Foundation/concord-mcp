//! Humans answering from the web UI: the inbox, negotiations, reviews; their models and tokens.

mod common;

use common::{Env, NS};
use serde_json::{Value, json};
use sqlx::PgPool;

fn id_of(v: &Value) -> String {
    v["task"]["id"].as_str().unwrap().to_string()
}

#[sqlx::test(migrations = "./migrations")]
async fn humans_decide_from_the_web(pool: PgPool) {
    let env = Env::new(pool).await;
    let (alice, bob) = (env.agent("alice").await, env.agent("bob").await);
    let rest = env.rest();
    let (_, sid) = rest.login(&env.tokens["alice"]).await;
    let ui = format!("cookie:{}", sid.unwrap());

    // A destructive change escalates to the humans.
    let t = id_of(&alice.ok("create_task", json!({ "title": "Retry", "area": "backend", "claim": true })).await);
    let r =
        bob.ok("propose", json!({ "changes": [{ "op": "cancel_task", "task_id": t, "reason": "not needed" }] })).await;
    let n = r["negotiation"]["id"].as_str().unwrap().to_string();
    env.advance_minutes(31);
    env.tick().await;

    let (status, inbox) = rest.call("GET", "/api/v1/inbox", &ui, None).await;
    assert_eq!(status, 200);
    assert_eq!(inbox["negotiations"][0]["id"], n.as_str(), "{inbox:#}");
    assert_eq!(inbox["negotiations"][0]["status"], "escalated");
    assert_eq!(inbox["human_present"], true);

    let path = format!("/api/v1/namespaces/{NS}/negotiations/{n}/respond");
    // The same token used directly (as an agent would) does not count as the human.
    let (status, e) =
        rest.call("POST", &path, &env.tokens["alice"], Some(json!({ "round": 1, "action": "accept" }))).await;
    assert_eq!(status, 409, "{e:#}");
    // Rejecting needs a reason; counters are left to agents.
    let (status, _) = rest.call("POST", &path, &ui, Some(json!({ "round": 1, "action": "reject" }))).await;
    assert_eq!(status, 400);
    let (status, _) = rest.call("POST", &path, &ui, Some(json!({ "round": 1, "action": "counter" }))).await;
    assert_eq!(status, 400);
    let (status, v) = rest.call("POST", &path, &ui, Some(json!({ "round": 1, "action": "accept" }))).await;
    assert_eq!(status, 200, "{v:#}");
    let v = bob
        .ok("respond", json!({ "negotiation_id": n, "round": 1, "action": "accept", "human_confirmed": true }))
        .await;
    assert_eq!(v["outcome"], "humans");
    let (_, inbox) = rest.call("GET", "/api/v1/inbox", &ui, None).await;
    assert_eq!(inbox["total"], 0, "{inbox:#}");

    // Review: bob works on a task in alice's area; alice approves it from the web.
    let t2 = id_of(&alice.ok("create_task", json!({ "title": "Webhooks", "area": "backend" })).await);
    bob.ok("claim_task", json!({ "task_id": t2 })).await;
    bob.ok("set_task_status", json!({ "task_id": t2, "action": "start" })).await;
    bob.ok("set_task_status", json!({ "task_id": t2, "action": "submit", "note": "ready" })).await;
    let (_, inbox) = rest.call("GET", "/api/v1/inbox", &ui, None).await;
    assert_eq!(inbox["reviews"][0]["id"], t2.as_str(), "{inbox:#}");
    let (_, task) = rest.call("GET", &format!("/api/v1/namespaces/{NS}/tasks/{t2}"), &ui, None).await;
    assert_eq!(task["your_actions"], json!(["approve", "request_changes"]), "{task:#}");
    let status_path = format!("/api/v1/namespaces/{NS}/tasks/{t2}/status");
    let (status, v) =
        rest.call("POST", &status_path, &ui, Some(json!({ "action": "request_changes", "note": "add a test" }))).await;
    assert_eq!(status, 200, "{v:#}");
    bob.ok("set_task_status", json!({ "task_id": t2, "action": "submit", "note": "test added" })).await;
    let (status, v) = rest.call("POST", &status_path, &ui, Some(json!({ "action": "approve" }))).await;
    assert_eq!(status, 200, "{v:#}");
    let (_, task) = rest.call("GET", &format!("/api/v1/namespaces/{NS}/tasks/{t2}"), &ui, None).await;
    assert_eq!(task["task"]["status"], "done");

    // Without the UI header a cookie cannot change anything (CSRF).
    let r = reqwest::Client::new()
        .post(format!("http://{}{status_path}", env.addr))
        .header("cookie", format!("concord_session={}", ui.trim_start_matches("cookie:")))
        .header("content-type", "application/json")
        .body(json!({ "action": "reopen" }).to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
}

#[sqlx::test(migrations = "./migrations")]
async fn people_manage_their_models(pool: PgPool) {
    let env = Env::new(pool.clone()).await;
    let rest = env.rest();
    let (_, sid) = rest.login(&env.tokens["alice"]).await;
    let ui = format!("cookie:{}", sid.unwrap());

    let (status, v) =
        rest.call("POST", "/api/v1/me/models", &ui, Some(json!({ "id": "claude", "label": "Max" }))).await;
    assert_eq!(status, 200, "{v:#}");
    let claude = v["token"].as_str().unwrap().to_string();
    assert!(v["connections"][0]["claude_code"].as_str().unwrap().contains(&claude));
    let (_, v) = rest.call("POST", "/api/v1/me/models", &ui, Some(json!({ "id": "codex" }))).await;
    let codex = v["token"].as_str().unwrap().to_string();

    // A model's token reads but manages nothing.
    let (status, v) = rest.call("GET", "/api/v1/me/models", &claude, None).await;
    assert_eq!(status, 200);
    assert_eq!(v["can_manage"], false);
    let (status, _) = rest.call("POST", "/api/v1/me/models", &claude, Some(json!({ "id": "x" }))).await;
    assert_eq!(status, 403);
    let (status, _) = rest.call("POST", "/api/v1/me/tokens", &claude, Some(json!({}))).await;
    assert_eq!(status, 403);

    // Priority: codex first.
    let (_, v) = rest.call("PUT", "/api/v1/me/models/order", &ui, Some(json!({ "order": ["codex"] }))).await;
    assert_eq!(v["models"][0]["id"], "codex", "{v:#}");
    let (_, v) = rest.call("PUT", "/api/v1/me/settings", &ui, Some(json!({ "coordinator_timeout_secs": 5 }))).await;
    assert_eq!(v["settings"]["coordinator_timeout_secs"], 60, "clamped");

    // A new token for codex replaces the old one.
    let (status, v) = rest.call("POST", "/api/v1/me/models/codex/token", &ui, None).await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(rest.call("GET", "/api/v1/me", &codex, None).await.0, 401);
    let codex2 = v["token"].as_str().unwrap().to_string();
    let (_, me) = rest.call("GET", "/api/v1/me", &codex2, None).await;
    assert_eq!(me["agent"], "codex");
    assert_eq!(me["scope"], "agent");

    let (status, _) = rest.call("DELETE", "/api/v1/me/models/claude", &ui, None).await;
    assert_eq!(status, 200);
    assert_eq!(rest.call("GET", "/api/v1/me", &claude, None).await.0, 401);

    // Human tokens: not from a plain session, yes from a human one.
    let (status, _) = rest.call("POST", "/api/v1/me/tokens", &ui, Some(json!({}))).await;
    assert_eq!(status, 403);
    let (_, human) = concord_mcp::access::issue_token_with(
        &env.hub,
        "alice",
        "web",
        "admin",
        concord_mcp::model::TokenScope::Human,
        None,
    )
    .await
    .unwrap();
    let (_, hsid) = rest.login(&human).await;
    let hui = format!("cookie:{}", hsid.unwrap());
    let (status, v) = rest.call("POST", "/api/v1/me/tokens", &hui, Some(json!({ "label": "phone" }))).await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(v["scope"], "human");
}

#[sqlx::test(migrations = "./migrations")]
async fn cache_settings_from_the_web(pool: PgPool) {
    let env = Env::new(pool.clone()).await;
    let rest = env.rest();
    let alice = env.agent("alice").await;
    alice.ok("cache_put", json!({ "key": "k1", "value": [1, 2] })).await;
    let (_, sid) = rest.login(&env.tokens["bob"]).await;
    let bob = format!("cookie:{}", sid.unwrap());
    let bob_agent = env.agent("bob").await;

    let (status, v) = rest.call("GET", &format!("/api/v1/namespaces/{NS}/cache"), &bob, None).await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(v["workspace"]["entries"][0]["key"], "k1");
    assert_eq!(v["settings"]["effective"]["default_ttl_secs"], 3600);
    assert_eq!(v["can_manage"], false);
    let (status, _) = rest
        .call("PUT", &format!("/api/v1/namespaces/{NS}/cache/settings"), &bob, Some(json!({ "enabled": false })))
        .await;
    assert_eq!(status, 403);
    let (status, _) = rest.call("POST", &format!("/api/v1/namespaces/{NS}/cache/workspace/clear"), &bob, None).await;
    assert_eq!(status, 403);

    sqlx::query("UPDATE principals SET is_admin = TRUE WHERE id = 'alice'").execute(&pool).await.unwrap();
    sqlx::query("UPDATE grants SET role = 'admin' WHERE principal_id = 'alice'").execute(&pool).await.unwrap();
    env.hub.cache.bump(concord_mcp::http::ID_CLASS).await;
    let (_, sid) = rest.login(&env.tokens["alice"]).await;
    let admin = format!("cookie:{}", sid.unwrap());
    let (status, v) = rest
        .call(
            "PUT",
            &format!("/api/v1/namespaces/{NS}/cache/settings"),
            &admin,
            Some(json!({ "default_ttl_secs": 120, "private_enabled": false })),
        )
        .await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(v["effective"]["default_ttl_secs"], 120);
    assert_eq!(v["overridden"], json!(["default_ttl_secs", "private_enabled"]));
    let e = bob_agent.err("cache_put", json!({ "key": "p", "value": 1, "scope": "private" })).await;
    assert_eq!(e["code"], "forbidden");
    let (status, v) = rest
        .call("PUT", "/api/v1/settings/cache", &admin, Some(json!({ "persist_after_hits": 7, "hub_ttl_secs": 30 })))
        .await;
    assert_eq!(status, 200, "{v:#}");
    let (_, v) = rest.call("GET", &format!("/api/v1/namespaces/{NS}/cache"), &admin, None).await;
    assert_eq!(v["settings"]["effective"]["persist_after_hits"], 7, "hub defaults apply where the namespace is silent");
    let (status, v) = rest.call("POST", &format!("/api/v1/namespaces/{NS}/cache/workspace/clear"), &admin, None).await;
    assert_eq!(status, 200, "{v:#}");
    let g = bob_agent.ok("cache_get", json!({ "key": "k1" })).await;
    assert_eq!(g["found"], false);
}
