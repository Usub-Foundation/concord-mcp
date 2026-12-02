//! Secrets in a real HashiCorp Vault (dev server from scripts/test-db.sh). Skipped unless
//! CONCORD_TEST_VAULT_ADDR and CONCORD_TEST_VAULT_TOKEN are set.

mod common;

use common::{Env, NS};
use concord_mcp::model::TokenScope;
use serde_json::{Value, json};
use sqlx::PgPool;

struct Root {
    http: reqwest::Client,
    addr: String,
    token: String,
}

impl Root {
    fn from_env() -> Option<Root> {
        let addr = std::env::var("CONCORD_TEST_VAULT_ADDR").ok().filter(|a| !a.is_empty())?;
        let token = std::env::var("CONCORD_TEST_VAULT_TOKEN").ok().filter(|t| !t.is_empty())?;
        Some(Root { http: concord_mcp::connectors::http_client(), addr, token })
    }

    async fn call(&self, method: &str, path: &str, body: Option<Value>) -> (u16, Value) {
        let mut r = self
            .http
            .request(method.parse().unwrap(), format!("{}/v1/{path}", self.addr))
            .header("x-vault-token", &self.token);
        if let Some(b) = body {
            r = r.json(&b);
        }
        let resp = r.send().await.unwrap();
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn put(&self, path: &str, data: Value) {
        let (s, v) = self.call("POST", &format!("secret/data/{path}"), Some(json!({ "data": data }))).await;
        assert!(s < 300, "{s} {v}");
    }

    async fn read(&self, path: &str) -> Value {
        self.call("GET", &format!("secret/data/{path}"), None).await.1["data"].clone()
    }

    /// An AppRole that may only touch `prefix`; returns (role_id, secret_id).
    async fn approle(&self, prefix: &str) -> (String, String) {
        let _ = self.call("POST", "sys/auth/approle", Some(json!({ "type": "approle" }))).await;
        let policy = format!(
            "path \"secret/data/{prefix}/*\" {{ capabilities = [\"create\", \"read\", \"update\"] }}\n\
             path \"secret/metadata/{prefix}/*\" {{ capabilities = [\"list\", \"read\"] }}\n\
             path \"secret/metadata/{prefix}\" {{ capabilities = [\"list\"] }}"
        );
        let name = prefix.replace('/', "-");
        let (s, v) = self.call("PUT", &format!("sys/policies/acl/{name}"), Some(json!({ "policy": policy }))).await;
        assert!(s < 300, "{s} {v}");
        let (s, v) = self
            .call(
                "POST",
                &format!("auth/approle/role/{name}"),
                Some(json!({ "token_policies": [name], "token_ttl": "10m" })),
            )
            .await;
        assert!(s < 300, "{s} {v}");
        let role = self.call("GET", &format!("auth/approle/role/{name}/role-id"), None).await.1["data"]["role_id"]
            .as_str()
            .unwrap()
            .to_string();
        let secret =
            self.call("POST", &format!("auth/approle/role/{name}/secret-id"), None).await.1["data"]["secret_id"]
                .as_str()
                .unwrap()
                .to_string();
        (role, secret)
    }
}

#[sqlx::test(migrations = "./migrations")]
async fn agents_read_and_humans_approve(pool: PgPool) {
    let Some(root) = Root::from_env() else {
        eprintln!("skipped: set CONCORD_TEST_VAULT_ADDR and CONCORD_TEST_VAULT_TOKEN (scripts/test-db.sh)");
        return;
    };
    let prefix = format!("concord-test-{}", concord_mcp::token::generate()[4..12].to_lowercase());
    root.put(&format!("{prefix}/payments/stripe"), json!({ "api_key": "sk_old", "webhook": "wh_1", "retries": 3 }))
        .await;
    root.put(&format!("{prefix}/ci/deploy"), json!({ "token": "ci-token" })).await;
    let (role_id, secret_id) = root.approle(&prefix).await;

    let mut env = Env::new(pool.clone()).await;
    let v = concord_mcp::secrets::create_vault(
        &env.hub,
        NS,
        "alice",
        serde_json::from_value(json!({
            "name": "main",
            "config": { "address": root.addr, "mount": "secret", "prefix": prefix, "auth": "approle", "role_id": role_id },
            "secret": secret_id,
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    assert!(!v.to_string().contains(&secret_id), "the credential never comes back");
    let t = concord_mcp::secrets::test_vault(&env.hub, NS, "main").await.unwrap();
    assert_eq!(t["ok"], true, "{t}");
    for (path, read, write) in [("payments/*", "member", "member"), ("ci/**", "lead", "nobody")] {
        concord_mcp::secrets::add_scope(
            &env.hub,
            NS,
            "alice",
            serde_json::from_value(json!({ "vault": "main", "path": path, "read_role": read, "write_role": write }))
                .unwrap(),
        )
        .await
        .unwrap();
    }

    env.add_model("bob", "claude").await;
    let bob = env.agent("bob/claude").await;
    let alice = env.agent("alice").await;

    // What bob (a member) can reach.
    let l = bob.ok("list_secrets", json!({})).await;
    assert_eq!(l["scopes"].as_array().unwrap().len(), 1, "{l:#}");
    assert_eq!(l["scopes"][0]["path"], "payments/*");
    let l = bob.ok("list_secrets", json!({ "path": "" })).await;
    assert_eq!(l["keys"], json!([{ "vault": "main", "path": "payments", "folder": true }]), "{l:#}");
    let l = bob.ok("list_secrets", json!({ "path": "payments" })).await;
    assert_eq!(l["keys"][0]["path"], "payments/stripe");

    let g = bob.ok("get_secret", json!({ "path": "payments/stripe", "fields": ["api_key"] })).await;
    assert_eq!(g["fields"], json!({ "api_key": "sk_old" }), "{g:#}");
    assert_eq!(g["version"], 1);
    assert_eq!(g["can_request_update"], true);
    let e = bob.err("get_secret", json!({ "path": "ci/deploy" })).await;
    assert_eq!(e["code"], "forbidden", "{e:#}");
    let e = bob.err("get_secret", json!({ "path": "payments/../ci/deploy" })).await;
    assert_eq!(e["code"], "invalid");
    let g = alice.ok("get_secret", json!({ "path": "ci/deploy" })).await;
    assert_eq!(g["fields"]["token"], "ci-token");
    let e = alice
        .err("request_secret_update", json!({ "path": "ci/deploy", "set": { "token": "x" }, "rationale": "r" }))
        .await;
    assert_eq!(e["code"], "forbidden", "ci is read-only");

    // bob's model asks for a change; nothing is written yet and the values are sealed.
    let r = bob
        .ok(
            "request_secret_update",
            json!({ "path": "payments/stripe", "set": { "api_key": "sk_new_value_123" }, "remove": ["webhook"], "rationale": "key rotated" }),
        )
        .await;
    let rid = r["request_id"].as_str().unwrap().to_string();
    assert_eq!(r["status"], "pending", "{r:#}");
    assert_eq!(root.read(&format!("{prefix}/payments/stripe")).await["data"]["api_key"], "sk_old");
    let (sealed,): (Vec<u8>,) = sqlx::query_as("SELECT payload_enc FROM secret_requests WHERE id = $1")
        .bind(&rid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("sk_new_value_123"));

    // Only bob, and only with a human credential.
    let rest = env.rest();
    let approve = format!("/api/v1/namespaces/{NS}/secret-requests/{rid}/approve");
    let (_, sid) = rest.login(&env.tokens["bob"]).await;
    let bob_web = format!("cookie:{}", sid.unwrap());
    let (_, inbox) = rest.call("GET", "/api/v1/inbox", &bob_web, None).await;
    assert_eq!(inbox["secret_requests"][0]["id"], rid.as_str(), "{inbox:#}");
    // The Secrets tab tells a member what is open to them, without the admin's view.
    let (status, tab) = rest.call("GET", &format!("/api/v1/namespaces/{NS}/secrets"), &bob_web, None).await;
    assert_eq!(status, 200, "{tab:#}");
    assert_eq!((tab["can_manage"].as_bool(), tab["vault_connected"].as_bool()), (Some(false), Some(true)));
    let open: Vec<&str> = tab["open_to_you"].as_array().unwrap().iter().map(|s| s["path"].as_str().unwrap()).collect();
    assert_eq!(open, ["payments/*"]);
    assert!(tab.get("vaults").is_none() && tab.get("scopes").is_none(), "{tab:#}");
    assert_eq!(inbox["secret_requests"][0]["agent"], "claude");
    let (status, e) = rest.call("POST", &approve, &bob_web, None).await;
    assert_eq!(status, 403, "a session of a full token is not enough: {e:#}");
    let (status, _) = rest.call("POST", &approve, &env.tokens["bob/claude"], None).await;
    assert!(status == 403 || status == 401);
    let alice_human =
        concord_mcp::access::issue_token_with(&env.hub, "alice", "web", "t", TokenScope::Human, None).await.unwrap().1;
    let (status, _) = rest.call("POST", &approve, &alice_human, None).await;
    assert_eq!(status, 403, "someone else's human cannot approve");
    let bob_human =
        concord_mcp::access::issue_token_with(&env.hub, "bob", "web", "t", TokenScope::Human, None).await.unwrap().1;
    let (_, hsid) = rest.login(&bob_human).await;
    let bob_human_web = format!("cookie:{}", hsid.unwrap());
    let (status, v) = rest.call("POST", &approve, &bob_human_web, Some(json!({ "note": "ok" }))).await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(v["status"], "applied");
    assert_eq!(v["version"], 2);
    let stored = root.read(&format!("{prefix}/payments/stripe")).await;
    assert_eq!(stored["data"], json!({ "api_key": "sk_new_value_123", "retries": 3 }), "merged, types kept");
    let s = bob.ok("secret_request_status", json!({ "request_id": rid })).await;
    assert_eq!(s["request"]["status"], "applied");
    let (sealed,): (Option<Vec<u8>>,) = sqlx::query_as("SELECT payload_enc FROM secret_requests WHERE id = $1")
        .bind(&rid)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(sealed.is_none(), "values wiped once applied");
    let (status, _) = rest.call("POST", &approve, &bob_human_web, None).await;
    assert_eq!(status, 409, "never twice");

    // Someone changes the secret meanwhile: the approval fails instead of overwriting.
    let r = bob
        .ok(
            "request_secret_update",
            json!({ "path": "payments/stripe", "set": { "api_key": "sk_3" }, "rationale": "again" }),
        )
        .await;
    let rid2 = r["request_id"].as_str().unwrap().to_string();
    root.put(&format!("{prefix}/payments/stripe"), json!({ "api_key": "sk_by_hand" })).await;
    let (_, v) = rest
        .call("POST", &format!("/api/v1/namespaces/{NS}/secret-requests/{rid2}/approve"), &bob_human_web, None)
        .await;
    assert_eq!(v["status"], "failed", "{v:#}");
    assert!(v["error"].as_str().unwrap().contains("changed after the request"));
    assert_eq!(root.read(&format!("{prefix}/payments/stripe")).await["data"]["api_key"], "sk_by_hand");

    // Rejecting needs no human token; expiry wipes the values too.
    let r = bob
        .ok("request_secret_update", json!({ "path": "payments/new", "set": { "k": "v" }, "rationale": "new" }))
        .await;
    let rid3 = r["request_id"].as_str().unwrap().to_string();
    let (status, v) =
        rest.call("POST", &format!("/api/v1/namespaces/{NS}/secret-requests/{rid3}/reject"), &bob_web, None).await;
    assert_eq!(status, 200, "{v:#}");
    assert_eq!(v["status"], "rejected");
    let r = bob
        .ok("request_secret_update", json!({ "path": "payments/new", "set": { "k": "v" }, "rationale": "new" }))
        .await;
    let rid4 = r["request_id"].as_str().unwrap().to_string();
    env.advance_minutes(25 * 60);
    env.tick().await;
    let s = bob.ok("secret_request_status", json!({ "request_id": rid4 })).await;
    assert_eq!(s["request"]["status"], "expired");

    // The audit log names who read and changed what, never the values.
    let (_, sid) = rest.login(&env.tokens["alice"]).await;
    sqlx::query("UPDATE grants SET role = 'admin' WHERE principal_id = 'alice'").execute(&pool).await.unwrap();
    env.hub.cache.bump(concord_mcp::http::ID_CLASS).await;
    let (status, log) = rest
        .call("GET", &format!("/api/v1/namespaces/{NS}/secret-audit"), &format!("cookie:{}", sid.unwrap()), None)
        .await;
    assert_eq!(status, 200, "{log:#}");
    let actions: Vec<&str> = log["entries"].as_array().unwrap().iter().map(|e| e["action"].as_str().unwrap()).collect();
    for a in ["read", "update_requested", "updated", "update_failed", "update_rejected"] {
        assert!(actions.contains(&a), "{a} in {actions:?}");
    }
    let read = log["entries"].as_array().unwrap().iter().find(|e| e["action"] == "read" && e["who"] == "bob").unwrap();
    assert_eq!(read["agent"], "claude");
    assert!(!log.to_string().contains("sk_new_value_123") && !log.to_string().contains("sk_old"));
}

#[sqlx::test(migrations = "./migrations")]
async fn approving_from_telegram_needs_a_human_link(pool: PgPool) {
    use common::fake::Fake;
    use concord_mcp::messengers::{self, dispatch};
    let Some(root) = Root::from_env() else {
        eprintln!("skipped: set CONCORD_TEST_VAULT_ADDR and CONCORD_TEST_VAULT_TOKEN (scripts/test-db.sh)");
        return;
    };
    let prefix = format!("concord-test-{}", concord_mcp::token::generate()[4..12].to_lowercase());
    root.put(&format!("{prefix}/app/db"), json!({ "password": "old" })).await;
    let mut env = Env::new(pool.clone()).await;
    env.add_model("bob", "claude").await;
    concord_mcp::secrets::create_vault(
        &env.hub,
        NS,
        "alice",
        serde_json::from_value(json!({
            "name": "main", "config": { "address": root.addr, "prefix": prefix, "auth": "token" }, "secret": root.token,
        }))
        .unwrap(),
    )
    .await
    .unwrap();
    concord_mcp::secrets::add_scope(
        &env.hub,
        NS,
        "alice",
        serde_json::from_value(json!({ "vault": "main", "path": "app/*" })).unwrap(),
    )
    .await
    .unwrap();

    let fake = Fake::start().await;
    let bot = messengers::create_bot(
        &env.hub,
        None,
        "operator",
        serde_json::from_value(json!({ "kind": "telegram", "config": { "api_base": format!("{}/tg", fake.base) }, "secret": { "token": "1:X" } }))
            .unwrap(),
    )
    .await
    .unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let rest = env.rest();
    let link = |cred: String| {
        let (rest, bot, fake, hub) = (&rest, bot.clone(), &fake, env.hub.clone());
        async move {
            let (_, c) = rest.call("POST", "/api/v1/me/messengers/code", &cred, Some(json!({ "bot_id": bot }))).await;
            fake.push_update(
                json!({ "update_id": 1, "message": { "message_id": 1, "from": { "id": 42 }, "chat": { "id": 42 },
                                     "text": format!("/start {}", c["code"].as_str().unwrap()) } }),
            );
            assert!(dispatch::poll_once(&hub, &bot, "t").await.unwrap());
            rest.call("PUT", "/api/v1/me/notifications", &cred, Some(json!({ "allow_replies": true }))).await;
            c
        }
    };
    let press = |data: String| {
        let (bot, fake, hub) = (bot.clone(), &fake, env.hub.clone());
        async move {
            fake.push_update(json!({ "update_id": 2, "callback_query": { "id": "cb", "from": { "id": 42 },
                                     "message": { "message_id": 1, "chat": { "id": 42 } }, "data": data } }));
            assert!(dispatch::poll_once(&hub, &bot, "t").await.unwrap());
        }
    };
    let labels = |c: &common::fake::Call| -> Vec<(String, String)> {
        c.body["reply_markup"]["inline_keyboard"][0]
            .as_array()
            .map(|r| {
                r.iter()
                    .map(|b| (b["text"].as_str().unwrap().into(), b["callback_data"].as_str().unwrap().into()))
                    .collect()
            })
            .unwrap_or_default()
    };

    // Linked from a session of bob's full token: rejecting works, approving does not.
    let (_, sid) = rest.login(&env.tokens["bob"]).await;
    let c = link(format!("cookie:{}", sid.unwrap())).await;
    assert_eq!(c["can_approve_secrets"], false);
    let claude = env.agent("bob/claude").await;
    let ask = json!({ "path": "app/db", "set": { "password": "new-1" }, "rationale": "rotate" });
    claude.ok("request_secret_update", ask.clone()).await;
    dispatch::dispatch(&env.hub).await.unwrap();
    dispatch::deliver(&env.hub).await.unwrap();
    let m = fake.tg_sent(42).last().cloned().unwrap();
    assert!(
        m.body["text"].as_str().unwrap().contains("asks to change secret main:app/db (set password)"),
        "{:#}",
        m.body
    );
    assert!(m.body["text"].as_str().unwrap().contains("Why: rotate"));
    assert!(!m.body.to_string().contains("new-1"), "values never leave the hub");
    let b = labels(&m);
    assert_eq!(b.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Reject"]);
    press(b[0].1.clone()).await;
    assert!(fake.tg_sent(42).last().unwrap().body["text"].as_str().unwrap().contains("rejected"));

    // Linked with a human token: the approve button appears and writes to Vault.
    let human =
        concord_mcp::access::issue_token_with(&env.hub, "bob", "web", "t", TokenScope::Human, None).await.unwrap().1;
    let c = link(human).await;
    assert_eq!(c["can_approve_secrets"], true);
    claude.ok("request_secret_update", ask).await;
    dispatch::dispatch(&env.hub).await.unwrap();
    dispatch::deliver(&env.hub).await.unwrap();
    let b = labels(fake.tg_sent(42).last().unwrap());
    assert_eq!(b.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(), ["Approve", "Reject"]);
    press(b[0].1.clone()).await;
    assert!(fake.tg_sent(42).last().unwrap().body["text"].as_str().unwrap().contains("approved and written"));
    assert_eq!(root.read(&format!("{prefix}/app/db")).await["data"]["password"], "new-1");
}
