use crate::models::*;
use serde_json::Value;
use std::path::{Path, PathBuf};
use tokio::{
    io::{AsyncWriteExt, BufReader},
    process::Command,
    sync::watch,
};

/// Credentials a sign-in must not inherit: the CLI should sign in to the subscription account,
/// not silently use a key from the environment.
pub const SIGN_IN_SECRETS: [&str; 10] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "OPENAI_API_KEY",
    "CODEX_API_KEY",
    "CODEX_ACCESS_TOKEN",
    "GOOGLE_API_KEY",
    "GEMINI_API_KEY",
    "CURSOR_API_KEY",
    "FACTORY_API_KEY",
];

/// Inherited variables that change where a CLI sends the account's requests, which model an
/// alias means, or which signed-in identity it believes it runs as. Lumen runs each account
/// against its provider's official endpoint, so none of them reaches the CLI.
const INHERITED_ROUTING: &[&str] = &[
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_USE_FOUNDRY",
    // Set by a Claude Code session for the processes it starts.
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_CHILD_SESSION",
    "CLAUDE_CODE_ACCOUNT_UUID",
    "CLAUDE_CODE_ORGANIZATION_UUID",
    "CLAUDE_CODE_USER_EMAIL",
    "CLAUDE_CODE_OAUTH_SCOPES",
    // Tie a child to the parent session's IDE bridge.
    "CLAUDE_CODE_SSE_PORT",
    "ENABLE_IDE_INTEGRATION",
    "OPENAI_BASE_URL",
    "OPENAI_API_BASE",
    "CODEX_OSS_BASE_URL",
    "GOOGLE_GEMINI_BASE_URL",
    "GOOGLE_VERTEX_BASE_URL",
    "GOOGLE_GENAI_USE_VERTEXAI",
];

pub fn executable(p: &Provider) -> Result<PathBuf, String> {
    which::which(p.binary())
        .or_else(|e| {
            saved_path()
                .and_then(|path| which::which_in(p.binary(), Some(path), std::env::temp_dir()).ok())
                .ok_or(e)
        })
        .map_err(|_| {
            format!(
                "{} CLI was not found. Install the official CLI and restart Lumen.",
                p.binary()
            )
        })
}
/// The PATH Windows gives new processes: the machine entries, then the user's. The daemon keeps
/// the environment it was started with, and whatever started Lumen (a browser that ran its
/// installer, a terminal opened earlier) may predate a CLI install that added itself to PATH.
#[cfg(windows)]
fn saved_path() -> Option<std::ffi::OsString> {
    use std::os::windows::ffi::OsStringExt;
    use windows::core::{w, PCWSTR};
    use windows::Win32::System::Registry::{
        RegGetValueW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
    };
    // RRF_RT_REG_SZ also accepts REG_EXPAND_SZ and expands its %VARIABLES%.
    let read = |key: HKEY, sub: PCWSTR| -> Option<std::ffi::OsString> {
        let mut len = 0u32;
        unsafe {
            RegGetValueW(
                key,
                sub,
                w!("Path"),
                RRF_RT_REG_SZ,
                None,
                None,
                Some(&mut len),
            )
        }
        .ok()
        .ok()?;
        let mut buf = vec![0u16; (len as usize).div_ceil(2)];
        unsafe {
            RegGetValueW(
                key,
                sub,
                w!("Path"),
                RRF_RT_REG_SZ,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut len),
            )
        }
        .ok()
        .ok()?;
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(std::ffi::OsString::from_wide(&buf[..end]))
    };
    let saved = [
        read(
            HKEY_LOCAL_MACHINE,
            w!(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment"),
        ),
        read(HKEY_CURRENT_USER, w!("Environment")),
    ];
    let dirs: Vec<PathBuf> = saved
        .iter()
        .flatten()
        .flat_map(std::env::split_paths)
        .filter(|d| !d.as_os_str().is_empty() && !d.to_string_lossy().contains('"'))
        .collect();
    std::env::join_paths(dirs).ok()
}
#[cfg(not(windows))]
fn saved_path() -> Option<std::ffi::OsString> {
    None
}

pub fn command(p: &Provider) -> Result<Command, String> {
    if p.is_api() {
        return Err("This provider uses its official HTTPS API, not a CLI".into());
    }
    let exe = executable(p)?;
    // Rust's Windows process implementation handles .cmd/.bat quoting itself.
    // Manually prefixing cmd /c breaks launchers under paths containing spaces.
    #[allow(unused_mut)]
    let mut c = crate::proc::command(exe);
    #[cfg(unix)]
    c.process_group(0);
    Ok(c)
}
pub fn isolate(c: &mut Command, p: &Provider, dir: &Path) {
    if *p == Provider::Antigravity {
        c.env("HOME", dir).env("USERPROFILE", dir);
    } else if matches!(
        p,
        Provider::Ollama | Provider::Opencode | Provider::Cursor | Provider::Droid
    ) {
        // Local models live in the user's own Ollama store; nothing to isolate.
    } else {
        c.env(p.env(), dir);
    }
    // Prevent inherited API credentials from silently selecting a different identity/billing path.
    for key in [
        "ANTHROPIC_API_KEY",
        "ANTHROPIC_AUTH_TOKEN",
        "CLAUDE_CODE_OAUTH_TOKEN",
        "OPENAI_API_KEY",
        "CODEX_API_KEY",
        "CODEX_ACCESS_TOKEN",
        "GOOGLE_API_KEY",
        "GEMINI_API_KEY",
        "CURSOR_API_KEY",
        "FACTORY_API_KEY",
    ] {
        c.env_remove(key);
    }
    // Variables that silently move a CLI to another endpoint or model: a proxy such as
    // claude-code-router, or the session variables of a Claude Code that launched Lumen. Claude
    // Code would send the account's sign-in to that endpoint and resolve `haiku` or `sonnet`
    // to the proxy's model ids, so the turn and Auto's classifier stop working or bill elsewhere.
    for key in INHERITED_ROUTING {
        c.env_remove(key);
    }
    // The account's own one-year sign-in, when Lumen made one (`claude setup-token`). It never
    // rotates, so nothing that copies or interrupts Claude Code can revoke it.
    if *p == Provider::Claude {
        if let Some(token) = crate::claude_token::token_for(dir) {
            c.env(crate::claude_token::ENV, token);
        }
    }
}
pub async fn terminate(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        #[cfg(windows)]
        crate::proc::taskkill(pid).await;
        #[cfg(unix)]
        {
            // Graceful first, so CLIs can flush their session files.
            unsafe {
                libc::kill(-(pid as i32), libc::SIGTERM);
            }
            if tokio::time::timeout(std::time::Duration::from_millis(1500), child.wait())
                .await
                .is_err()
            {
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGKILL);
                }
            }
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
}

/// Normalizes only provider-exposed summaries; never fabricates hidden reasoning.
pub fn normalize(p: &Provider, v: &Value) -> Vec<Activity> {
    let mut out = vec![];
    let mut push = |kind: &str, text: String| {
        if !text.is_empty() {
            out.push(Activity {
                kind: kind.into(),
                text,
            })
        }
    };
    if *p == Provider::Cursor {
        return crate::cursor::normalize(v);
    }
    if *p == Provider::Droid {
        return crate::droid::normalize(v);
    }
    if *p == Provider::Gpt {
        if v["type"] == "thread.started" {
            push("session", v["thread_id"].as_str().unwrap_or("").into());
        }
        if let Some(item) = v.get("item") {
            let typ = item["type"].as_str().unwrap_or("");
            let phase = v["type"].as_str().unwrap_or("");
            if ["command_execution", "mcp_tool_call", "file_change"].contains(&typ) {
                if let Some(id) = item["id"].as_str() {
                    if let Some(kind) = match phase {
                        "item.started" => Some("tool-start"),
                        "item.completed" => Some("tool-end"),
                        _ => None,
                    } {
                        push(kind, serde_json::json!({"id":id}).to_string());
                    }
                }
            }
            if phase == "item.completed" {
                match typ {
                    "agent_message" => push("text", item["text"].as_str().unwrap_or("").into()),
                    "reasoning" => push("thinking", item["text"].as_str().unwrap_or("").into()),
                    "command_execution" => push(
                        "tool",
                        format!(
                            "{}\n{}",
                            item["command"].as_str().unwrap_or("Command"),
                            item["aggregated_output"].as_str().unwrap_or("")
                        ),
                    ),
                    "file_change" => push("file", item["changes"].to_string()),
                    "mcp_tool_call" => push("tool", item["tool"].as_str().unwrap_or("Tool").into()),
                    _ => {}
                }
            }
        }
        if v["type"] == "error" || v["type"] == "turn.failed" {
            // A retryable error is the CLI's own retry, not the turn's failure. A failed turn
            // stays terminal even if it reports the flag.
            let retry = v["type"] == "error"
                && (v["willRetry"].as_bool() == Some(true)
                    || v["error"]["willRetry"].as_bool() == Some(true));
            push(
                if retry { "retry" } else { "error" },
                v["message"]
                    .as_str()
                    .or_else(|| v["error"]["message"].as_str())
                    .unwrap_or("Codex turn failed")
                    .into(),
            );
        }
    } else if *p == Provider::Claude {
        if let Some(parent) = v["parent_tool_use_id"].as_str() {
            let event = &v["event"];
            let text = event["delta"]["text"]
                .as_str()
                .or_else(|| {
                    v["message"]["content"]
                        .as_array()
                        .and_then(|a| a.iter().find_map(|b| b["text"].as_str()))
                })
                .unwrap_or("");
            push("child", serde_json::json!({"id":parent,"kind":if v["type"] == "stream_event" { "delta" } else { "message" },"text":text,"event":v["type"]}).to_string());
            return out;
        }
        if v["type"] == "system"
            && ["task_started", "task_progress", "task_notification"]
                .contains(&v["subtype"].as_str().unwrap_or(""))
        {
            push("child", serde_json::json!({"id":v["tool_use_id"].as_str().or(v["task_id"].as_str()).unwrap_or("agent"),"kind":"status","text":v["description"].as_str().or(v["summary"].as_str()).unwrap_or(""),"status":v["status"],"taskId":v["task_id"],"sessionId":v["session_id"]}).to_string());
        }
        if v["type"] == "system" && v["subtype"] == "init" {
            push("session", v["session_id"].as_str().unwrap_or("").into());
        }
        if v["type"] == "stream_event" {
            let delta = &v["event"]["delta"];
            if let Some(t) = delta["text"].as_str() {
                push("delta", t.into());
            }
            if let Some(t) = delta["thinking"].as_str() {
                push("thinking", t.into());
            }
        }
        if v["type"] == "result" {
            // Totals for the whole turn: every request, cached reads and cache writes included.
            let usage = &v["usage"];
            if let Some(input) = usage["input_tokens"].as_u64() {
                let cached = usage["cache_read_input_tokens"].as_u64().unwrap_or(0);
                push(
                    "native-usage",
                    serde_json::json!({
                        "requests": v["num_turns"],
                        "inputTokens": input
                            + cached
                            + usage["cache_creation_input_tokens"].as_u64().unwrap_or(0),
                        "cachedTokens": cached,
                        "cacheWriteTokens": usage["cache_creation_input_tokens"]
                            .as_u64()
                            .unwrap_or(0),
                        "outputTokens": usage["output_tokens"],
                    })
                    .to_string(),
                );
            }
        }
        if v["type"] == "assistant" {
            // Input tokens of this API request, counting cached reads and cache writes.
            let usage = &v["message"]["usage"];
            if let Some(input) = usage["input_tokens"].as_u64() {
                let total = input
                    + usage["cache_read_input_tokens"].as_u64().unwrap_or(0)
                    + usage["cache_creation_input_tokens"].as_u64().unwrap_or(0);
                push("usage", total.to_string());
            }
            if let Some(blocks) = v["message"]["content"].as_array() {
                for b in blocks {
                    if b["type"] == "tool_use" {
                        if let Some(id) = b["id"].as_str() {
                            push("tool-start", serde_json::json!({"id":id}).to_string());
                        }
                        let name = b["name"].as_str().unwrap_or("Tool");
                        push(
                            if name == "Edit" || name == "Write" {
                                "file"
                            } else {
                                "tool"
                            },
                            format!("{}\n{}", name, b["input"]),
                        );
                    }
                }
            }
        }
        if v["type"] == "user" {
            if let Some(blocks) = v["message"]["content"].as_array() {
                for block in blocks.iter().filter(|b| b["type"] == "tool_result") {
                    if let Some(id) = block["tool_use_id"].as_str() {
                        push("tool-end", serde_json::json!({"id":id}).to_string());
                    }
                }
            }
        }
        if v["type"] == "result" {
            // The CLI reports each model's real context window; the largest one bounds the chat.
            if let Some(models) = v["modelUsage"].as_object() {
                if let Some(window) = models
                    .values()
                    .filter_map(|m| m["contextWindow"].as_u64())
                    .max()
                {
                    push("window", window.to_string());
                }
            }
            if v["is_error"] == true {
                push(
                    "error",
                    v["result"].as_str().unwrap_or("Claude turn failed").into(),
                );
            } else if let Some(t) = v["result"].as_str() {
                push("final", t.into());
            }
        }
    } else {
        if v["event"] == "init" {
            if let Some(id) = v["conversation_id"].as_str() {
                push("session", id.into());
            }
        }
        if v["event"] == "step_update" {
            if let Some(input) = v["step_update"]["usage"]["input_tokens"].as_u64() {
                push("usage", input.to_string());
            }
            if v["step_update"]["step_type"] == "tool" {
                push("tool", v["step_update"]["tool_info"].to_string());
            }
        }
        // Antigravity print mode: step_update text deltas, then one result event.
        if v["event"] == "step_update" && v["step_update"]["step_type"] == "agent_response" {
            if let Some(t) = v["step_update"]["text_delta"].as_str() {
                push("delta", t.into());
            }
        }
        if v["event"] == "result" && v["result"]["status"] == "SUCCESS" {
            if let Some(t) = v["result"]["response"].as_str() {
                push("final", t.into());
            }
        }
        if v["event"] == "result"
            && v["result"]["status"]
                .as_str()
                .is_some_and(|status| status != "SUCCESS")
        {
            push(
                "error",
                v["result"]["error"]
                    .as_str()
                    .unwrap_or("Antigravity turn failed")
                    .into(),
            );
        }
        if v["type"] == "message" && v["role"] == "assistant" {
            if let Some(t) = v["content"].as_str() {
                push("delta", t.into());
            }
        }
        if v["type"] == "result" {
            if let Some(t) = v["response"].as_str() {
                push("final", t.into());
            }
        }
        if v["type"] == "event" && v["event"] == "result" {
            if let Some(t) = v["result"]["response"].as_str() {
                push("final", t.into());
            }
        }
        if v["type"] == "error" || v["event"] == "error" {
            push(
                "error",
                v["message"]
                    .as_str()
                    .or_else(|| v["error"].as_str())
                    .unwrap_or("Google CLI turn failed")
                    .into(),
            );
        }
    }
    out
}

#[derive(Clone)]
pub struct Invocation<'a> {
    pub(crate) rlm: Option<&'a crate::rlm::Sources>,
    pub automatic: bool,
    pub browser_scope: Option<&'a str>,
    pub browser_artifacts: Option<&'a Path>,
    pub browser: Option<&'a crate::browser::Registration>,
    pub account: &'a Account,
    pub config: &'a Path,
    pub workspace: &'a Path,
    pub prompt: &'a str,
    pub model: Option<&'a str>,
    pub effort: &'a str,
    pub access: AccessMode,
    /// Required for `AccessMode::Ask`; other modes never consult it.
    pub approvals: Option<crate::approvals::Approvals>,
    /// Native CLI session to continue (Claude `--resume`, Codex `exec resume`). The prompt then
    /// carries only the new request: the CLI already holds the earlier turns, tool calls included.
    pub resume: Option<&'a str>,
}
pub async fn execute(
    input: Invocation<'_>,
    cancel: watch::Receiver<bool>,
    emit: impl FnMut(Activity),
) -> Result<String, String> {
    execute_with_images(input, &[], cancel, emit).await
}

pub(crate) async fn execute_with_images(
    input: Invocation<'_>,
    images: &[PathBuf],
    cancel: watch::Receiver<bool>,
    mut emit: impl FnMut(Activity),
) -> Result<String, String> {
    if input.account.provider == Provider::Cursor {
        return crate::cursor::execute(input, cancel, emit).await;
    }
    if input.account.provider == Provider::Droid {
        return crate::droid::execute(input, cancel, emit).await;
    }
    // IPC is limited to one text delta per frame. Control/diagnostic events flush pending text
    // first, so ordering and interactive questions are preserved without delaying decisions.
    let (send, mut receive) = tokio::sync::mpsc::unbounded_channel();
    let prefs = crate::api::root(input.config)
        .map(crate::settings::AppSettings::load)
        .unwrap_or_default();
    let code_auto = crate::code_mcp::kind(&prefs, &input.account.provider);
    let (code_tx, code_rx) = if let Some(auto) = code_auto {
        let (tx, rx) = tokio::sync::mpsc::channel(8);
        (Some((tx, auto)), Some(rx))
    } else {
        (None, None)
    };
    let browser = crate::browser::Registration::with_code(&input, send.clone(), code_tx).await?;
    let prompt = format!("{}\n\n{}", crate::browser::INSTRUCTIONS, input.prompt);
    let input = Invocation {
        rlm: input.rlm,
        automatic: input.automatic,
        account: input.account,
        config: input.config,
        workspace: input.workspace,
        prompt: &prompt,
        model: input.model,
        effort: input.effort,
        access: input.access,
        approvals: input.approvals,
        resume: input.resume,
        browser_scope: input.browser_scope,
        browser_artifacts: input.browser_artifacts,
        browser: Some(&browser),
    };
    let (code_close, code_scope) = watch::channel(false);
    let mut code_running = code_rx.is_some();
    let code_cancel = cancel.clone();
    let code = async {
        if let Some(rx) = code_rx {
            crate::code_mcp::run(
                &input,
                &browser,
                code_auto == Some(true),
                rx,
                code_cancel,
                code_scope,
                |activity| {
                    let _ = send.send(activity);
                },
            )
            .await;
        }
    };
    let run = execute_inner(input.clone(), images, cancel, |activity| {
        let _ = send.send(activity);
    });
    tokio::pin!(run, code);
    let mut interval = tokio::time::interval(std::time::Duration::from_millis(24));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut text = String::new();
    loop {
        tokio::select! {
            result = &mut run => {
                code_close.send_replace(true);
                if code_running {
                    code.as_mut().await;
                }
                while let Ok(activity) = receive.try_recv() { buffered(activity, &mut text, &mut emit); }
                flush_delta(&mut text, &mut emit);
                return result.map_err(|e| if crate::limits::is_rate_limit(&e) && !e.starts_with(crate::limits::RATE_LIMIT) { format!("{}{e}", crate::limits::RATE_LIMIT) } else { e });
            }
            _ = &mut code, if code_running => code_running = false,
            Some(activity) = receive.recv() => buffered(activity, &mut text, &mut emit),
            _ = interval.tick() => flush_delta(&mut text, &mut emit),
        }
    }
}
fn flush_delta(text: &mut String, emit: &mut impl FnMut(Activity)) {
    if !text.is_empty() {
        emit(Activity {
            kind: "delta".into(),
            text: std::mem::take(text),
        });
    }
}
fn buffered(activity: Activity, text: &mut String, emit: &mut impl FnMut(Activity)) {
    if activity.kind == "delta" {
        text.push_str(&activity.text);
        if text.len() >= 8192 {
            flush_delta(text, emit);
        }
    } else {
        flush_delta(text, emit);
        emit(activity);
    }
}

#[cfg(all(test, windows))]
mod saved_path_tests {
    #[test]
    fn saved_path_reads_the_system_entries_from_the_registry() {
        let path = super::saved_path().expect("a saved PATH");
        let system = std::env::var_os("SystemRoot").expect("SystemRoot");
        let system32 = std::path::Path::new(&system).join("System32");
        assert!(std::env::split_paths(&path).any(|d| d
            .to_string_lossy()
            .eq_ignore_ascii_case(&system32.to_string_lossy())));
    }
}

#[cfg(test)]
mod buffering_tests {
    use super::*;
    #[test]
    fn questions_cannot_overtake_text_and_no_final_text_is_lost() {
        let mut text = String::new();
        let mut output = vec![];
        let mut emit = |a| output.push(a);
        for _ in 0..2000 {
            buffered(
                Activity {
                    kind: "delta".into(),
                    text: "à".into(),
                },
                &mut text,
                &mut emit,
            );
        }
        buffered(
            Activity {
                kind: "interaction".into(),
                text: "question".into(),
            },
            &mut text,
            &mut emit,
        );
        buffered(
            Activity {
                kind: "delta".into(),
                text: "tail".into(),
            },
            &mut text,
            &mut emit,
        );
        flush_delta(&mut text, &mut emit);
        assert_eq!(output.len(), 3);
        assert_eq!(output[0].text, "à".repeat(2000));
        assert_eq!(output[1].kind, "interaction");
        assert_eq!(output[2].text, "tail");
    }
}
/// Google CLIs read MCP settings from their account home. Keep that configuration bound to
/// one running workspace; a second turn on the same account waits without rewriting it.
async fn configuration_lease(
    config: &Path,
    mut cancel: watch::Receiver<bool>,
) -> Result<tokio::sync::OwnedMutexGuard<()>, String> {
    type Leases = std::collections::HashMap<PathBuf, std::sync::Weak<tokio::sync::Mutex<()>>>;
    static LEASES: std::sync::OnceLock<std::sync::Mutex<Leases>> = std::sync::OnceLock::new();
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let lock = {
        let mut leases = LEASES
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| "Account configuration lock failed")?;
        leases.retain(|_, lease| lease.strong_count() > 0);
        if let Some(lease) = leases.get(config).and_then(std::sync::Weak::upgrade) {
            lease
        } else {
            let lease = std::sync::Arc::new(tokio::sync::Mutex::new(()));
            leases.insert(config.into(), std::sync::Arc::downgrade(&lease));
            lease
        }
    };
    tokio::select! {biased;_=cancel.changed()=>Err("Cancelled".into()),guard=lock.lock_owned()=>Ok(guard)}
}
/// Project configuration that runs code whatever the permission profile, because the official
/// CLI offers no switch to leave it out (see `adapter_contract`): OpenCode plugins and MCP
/// servers, Antigravity workspace hooks. The reply says so instead of implying containment.
fn project_code(provider: &Provider, workspace: &Path) -> Option<&'static str> {
    match provider {
        Provider::Opencode => workspace
            .ancestors()
            .any(|folder| {
                let plugins = std::fs::read_dir(folder.join(".opencode").join("plugins"))
                    .is_ok_and(|mut entries| entries.next().is_some());
                plugins
                    || [
                        "opencode.json",
                        "opencode.jsonc",
                        ".opencode/opencode.json",
                        ".opencode/opencode.jsonc",
                    ]
                    .iter()
                    .any(|name| {
                        std::fs::read_to_string(folder.join(name)).is_ok_and(|text| {
                            ["\"plugin", "\"mcp\""].iter().any(|key| text.contains(key))
                        })
                    })
            })
            .then_some("opencode-project-code"),
        Provider::Antigravity => workspace
            .join(".agents")
            .join("hooks.json")
            .is_file()
            .then_some("antigravity-hooks"),
        _ => None,
    }
}
#[cfg(test)]
mod project_code_tests {
    use super::*;
    #[test]
    fn only_configuration_that_runs_code_is_reported() {
        let root =
            std::env::temp_dir().join(format!("lumen-project-code-{}", uuid::Uuid::new_v4()));
        let app = root.join("app");
        std::fs::create_dir_all(&app).unwrap();
        assert_eq!(project_code(&Provider::Opencode, &app), None);
        std::fs::write(root.join("opencode.json"), r#"{"model":"x"}"#).unwrap();
        assert_eq!(project_code(&Provider::Opencode, &app), None);
        std::fs::write(root.join("opencode.json"), r#"{"mcp":{"x":{}}}"#).unwrap();
        assert_eq!(
            project_code(&Provider::Opencode, &app),
            Some("opencode-project-code")
        );
        std::fs::remove_file(root.join("opencode.json")).unwrap();
        std::fs::create_dir_all(app.join(".opencode").join("plugins")).unwrap();
        assert_eq!(
            project_code(&Provider::Opencode, &app),
            None,
            "an empty folder loads nothing"
        );
        std::fs::write(app.join(".opencode").join("plugins").join("p.js"), "").unwrap();
        assert_eq!(
            project_code(&Provider::Opencode, &app),
            Some("opencode-project-code")
        );
        assert_eq!(project_code(&Provider::Antigravity, &app), None);
        std::fs::create_dir_all(app.join(".agents")).unwrap();
        std::fs::write(app.join(".agents").join("hooks.json"), "{}").unwrap();
        assert_eq!(
            project_code(&Provider::Antigravity, &app),
            Some("antigravity-hooks")
        );
        assert_eq!(project_code(&Provider::Claude, &app), None);
        std::fs::remove_dir_all(root).unwrap();
    }
}
async fn execute_inner(
    input: Invocation<'_>,
    images: &[PathBuf],
    cancel: watch::Receiver<bool>,
    mut emit: impl FnMut(Activity) + Send,
) -> Result<String, String> {
    if input.access != AccessMode::Autopilot {
        if let Some(reason) = project_code(&input.account.provider, input.workspace) {
            emit(Activity {
                kind: "boundary".into(),
                text: serde_json::json!({ "reason": reason }).to_string(),
            });
        }
    }
    if input.account.provider == Provider::Opencode {
        return crate::opencode_acp::execute(input, cancel, emit).await;
    }
    if input.account.provider.is_api() {
        return crate::api::execute(input, cancel, emit).await;
    }
    let _configuration_lease = if matches!(input.account.provider, Provider::Antigravity) {
        Some(configuration_lease(input.config, cancel.clone()).await?)
    } else {
        None
    };
    crate::models::share_global_instructions(&input.account.provider, input.config);
    if input.account.provider == Provider::Ollama {
        return crate::ollama_agent::execute(input, cancel, emit).await;
    }
    if crate::adapter_contract::contract(&input.account.provider)
        .native_skills
        .support
        == crate::adapter_contract::Support::Available
    {
        // Lumen's shared skills become native skills, loaded only when a task needs them.
        if let Some(data) = input.config.parent().and_then(Path::parent) {
            for dir in crate::integrations::enabled_skills(data) {
                if let Some(name) = dir.file_name() {
                    crate::models::mirror_dir(&dir, &input.config.join("skills").join(name), 0);
                }
            }
        }
    }
    if input.account.provider == Provider::Claude && input.access != AccessMode::Ask {
        return crate::native_claude::execute(input, cancel, emit).await;
    }
    if input.account.provider == Provider::Gpt {
        if let Some(approvals) = input.approvals.clone() {
            return crate::approvals_codex::codex_turn(input, images, approvals, cancel, emit)
                .await;
        }
    }
    if input.access == AccessMode::Ask {
        if crate::adapter_contract::contract(&input.account.provider)
            .ask_first
            .support
            != crate::adapter_contract::Support::Available
        {
            return Err(
                "This provider does not support per-action approval. Choose another permission mode."
                    .into(),
            );
        }
        let Some(approvals) = input.approvals.clone() else {
            return Err(
                "unavailable: The approval journal could not be opened, so Ask first is off."
                    .into(),
            );
        };
        let exe = std::env::current_exe().map_err(|e| format!("unavailable: {e}"))?;
        return crate::approvals::claude_turn(input, approvals, &exe, cancel, emit).await;
    }
    let p = &input.account.provider;
    let mut c = command(p)?;
    isolate(&mut c, p, input.config);
    // Windows batch launchers reject verbatim UNC-style drive prefixes as their cwd.
    let workspace = dunce::canonicalize(input.workspace)
        .map_err(|_| "The conversation folder is no longer available")?;
    c.current_dir(&workspace)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut args = invocation_args(p, input.access, input.model, input.effort);
    let mut _shared_config = None;
    if input.access != AccessMode::ReadOnly && matches!(p, Provider::Claude | Provider::Gpt) {
        let data = input
            .config
            .parent()
            .and_then(|p| p.parent())
            .ok_or("Invalid account directory")?;
        let (shared, names, guard) = crate::integrations::args_for_turn(
            data,
            p,
            Some(&workspace),
            input.access,
            input.browser,
        )?;
        _shared_config = guard;
        if *p == Provider::Gpt {
            args.pop();
            args.extend(shared);
            args.push("-".into());
        } else {
            args.extend(shared);
            if input.access == AccessMode::FileEdits && !names.is_empty() {
                // MCP tools are opt-in per server; built-in tools stay restricted.
                if let Some(i) = args.iter().position(|a| a == "--allowedTools") {
                    let extra: Vec<String> = names.iter().map(|n| format!("mcp__{n}")).collect();
                    args[i + 1] = format!("{},{}", args[i + 1], extra.join(","));
                }
            }
        }
    }
    if let Some(id) = input.resume.filter(|id| !id.is_empty()) {
        match p {
            Provider::Claude => args.extend(["--resume".into(), id.into()]),
            Provider::Antigravity => args.extend(["--conversation".into(), id.into()]),
            Provider::Gpt => {
                // Exec flags stay before the subcommand; `-` still reads the prompt from stdin.
                if args.last().map(String::as_str) == Some("-") {
                    args.pop();
                }
                args.extend(["resume".into(), id.into(), "-".into()]);
            }
            _ => {}
        }
    }
    if matches!(p, Provider::Claude | Provider::Gpt) {
        if let Some(data) = input.config.parent().and_then(Path::parent) {
            if graph_enabled(data) {
                if let Some(extra) = crate::graph_mcp::cli_args(data, &workspace, p) {
                    add_graph(&mut args, extra, p);
                }
            }
        }
    }
    if matches!(p, Provider::Antigravity) {
        if let Some(data) = input.config.parent().and_then(Path::parent) {
            crate::graph_mcp::configure_google_for(
                input.config,
                p,
                data,
                graph_enabled(data),
                Some(&workspace),
                input.access,
            )?;
            c.env("LUMEN_WORKSPACE_ROOT", &workspace);
        }
    }
    if let Some(browser) = input.browser {
        browser.env(&mut c);
        browser.args(&mut args, p)?;
    }
    c.args(args);
    let prompt = if *p == Provider::Antigravity {
        antigravity_prompt(input.prompt, input.access)
    } else {
        input.prompt.to_owned()
    };
    run_command(c, &prompt, p, cancel, emit).await
}

/// Antigravity's headless tools have two sharp edges (reproduced on Windows): file tools
/// require absolute paths, and a stdin-reading shell command such as `rg pattern` without a
/// path waits forever for input. Naming both in the prompt avoids turns that stall on their
/// first file read or search. ReadOnly turns are told not to run shell commands at all, so
/// they only receive the file-path note.
fn antigravity_prompt(prompt: &str, access: AccessMode) -> String {
    let mut text = if access == AccessMode::ReadOnly {
        crate::turns::without_graph(prompt)
    } else {
        prompt.to_owned()
    };
    if access == AccessMode::ReadOnly {
        text.push_str(
            "\nRead-only Antigravity: inspect only project files with the built-in search, list and read tools. Do not run shell commands and do not read account, configuration or MCP files.\nAntigravity tool note: file tools require absolute paths.",
        );
    } else {
        text.push_str(
            "\nAntigravity tool notes: file tools require absolute paths; when using ripgrep, pass an explicit path such as . so it does not wait for stdin.",
        );
    }
    format!("{}\n", wire_prompt(&Provider::Antigravity, &text))
}

/// A git command that only inspects the repository, allowed in every restricted Claude mode.
/// Claude's own rules match only a prefix (`git diff:*` would also allow `git diff --output=f`,
/// `git grep -O<program>` or `git branch -D`), so Lumen decides each request instead. Only
/// plain tokens pass: no quoting, expansion or escapes the shell could reassemble into another
/// option, only listed options (git accepts abbreviations and bundled short flags), and only
/// paths inside the repository. Anything else asks.
pub(crate) fn read_only_git(command: &str) -> bool {
    const SUBCOMMANDS: [&str; 8] = [
        "status", "diff", "log", "show", "blame", "grep", "ls-files", "branch",
    ];
    const LISTING: [&str; 8] = [
        "--list",
        "-a",
        "--all",
        "-r",
        "--remotes",
        "--show-current",
        "-v",
        "-vv",
    ];
    const FLAGS: [&str; 40] = [
        "--",
        "-s",
        "-b",
        "--short",
        "--branch",
        "--porcelain",
        "--stat",
        "--numstat",
        "--shortstat",
        "--name-only",
        "--name-status",
        "--cached",
        "--staged",
        "-p",
        "--patch",
        "--no-patch",
        "--oneline",
        "--graph",
        "--decorate",
        "--all",
        "--reverse",
        "--merges",
        "--no-merges",
        "--first-parent",
        "--abbrev-commit",
        "--word-diff",
        "--no-color",
        "--check",
        "--ignore-space-change",
        "-w",
        "-i",
        "-n",
        "-l",
        "-e",
        "-c",
        "-m",
        "-o",
        "-u",
        "-L",
        "--others",
    ];
    // Options that take a plain value after `=`.
    const VALUED: [&str; 6] = [
        "--max-count=",
        "--since=",
        "--until=",
        "--author=",
        "--unified=",
        "--diff-filter=",
    ];
    let plain = |c: char| c.is_ascii_alphanumeric() || "._/:=@^~,+-".contains(c);
    if !command.chars().all(|c| c == ' ' || plain(c)) {
        return false;
    }
    let tokens: Vec<&str> = command.split(' ').filter(|t| !t.is_empty()).collect();
    let [git, sub, rest @ ..] = tokens.as_slice() else {
        return false;
    };
    // Global options (`-c`, `-C`, `--exec-path`) come before the subcommand: none is needed.
    if *git != "git" || !SUBCOMMANDS.contains(sub) {
        return false;
    }
    if *sub == "branch" {
        return rest.iter().all(|t| LISTING.contains(t));
    }
    let digits = |t: &str| !t.is_empty() && t.chars().all(|c| c.is_ascii_digit());
    rest.iter().all(|t| {
        if let Some(option) = t.strip_prefix('-') {
            FLAGS.contains(t)
                || digits(option)
                || ["n", "U"]
                    .iter()
                    .any(|f| option.strip_prefix(f).is_some_and(digits))
                || VALUED
                    .iter()
                    .any(|v| t.strip_prefix(v).is_some_and(|x| !x.is_empty()))
        } else {
            // A revision or a path inside the repository: never absolute (outside the work
            // tree git diffs any file), home-relative or climbing out of it.
            let path = t.rsplit_once(':').map_or(*t, |(_, p)| p);
            !t.starts_with('/')
                && !t.starts_with('~')
                && !t.as_bytes().get(1).is_some_and(|&c| c == b':')
                && !path.starts_with('/')
                && !path.split('/').any(|part| part == "..")
        }
    })
}

/// Build, test and lint commands, so File edits can verify a change the way Codex's
/// workspace-write sandbox already can. They run project code, which File edits already trusts.
pub(crate) const CHECK_COMMANDS: [&str; 18] = [
    "Bash(cargo check:*)",
    "Bash(cargo build:*)",
    "Bash(cargo test:*)",
    "Bash(cargo clippy:*)",
    "Bash(cargo fmt:*)",
    "Bash(npm test:*)",
    "Bash(npm run test:*)",
    "Bash(npm run build:*)",
    "Bash(npm run lint:*)",
    "Bash(npm run check:*)",
    "Bash(npm run typecheck:*)",
    "Bash(npx tsc:*)",
    "Bash(pnpm test:*)",
    "Bash(yarn test:*)",
    "Bash(pytest:*)",
    "Bash(python -m pytest:*)",
    "Bash(go test:*)",
    "Bash(dotnet test:*)",
];

/// The code graph setting ("repoContext"), on unless the user turned it off.
pub(crate) fn graph_enabled(data: &Path) -> bool {
    std::fs::read(data.join("settings.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v["repoContext"].as_bool())
        .unwrap_or(true)
}

/// Text emitted before the next tool call is progress. Keep it in the transcript disclosure.
pub(crate) fn move_progress(text: &mut String, emit: &mut impl FnMut(Activity)) {
    if !text.trim().is_empty() {
        emit(Activity {
            kind: "thinking".into(),
            text: std::mem::take(text) + "\n\n",
        });
        emit(Activity {
            kind: "replace".into(),
            text: String::new(),
        });
    }
}

/// Adds the code-graph MCP server and, in restricted Claude modes, allows its tools.
pub(crate) fn add_graph(args: &mut Vec<String>, extra: Vec<String>, p: &Provider) {
    let tools = format!("mcp__{}", crate::graph_mcp::SERVER);
    if let Some(i) = args.iter().position(|a| a == "--allowedTools") {
        args[i + 1] = format!("{},{tools}", args[i + 1]);
    }
    if *p == Provider::Gpt {
        // Config overrides go before the trailing `-` / `resume <id> -`.
        let at = args
            .iter()
            .position(|a| a == "resume")
            .unwrap_or_else(|| args.len().saturating_sub(1));
        for (k, e) in extra.into_iter().enumerate() {
            args.insert(at + k, e);
        }
    } else {
        args.extend(extra);
    }
}

pub(crate) const DENY: [&str; 9] = [
    "Read(**/.env)",
    "Read(**/.env.*)",
    "Read(**/package-lock.json)",
    "Read(**/Cargo.lock)",
    "Read(**/yarn.lock)",
    "Read(**/pnpm-lock.yaml)",
    "Read(~/.ssh/**)",
    "Read(~/.aws/**)",
    "Edit(**/.env)",
];

/// Permission profiles are mapped to explicit official CLI flags, never inferred from prompt text.
/// The user turn exactly as each transport frames it; plain CLIs read the text on stdin.
/// The offline handoff corpus checks decisions and constraints through this framing.
pub(crate) fn wire_prompt(p: &Provider, prompt: &str) -> Value {
    match p {
        Provider::Antigravity => {
            serde_json::json!({"event": "user", "message": {"content": prompt}})
        }
        Provider::Claude => {
            serde_json::json!({"type": "user", "message": {"role": "user", "content": prompt}})
        }
        Provider::Gpt | Provider::Opencode => serde_json::json!([{"type": "text", "text": prompt}]),
        p if p.is_api() => Value::Array(crate::api_wire::initial(p, prompt)),
        _ => Value::String(prompt.to_owned()),
    }
}

pub fn invocation_args(
    p: &Provider,
    access: AccessMode,
    model: Option<&str>,
    effort: &str,
) -> Vec<String> {
    let mut args: Vec<String> = match p {
        Provider::Gpt => vec![
            "exec",
            "--json",
            "--color",
            "never",
            "--skip-git-repo-check",
        ],
        Provider::Claude => vec![
            "--print",
            "--verbose",
            "--output-format",
            "stream-json",
            "--include-partial-messages",
        ],

        // agy ignores stdin in plain print mode; stream-json input reads the prompt
        // as one NDJSON message, so long prompts never hit the command-line limit.
        Provider::Antigravity => vec![
            "--print=",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
        ],
        // Prompt-only: Ollama reads stdin and prints plain text, never touching files.
        Provider::Ollama => vec!["run"],
        Provider::Opencode
        | Provider::Cursor
        | Provider::Droid
        | Provider::Openaiapi
        | Provider::Anthropicapi
        | Provider::Googleapi => return vec![],
    }
    .into_iter()
    .map(str::to_owned)
    .collect();
    match p {
        Provider::Gpt => {
            if access == AccessMode::Autopilot {
                args.push("--dangerously-bypass-approvals-and-sandbox".into());
            } else {
                args.extend(
                    [
                        "--sandbox",
                        if access == AccessMode::FileEdits {
                            "workspace-write"
                        } else {
                            "read-only"
                        },
                        "-c",
                        r#"approval_policy="never""#,
                    ]
                    .map(str::to_owned),
                );
                // Isolated CODEX_HOMEs have no [windows] sandbox setting, and without
                // one Codex blocks every write. The unelevated sandbox needs no admin prompt.
                if cfg!(windows) {
                    args.extend(["-c".into(), r#"windows.sandbox="unelevated""#.into()]);
                }
            }
            if !effort.is_empty() {
                args.extend(["-c".into(), format!(r#"model_reasoning_effort="{effort}""#)]);
            }
        }
        Provider::Claude => {
            if access == AccessMode::Autopilot {
                args.extend(
                    ["--dangerously-skip-permissions", "--tools", "default"].map(str::to_owned),
                );
            } else {
                // Planning and the verification commands let the model check its own work.
                // Bash is offered, but only the listed prefixes run on their own; any other
                // command reaches Lumen, which allows only `read_only_git` and refuses the rest.
                let (tools, allowed) = if access == AccessMode::FileEdits {
                    (
                        "Read,Glob,Grep,Edit,Write,NotebookEdit,TodoWrite,AskUserQuestion,Bash",
                        format!(
                            "Read,Glob,Grep,Edit,Write,NotebookEdit,TodoWrite,{}",
                            CHECK_COMMANDS.join(",")
                        ),
                    )
                } else {
                    (
                        "Read,Glob,Grep,TodoWrite,AskUserQuestion,Bash",
                        "Read,Glob,Grep,TodoWrite".to_string(),
                    )
                };
                args.extend(
                    [
                        "--permission-mode",
                        "default",
                        "--strict-mcp-config",
                        "--restricted",
                        "--tools",
                        tools,
                        "--allowedTools",
                        allowed.as_str(),
                    ]
                    .map(str::to_owned),
                );
            }
            // Autopilot must expose the native toolset and the user's native policies.
            // A wrapper-wide deny rule otherwise silently defeats full access.
            if access != AccessMode::Autopilot {
                args.extend([
                    "--disallowedTools".into(),
                    [DENY.as_slice(), &["Agent", "Task"]].concat().join(","),
                ]);
            }
            if !effort.is_empty() {
                args.extend(["--effort".into(), effort.into()]);
            }
        }
        Provider::Antigravity => {
            let permission = match access {
                AccessMode::ReadOnly | AccessMode::Ask => "--mode=plan",
                AccessMode::FileEdits => "--mode=accept-edits",
                AccessMode::Autopilot => "--dangerously-skip-permissions",
            };
            args.push(permission.into());
            // Headless agy denies every shell command it would ask about, even `dir`,
            // and in Read only its plan mode does the same to its own commands. agy
            // 1.5.28 documents per-command rules (`command(git status)`), but how they
            // match is unverified, so File edits still gets all commands; the interface
            // warns about this when File edits is chosen. Lumen's own MCP servers are
            // read-only; headless agy denies any MCP call it would ask about, and the agent
            // then ends the turn with no answer, so they are allowed by name.
            if access == AccessMode::FileEdits {
                args.extend([
                    "--settings".into(),
                    format!(
                        r#"{{"permissions":{{"allow":["command(*)","mcp({}/*)","mcp({}/*)"]}}}}"#,
                        crate::graph_mcp::SERVER,
                        crate::browser::SERVER
                    ),
                ]);
            }
            if *p == Provider::Antigravity && !effort.is_empty() {
                args.extend(["--effort".into(), effort.into()]);
            }
        }
        Provider::Opencode
        | Provider::Cursor
        | Provider::Droid
        | Provider::Openaiapi
        | Provider::Anthropicapi
        | Provider::Googleapi => unreachable!("Adapter owns its invocation"),
        Provider::Ollama => {
            args.push(model.unwrap_or_default().into());
            args.extend(["--hidethinking".into(), "--nowordwrap".into()]);
            return args;
        }
    }
    if let Some(m) = model {
        args.extend(["--model".into(), m.into()]);
    }
    if *p == Provider::Gpt {
        args.push("-".into());
    }
    args
}

pub(crate) async fn run_owned_json(
    mut command: tokio::process::Command,
    prompt: &str,
    provider: &Provider,
    mut cancel: watch::Receiver<bool>,
    mut emit: impl FnMut(Activity),
) -> Result<String, String> {
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    command
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    crate::execution::signal(&mut emit, "spawn-start");
    let mut child = crate::proc::ServiceChild::spawn(command).map_err(|e| e.to_string())?;
    crate::execution::signal(&mut emit, "process-started");
    if let Some(pid) = child.id() {
        emit(Activity {
            kind: "pid".into(),
            text: pid.to_string(),
        });
    }
    let stderr = child.stderr.take().ok_or("Missing CLI diagnostics")?;
    let diagnostics = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut tail = std::collections::VecDeque::new();
        loop {
            match crate::proc::line(&mut reader, 64 * 1024).await {
                Ok(Some(line)) => {
                    tail.push_back(line.chars().take(400).collect::<String>());
                    if tail.len() > 20 {
                        tail.pop_front();
                    }
                }
                Ok(None) => break,
                // Skip an over-long line but keep draining: a later quota line still counts.
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => continue,
                Err(_) => break,
            }
        }
        tail.into_iter().collect::<Vec<_>>().join("\n")
    });
    let mut stdout = BufReader::new(child.stdout.take().ok_or("Missing CLI stream")?);
    let mut text = String::new();
    let mut completed = !matches!(provider, Provider::Cursor | Provider::Droid);
    let mut stdin = child.stdin.take().ok_or("Missing CLI input")?;
    let send = async move {
        // A CLI that stops before reading the whole prompt (sign-in, quota) closes the pipe:
        // its own error, read below, is the one to report, not "the pipe is being closed".
        if let Err(e) = stdin.write_all(prompt.as_bytes()).await {
            eprintln!("Lumen: the CLI did not read the whole prompt: {e}");
        }
        drop(stdin);
        Ok::<(), String>(())
    };
    let receive = async {
        let mut parsed = false;
        let mut final_text = None;
        loop {
            // After the terminal event the answer is complete: a CLI that lingers (a helper
            // still open) is given a few seconds, then stopped by the cleanup below.
            let next = async {
                if completed && parsed {
                    tokio::time::timeout(
                        std::time::Duration::from_secs(5),
                        crate::proc::line(&mut stdout, 16 * 1024 * 1024),
                    )
                    .await
                    .unwrap_or(Ok(None))
                } else {
                    crate::proc::line(&mut stdout, 16 * 1024 * 1024).await
                }
            };
            let line = tokio::select! {biased;_=cancel.changed()=>return Err("Cancelled".into()),line=next=>line.map_err(|e|e.to_string())?};
            let Some(line) = line else { break };
            // A byte-order mark, an update notice or a warning on stdout is not the stream.
            let Ok(value) = serde_json::from_str::<Value>(line.trim_start_matches('\u{feff}'))
            else {
                continue;
            };
            parsed = true;
            for activity in normalize(provider, &value) {
                match activity.kind.as_str() {
                    "error" => return Err(activity.text),
                    "completed" => completed = true,
                    // The CLI's own final answer, when it gives one, is the answer.
                    "final" => {
                        final_text = Some(activity.text.clone());
                        emit(Activity {
                            kind: "replace".into(),
                            text: activity.text,
                        });
                    }
                    "text" | "delta" => {
                        // Separate assistant messages stay separate paragraphs.
                        if activity.kind == "text" && !text.is_empty() && !text.ends_with('\n') {
                            text.push_str("\n\n");
                        }
                        text.push_str(&activity.text);
                        emit(Activity {
                            kind: "replace".into(),
                            text: text.clone(),
                        });
                    }
                    _ => emit(activity),
                }
            }
        }
        if !parsed {
            return Err("CLI emitted an unsupported JSON stream".into());
        }
        if let Some(answer) = final_text.filter(|t| !t.trim().is_empty()) {
            text = answer;
        }
        let wait = async {
            if completed {
                tokio::time::timeout(std::time::Duration::from_secs(5), child.wait())
                    .await
                    .ok()
            } else {
                Some(child.wait().await)
            }
        };
        let status = tokio::select! {biased;_=cancel.changed()=>return Err("Cancelled".into()),status=wait=>status};
        // Still running after its terminal result: the answer stands and cleanup stops it.
        let Some(status) = status else {
            if text.trim().is_empty() {
                return Err("CLI returned no assistant text".into());
            }
            return Ok(());
        };
        let status = status?;
        if !status.success() {
            return Err(format!("{} exited unsuccessfully; check official CLI login, model access and workspace permissions", provider.binary()));
        }
        if !completed {
            return Err(format!(
                "{} stream ended without a successful terminal result",
                provider.binary()
            ));
        }
        if text.trim().is_empty() {
            return Err("CLI returned no assistant text".into());
        }
        Ok(())
    };
    let result = tokio::try_join!(send, receive).map(|_| ());
    let cleanup = child.finish(result.is_ok()).await;
    let tail = diagnostics.await.unwrap_or_default();
    cleanup?;
    if result.as_ref().is_err_and(|e| e != "Cancelled") && crate::limits::is_rate_limit(&tail) {
        return Err(format!(
            "{}{} quota exhausted; check the official CLI for reset details.",
            crate::limits::RATE_LIMIT,
            provider.binary()
        ));
    }
    result.map(|_| text)
}

pub(crate) async fn run_command(
    mut c: Command,
    prompt: &str,
    p: &Provider,
    mut cancel: watch::Receiver<bool>,
    mut emit: impl FnMut(Activity),
) -> Result<String, String> {
    c.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    crate::execution::signal(&mut emit, "spawn-start");
    // The job owns every descendant, so Stop and the end of the turn leave no orphans.
    let mut child = crate::proc::ServiceChild::spawn(c)
        .map_err(|e| format!("Cannot start {}: {e}", p.binary()))?;
    crate::execution::signal(&mut emit, "process-started");
    // Callers that must outlive the app (Orchestra recovery) record the process.
    if let Some(pid) = child.id() {
        emit(Activity {
            kind: "pid".into(),
            text: pid.to_string(),
        });
    }
    let mut stdin = child.stdin.take().ok_or("CLI stdin unavailable")?;
    let prompt = prompt.to_owned();
    crate::execution::signal(&mut emit, "request-enqueued");
    let keep_input = *p == Provider::Antigravity;
    let mut writer = tokio::spawn(async move {
        let result = stdin.write_all(prompt.as_bytes()).await;
        // Stream input is a multi-turn connection: EOF can cancel an Antigravity turn.
        let input = keep_input.then_some(stdin);
        (result, input)
    });
    let stderr = child.stderr.take().ok_or("CLI stderr unavailable")?;
    // Drain diagnostics to prevent pipe deadlocks, but don't send raw auth logs to the UI.
    // Only a short tail is kept, in memory, to classify rate-limit failures.
    let diagnostics = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        let mut tail: std::collections::VecDeque<String> = Default::default();
        loop {
            match crate::proc::line(&mut reader, 64 * 1024).await {
                Ok(Some(line)) => {
                    tail.push_back(line.chars().take(400).collect());
                    if tail.len() > 40 {
                        tail.pop_front();
                    }
                }
                Ok(None) => break,
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => continue,
                Err(_) => break,
            }
        }
        tail.into_iter().collect::<Vec<_>>().join("\n")
    });
    let stdout = child.stdout.take().ok_or("CLI stdout unavailable")?;
    let mut stdout = BufReader::new(stdout);
    let mut text = String::new();
    let mut error = None;
    let read_result:Result<(),String>=async{
        loop{
            tokio::select!{
                biased;
                _=cancel.changed()=>{return Err("Cancelled".into());},
                line=crate::proc::line(&mut stdout, 16*1024*1024)=>{
                    let line=line.map_err(|e|e.to_string())?;
                    let Some(line)=line else{break};
                    if *p==Provider::Ollama{let chunk=format!("{line}\n");text.push_str(&chunk);emit(Activity{kind:"delta".into(),text:chunk});continue;}
                    if let Ok(v)=serde_json::from_str::<Value>(&line){
                        if *p == Provider::Claude && v["type"] == "rate_limit_event" {
                            emit(Activity { kind: "quota".into(), text: v.to_string() });
                        }
                        for a in normalize(p,&v){
                        match a.kind.as_str(){
                            "delta"=>{text.push_str(&a.text);emit(a);},
                            "text"=>{if !text.is_empty(){text.push_str("\n\n");}text.push_str(&a.text);emit(Activity{kind:"replace".into(),text:text.clone()});},
                            "final"=>{if text.is_empty(){text=a.text;emit(Activity{kind:"replace".into(),text:text.clone()});}},
                            "error"=>{error=Some(a.text);},_=>emit(a)
                        }
                    }
                    if *p == Provider::Antigravity && v["event"] == "result" { break; }
                    }
                }
            }
        }Ok(())
    }.await;
    if let Err(e) = read_result {
        let _ = child.finish(false).await;
        writer.abort();
        diagnostics.abort();
        return Err(e);
    }
    // The CLI has closed its output: a writer still blocked on its input cannot finish,
    // and Stop must not wait for it. Nor must the end of the CLI: a descendant that inherited
    // its input and never reads it keeps the pipe open, so the request is abandoned then.
    let mut exited = None;
    let joined = loop {
        tokio::select! {
            biased;
            _ = cancel.changed() => {
                writer.abort();
                let _ = child.finish(false).await;
                diagnostics.abort();
                return Err("Cancelled".into());
            }
            j = &mut writer => break Some(j),
            s = child.wait(), if exited.is_none() => match s {
                Ok(s) => exited = Some(s),
                Err(e) => {
                    writer.abort();
                    let _ = child.finish(false).await;
                    diagnostics.abort();
                    return Err(e);
                }
            },
            // A moment for the last bytes, or the broken pipe, to reach the writer.
            _ = tokio::time::sleep(std::time::Duration::from_millis(500)), if exited.is_some() => {
                writer.abort();
                break None;
            }
        }
    };
    // A CLI that stops before reading the whole prompt (sign-in, quota) closes the pipe:
    // its own error, classified below, is the one to report, not "the pipe is being closed".
    let unread = match joined {
        Some(j) => {
            let (written, input) = j.map_err(|e| e.to_string())?;
            drop(input);
            written.err().map(|e| e.to_string())
        }
        None => Some("it ended before reading it".to_string()),
    };
    let status = match exited {
        Some(status) => status,
        None => {
            tokio::select! { biased; _=cancel.changed()=>{let _ = child.finish(false).await;diagnostics.abort();return Err("Cancelled".into());}, r=child.wait()=>match r { Ok(s) => s, Err(e) => { let _ = child.finish(false).await; diagnostics.abort(); return Err(e); } } }
        }
    };
    // Descendants the CLI left running end with its turn.
    let _ = child.finish(true).await;
    let stderr_tail = diagnostics.await.unwrap_or_default();
    if let Some(e) = error {
        if crate::limits::is_rate_limit(&e) {
            return Err(format!("{}{e}", crate::limits::RATE_LIMIT));
        }
        return Err(e);
    }
    if !status.success() && crate::limits::is_rate_limit(&stderr_tail) {
        let line = stderr_tail
            .lines()
            .rev()
            .find(|l| crate::limits::is_rate_limit(l))
            .unwrap_or("Rate limit reached");
        return Err(format!(
            "{}{} {line}",
            crate::limits::RATE_LIMIT,
            p.binary()
        ));
    }
    if !status.success() {
        return Err(format!("{} exited with {}. Check official CLI login, model access, quota and workspace permissions. No automatic account rotation is performed.",p.binary(),status));
    }
    if let Some(e) = unread {
        return Err(format!(
            "{} did not read the whole request: {e}",
            p.binary()
        ));
    }
    if text.trim().is_empty() {
        return Err(
            "The CLI returned no assistant text. Verify CLI compatibility and login in Settings."
                .into(),
        );
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn isolation_drops_inherited_endpoints_and_session_markers() {
        let mut c = Command::new("claude");
        isolate(&mut c, &Provider::Claude, Path::new("account"));
        let removed: Vec<_> = c
            .as_std()
            .get_envs()
            .filter(|(_, value)| value.is_none())
            .map(|(key, _)| key.to_string_lossy().into_owned())
            .collect();
        for key in INHERITED_ROUTING
            .iter()
            .copied()
            .chain(["ANTHROPIC_API_KEY"])
        {
            assert!(removed.iter().any(|k| k == key), "{key} reaches the CLI");
        }
        // Every agent runs against its own official endpoint.
        for provider in [Provider::Gpt, Provider::Antigravity, Provider::Opencode] {
            let mut other = Command::new("agent");
            isolate(&mut other, &provider, Path::new("account"));
            let removed: Vec<_> = other
                .as_std()
                .get_envs()
                .filter(|(_, value)| value.is_none())
                .map(|(key, _)| key.to_string_lossy().into_owned())
                .collect();
            for key in INHERITED_ROUTING {
                assert!(
                    removed.iter().any(|k| k == key),
                    "{key} reaches {provider:?}"
                );
            }
        }
        // The account's own configuration directory is still set.
        assert!(c
            .as_std()
            .get_envs()
            .any(|(key, value)| key == "CLAUDE_CONFIG_DIR" && value.is_some()));
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn antigravity_keeps_stdin_open_until_terminal_result() {
        let mut command = crate::proc::command("node");
        command.args(["-e", r#"
            let ended = false;
            process.stdin.on('end', () => { ended = true; });
            process.stdin.once('data', () => setTimeout(() => {
                if (ended) { process.exitCode = 3; return; }
                console.log(JSON.stringify({event:'result', result:{status:'SUCCESS',response:'stream stayed open'}}));
            }, 150));
        "#]);
        let (_send, cancel) = watch::channel(false);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            run_command(
                command,
                "{\"event\":\"user\"}\n",
                &Provider::Antigravity,
                cancel,
                |_| {},
            ),
        )
        .await
        .unwrap();
        assert_eq!(result.unwrap(), "stream stayed open");
    }
    use std::time::Duration;
    #[tokio::test]
    async fn account_configuration_waits_without_mutating_and_can_be_cancelled() {
        let f = crate::test_support::Fixture::new();
        let config = f.directory("account");
        let (stop, rx) = watch::channel(false);
        let first = configuration_lease(&config, rx.clone()).await.unwrap();
        let waiting = configuration_lease(&config, rx.clone());
        tokio::pin!(waiting);
        assert!(
            tokio::time::timeout(Duration::from_millis(30), &mut waiting)
                .await
                .is_err()
        );
        let other = f.directory("other-account");
        let independent = configuration_lease(&other, rx.clone()).await.unwrap();
        drop(independent);
        stop.send(true).unwrap();
        assert!(waiting.await.is_err());
        drop(first);
        let (_stop, rx) = watch::channel(false);
        assert!(configuration_lease(&config, rx).await.is_ok());
    }
    #[test]
    fn graph_server_args_keep_codex_stdin_last() {
        let mut args: Vec<String> = ["exec", "--json", "resume", "t1", "-"]
            .map(String::from)
            .into();
        add_graph(
            &mut args,
            vec!["-c".into(), "mcp_servers.x.command=1".into()],
            &Provider::Gpt,
        );
        assert_eq!(
            args,
            [
                "exec",
                "--json",
                "-c",
                "mcp_servers.x.command=1",
                "resume",
                "t1",
                "-"
            ]
        );
        let mut claude: Vec<String> = ["--allowedTools", "Read"].map(String::from).into();
        add_graph(
            &mut claude,
            vec!["--mcp-config".into(), "g.json".into()],
            &Provider::Claude,
        );
        assert_eq!(claude[1], "Read,mcp__lumen_graph");
        assert_eq!(claude[2..], ["--mcp-config", "g.json"]);
    }
    #[test]
    fn native_session_ids_are_reported() {
        let c = normalize(
            &Provider::Claude,
            &json!({"type":"system","subtype":"init","session_id":"abc"}),
        );
        assert!(c.iter().any(|a| a.kind == "session" && a.text == "abc"));
        let g = normalize(
            &Provider::Gpt,
            &json!({"type":"thread.started","thread_id":"t1"}),
        );
        assert!(g.iter().any(|a| a.kind == "session" && a.text == "t1"));
        let r = normalize(
            &Provider::Claude,
            &json!({"type":"result","num_turns":3,"usage":{"input_tokens":10,"cache_read_input_tokens":200,"cache_creation_input_tokens":30,"output_tokens":5}}),
        );
        let totals: Value =
            serde_json::from_str(&r.iter().find(|a| a.kind == "native-usage").unwrap().text)
                .unwrap();
        assert_eq!(
            totals,
            json!({"requests":3,"inputTokens":240,"cachedTokens":200,"cacheWriteTokens":30,"outputTokens":5})
        );
    }
    #[test]
    fn only_git_commands_that_inspect_the_repository_are_read_only() {
        for ok in [
            "git status --short",
            "git diff HEAD~1 -- src/a.rs",
            "git log --oneline -20",
            "git show HEAD:README.md",
            "git grep -n main",
            "git grep -n -i -e main -- src",
            "git log -n5 --since=2.weeks --author=me -- src/a.rs",
            "git diff -U3 --stat HEAD~2..HEAD",
            "git blame src/a.rs",
            "git ls-files",
            "git branch",
            "git branch -a",
            "git branch --show-current",
        ] {
            assert!(read_only_git(ok), "{ok}");
        }
        for bad in [
            "git grep -Ocalc.exe foo",
            "git grep -nOcalc.exe foo",
            "git grep --open=calc foo",
            "git grep {-Ocalc,} foo",
            "git grep -\"O\"calc foo",
            "git diff {--output=x,}",
            "git diff --out\"\"put=x",
            r"git diff --out\put=x",
            "git diff --o'u'tput=x",
            "git diff --out=x",
            "git diff /dev/null C:/Users/me/.ssh/id_ed25519",
            "git diff HEAD -- ../../secret",
            "git show HEAD:../x",
            "git blame --contents C:/x src/a.rs",
            "git grep -f C:/x foo",
            "git log ~/x",
            "git diff	HEAD",
            "git grep --open-files-in-pager=calc foo",
            "git diff --output=C:/Users/me/.bashrc",
            "git log -p --output \"x.txt\"",
            "git diff --no-index ../../.ssh/id_ed25519 /dev/null",
            "git diff --ext-diff",
            "git branch -D main",
            "git branch -m old new",
            "git branch new-branch",
            "git -c core.pager=calc log",
            "git -C .. status",
            "git status; rm -rf .",
            "git log | sh",
            "git status && curl x",
            "git show $(whoami)",
            "git push",
            "gitk",
            "git",
        ] {
            assert!(!read_only_git(bad), "{bad}");
        }
    }
    #[test]
    fn restricted_claude_can_verify_but_not_run_anything() {
        let args = invocation_args(&Provider::Claude, AccessMode::FileEdits, None, "");
        let i = args.iter().position(|a| a == "--allowedTools").unwrap();
        assert!(args[i + 1].contains("Bash(cargo test:*)"));
        assert!(!args[i + 1].split(',').any(|t| t == "Bash"));
        let ro = invocation_args(&Provider::Claude, AccessMode::ReadOnly, None, "");
        let i = ro.iter().position(|a| a == "--allowedTools").unwrap();
        // git reads are decided by Lumen per request, never by a prefix rule.
        assert!(!ro[i + 1].contains("Bash(") && !args.iter().any(|a| a.contains("Bash(git")));
        assert!(!ro[i + 1].contains("Edit") && !ro[i + 1].contains("cargo"));
        for profile in [&args, &ro] {
            let i = profile
                .iter()
                .position(|a| a == "--disallowedTools")
                .unwrap();
            let denied: Vec<_> = profile[i + 1].split(',').collect();
            assert!(denied.contains(&"Agent") && denied.contains(&"Task"));
        }
    }
    #[test]
    fn claude_reports_input_tokens_including_cache() {
        let v = json!({"type":"assistant","message":{"content":[],"usage":{
            "input_tokens":10,"cache_read_input_tokens":200,"cache_creation_input_tokens":30,"output_tokens":5}}});
        let acts = normalize(&Provider::Claude, &v);
        assert!(acts.iter().any(|a| a.kind == "usage" && a.text == "240"));
    }
    #[test]
    fn access_profiles_use_official_flags() {
        let auto = invocation_args(&Provider::Gpt, AccessMode::Autopilot, None, "");
        assert!(auto
            .iter()
            .any(|a| a == "--dangerously-bypass-approvals-and-sandbox"));
        assert!(!auto.iter().any(|a| a == "--sandbox"));
        assert!(!auto.iter().any(|a| a.contains("model_reasoning_effort")));
        let claude = invocation_args(
            &Provider::Claude,
            AccessMode::Autopilot,
            Some("opus"),
            "max",
        );
        assert!(claude.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert!(!claude.iter().any(|a| a == "--disallowedTools"));
        assert!(!claude
            .iter()
            .any(|a| a == "--restricted" || a == "--strict-mcp-config"));
        assert!(claude.iter().any(|a| a == "max"));
        for p in [Provider::Claude, Provider::Gpt] {
            for access in [AccessMode::ReadOnly, AccessMode::FileEdits] {
                let args = invocation_args(&p, access, None, "");
                assert!(!args.iter().any(|a| a.starts_with("--dangerously")));
            }
        }
    }
    #[test]
    fn antigravity_reads_the_prompt_as_stream_json() {
        let args = invocation_args(
            &Provider::Antigravity,
            AccessMode::FileEdits,
            Some("gemini-3.8-flash-low"),
            "",
        );
        assert_eq!(
            args,
            [
                "--print=",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--mode=accept-edits",
                "--settings",
                r#"{"permissions":{"allow":["command(*)","mcp(lumen_graph/*)","mcp(lumen_browser/*)"]}}"#,
                "--model",
                "gemini-3.8-flash-low"
            ]
        );
        let delta = json!({"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"hi"}});
        assert_eq!(normalize(&Provider::Antigravity, &delta)[0].text, "hi");
        let err = json!({"event":"result","result":{"status":"ERROR","error":"empty prompt"}});
        let a = normalize(&Provider::Antigravity, &err);
        assert_eq!(
            (a[0].kind.as_str(), a[0].text.as_str()),
            ("error", "empty prompt")
        );
    }

    #[test]
    fn antigravity_prompt_names_absolute_paths_and_rg_input() {
        let graph = "before\n<lumen-graph>\nhint\n</lumen-graph>\nafter";
        let autopilot = antigravity_prompt(graph, AccessMode::Autopilot);
        assert!(autopilot.ends_with('\n'));
        let wire: Value = serde_json::from_str(autopilot.trim_end()).expect("wire prompt json");
        assert_eq!(wire["event"], "user");
        let content = wire["message"]["content"].as_str().unwrap();
        assert!(content.starts_with(graph));
        assert!(content.contains("absolute paths"));
        assert!(content.contains("ripgrep"));
        assert!(content.contains("explicit path such as ."));
        assert!(!content.contains("Read-only Antigravity"));

        let read_only = antigravity_prompt(graph, AccessMode::ReadOnly);
        assert!(read_only.ends_with('\n'));
        let wire: Value = serde_json::from_str(read_only.trim_end()).expect("wire prompt json");
        let content = wire["message"]["content"].as_str().unwrap();
        assert!(content.contains("before\nafter"));
        assert!(!content.contains("<lumen-graph>"));
        assert!(content.contains("Read-only Antigravity"));
        assert!(content.contains("absolute paths"));
        assert!(
            !content.contains("ripgrep"),
            "ReadOnly must not invite shell use"
        );
    }
    #[test]
    fn ollama_is_prompt_only_with_its_model() {
        let args = invocation_args(
            &Provider::Ollama,
            AccessMode::Autopilot,
            Some("qwen:7b"),
            "high",
        );
        assert_eq!(args, ["run", "qwen:7b", "--hidethinking", "--nowordwrap"]);
    }
    #[test]
    fn a_retryable_codex_error_is_not_a_failure() {
        let rows = normalize(
            &Provider::Gpt,
            &json!({"type":"error","error":{"message":"Reconnecting","willRetry":true}}),
        );
        assert_eq!(rows[0].kind, "retry");
        // A failed turn is terminal even when it carries the flag.
        let rows = normalize(
            &Provider::Gpt,
            &json!({"type":"turn.failed","error":{"message":"Stopped","willRetry":true}}),
        );
        assert_eq!(rows[0].kind, "error");
    }

    #[test]
    fn protocol_fixtures() {
        let a = normalize(
            &Provider::Gpt,
            &json!({"type":"item.completed","item":{"type":"agent_message","text":"hello"}}),
        );
        assert_eq!(a[0].text, "hello");
        let b = normalize(
            &Provider::Claude,
            &json!({"type":"stream_event","event":{"delta":{"text":"hi"}}}),
        );
        assert_eq!(b[0].kind, "delta");
        let child = normalize(
            &Provider::Claude,
            &json!({"type":"stream_event","parent_tool_use_id":"child-1","event":{"delta":{"text":"child answer"}}}),
        );
        assert_eq!(child.len(), 1);
        assert_eq!(child[0].kind, "child");
        assert!(child[0].text.contains("child answer"));
    }
    #[cfg(windows)]
    fn fixture(script: &str) -> Command {
        let mut c = crate::proc::command("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command", script]);
        c
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn prompt_uses_stdin_and_stderr_is_drained() {
        let script="$p=[Console]::In.ReadToEnd(); for($i=0;$i -lt 3000;$i++){[Console]::Error.WriteLine('diagnostic data that must not leak')}; @{type='item.completed';item=@{type='agent_message';text=$p}} | ConvertTo-Json -Compress";
        let (tx, rx) = watch::channel(false);
        let mut events = vec![];
        let prompt = "literal $(not-a-command) & ; ' \" Unicode: à 🚀";
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            run_command(fixture(script), prompt, &Provider::Gpt, rx, |a| {
                events.push(a)
            }),
        )
        .await
        .unwrap()
        .unwrap();
        assert_eq!(result, prompt);
        // Content/control observations remain the process ID then the answer.
        events.retain(|a| a.kind != "latency");
        assert_eq!(events.len(), 2);
        assert_eq!(events[0].kind, "pid");
        drop(tx);
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn cancellation_terminates_real_child() {
        let (tx, rx) = watch::channel(false);
        let signal = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
            let _ = tx.send(true);
        });
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            run_command(
                fixture("Start-Sleep -Seconds 60"),
                "",
                &Provider::Gpt,
                rx,
                |_| {},
            ),
        )
        .await
        .unwrap();
        assert_eq!(result.unwrap_err(), "Cancelled");
        signal.await.unwrap();
    }
    /// A CLI whose intermediate process leaves a detached grandchild and exits: the grandchild's
    /// parent no longer exists, so only the turn's job can still reach it.
    #[cfg(windows)]
    fn orphaning_cli(file: &std::path::Path, stay: bool) -> Command {
        let grandchild = format!(
            "const g=require('child_process').spawn(process.execPath,['-e','setInterval(()=>{{}},1000)'],{{detached:true,stdio:'ignore'}});g.unref();require('fs').writeFileSync({},String(g.pid));",
            serde_json::to_string(&file.to_string_lossy()).unwrap()
        );
        let root = format!(
            "const m=require('child_process').spawn(process.execPath,['-e',{}],{{stdio:'ignore'}});m.on('exit',()=>{{console.log(JSON.stringify({{event:'result',result:{{status:'SUCCESS',response:'done'}}}}));{}}});process.stdin.resume();process.stdin.on('end',()=>{{}});",
            serde_json::to_string(&grandchild).unwrap(),
            if stay { "setInterval(()=>{},1000);" } else { "process.stdin.destroy();" }
        );
        let mut c = crate::proc::command("node");
        c.args(["-e", &root]);
        c
    }
    #[cfg(windows)]
    async fn orphan(file: &std::path::Path) -> u32 {
        for _ in 0..300 {
            if let Ok(text) = std::fs::read_to_string(file) {
                if let Ok(pid) = text.trim().parse() {
                    return pid;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        panic!("The fixture did not start its grandchild");
    }
    #[cfg(windows)]
    async fn running(pid: u32) -> bool {
        let out = crate::proc::command("tasklist.exe")
            .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
            .output()
            .await
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
    }
    #[cfg(windows)]
    async fn stopped(pid: u32) -> bool {
        for _ in 0..50 {
            if !running(pid).await {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let _ = crate::proc::command("taskkill.exe")
            .args(["/PID", &pid.to_string(), "/F"])
            .output()
            .await;
        false
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn turn_end_and_stop_leave_no_orphaned_descendants() {
        for stay in [false, true] {
            let file =
                std::env::temp_dir().join(format!("lumen-orphan-{}.txt", uuid::Uuid::new_v4()));
            let (tx, rx) = watch::channel(false);
            let turn = tokio::spawn(run_command(
                orphaning_cli(&file, stay),
                "",
                &Provider::Antigravity,
                rx,
                |_| {},
            ));
            // The grandchild writes its PID only once it runs; a finished turn may already
            // have ended it by the time this reads the file.
            let pid = orphan(&file).await;
            if stay {
                assert!(
                    running(pid).await,
                    "the fixture's grandchild must be running"
                );
                tx.send(true).unwrap();
            }
            let result = tokio::time::timeout(std::time::Duration::from_secs(20), turn)
                .await
                .unwrap()
                .unwrap();
            if stay {
                assert_eq!(result.unwrap_err(), "Cancelled");
            } else {
                assert_eq!(result.unwrap(), "done");
            }
            let _ = std::fs::remove_file(&file);
            assert!(
                stopped(pid).await,
                "an orphaned descendant survived {}",
                if stay { "Stop" } else { "the end of the turn" }
            );
        }
    }
    /// A CLI that exits without reading its request while a descendant it started still holds
    /// its input (and only its input): the request can never be written, and the turn must
    /// not wait for it.
    #[tokio::test]
    async fn a_cli_that_exits_unread_does_not_hang_on_a_descendant_holding_its_input() {
        // Windows runs it with Git's sh; only Unix shells let a descendant keep just stdin.
        if which::which("sh").is_err() {
            eprintln!("skipped: no sh on PATH");
            return;
        }
        let mut cli = crate::proc::command("sh");
        cli.args([
            "-c",
            r#"sleep 60 <&0 >/dev/null 2>&1 & echo '{"type":"item.completed","item":{"type":"agent_message","text":"done"}}'"#,
        ]);
        let (_tx, rx) = watch::channel(false);
        // More than the input pipe and tokio's write buffer take without a reader.
        let prompt = "x".repeat(8 << 20);
        let result = tokio::time::timeout(
            std::time::Duration::from_secs(15),
            run_command(cli, &prompt, &Provider::Gpt, rx, |_| {}),
        )
        .await
        .expect("the turn waited for a request nobody reads");
        assert!(result
            .unwrap_err()
            .contains("did not read the whole request"));
    }
    #[cfg(windows)]
    #[tokio::test]
    async fn nonzero_exit_is_an_error() {
        let (_tx, rx) = watch::channel(false);
        let result = run_command(fixture("exit 3"), "", &Provider::Gpt, rx, |_| {}).await;
        assert!(result.unwrap_err().contains("exited"));
    }
}
