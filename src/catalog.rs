//! Tools people connect as models: how each one reaches the hub over MCP and, for tools with a
//! headless mode, how `concord-agent run` starts it for a task.
//!
//! Snippets are templates: `{name}` (the MCP server name, `concord-<namespace>`), `{url}` and
//! `{token}`. Run commands are executed with `sh -c` and get the prompt in `$CONCORD_PROMPT`
//! (also as a file in `$CONCORD_PROMPT_FILE`); `{model}` is replaced by the model flag.

use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Model {
    pub id: &'static str,
    pub label: &'static str,
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    pub vendor: &'static str,
    /// A brand mark the web UI knows, or `lucide:<name>`.
    pub icon: &'static str,
    /// Models to pick from; free text is always allowed.
    pub models: &'static [Model],
    /// Placeholder for the model field.
    pub model_hint: &'static str,
    /// Where the snippet goes.
    pub connect_where: &'static str,
    /// "sh", "json" or "toml".
    pub connect_lang: &'static str,
    pub connect: &'static str,
    /// Headless command for `concord-agent run`; `None` for editor-only tools.
    pub run: Option<&'static str>,
    /// How `{model}` is passed (e.g. "--model {}"); empty when the model is not passed.
    pub model_flag: &'static str,
    pub run_note: &'static str,
}

const CLAUDE_MODELS: &[Model] = &[
    Model { id: "claude-opus-5-5", label: "Claude Opus 5.5" },
    Model { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5" },
    Model { id: "claude-haiku-5-5", label: "Claude Haiku 5.5" },
    Model { id: "claude-fable-5-2", label: "Claude Fable 5.2" },
];

const JSON_MCP_SERVERS: &str = r#"{
  "mcpServers": {
    "{name}": {
      "url": "{url}",
      "headers": { "Authorization": "Bearer {token}" }
    }
  }
}"#;

pub const TOOLS: &[Tool] = &[
    Tool {
        id: "claude-code",
        name: "Claude Code",
        vendor: "Anthropic",
        icon: "claudecode",
        models: CLAUDE_MODELS,
        model_hint: "the subscription's default",
        connect_where: "Run in a terminal",
        connect_lang: "sh",
        connect: r#"claude mcp add --scope user --transport http {name} {url} --header "Authorization: Bearer {token}""#,
        run: Some(r#"claude -p "$CONCORD_PROMPT" --permission-mode auto{model}"#),
        model_flag: " --model {}",
        run_note: "Auto mode: edits and safe commands run, risky actions are refused instead of asked",
    },
    Tool {
        id: "codex",
        name: "Codex CLI",
        vendor: "OpenAI",
        icon: "lucide:terminal",
        models: &[],
        model_hint: "as in codex -m; empty = Codex's default",
        connect_where: "Add to ~/.codex/config.toml",
        connect_lang: "toml",
        connect: r#"[mcp_servers.{name}]
url = "{url}"
http_headers = { Authorization = "Bearer {token}" }"#,
        run: Some(r#"codex exec --full-auto{model} "$CONCORD_PROMPT""#),
        model_flag: " -m {}",
        run_note: "--full-auto: works inside the repository sandbox without asking",
    },
    Tool {
        id: "gemini",
        name: "Gemini CLI",
        vendor: "Google",
        icon: "googlegemini",
        models: &[],
        model_hint: "as in gemini -m; empty = Auto",
        connect_where: "Merge into ~/.gemini/settings.json",
        connect_lang: "json",
        connect: r#"{
  "mcpServers": {
    "{name}": {
      "httpUrl": "{url}",
      "headers": { "Authorization": "Bearer {token}" }
    }
  }
}"#,
        run: Some(r#"gemini{model} --approval-mode auto_edit -p "$CONCORD_PROMPT""#),
        model_flag: " -m {}",
        run_note: "auto_edit: file edits run, shell commands still need approval and are skipped",
    },
    Tool {
        id: "kimi",
        name: "Kimi Code",
        vendor: "Moonshot AI",
        icon: "kimi",
        models: &[],
        model_hint: "model alias from config.toml; empty = default_model",
        connect_where: "Run in a terminal",
        connect_lang: "sh",
        connect: r#"kimi mcp add --transport http {name} {url} --header "Authorization: Bearer {token}""#,
        run: Some(r#"kimi -y{model} -p "$CONCORD_PROMPT""#),
        model_flag: " -m {}",
        run_note: "-y: routine edits and commands run, risky actions still ask (and stop in headless mode)",
    },
    Tool {
        id: "qwen",
        name: "Qwen Code",
        vendor: "Alibaba",
        icon: "qwen",
        models: &[],
        model_hint: "as in qwen -m; empty = default",
        connect_where: "Merge into ~/.qwen/settings.json",
        connect_lang: "json",
        connect: r#"{
  "mcpServers": {
    "{name}": {
      "httpUrl": "{url}",
      "headers": { "Authorization": "Bearer {token}" }
    }
  }
}"#,
        run: Some(r#"qwen{model} -p "$CONCORD_PROMPT""#),
        model_flag: " -m {}",
        run_note: "Tools that need approval are skipped in headless mode; add an approval flag if you want more",
    },
    Tool {
        id: "opencode",
        name: "OpenCode",
        vendor: "SST",
        icon: "opencode",
        models: &[],
        model_hint: "provider/model, e.g. anthropic/claude-sonnet-5-5",
        connect_where: "Merge into opencode.json (project) or ~/.config/opencode/opencode.json",
        connect_lang: "json",
        connect: r#"{
  "mcp": {
    "{name}": {
      "type": "remote",
      "url": "{url}",
      "oauth": false,
      "headers": { "Authorization": "Bearer {token}" }
    }
  }
}"#,
        run: Some(r#"opencode run{model} "$CONCORD_PROMPT""#),
        model_flag: " -m {}",
        run_note: "",
    },
    Tool {
        id: "cursor",
        name: "Cursor",
        vendor: "Anysphere",
        icon: "cursor",
        models: &[],
        model_hint: "the model picked in Cursor",
        connect_where: "Merge into ~/.cursor/mcp.json",
        connect_lang: "json",
        connect: JSON_MCP_SERVERS,
        run: Some(r#"cursor-agent -p --force --approve-mcps{model} "$CONCORD_PROMPT""#),
        model_flag: " --model {}",
        run_note: "Cursor's CLI has open issues with MCP headers in headless mode; check it sees the concord tools",
    },
    Tool {
        id: "copilot",
        name: "GitHub Copilot",
        vendor: "GitHub",
        icon: "githubcopilot",
        models: &[],
        model_hint: "the model picked in the editor",
        connect_where: "Merge into .vscode/mcp.json",
        connect_lang: "json",
        connect: r#"{
  "servers": {
    "{name}": {
      "type": "http",
      "url": "{url}",
      "headers": { "Authorization": "Bearer {token}" }
    }
  }
}"#,
        run: None,
        model_flag: "",
        run_note: "Works inside the editor; start it there",
    },
    Tool {
        id: "windsurf",
        name: "Windsurf",
        vendor: "Windsurf",
        icon: "windsurf",
        models: &[],
        model_hint: "the model picked in Windsurf",
        connect_where: "Merge into ~/.codeium/windsurf/mcp_config.json",
        connect_lang: "json",
        connect: r#"{
  "mcpServers": {
    "{name}": {
      "serverUrl": "{url}",
      "headers": { "Authorization": "Bearer {token}" }
    }
  }
}"#,
        run: None,
        model_flag: "",
        run_note: "Works inside the editor; start it there",
    },
    Tool {
        id: "other",
        name: "Another tool",
        vendor: "",
        icon: "lucide:bot",
        models: &[],
        model_hint: "any name",
        connect_where: "MCP over Streamable HTTP",
        connect_lang: "text",
        connect: "URL: {url}\nHeader: Authorization: Bearer {token}",
        run: None,
        model_flag: "",
        run_note: "Give concord-agent your own command with --cmd; the prompt is in $CONCORD_PROMPT",
    },
];

pub fn tool(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id == id)
}

/// The headless command for a model, or `None` when its tool has none.
pub fn run_command(tool_id: &str, model: &str) -> Option<String> {
    let t = tool(tool_id)?;
    let cmd = t.run?;
    let model = model.trim();
    // Model names are slugs (letters, digits, . _ / : -): anything else is not passed to a shell.
    let safe = !model.is_empty()
        && model.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '/' | ':' | '-'))
        && !t.model_flag.is_empty();
    let flag = if safe { t.model_flag.replace("{}", model) } else { String::new() };
    Some(cmd.replace("{model}", &flag))
}

/// A readable default name for a new model.
pub fn label_for(tool_id: &str, model: &str) -> String {
    let t = tool(tool_id);
    let model = model.trim();
    let known = t.and_then(|t| t.models.iter().find(|m| m.id == model)).map(|m| m.label);
    match (t, known) {
        (_, Some(label)) => label.to_string(),
        (Some(t), None) if !model.is_empty() => format!("{} · {model}", t.name),
        (Some(t), None) => t.name.to_string(),
        (None, _) if !model.is_empty() => model.to_string(),
        (None, _) => "model".to_string(),
    }
}

/// A short id for a new model: the model (or tool) as a slug.
pub fn id_for(tool_id: &str, model: &str) -> String {
    let base = if !model.trim().is_empty() { model.trim() } else { tool_id };
    let base = base.rsplit('/').next().unwrap_or(base).trim_start_matches("claude-");
    let mut out = String::new();
    for c in base.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    let out: String = out.trim_matches('-').chars().take(40).collect();
    if out.is_empty() { "model".into() } else { out }
}

pub fn view() -> Value {
    json!({ "tools": TOOLS })
}

#[cfg(test)]
mod tests {

    /// concord-agent builds the commands itself; its table must say what the catalog shows.
    #[test]
    fn agent_script_matches_the_catalog() {
        for t in TOOLS {
            let Some(run) = t.run else { continue };
            let model = format!("'\"${{m:+{}}}\"'", t.model_flag.replace("{}", "$m"));
            let expected = format!("'{}'", run.replace("{model}", &model)).replace("''", "");
            assert!(
                crate::runner::SCRIPT.contains(&format!("{}) printf '%s' {expected} ;;", t.id)),
                "{}: {expected}",
                t.id
            );
        }
    }

    use super::*;

    #[test]
    fn run_commands_pass_only_safe_model_names() {
        assert_eq!(
            run_command("claude-code", "claude-opus-5-5").unwrap(),
            r#"claude -p "$CONCORD_PROMPT" --permission-mode auto --model claude-opus-5-5"#
        );
        assert_eq!(run_command("claude-code", "").unwrap(), r#"claude -p "$CONCORD_PROMPT" --permission-mode auto"#);
        assert_eq!(run_command("codex", "x; echo pwned").unwrap(), r#"codex exec --full-auto "$CONCORD_PROMPT""#);
        assert!(run_command("copilot", "").is_none());
        assert!(run_command("nope", "").is_none());
    }

    #[test]
    fn names_and_ids() {
        assert_eq!(label_for("claude-code", "claude-opus-5-5"), "Claude Opus 5.5");
        assert_eq!(label_for("codex", "gpt-x"), "Codex CLI · gpt-x");
        assert_eq!(label_for("gemini", ""), "Gemini CLI");
        assert_eq!(id_for("claude-code", "claude-opus-5-5"), "opus-5-5");
        assert_eq!(id_for("opencode", "anthropic/claude-sonnet-5-5"), "sonnet-5-5");
        assert_eq!(id_for("codex", ""), "codex");
        assert_eq!(id_for("other", "!!!"), "model");
        for t in TOOLS {
            assert!(t.connect.contains("{url}") && t.connect.contains("{token}"), "{}", t.id);
        }
    }
}
