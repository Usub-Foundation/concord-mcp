//! For `concord-agent run` on a person's machine (with one model's token), and the script itself.
//!
//! The script has only sh and curl, so with `Accept: text/plain` the answers are plain text:
//! `next` gives "key value" lines, an empty line and the prompt (or "none", and "held <why>"
//! when the model is paused or out of starts for the day); `beat` gives "continue" or
//! "stop <reason>". `finish` takes the exit code in the query and the output's tail as the body.

use std::sync::Arc;

use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::Value;

use super::{ApiError, Auth, forbidden};
use crate::access::Actor;
use crate::http::Gate;
use crate::runner::{self, FinishBody, NextBody};

pub fn router() -> Router<Arc<Gate>> {
    Router::new()
        .route("/agent.sh", get(script))
        .route("/api/v1/runner/next", post(next))
        .route("/api/v1/runner/runs/{id}/beat", post(beat))
        .route("/api/v1/runner/runs/{id}/finish", post(finish))
}

async fn script(State(gate): State<Arc<Gate>>) -> impl IntoResponse {
    let body = runner::SCRIPT.replace("__CONCORD_HUB__", gate.hub.public_url().trim_end_matches('/'));
    ([(header::CONTENT_TYPE, "text/x-shellscript; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")], body)
}

/// The runner works as one model: it needs that model's token.
fn model_of(a: &Actor) -> Result<String, ApiError> {
    a.agent.clone().ok_or_else(|| {
        forbidden(
            "concord-agent runs as one of your models: use that model's token (My models → the model → New token)",
        )
    })
}

fn wants_text(h: &HeaderMap) -> bool {
    h.get(header::ACCEPT).and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("text/plain"))
}

fn text(body: String) -> Response {
    ([(header::CONTENT_TYPE, "text/plain; charset=utf-8")], body).into_response()
}

#[derive(Deserialize, Default)]
struct NextQuery {
    #[serde(default)]
    wait: Option<u64>,
    #[serde(default)]
    host: Option<String>,
}

async fn next(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    headers: HeaderMap,
    Query(q): Query<NextQuery>,
) -> Result<Response, ApiError> {
    let agent = model_of(&a)?;
    // A model given access to a namespace may never have opened MCP there: make its person a
    // member, so work, proposals and reviews in that namespace reach it. (Cached per namespace.)
    for n in crate::access::namespaces_of(&gate.hub.pool, &a).await? {
        let granted = a.grants.iter().any(|g| g.namespace == n.id || g.namespace == crate::access::ALL);
        if granted && n.role.can_write() {
            gate.enter(&a, &n.id).await.ok();
        }
    }
    let b = NextBody { wait_secs: q.wait, host: q.host.unwrap_or_default() };
    let v = runner::next(&gate.hub, &a.principal, &agent, b).await?;
    if !wants_text(&headers) {
        return Ok(Json(v).into_response());
    }
    if v["run_id"].is_null() {
        return Ok(text(match v["held"].as_str() {
            Some(why) => format!("none\nheld {}\n", why.replace('\n', " ")),
            None => "none\n".into(),
        }));
    }
    let line = |k: &str, v: &Value| {
        format!(
            "{k} {}\n",
            if v.is_null() { String::new() } else { v.as_str().map(String::from).unwrap_or_else(|| v.to_string()) }
        )
    };
    let mut out = String::new();
    out.push_str(&line("run_id", &v["run_id"]));
    out.push_str(&line("kind", &v["kind"]));
    out.push_str(&line("task", &v["task"]["id"]));
    out.push_str(&line("namespace", &v["namespace"]));
    out.push_str(&line("attempt", &v["attempt"]));
    out.push_str(&line("beat", &v["beat_every_secs"]));
    // The script builds the command from these itself; it never runs one sent by the hub.
    out.push_str(&format!("tool {}\n", v["tool"].as_str().unwrap_or("")));
    out.push_str(&format!("model {}\n", v["model"].as_str().unwrap_or("")));
    out.push('\n');
    out.push_str(v["prompt"].as_str().unwrap_or(""));
    Ok(text(out))
}

async fn beat(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Result<Response, ApiError> {
    let agent = model_of(&a)?;
    let v = runner::beat(&gate.hub, &a.principal, &agent, id).await?;
    if !wants_text(&headers) {
        return Ok(Json(v).into_response());
    }
    Ok(text(if v["continue"] == true {
        "continue\n".into()
    } else {
        format!("stop {}\n", v["reason"].as_str().unwrap_or("the task moved on"))
    }))
}

#[derive(Deserialize, Default)]
struct FinishQuery {
    #[serde(default)]
    exit_code: Option<i32>,
}

/// The body is the tail of the tool's output (any bytes).
async fn finish(
    State(gate): State<Arc<Gate>>,
    Auth(a): Auth,
    Path(id): Path<i64>,
    Query(q): Query<FinishQuery>,
    body: Bytes,
) -> Result<Response, ApiError> {
    let agent = model_of(&a)?;
    let tail = String::from_utf8_lossy(&body).into_owned();
    let v = runner::finish(&gate.hub, &a.principal, &agent, id, FinishBody { exit_code: q.exit_code, tail }).await?;
    Ok(Json(v).into_response())
}
