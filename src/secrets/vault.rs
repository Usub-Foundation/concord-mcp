//! A small HashiCorp Vault client: KV secrets engine v1 and v2, token or AppRole login,
//! Enterprise/HCP namespaces.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use zeroize::Zeroizing;

use crate::error::HubError;

fn default_mount() -> String {
    "secret".into()
}
fn default_kv() -> u8 {
    2
}
fn default_approle() -> String {
    "approle".into()
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AuthMethod {
    /// The credential is a Vault token.
    #[default]
    Token,
    /// The credential is an AppRole secret_id (role_id in the config).
    Approle,
}

/// Non-secret settings of a Vault connection.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct VaultConfig {
    /// https://vault.example.com:8200
    pub address: String,
    /// Mount path of the KV engine (default "secret").
    #[serde(default = "default_mount")]
    pub mount: String,
    /// KV engine version: 2 (versioned, default) or 1.
    #[serde(default = "default_kv")]
    pub kv_version: u8,
    /// Only paths under this prefix are reachable ("" = the whole mount).
    #[serde(default)]
    pub prefix: String,
    /// Vault Enterprise / HCP namespace (X-Vault-Namespace).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default)]
    pub auth: AuthMethod,
    /// AppRole role_id (the secret_id is the stored credential).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role_id: Option<String>,
    /// AppRole auth mount (default "approle").
    #[serde(default = "default_approle")]
    pub approle_mount: String,
}

impl VaultConfig {
    pub fn validate(&self) -> Result<(), HubError> {
        let a = self.address.trim();
        if !(a.starts_with("https://") || a.starts_with("http://")) {
            return Err(HubError::invalid(
                "Vault address must start with https:// (or http:// for a local dev server)",
            ));
        }
        if !matches!(self.kv_version, 1 | 2) {
            return Err(HubError::invalid("kv_version must be 1 or 2"));
        }
        clean_path(&self.mount).map_err(|_| HubError::invalid("invalid mount path"))?;
        if !self.prefix.trim().is_empty() {
            clean_path(&self.prefix).map_err(|_| HubError::invalid("invalid prefix"))?;
        }
        if self.auth == AuthMethod::Approle && self.role_id.as_deref().is_none_or(|r| r.trim().is_empty()) {
            return Err(HubError::invalid("AppRole needs role_id"));
        }
        Ok(())
    }
}

/// Normalizes a secret path: no leading/trailing slashes, no empty, `.` or `..` segments.
pub fn clean_path(p: &str) -> Result<String, HubError> {
    let segs: Vec<&str> = p.trim().trim_matches('/').split('/').collect();
    if segs.iter().any(|s| s.is_empty() || *s == "." || *s == ".." || s.chars().any(|c| c.is_control())) {
        return Err(HubError::invalid(format!("invalid secret path {p:?} (use e.g. \"payments/stripe\")")));
    }
    Ok(segs.join("/"))
}

#[derive(Debug, thiserror::Error)]
pub enum VaultError {
    #[error("Vault refused: {0}")]
    Denied(String),
    #[error("not found in Vault: {0}")]
    NotFound(String),
    #[error("the secret changed meanwhile (check-and-set failed)")]
    CasMismatch,
    #[error("Vault error: {0}")]
    Other(String),
}

impl From<reqwest::Error> for VaultError {
    fn from(e: reqwest::Error) -> Self {
        VaultError::Other(format!("request failed: {e}"))
    }
}

impl From<VaultError> for HubError {
    fn from(e: VaultError) -> Self {
        match e {
            VaultError::NotFound(m) => HubError::NotFound(format!("not found in Vault: {m}")),
            other => HubError::conflict(other.to_string(), json!({ "vault_error": true })),
        }
    }
}

pub type VResult<T> = Result<T, VaultError>;

/// A secret as read: its fields and the KV v2 version (None on KV v1).
pub struct Secret {
    pub data: Map<String, Value>,
    pub version: Option<i64>,
}

// Client tokens from AppRole logins, per vault id, until shortly before they expire.
type LoginCache = Mutex<HashMap<String, (Zeroizing<String>, Instant)>>;
static LOGINS: LazyLock<LoginCache> = LazyLock::new(Default::default);

pub struct Vault {
    http: reqwest::Client,
    id: String,
    cfg: VaultConfig,
    credential: Zeroizing<String>,
}

impl Vault {
    pub fn new(id: &str, cfg: VaultConfig, credential: Zeroizing<String>, http: reqwest::Client) -> Vault {
        Vault { http, id: id.to_string(), cfg, credential }
    }

    pub fn config(&self) -> &VaultConfig {
        &self.cfg
    }

    fn url(&self, path: &str) -> String {
        format!("{}/v1/{path}", self.cfg.address.trim().trim_end_matches('/'))
    }

    fn req(&self, method: reqwest::Method, path: &str, token: Option<&str>) -> reqwest::RequestBuilder {
        let mut r = self.http.request(method, self.url(path)).timeout(Duration::from_secs(15));
        if let Some(ns) = self.cfg.namespace.as_deref().filter(|n| !n.trim().is_empty()) {
            r = r.header("x-vault-namespace", ns.trim());
        }
        if let Some(t) = token {
            r = r.header("x-vault-token", t);
        }
        r
    }

    async fn token(&self) -> VResult<Zeroizing<String>> {
        if self.cfg.auth == AuthMethod::Token {
            return Ok(Zeroizing::new(self.credential.trim().to_string()));
        }
        if let Some((t, until)) = LOGINS.lock().expect("logins").get(&self.id)
            && Instant::now() < *until
        {
            return Ok(t.clone());
        }
        let body =
            json!({ "role_id": self.cfg.role_id.as_deref().unwrap_or("").trim(), "secret_id": self.credential.trim() });
        let path = format!("auth/{}/login", self.cfg.approle_mount.trim_matches('/'));
        let resp = self.req(reqwest::Method::POST, &path, None).json(&body).send().await?;
        let v = Self::check(resp, "AppRole login").await?;
        let token = v["auth"]["client_token"]
            .as_str()
            .ok_or_else(|| VaultError::Other("AppRole login returned no token".into()))?
            .to_string();
        let ttl = v["auth"]["lease_duration"].as_u64().unwrap_or(300).max(30);
        let until = Instant::now() + Duration::from_secs(ttl * 3 / 4);
        LOGINS.lock().expect("logins").insert(self.id.clone(), (Zeroizing::new(token.clone()), until));
        Ok(Zeroizing::new(token))
    }

    /// Forgets the cached AppRole login (after a 403, in case the token was revoked).
    fn forget_login(&self) {
        LOGINS.lock().expect("logins").remove(&self.id);
    }

    async fn check(resp: reqwest::Response, what: &str) -> VResult<Value> {
        let status = resp.status().as_u16();
        let text = resp.text().await.unwrap_or_default();
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let errors = v["errors"]
            .as_array()
            .map(|e| e.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join("; "))
            .unwrap_or_default();
        match status {
            200..=299 => Ok(v),
            403 | 401 => Err(VaultError::Denied(format!(
                "{what}: {}",
                if errors.is_empty() { "permission denied" } else { &errors }
            ))),
            404 => Err(VaultError::NotFound(what.to_string())),
            400 if errors.contains("check-and-set") => Err(VaultError::CasMismatch),
            _ => Err(VaultError::Other(format!(
                "{what}: HTTP {status} {}",
                errors.chars().take(300).collect::<String>()
            ))),
        }
    }

    /// Full path inside the mount for a path relative to the prefix.
    pub fn full(&self, rel: &str) -> String {
        let p = self.cfg.prefix.trim().trim_matches('/');
        let rel = rel.trim().trim_matches('/');
        match (p.is_empty(), rel.is_empty()) {
            (true, _) => rel.to_string(),
            (false, true) => p.to_string(),
            (false, false) => format!("{p}/{rel}"),
        }
    }

    fn mount(&self) -> &str {
        self.cfg.mount.trim().trim_matches('/')
    }

    async fn send(&self, method: reqwest::Method, path: &str, body: Option<Value>, what: &str) -> VResult<Value> {
        for attempt in 0..2 {
            let token = self.token().await?;
            let mut r = self.req(method.clone(), path, Some(&token));
            if let Some(b) = &body {
                r = r.json(b);
            }
            match Self::check(r.send().await?, what).await {
                Err(VaultError::Denied(_)) if attempt == 0 && self.cfg.auth == AuthMethod::Approle => {
                    self.forget_login()
                }
                other => return other,
            }
        }
        unreachable!("the loop returns")
    }

    /// Who the credentials are (for "Test connection").
    pub async fn check_access(&self) -> VResult<String> {
        let v = self.send(reqwest::Method::GET, "auth/token/lookup-self", None, "token lookup").await?;
        let name = v["data"]["display_name"].as_str().unwrap_or("?");
        let policies: Vec<&str> =
            v["data"]["policies"].as_array().map(|a| a.iter().filter_map(|p| p.as_str()).collect()).unwrap_or_default();
        Ok(format!("Vault token {name} (policies: {})", policies.join(", ")))
    }

    /// Keys directly under `rel` (folders end with "/").
    pub async fn list(&self, rel: &str) -> VResult<Vec<String>> {
        let full = self.full(rel);
        let path = match self.cfg.kv_version {
            1 => format!("{}/{full}", self.mount()),
            _ => format!("{}/metadata/{full}", self.mount()),
        };
        match self
            .send(
                reqwest::Method::from_bytes(b"LIST").expect("method"),
                path.trim_end_matches('/'),
                None,
                &format!("list {rel}"),
            )
            .await
        {
            Ok(v) => Ok(v["data"]["keys"]
                .as_array()
                .map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect())
                .unwrap_or_default()),
            Err(VaultError::NotFound(_)) => Ok(vec![]),
            Err(e) => Err(e),
        }
    }

    pub async fn read(&self, rel: &str, version: Option<i64>) -> VResult<Secret> {
        let full = self.full(rel);
        let (path, data_at) = match self.cfg.kv_version {
            1 => (format!("{}/{full}", self.mount()), "/data"),
            _ => {
                let q = version.map(|v| format!("?version={v}")).unwrap_or_default();
                (format!("{}/data/{full}{q}", self.mount()), "/data/data")
            }
        };
        let v = self.send(reqwest::Method::GET, &path, None, rel).await?;
        let data = match v.pointer(data_at).and_then(|d| d.as_object()) {
            Some(obj) => obj.clone(),
            None => Map::new(),
        };
        if v.pointer(data_at).is_none_or(|d| d.is_null())
            && self.cfg.kv_version == 2
            && v.pointer("/data/metadata/deletion_time").and_then(|d| d.as_str()).is_some_and(|d| !d.is_empty())
        {
            return Err(VaultError::NotFound(format!("{rel} (deleted)")));
        }
        let version = v.pointer("/data/metadata/version").and_then(|x| x.as_i64());
        Ok(Secret { data, version })
    }

    /// Current version of a KV v2 secret (0 when it does not exist), None on KV v1.
    pub async fn version_of(&self, rel: &str) -> VResult<Option<i64>> {
        if self.cfg.kv_version == 1 {
            return Ok(None);
        }
        match self.read(rel, None).await {
            Ok(s) => Ok(Some(s.version.unwrap_or(0))),
            Err(VaultError::NotFound(_)) => Ok(Some(0)),
            Err(e) => Err(e),
        }
    }

    /// Writes the whole secret. On KV v2 `cas` is the version the write expects (0 = must not
    /// exist yet); returns the new version.
    pub async fn write(&self, rel: &str, fields: Map<String, Value>, cas: Option<i64>) -> VResult<Option<i64>> {
        let full = self.full(rel);
        let (path, body) = match self.cfg.kv_version {
            1 => (format!("{}/{full}", self.mount()), Value::Object(fields)),
            _ => {
                let mut b = json!({ "data": fields });
                if let Some(c) = cas {
                    b["options"] = json!({ "cas": c });
                }
                (format!("{}/data/{full}", self.mount()), b)
            }
        };
        let v = self.send(reqwest::Method::POST, &path, Some(body), &format!("write {rel}")).await?;
        Ok(v.pointer("/data/version").and_then(|x| x.as_i64()))
    }
}
