//! Secrets in HashiCorp Vault for the agents.
//!
//! An admin connects a Vault (KV v1/v2, token or AppRole) to a namespace and opens **scopes**:
//! path globs with the role needed to read them and to ask for a change. Agents read secrets in
//! their scopes directly (every read is audited). They never write: `request_secret_update`
//! stores the new values sealed and asks the agent's own human, who approves or rejects it in the
//! web UI (with a human token) or in their linked messenger. Only then the hub writes to Vault,
//! with check-and-set against the version the agent saw. Values are wiped from the hub as soon
//! as a request is decided or expires.

pub mod vault;

use serde::Deserialize;
use serde_json::{Map, Value, json};
use sqlx::PgConnection;
use sqlx::types::Json;
use time::OffsetDateTime;
use zeroize::Zeroizing;

use crate::clock::rfc3339;
use crate::connectors::crypto;
use crate::error::{HubError, Result};
use crate::hub::Hub;
use crate::model::{Caller, Role};
use vault::{Vault, VaultConfig, VaultError, clean_path};

pub const REQUEST_TTL_HOURS: i64 = 24;
const MAX_FIELDS: usize = 50;
const MAX_VALUE: usize = 64 * 1024;

// ---------- vault connections ----------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct VaultRow {
    pub id: String,
    pub namespace_id: String,
    pub name: String,
    pub config: Json<Value>,
    pub secret_enc: Vec<u8>,
    pub secret_hint: String,
    pub enabled: bool,
    pub last_error: Option<String>,
    pub created_by: String,
    pub created_at: OffsetDateTime,
}

impl VaultRow {
    pub fn config(&self) -> Result<VaultConfig> {
        serde_json::from_value(self.config.0.clone()).map_err(|e| HubError::Internal(format!("vault config: {e}")))
    }
    pub fn view(&self) -> Value {
        json!({
            "id": self.id,
            "name": self.name,
            "config": self.config.0,
            "credential": self.secret_hint,
            "enabled": self.enabled,
            "last_error": self.last_error,
            "created_by": self.created_by,
            "created_at": rfc3339(self.created_at),
        })
    }
    fn client(&self, hub: &Hub) -> Result<Vault> {
        let cred = Zeroizing::new(hub.secrets.open(&self.secret_enc)?);
        Ok(Vault::new(&self.id, self.config()?, cred, hub.http.clone()))
    }
}

pub async fn vaults(pool: &sqlx::PgPool, ns: &str) -> Result<Vec<VaultRow>> {
    Ok(sqlx::query_as("SELECT * FROM vaults WHERE namespace_id = $1 ORDER BY created_at")
        .bind(ns)
        .fetch_all(pool)
        .await?)
}

pub async fn load_vault(pool: &sqlx::PgPool, ns: &str, id: &str) -> Result<VaultRow> {
    let row: Option<VaultRow> =
        sqlx::query_as("SELECT * FROM vaults WHERE namespace_id = $1 AND (id = $2 OR name = $2)")
            .bind(ns)
            .bind(id)
            .fetch_optional(pool)
            .await?;
    row.ok_or_else(|| HubError::not_found(format!("vault {id} not found")))
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewVault {
    #[serde(default)]
    pub name: String,
    pub config: VaultConfig,
    /// Vault token, or AppRole secret_id. Stored encrypted, never returned.
    pub secret: String,
}

pub async fn create_vault(hub: &Hub, ns: &str, by: &str, n: NewVault) -> Result<Value> {
    n.config.validate()?;
    let secret = crate::ops::non_empty("credential", &n.secret, 4000)?;
    let id = format!("vlt_{}", &crate::token::generate()[4..14]);
    let name = if n.name.trim().is_empty() { "vault".to_string() } else { n.name.trim().to_lowercase() };
    crate::ops::valid_slug("vault name", &name)?;
    sqlx::query(
        "INSERT INTO vaults (id, namespace_id, name, config, secret_enc, secret_hint, created_by, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
    )
    .bind(&id)
    .bind(ns)
    .bind(&name)
    .bind(Json(serde_json::to_value(&n.config)?))
    .bind(hub.secrets.seal(&secret))
    .bind(crypto::hint(&secret))
    .bind(by)
    .bind(hub.now())
    .execute(&hub.pool)
    .await
    .map_err(|e| match &e {
        sqlx::Error::Database(d) if d.is_foreign_key_violation() => {
            HubError::not_found(format!("namespace {ns} not found"))
        }
        _ => HubError::Db(e),
    })?;
    audit(&hub.pool, ns, Who::person(by), "vault_added", Some(&id), "", &[], &name, hub.now()).await?;
    Ok(load_vault(&hub.pool, ns, &id).await?.view())
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct PatchVault {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub config: Option<VaultConfig>,
    #[serde(default)]
    pub secret: Option<String>,
    #[serde(default)]
    pub enabled: Option<bool>,
}

pub async fn update_vault(hub: &Hub, ns: &str, id: &str, by: &str, p: PatchVault) -> Result<Value> {
    let row = load_vault(&hub.pool, ns, id).await?;
    if let Some(c) = &p.config {
        c.validate()?;
    }
    let name = p.name.as_deref().map(|n| n.trim().to_lowercase()).filter(|n| !n.is_empty());
    if let Some(n) = &name {
        crate::ops::valid_slug("vault name", n)?;
    }
    let secret = p.secret.as_deref().map(str::trim).filter(|s| !s.is_empty());
    sqlx::query(
        "UPDATE vaults SET name = COALESCE($3, name), config = COALESCE($4, config), secret_enc = COALESCE($5, secret_enc),
                secret_hint = COALESCE($6, secret_hint), enabled = COALESCE($7, enabled), last_error = NULL
         WHERE namespace_id = $1 AND id = $2",
    )
    .bind(ns)
    .bind(&row.id)
    .bind(name)
    .bind(p.config.as_ref().map(serde_json::to_value).transpose()?.map(Json))
    .bind(secret.map(|s| hub.secrets.seal(s)))
    .bind(secret.map(crypto::hint))
    .bind(p.enabled)
    .execute(&hub.pool)
    .await?;
    audit(&hub.pool, ns, Who::person(by), "vault_changed", Some(&row.id), "", &[], &row.name, hub.now()).await?;
    Ok(load_vault(&hub.pool, ns, &row.id).await?.view())
}

pub async fn delete_vault(hub: &Hub, ns: &str, id: &str, by: &str) -> Result<()> {
    let row = load_vault(&hub.pool, ns, id).await?;
    sqlx::query("DELETE FROM vaults WHERE namespace_id = $1 AND id = $2")
        .bind(ns)
        .bind(&row.id)
        .execute(&hub.pool)
        .await?;
    audit(&hub.pool, ns, Who::person(by), "vault_removed", None, "", &[], &row.name, hub.now()).await?;
    Ok(())
}

pub async fn test_vault(hub: &Hub, ns: &str, id: &str) -> Result<Value> {
    let row = load_vault(&hub.pool, ns, id).await?;
    let v = row.client(hub)?;
    let res = v.check_access().await;
    let err = res.as_ref().err().map(|e| e.to_string());
    sqlx::query("UPDATE vaults SET last_error = $3 WHERE namespace_id = $1 AND id = $2")
        .bind(ns)
        .bind(&row.id)
        .bind(&err)
        .execute(&hub.pool)
        .await?;
    Ok(match res {
        Ok(detail) => json!({ "ok": true, "detail": detail }),
        Err(e) => json!({ "ok": false, "detail": e.to_string() }),
    })
}

// ---------- scopes ----------

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ScopeRow {
    pub id: String,
    pub vault_id: String,
    pub path: String,
    pub read_role: String,
    pub write_role: String,
    pub principals: Option<Json<Vec<String>>>,
    pub description: String,
}

impl ScopeRow {
    fn admits(&self, member: &str) -> bool {
        self.principals.as_ref().is_none_or(|p| p.0.iter().any(|x| x == member))
    }
    fn can_read(&self, c: &Caller) -> bool {
        self.admits(&c.member) && Role::parse(&self.read_role).is_some_and(|r| c.role.rank() >= r.rank())
    }
    fn can_request(&self, c: &Caller) -> bool {
        self.admits(&c.member) && Role::parse(&self.write_role).is_some_and(|r| c.role.rank() >= r.rank())
    }
    pub fn view(&self, vault_name: &str) -> Value {
        json!({
            "id": self.id, "vault": vault_name, "vault_id": self.vault_id, "path": self.path,
            "read_role": self.read_role, "write_role": self.write_role,
            "principals": self.principals.as_ref().map(|p| p.0.clone()), "description": self.description,
        })
    }
}

fn member() -> String {
    "member".into()
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewScope {
    /// Vault id or name.
    pub vault: String,
    /// Glob relative to the vault's prefix: "payments/*", "ci/**".
    pub path: String,
    #[serde(default = "member")]
    pub read_role: String,
    /// Role needed to ask for a change ("nobody" = read-only).
    #[serde(default = "member")]
    pub write_role: String,
    /// Only these people (and their models); empty = everyone with the role.
    #[serde(default)]
    pub principals: Option<Vec<String>>,
    #[serde(default)]
    pub description: String,
}

/// Scopes of enabled vaults.
pub async fn scopes(pool: &sqlx::PgPool, ns: &str) -> Result<Vec<ScopeRow>> {
    Ok(sqlx::query_as(
        "SELECT s.id, s.vault_id, s.path, s.read_role, s.write_role, s.principals, s.description
         FROM secret_scopes s JOIN vaults v ON v.id = s.vault_id
         WHERE s.namespace_id = $1 AND v.enabled ORDER BY s.created_at",
    )
    .bind(ns)
    .fetch_all(pool)
    .await?)
}

pub async fn add_scope(hub: &Hub, ns: &str, by: &str, n: NewScope) -> Result<Value> {
    let v = load_vault(&hub.pool, ns, &n.vault).await?;
    let path = n.path.trim().trim_matches('/').to_string();
    if path.is_empty() || path.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return Err(HubError::invalid("scope path is a glob like \"payments/*\" or \"ci/**\""));
    }
    if Role::parse(&n.read_role).is_none() {
        return Err(HubError::invalid("read_role is viewer, member, lead or admin"));
    }
    if n.write_role != "nobody" && Role::parse(&n.write_role).is_none() {
        return Err(HubError::invalid("write_role is viewer, member, lead, admin or nobody"));
    }
    let principals = n.principals.filter(|p| !p.is_empty());
    let id = format!("scp_{}", &crate::token::generate()[4..12]);
    sqlx::query(
        "INSERT INTO secret_scopes (id, namespace_id, vault_id, path, read_role, write_role, principals, description,
                                    created_by, created_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(&id)
    .bind(ns)
    .bind(&v.id)
    .bind(&path)
    .bind(&n.read_role)
    .bind(&n.write_role)
    .bind(principals.map(Json))
    .bind(n.description.trim())
    .bind(by)
    .bind(hub.now())
    .execute(&hub.pool)
    .await?;
    let detail = format!("read {} / update {}", n.read_role, n.write_role);
    audit(&hub.pool, ns, Who::person(by), "scope_added", Some(&v.id), &path, &[], &detail, hub.now()).await?;
    Ok(json!({ "id": id }))
}

pub async fn delete_scope(hub: &Hub, ns: &str, id: &str, by: &str) -> Result<()> {
    let row: Option<(String, String)> =
        sqlx::query_as("DELETE FROM secret_scopes WHERE namespace_id = $1 AND id = $2 RETURNING vault_id, path")
            .bind(ns)
            .bind(id)
            .fetch_optional(&hub.pool)
            .await?;
    let (vault_id, path) = row.ok_or_else(|| HubError::not_found(format!("scope {id} not found")))?;
    audit(&hub.pool, ns, Who::person(by), "scope_removed", Some(&vault_id), &path, &[], "", hub.now()).await?;
    Ok(())
}

// ---------- audit ----------

struct Who<'a> {
    principal: &'a str,
    agent: Option<&'a str>,
}

impl<'a> Who<'a> {
    fn person(p: &'a str) -> Who<'a> {
        Who { principal: p, agent: None }
    }
    fn caller(c: &'a Caller) -> Who<'a> {
        Who { principal: &c.member, agent: c.agent.as_deref() }
    }
}

#[allow(clippy::too_many_arguments)]
async fn audit(
    pool: &sqlx::PgPool,
    ns: &str,
    who: Who<'_>,
    action: &str,
    vault: Option<&str>,
    path: &str,
    fields: &[String],
    detail: &str,
    at: OffsetDateTime,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO secret_audit (namespace_id, at, principal_id, agent, action, vault_id, path, fields, detail)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
    )
    .bind(ns)
    .bind(at)
    .bind(who.principal)
    .bind(who.agent)
    .bind(action)
    .bind(vault)
    .bind(path)
    .bind(Json(fields))
    .bind(detail)
    .execute(pool)
    .await?;
    Ok(())
}

type AuditRow = (OffsetDateTime, String, Option<String>, String, Option<String>, String, Json<Vec<String>>, String);

pub async fn audit_log(pool: &sqlx::PgPool, ns: &str, limit: i64) -> Result<Value> {
    let rows: Vec<AuditRow> = sqlx::query_as(
        "SELECT a.at, a.principal_id, a.agent, a.action, v.name, a.path, a.fields, a.detail
         FROM secret_audit a LEFT JOIN vaults v ON v.id = a.vault_id
         WHERE a.namespace_id = $1 ORDER BY a.id DESC LIMIT $2",
    )
    .bind(ns)
    .bind(limit.clamp(1, 500))
    .fetch_all(pool)
    .await?;
    let entries: Vec<Value> = rows
        .into_iter()
        .map(|(at, who, agent, action, vault, path, fields, detail)| {
            json!({
                "at": rfc3339(at), "who": who, "agent": agent, "action": action, "vault": vault, "path": path,
                "fields": fields.0, "detail": detail,
            })
        })
        .collect();
    Ok(json!({ "entries": entries }))
}

// ---------- what agents do ----------

struct Resolved {
    vault: VaultRow,
    path: String,
    scope: ScopeRow,
}

/// Finds the vault and the scope that let `c` reach `path`; `write` asks for update rights.
async fn resolve(hub: &Hub, c: &Caller, vault: Option<&str>, path: &str, write: bool) -> Result<Resolved> {
    let path = clean_path(path)?;
    let all = vaults(&hub.pool, &c.namespace).await?;
    let candidates: Vec<&VaultRow> =
        all.iter().filter(|v| v.enabled && vault.is_none_or(|n| n == v.id || n == v.name)).collect();
    if candidates.is_empty() {
        return Err(HubError::not_found(match vault {
            Some(v) => format!("vault {v} is not connected to this namespace"),
            None => "no Vault is connected to this namespace".to_string(),
        }));
    }
    let scopes = scopes(&hub.pool, &c.namespace).await?;
    let mut matched_elsewhere = false;
    for v in &candidates {
        let mut matching: Vec<&ScopeRow> =
            scopes.iter().filter(|s| s.vault_id == v.id && crate::glob::matches(&s.path, &path)).collect();
        matching.sort_by_key(|s| std::cmp::Reverse(crate::glob::specificity(&s.path)));
        if let Some(s) = matching.iter().find(|s| if write { s.can_request(c) } else { s.can_read(c) }) {
            return Ok(Resolved { vault: (*v).clone(), path, scope: (*s).clone() });
        }
        matched_elsewhere |= !matching.is_empty();
    }
    Err(HubError::forbidden(if matched_elsewhere {
        format!(
            "{} {path} needs a higher role or is limited to named people (secret scopes, set by an admin)",
            if write { "asking to change" } else { "reading" }
        )
    } else {
        format!("{path} is outside every secret scope of this namespace; list_secrets shows what you can reach")
    }))
}

fn literal_prefix(glob: &str) -> String {
    glob.split('/').take_while(|s| !s.contains(['*', '?'])).collect::<Vec<_>>().join("/")
}

/// May a folder hold something a scope pattern matches?
fn folder_visible(pattern: &str, folder: &str) -> bool {
    let lit = literal_prefix(pattern);
    lit.is_empty() || lit == folder || lit.starts_with(&format!("{folder}/")) || folder.starts_with(&format!("{lit}/"))
}

/// Scopes the caller can use; with `path`, the keys under it they may see.
pub async fn list(hub: &Hub, c: &Caller, vault: Option<&str>, path: Option<&str>) -> Result<Value> {
    let all = vaults(&hub.pool, &c.namespace).await?;
    let scopes = scopes(&hub.pool, &c.namespace).await?;
    let name_of = |id: &str| all.iter().find(|v| v.id == id).map(|v| v.name.clone()).unwrap_or_default();
    let mine: Vec<&ScopeRow> = scopes.iter().filter(|s| s.can_read(c) || s.can_request(c)).collect();
    let scope_list: Vec<Value> = mine
        .iter()
        .map(|s| {
            let mut v = s.view(&name_of(&s.vault_id));
            v["you_can_read"] = json!(s.can_read(c));
            v["you_can_request_update"] = json!(s.can_request(c));
            v
        })
        .collect();
    let Some(path) = path else {
        let hint = if scope_list.is_empty() {
            "No secret is open to you here. An admin connects a Vault and opens scopes in the web UI."
        } else {
            "list_secrets(path=...) lists keys; get_secret reads one; request_secret_update asks your human to approve a change."
        };
        return Ok(json!({ "scopes": scope_list, "hint": hint }));
    };
    let folder = if path.trim().trim_matches('/').is_empty() { String::new() } else { clean_path(path)? };
    let mut out = vec![];
    for v in all.iter().filter(|v| v.enabled && vault.is_none_or(|n| n == v.id || n == v.name)) {
        let vs: Vec<&&ScopeRow> = mine.iter().filter(|s| s.vault_id == v.id).collect();
        if vs.is_empty() {
            continue;
        }
        let keys = v.client(hub)?.list(&folder).await.map_err(HubError::from)?;
        for k in keys {
            let full = if folder.is_empty() {
                k.trim_end_matches('/').to_string()
            } else {
                format!("{folder}/{}", k.trim_end_matches('/'))
            };
            let is_folder = k.ends_with('/');
            let visible = if is_folder {
                vs.iter().any(|s| folder_visible(&s.path, &full))
            } else {
                vs.iter().any(|s| crate::glob::matches(&s.path, &full))
            };
            if visible {
                out.push(json!({ "vault": v.name, "path": full, "folder": is_folder }));
            }
        }
    }
    Ok(json!({ "path": folder, "keys": out }))
}

/// Reads a secret (all fields, or `fields`). Audited.
pub async fn get(
    hub: &Hub,
    c: &Caller,
    vault: Option<&str>,
    path: &str,
    fields: &[String],
    version: Option<i64>,
) -> Result<Value> {
    let r = resolve(hub, c, vault, path, false).await?;
    let secret = match r.vault.client(hub)?.read(&r.path, version).await {
        Ok(s) => s,
        Err(e) => {
            let detail = e.to_string();
            audit(
                &hub.pool,
                &c.namespace,
                Who::caller(c),
                "read_failed",
                Some(&r.vault.id),
                &r.path,
                fields,
                &detail,
                hub.now(),
            )
            .await?;
            return Err(e.into());
        }
    };
    let mut data = Map::new();
    let mut missing = vec![];
    if fields.is_empty() {
        data = secret.data.clone();
    } else {
        for f in fields {
            match secret.data.get(f) {
                Some(v) => {
                    data.insert(f.clone(), v.clone());
                }
                None => missing.push(f.clone()),
            }
        }
    }
    let names: Vec<String> = data.keys().cloned().collect();
    audit(&hub.pool, &c.namespace, Who::caller(c), "read", Some(&r.vault.id), &r.path, &names, "", hub.now()).await?;
    Ok(json!({
        "vault": r.vault.name,
        "path": r.path,
        "version": secret.version,
        "fields": data,
        "missing_fields": missing,
        "all_fields": secret.data.keys().collect::<Vec<_>>(),
        "can_request_update": r.scope.can_request(c),
        "care": "Use these values only for the task at hand. Never put them into tasks, messages, notes, the cache, commits or logs.",
    }))
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateRequest {
    #[serde(default)]
    pub vault: Option<String>,
    pub path: String,
    #[serde(default)]
    pub set: Map<String, Value>,
    #[serde(default)]
    pub remove: Vec<String>,
    pub rationale: String,
}

fn describe_fields(set: &[String], remove: &[String]) -> String {
    let mut parts = vec![];
    if !set.is_empty() {
        parts.push(format!("set {}", set.join(", ")));
    }
    if !remove.is_empty() {
        parts.push(format!("remove {}", remove.join(", ")));
    }
    parts.join("; ")
}

/// Asks the caller's human to approve a change of a secret.
pub async fn request_update(hub: &Hub, c: &Caller, u: UpdateRequest) -> Result<Value> {
    if u.set.is_empty() && u.remove.is_empty() {
        return Err(HubError::invalid("give the fields to change in `set` and/or to delete in `remove`"));
    }
    if u.set.len() + u.remove.len() > MAX_FIELDS {
        return Err(HubError::invalid(format!("at most {MAX_FIELDS} fields per request")));
    }
    let rationale = crate::ops::non_empty("rationale", &u.rationale, 2000)?;
    for k in u.set.keys().chain(u.remove.iter()) {
        if k.trim().is_empty() || k.len() > 200 || k.chars().any(|ch| ch.is_control()) {
            return Err(HubError::invalid(format!("invalid field name {k:?}")));
        }
    }
    if let Some(k) = u.remove.iter().find(|k| u.set.contains_key(*k)) {
        return Err(HubError::invalid(format!("{k} is both set and removed")));
    }
    let payload = Zeroizing::new(serde_json::to_string(&u.set)?);
    if payload.len() > MAX_VALUE {
        return Err(HubError::invalid("the new values are too large"));
    }
    let r = resolve(hub, c, u.vault.as_deref(), &u.path, true).await?;
    let base = r.vault.client(hub)?.version_of(&r.path).await.map_err(HubError::from)?;
    let now = hub.now();
    let expires = now + time::Duration::hours(REQUEST_TTL_HOURS);
    let id = format!("SR-{}", &crate::token::generate()[4..12]);
    let set_fields: Vec<String> = u.set.keys().cloned().collect();
    sqlx::query(
        "INSERT INTO secret_requests (namespace_id, id, vault_id, path, set_fields, remove_fields, payload_enc, base_version,
                                      requested_by, agent, approver, rationale, status, created_at, expires_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $9, $11, 'pending', $12, $13)",
    )
    .bind(&c.namespace)
    .bind(&id)
    .bind(&r.vault.id)
    .bind(&r.path)
    .bind(Json(&set_fields))
    .bind(Json(&u.remove))
    .bind(hub.secrets.seal(&payload))
    .bind(base)
    .bind(&c.member)
    .bind(c.agent.as_deref())
    .bind(&rationale)
    .bind(now)
    .bind(expires)
    .execute(&hub.pool)
    .await?;
    let mut fields = set_fields.clone();
    fields.extend(u.remove.iter().cloned());
    audit(&hub.pool, &c.namespace, Who::caller(c), "update_requested", Some(&r.vault.id), &r.path, &fields, &id, now)
        .await?;
    let who = match c.agent.as_deref() {
        Some(a) => format!("{} ({a})", c.member),
        None => c.member.clone(),
    };
    let summary = format!(
        "{who} asks to change secret {}:{} ({}); approve or reject",
        r.vault.name,
        r.path,
        describe_fields(&set_fields, &u.remove)
    );
    let (member, request_id) = (c.member.clone(), id.clone());
    hub.write_by(c, move |op| {
        Box::pin(async move {
            op.emit("secret.update_requested", None, Some(vec![member]), summary, json!({ "request_id": request_id }))
                .await
                .map(|_| ())
        })
    })
    .await?;
    Ok(json!({
        "request_id": id,
        "status": "pending",
        "expires_at": rfc3339(expires),
        "base_version": base,
        "next": "Your human approves or rejects it in the concord web UI (Inbox) or in their messenger. Check with secret_request_status. Never ask them to paste the values anywhere.",
    }))
}

#[derive(sqlx::FromRow)]
struct RequestRow {
    namespace_id: String,
    id: String,
    vault: String,
    path: String,
    set_fields: Json<Vec<String>>,
    remove_fields: Json<Vec<String>>,
    requested_by: String,
    agent: Option<String>,
    rationale: String,
    status: String,
    decided_by: Option<String>,
    decided_via: Option<String>,
    decision_note: Option<String>,
    result_version: Option<i64>,
    error: Option<String>,
    created_at: OffsetDateTime,
    decided_at: Option<OffsetDateTime>,
    expires_at: OffsetDateTime,
}

const REQUEST_COLS: &str = "r.namespace_id, r.id, v.name AS vault, r.path, r.set_fields, r.remove_fields, r.requested_by,
    r.agent, r.rationale, r.status, r.decided_by, r.decided_via, r.decision_note, r.result_version, r.error, r.created_at,
    r.decided_at, r.expires_at";

fn request_view(r: RequestRow) -> Value {
    json!({
        "namespace": r.namespace_id, "id": r.id, "vault": r.vault, "path": r.path,
        "summary": describe_fields(&r.set_fields.0, &r.remove_fields.0),
        "set_fields": r.set_fields.0, "remove_fields": r.remove_fields.0,
        "requested_by": r.requested_by, "agent": r.agent,
        "rationale": crate::ops::untrusted(&r.requested_by, &r.rationale),
        "status": r.status, "decided_by": r.decided_by, "decided_via": r.decided_via, "decision_note": r.decision_note,
        "result_version": r.result_version, "error": r.error,
        "created_at": rfc3339(r.created_at), "decided_at": r.decided_at.map(rfc3339), "expires_at": rfc3339(r.expires_at),
    })
}

/// Secret update requests waiting for this person's approval (every namespace).
pub async fn pending_for(conn: &mut PgConnection, principal: &str) -> Result<Vec<Value>> {
    let rows: Vec<RequestRow> = sqlx::query_as(&format!(
        "SELECT {REQUEST_COLS} FROM secret_requests r JOIN vaults v ON v.id = r.vault_id
         WHERE r.approver = $1 AND r.status = 'pending' ORDER BY r.created_at"
    ))
    .bind(principal)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(request_view).collect())
}

/// One request, or recent ones (the member's own, or all with `all`).
pub async fn status(hub: &Hub, ns: &str, member: &str, id: Option<&str>, all: bool) -> Result<Value> {
    let rows: Vec<RequestRow> = sqlx::query_as(&format!(
        "SELECT {REQUEST_COLS} FROM secret_requests r JOIN vaults v ON v.id = r.vault_id
         WHERE r.namespace_id = $1 AND ($2 OR r.requested_by = $3) AND ($4::text IS NULL OR r.id = $4)
         ORDER BY r.created_at DESC LIMIT 50"
    ))
    .bind(ns)
    .bind(all)
    .bind(member)
    .bind(id)
    .fetch_all(&hub.pool)
    .await?;
    if let Some(id) = id {
        let r = rows.into_iter().next().ok_or_else(|| HubError::not_found(format!("secret request {id} not found")))?;
        return Ok(json!({ "request": request_view(r) }));
    }
    Ok(json!({ "requests": rows.into_iter().map(request_view).collect::<Vec<_>>() }))
}

/// How a decision reached the hub.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Channel {
    Web,
    Messenger(&'static str),
}

impl Channel {
    pub fn as_str(&self) -> &'static str {
        match self {
            Channel::Web => "web",
            Channel::Messenger(k) => k,
        }
    }
}

type Claimed =
    (String, String, Json<Vec<String>>, Json<Vec<String>>, Option<Vec<u8>>, Option<i64>, String, Option<String>);

/// The requester's human approves or rejects a request. The caller has already checked that the
/// decision comes from a human channel of `principal`.
pub async fn decide(
    hub: &Hub,
    ns: &str,
    id: &str,
    principal: &str,
    approve: bool,
    via: Channel,
    note: &str,
) -> Result<Value> {
    let now = hub.now();
    let note: String = note.trim().chars().take(1000).collect();
    // Claim the request atomically, so two channels never apply it twice.
    let claimed: Option<Claimed> = sqlx::query_as(
        "UPDATE secret_requests SET status = CASE WHEN $4 THEN 'applying' ELSE 'rejected' END,
                decided_by = $3, decided_via = $5, decision_note = $6, decided_at = $7,
                payload_enc = CASE WHEN $4 THEN payload_enc ELSE NULL END
         WHERE namespace_id = $1 AND id = $2 AND status = 'pending' AND approver = $3 AND expires_at > $7
         RETURNING vault_id, path, set_fields, remove_fields, payload_enc, base_version, requested_by, agent",
    )
    .bind(ns)
    .bind(id)
    .bind(principal)
    .bind(approve)
    .bind(via.as_str())
    .bind(&note)
    .bind(now)
    .fetch_optional(&hub.pool)
    .await?;
    let Some((vault_id, path, set, remove, payload, base, requested_by, agent)) = claimed else {
        let cur: Option<(String, String)> =
            sqlx::query_as("SELECT status, approver FROM secret_requests WHERE namespace_id = $1 AND id = $2")
                .bind(ns)
                .bind(id)
                .fetch_optional(&hub.pool)
                .await?;
        return Err(match cur {
            None => HubError::not_found(format!("secret request {id} not found")),
            Some((_, approver)) if approver != principal => {
                HubError::forbidden("only the human of the agent that asked can decide on this request")
            }
            Some((status, _)) if status == "pending" => {
                HubError::conflict(format!("{id} has expired"), json!({ "status": "expired" }))
            }
            Some((status, _)) => HubError::conflict(format!("{id} is already {status}"), json!({ "status": status })),
        });
    };
    let mut fields = set.0.clone();
    fields.extend(remove.0.iter().cloned());
    let (outcome, version, error) = if !approve {
        ("rejected", None, None)
    } else {
        match apply(hub, ns, &vault_id, &path, payload.as_deref(), &remove.0, base).await {
            Ok(v) => ("applied", v, None),
            Err(e) => ("failed", None, Some(e)),
        }
    };
    sqlx::query(
        "UPDATE secret_requests SET status = $3, result_version = $4, error = $5, payload_enc = NULL
         WHERE namespace_id = $1 AND id = $2",
    )
    .bind(ns)
    .bind(id)
    .bind(outcome)
    .bind(version)
    .bind(&error)
    .execute(&hub.pool)
    .await?;
    let action = match outcome {
        "applied" => "updated",
        "rejected" => "update_rejected",
        _ => "update_failed",
    };
    let detail = format!("{id} via {}{}", via.as_str(), error.as_deref().map(|e| format!(": {e}")).unwrap_or_default());
    audit(&hub.pool, ns, Who::person(principal), action, Some(&vault_id), &path, &fields, &detail, now).await?;
    let summary = match outcome {
        "applied" => format!("secret {path} updated: {principal} approved {id}"),
        "rejected" => format!("{principal} rejected secret change {id} ({path})"),
        _ => format!("secret change {id} ({path}) failed: {}", error.clone().unwrap_or_default()),
    };
    let data = json!({ "request_id": id, "outcome": outcome, "agent": agent, "version": version, "note": note });
    hub.write(ns, principal, move |op| {
        Box::pin(async move {
            op.emit("secret.update_decided", None, Some(vec![requested_by]), summary, data).await.map(|_| ())
        })
    })
    .await?;
    Ok(json!({ "request_id": id, "status": outcome, "version": version, "error": error }))
}

async fn apply(
    hub: &Hub,
    ns: &str,
    vault_id: &str,
    path: &str,
    payload: Option<&[u8]>,
    remove: &[String],
    base: Option<i64>,
) -> std::result::Result<Option<i64>, String> {
    let row = load_vault(&hub.pool, ns, vault_id).await.map_err(|e| e.to_string())?;
    if !row.enabled {
        return Err("the vault is switched off".into());
    }
    let client = row.client(hub).map_err(|e| e.to_string())?;
    let set: Map<String, Value> = match payload {
        Some(p) => {
            let plain = Zeroizing::new(hub.secrets.open(p).map_err(|e| e.to_string())?);
            serde_json::from_str(&plain).map_err(|_| "stored values are corrupt".to_string())?
        }
        None => Map::new(),
    };
    let current = match client.read(path, None).await {
        Ok(s) => Some(s),
        Err(VaultError::NotFound(_)) => None,
        Err(e) => return Err(e.to_string()),
    };
    let now_version = current.as_ref().and_then(|s| s.version).unwrap_or(0);
    if let Some(b) = base
        && b != now_version
    {
        return Err(format!(
            "the secret changed after the request (version {b} → {now_version}); ask the agent to request again"
        ));
    }
    let mut data = current.map(|s| s.data).unwrap_or_default();
    for (k, v) in set {
        data.insert(k, v);
    }
    for k in remove {
        data.remove(k);
    }
    client.write(path, data, base).await.map_err(|e| e.to_string())
}

/// Sweeper: pending requests past their deadline expire; interrupted ones are marked failed.
pub async fn sweep(hub: &Hub) -> Result<u64> {
    let now = hub.now();
    let expired: Vec<(String, String, String)> = sqlx::query_as(
        "UPDATE secret_requests SET status = 'expired', payload_enc = NULL, decided_at = $1
         WHERE status = 'pending' AND expires_at <= $1 RETURNING namespace_id, id, requested_by",
    )
    .bind(now)
    .fetch_all(&hub.pool)
    .await?;
    sqlx::query(
        "UPDATE secret_requests SET status = 'failed', payload_enc = NULL,
                error = 'interrupted while writing to Vault; check the secret before asking again'
         WHERE status = 'applying' AND decided_at < $1",
    )
    .bind(now - time::Duration::minutes(10))
    .execute(&hub.pool)
    .await?;
    for (ns, id, who) in &expired {
        let (who, id) = (who.clone(), id.clone());
        let res = hub
            .write(ns, "operator", move |op| {
                Box::pin(async move {
                    let summary = format!("secret change {id} expired without a decision");
                    op.emit(
                        "secret.update_decided",
                        None,
                        Some(vec![who]),
                        summary,
                        json!({ "request_id": id, "outcome": "expired" }),
                    )
                    .await
                    .map(|_| ())
                })
            })
            .await;
        if let Err(e) = res {
            tracing::warn!(error = %e, "recording an expired secret request");
        }
    }
    Ok(expired.len() as u64)
}

/// Vault connections and scopes of a namespace (for its admins).
pub async fn admin_view(hub: &Hub, ns: &str) -> Result<Value> {
    let vs = vaults(&hub.pool, ns).await?;
    let name_of = |id: &str| vs.iter().find(|v| v.id == id).map(|v| v.name.clone()).unwrap_or_default();
    let sc: Vec<ScopeRow> = sqlx::query_as(
        "SELECT id, vault_id, path, read_role, write_role, principals, description FROM secret_scopes
         WHERE namespace_id = $1 ORDER BY created_at",
    )
    .bind(ns)
    .fetch_all(&hub.pool)
    .await?;
    Ok(json!({
        "vaults": vs.iter().map(|v| v.view()).collect::<Vec<_>>(),
        "scopes": sc.iter().map(|s| s.view(&name_of(&s.vault_id))).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_and_paths() {
        assert!(folder_visible("payments/*", "payments"));
        assert!(folder_visible("payments/stripe/*", "payments"));
        assert!(!folder_visible("payments/*", "ci"));
        assert!(folder_visible("**", "anything"));
        assert!(folder_visible("ci/**", "ci/deploy"));
        assert_eq!(clean_path("/a/b/").unwrap(), "a/b");
        assert!(clean_path("a/../b").is_err());
        assert!(clean_path("a//b").is_err());
    }
}
