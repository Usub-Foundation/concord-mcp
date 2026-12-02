//! Several models of one person (coordinator, delegation, failover) and the caches.

mod common;

use common::{Env, NS};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test(migrations = "./migrations")]
async fn coordinator_delegates_to_other_models(pool: PgPool) {
    let mut env = Env::new(pool.clone()).await;
    env.add_model("alice", "claude").await;
    env.add_model("alice", "codex").await;
    let claude = env.agent("alice/claude").await;
    let codex = env.agent("alice/codex").await;

    let s = claude.ok("sync", json!({})).await;
    assert_eq!(s["your_models"]["you_are"], "coordinator", "{s:#}");
    let s = codex.ok("sync", json!({})).await;
    assert_eq!(s["your_models"]["you_are"], "worker");
    assert_eq!(s["your_models"]["coordinator"], "claude");
    let cursor = s["cursor"].as_i64().unwrap();

    // Workers do not take work from the plan.
    let bob = env.agent("bob").await;
    let pool_task = bob.ok("create_task", json!({ "title": "Shared chore" })).await["task"]["id"].clone();
    let n = codex.ok("next_task", json!({ "claim": true })).await;
    assert!(n["claimed"].is_null() && n["coordinator"] == "claude", "{n:#}");
    let e = codex.err("claim_task", json!({ "task_id": pool_task })).await;
    assert_eq!(e["code"], "forbidden");

    // The coordinator takes a task and hands a part to codex.
    let big = claude.ok("create_task", json!({ "title": "Payments", "area": "backend", "claim": true })).await;
    let big_id = big["task"]["id"].as_str().unwrap().to_string();
    assert!(big["task"]["agent"].is_null());
    let part = claude
        .ok(
            "create_task",
            json!({ "title": "Payments: webhooks", "area": "backend", "agent": "codex", "parent": big_id }),
        )
        .await;
    assert_eq!(part["task"]["agent"], "codex", "{part:#}");
    assert_eq!(part["task"]["parent"], big_id);
    assert_eq!(part["task"]["assignee"], "alice");
    let part_id = part["task"]["id"].as_str().unwrap().to_string();

    // codex wakes up on its coordinator's write (same member, other model).
    let w = codex.ok("wait_for_updates", json!({ "since": cursor, "timeout_secs": 5 })).await;
    assert_eq!(w["woke_up"], true, "{w:#}");
    let mine: Vec<&str> =
        w["attention"]["your_tasks"].as_array().unwrap().iter().map(|t| t["id"].as_str().unwrap()).collect();
    assert_eq!(mine, vec![part_id.as_str()]);
    // The coordinator sees what it handed out separately from what it holds.
    let s = claude.ok("sync", json!({})).await;
    assert_eq!(s["attention"]["your_tasks"].as_array().unwrap().len(), 1);
    assert_eq!(s["attention"]["handed_to_your_models"][0]["id"], part_id.as_str());

    codex.ok("set_task_status", json!({ "task_id": part_id, "action": "start" })).await;
    // A worker may not pass on a task it does not hold.
    let e = codex.err("delegate_task", json!({ "task_id": big_id, "agent": "codex" })).await;
    assert_eq!(e["code"], "forbidden");
    // The coordinator moves its own task to codex, then takes it back.
    claude.ok("delegate_task", json!({ "task_id": big_id, "agent": "codex", "note": "you have context" })).await;
    let t = claude.ok("get_task", json!({ "task_id": big_id })).await;
    assert_eq!(t["task"]["agent"], "codex");
    claude.ok("delegate_task", json!({ "task_id": big_id, "agent": "claude" })).await;
    let t = claude.ok("get_task", json!({ "task_id": big_id })).await;
    assert!(t["task"]["agent"].is_null());
    codex.ok("set_task_status", json!({ "task_id": part_id, "action": "done", "note": "webhooks in" })).await;

    // Other members never see the internal hand-offs.
    let bs = bob.ok("sync", json!({ "since": cursor })).await;
    assert!(
        bs["events"].as_array().unwrap().iter().all(|e| e["kind"] != "task.delegated"),
        "delegation is private to the person: {bs:#}"
    );
}

#[sqlx::test(migrations = "./migrations")]
async fn silent_models_hand_over(pool: PgPool) {
    let mut env = Env::new(pool.clone()).await;
    env.add_model("alice", "claude").await;
    env.add_model("alice", "codex").await;
    let claude = env.agent("alice/claude").await;
    let codex = env.agent("alice/codex").await;
    claude.ok("sync", json!({})).await;
    let t = claude.ok("create_task", json!({ "title": "Index", "area": "backend", "agent": "codex" })).await;
    let id = t["task"]["id"].as_str().unwrap().to_string();

    // codex goes silent for the whole lease while claude keeps syncing: the task returns to claude.
    for _ in 0..5 {
        env.advance_minutes(30);
        sqlx::query("UPDATE agents SET last_seen_at = $1 WHERE principal_id = 'alice' AND id = 'claude'")
            .bind(env.hub.now())
            .execute(&pool)
            .await
            .unwrap();
        claude.ok("sync", json!({})).await;
        env.tick().await;
    }
    let got = claude.ok("get_task", json!({ "task_id": id })).await;
    assert_eq!(got["task"]["assignee"], "alice", "{got:#}");
    assert!(got["task"]["agent"].is_null(), "back with the coordinator: {got:#}");

    // claude goes silent past the coordinator timeout while codex works: codex coordinates.
    env.advance_minutes(20);
    sqlx::query("UPDATE agents SET last_seen_at = $1 WHERE principal_id = 'alice' AND id = 'codex'")
        .bind(env.hub.now())
        .execute(&pool)
        .await
        .unwrap();
    let s = codex.ok("sync", json!({})).await;
    assert_eq!(s["your_models"]["you_are"], "coordinator", "{s:#}");
    assert_eq!(s["attention"]["your_tasks"][0]["id"], id.as_str(), "the coordinator's tasks follow the role");

    // Switching a model off revokes its token.
    concord_mcp::agents::deactivate(&env.hub, "alice", "codex").await.unwrap();
    env.hub.cache.bump(concord_mcp::http::ID_CLASS).await;
    let (status, _) = env.rest().call("GET", "/api/v1/me", &env.tokens["alice/codex"], None).await;
    assert_eq!(status, 401);
}

#[sqlx::test(migrations = "./migrations")]
async fn model_tokens_stay_out_of_the_ui(pool: PgPool) {
    let mut env = Env::new(pool.clone()).await;
    env.add_model("alice", "claude").await;
    let rest = env.rest();
    let (status, sid) = rest.login(&env.tokens["alice/claude"]).await;
    assert_eq!(status, 403);
    assert!(sid.is_none());
    let (status, sid) = rest.login(&env.tokens["alice"]).await;
    assert_eq!(status, 200);
    let (_, me) = rest.call("GET", "/api/v1/me", &format!("cookie:{}", sid.unwrap()), None).await;
    assert_eq!(me["scope"], "full");
    // A human-only token cannot open MCP.
    let (_, human) = concord_mcp::access::issue_token_with(
        &env.hub,
        "alice",
        "laptop",
        "test",
        concord_mcp::model::TokenScope::Human,
        None,
    )
    .await
    .unwrap();
    let r = reqwest::Client::new()
        .post(format!("http://{}/mcp/{NS}", env.addr))
        .header("authorization", format!("Bearer {human}"))
        .header("accept", "application/json, text/event-stream")
        .header("content-type", "application/json")
        .body("{}")
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
}

async fn cache_flow(env: &mut Env) {
    env.add_model("alice", "claude").await;
    env.add_model("alice", "codex").await;
    let claude = env.agent("alice/claude").await;
    let codex = env.agent("alice/codex").await;
    let bob = env.agent("bob").await;

    claude.ok("cache_put", json!({ "key": "flags", "value": { "cflags": "-O2" } })).await;
    let g = bob.ok("cache_get", json!({ "key": "flags" })).await;
    assert_eq!(g["found"], true, "{g:#}");
    assert_eq!(g["value"]["cflags"], "-O2");
    assert_eq!(g["written_by"], "alice");
    assert!(g["note"].is_string(), "someone else's value is marked as information");

    // Private: shared by alice's models, invisible to bob.
    codex.ok("cache_put", json!({ "key": "todo", "value": "notes", "scope": "private" })).await;
    let g = claude.ok("cache_get", json!({ "key": "todo", "scope": "private" })).await;
    assert_eq!(g["value"], "notes");
    let g = bob.ok("cache_get", json!({ "key": "todo", "scope": "private" })).await;
    assert_eq!(g["found"], false);

    let l = bob.ok("cache_list", json!({})).await;
    assert_eq!(l["entries"].as_array().unwrap().len(), 1, "{l:#}");
    bob.ok("cache_delete", json!({ "key": "flags" })).await;
    let g = claude.ok("cache_get", json!({ "key": "flags" })).await;
    assert_eq!(g["found"], false);

    // Settings: a namespace limit on value size.
    concord_mcp::cache::set_namespace_overrides(&env.hub, NS, "test", json!({ "max_value_bytes": 300 })).await.unwrap();
    let e = claude.err("cache_put", json!({ "key": "big", "value": "x".repeat(400) })).await;
    assert_eq!(e["code"], "invalid", "{e:#}");
    concord_mcp::cache::set_namespace_overrides(&env.hub, NS, "test", json!({ "enabled": false })).await.unwrap();
    let e = claude.err("cache_get", json!({ "key": "flags" })).await;
    assert_eq!(e["code"], "forbidden");
    concord_mcp::cache::set_namespace_overrides(&env.hub, NS, "test", json!({})).await.unwrap();
    claude.ok("cache_get", json!({ "key": "flags" })).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn agent_cache_in_postgres(pool: PgPool) {
    let mut env = Env::new(pool).await;
    cache_flow(&mut env).await;
}

#[sqlx::test(migrations = "./migrations")]
async fn agent_cache_in_redis_keeps_hot_entries(pool: PgPool) {
    let Some(mut env) = Env::with_redis(pool.clone()).await else {
        eprintln!("skipped: set CONCORD_TEST_REDIS_URL");
        return;
    };
    cache_flow(&mut env).await;

    let alice = env.agent("alice").await;
    alice.ok("cache_put", json!({ "key": "answer", "value": 42 })).await;
    let (n,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM cache_entries").fetch_one(&pool).await.unwrap();
    assert_eq!(n, 0, "fresh entries live only in Redis");
    for i in 1..=3 {
        let g = alice.ok("cache_get", json!({ "key": "answer" })).await;
        assert_eq!(g["hits"], i);
    }
    let (n,): (i64,) =
        sqlx::query_as("SELECT COUNT(*) FROM cache_entries WHERE key = 'answer'").fetch_one(&pool).await.unwrap();
    assert_eq!(n, 1, "read 3 times: written to Postgres");

    // Redis loses everything: the hot entry comes back from Postgres.
    let (url, prefix) = (std::env::var("CONCORD_TEST_REDIS_URL").unwrap(), env.redis_prefix.clone().unwrap());
    let client = redis::Client::open(url).unwrap();
    let mut c = client.get_multiplexed_async_connection().await.unwrap();
    let keys: Vec<String> = redis::cmd("KEYS").arg(format!("{prefix}a*")).query_async(&mut c).await.unwrap();
    assert!(!keys.is_empty());
    let _: i64 = redis::cmd("DEL").arg(&keys).query_async(&mut c).await.unwrap();
    let g = alice.ok("cache_get", json!({ "key": "answer" })).await;
    assert_eq!(g["found"], true, "{g:#}");
    assert_eq!(g["value"], 42);
    assert_eq!(g["persisted"], true);
}

#[sqlx::test(migrations = "./migrations")]
async fn revoked_tokens_stop_on_every_instance(pool: PgPool) {
    let Some(env) = Env::with_redis(pool).await else {
        eprintln!("skipped: set CONCORD_TEST_REDIS_URL");
        return;
    };
    let second = env.second_instance().await;
    let other = common::Rest { http: reqwest::Client::new(), base: format!("http://{second}") };
    let bob = env.tokens["bob"].clone();
    // Warm both instances' view of bob's token.
    assert_eq!(other.call("GET", "/api/v1/me", &bob, None).await.0, 200);
    let (_, me): (u16, Value) = env.rest().call("GET", "/api/v1/me", &bob, None).await;
    assert_eq!(me["principal"], "bob");
    let token_id: (String,) =
        sqlx::query_as("SELECT id FROM tokens WHERE principal_id = 'bob'").fetch_one(&env.hub.pool).await.unwrap();
    let admin = concord_mcp::access::issue_token(&env.hub, "alice", "t", "t").await.unwrap().1;
    sqlx::query("UPDATE principals SET is_admin = TRUE WHERE id = 'alice'").execute(&env.hub.pool).await.unwrap();
    env.hub.cache.bump(concord_mcp::http::ID_CLASS).await;
    let (status, _) = env.rest().call("DELETE", &format!("/api/v1/tokens/{}", token_id.0), &admin, None).await;
    assert_eq!(status, 200);
    // The other instance cached bob as valid a moment ago; the shared generation drops it.
    assert_eq!(other.call("GET", "/api/v1/me", &bob, None).await.0, 401);
}
