//! OpenCode v2 session policy API + official ACP. No global configuration is rewritten.
use crate::{
    models::*,
    providers::{self, Invocation},
};
use serde_json::{json, Value};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    sync::watch,
};
fn valid_session(s: &str) -> bool {
    s.starts_with("ses_")
        && s.len() <= 160
        && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}
async fn metadata(
    input: &Invocation<'_>,
    method: &str,
    path: &str,
    body: Option<Value>,
    cancel: watch::Receiver<bool>,
) -> Result<Value, String> {
    crate::opencode::api_request(
        input.config,
        Some(input.workspace),
        method,
        path,
        body,
        true,
        Some(cancel),
        true,
    )
    .await
}
fn rules(access: AccessMode, servers: &[Value]) -> Value {
    if access == AccessMode::Autopilot {
        return json!([]);
    }
    if access == AccessMode::Ask {
        return json!([{"action":"*","resource":"*","effect":"ask"},{"action":"execute","resource":"*","effect":"deny"},{"action":"lumen_browser_*","resource":"*","effect":"allow"},{"action":"lumen_graph_*","resource":"*","effect":"allow"},{"action":"subagent","resource":"*","effect":"deny"}]);
    }
    let mut rules = vec![json!({"action":"*","resource":"*","effect":"deny"})];
    for action in [
        "read",
        "glob",
        "grep",
        "skill",
        "question",
        "webfetch",
        "websearch",
    ] {
        rules.push(json!({"action":action,"resource":"*","effect":"allow"}));
    }
    if access == AccessMode::FileEdits {
        rules.push(json!({"action":"edit","resource":"*","effect":"allow"}));
    }
    // Source gateways filter their actual tools; native unknown namespaces stay denied.
    for s in servers {
        if let Some(name) = s["name"].as_str() {
            let name = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect::<String>();
            rules.push(json!({"action":format!("{name}_*"),"resource":"*","effect":"allow"}));
        }
    }
    rules.push(json!({"action":"execute","resource":"*","effect":"deny"}));
    // A custom subagent must never escape the parent turn's restricted profile.
    rules.push(json!({"action":"subagent","resource":"*","effect":"deny"}));
    rules.push(json!({"action":"external_directory","resource":"*","effect":"deny"}));
    json!(rules)
}
pub(crate) fn servers(input: &Invocation<'_>) -> Result<Vec<Value>, String> {
    let data = crate::api::root(input.config)?;
    let browser = input.browser.ok_or("Moli scope unavailable")?;
    // With Code Mode on, Moli and shared MCP are reached only through lumen_code.
    let mut configs = if browser.code_only() {
        Default::default()
    } else {
        crate::capability_catalog::shared_servers(data, Some(input.workspace), input.access)
    };
    let exe = std::env::current_exe().map_err(|_| "Lumen executable unavailable")?;
    if !browser.code_only() {
        configs.insert(
            "lumen_browser".into(),
            json!({"command":exe,"args":["--lumen-browser-mcp"]}),
        );
    }
    if providers::graph_enabled(data) {
        configs.insert(
            crate::graph_mcp::SERVER.into(),
            json!({"command":exe,"args":[crate::graph_mcp::FLAG,data,input.workspace]}),
        );
    }
    let mut inherited = crate::proc::command(&exe);
    browser.env(&mut inherited);
    if let Some(env) = browser.code_env() {
        configs.insert(
            crate::code_mcp::SERVER.into(),
            json!({
                "command":exe, "args":[crate::code_mcp::FLAG],
                "env":env.into_iter().collect::<std::collections::BTreeMap<_, _>>()
            }),
        );
    }
    let inherited = inherited
        .as_std()
        .get_envs()
        .filter(|(k, _)| *k == "LUMEN_BROWSER_URL" || *k == "LUMEN_BROWSER_CAP")
        .filter_map(|(k, v)| {
            v.map(|v| json!({"name":k.to_string_lossy(),"value":v.to_string_lossy()}))
        })
        .collect::<Vec<_>>();
    let mut servers = vec![];
    for (name, c) in configs {
        if let Some(command) = c["command"].as_str() {
            let mut env = if name == "lumen_browser" {
                inherited.clone()
            } else {
                vec![]
            };
            env.extend(
                c["env"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter_map(|(k, v)| v.as_str().map(|v| json!({"name":k,"value":v}))),
            );
            servers.push(json!({"name":name,"command":command,"args":c["args"].as_array().cloned().unwrap_or_default(),"env":env}));
        } else if let Some(url) = c["url"].as_str().or(c["serverUrl"].as_str()) {
            if c["type"] == "sse" {
                continue;
            }
            let headers = c["headers"]
                .as_object()
                .into_iter()
                .flatten()
                .filter_map(|(k, v)| v.as_str().map(|v| json!({"name":k,"value":v})))
                .collect::<Vec<_>>();
            servers.push(json!({"type":"http","name":name,"url":url,"headers":headers}));
        }
    }
    Ok(servers)
}
fn active_session(turn: bool, expected: Option<&str>, params: &Value) -> bool {
    turn && expected.is_some() && params["sessionId"].as_str() == expected
}
struct Client {
    input: tokio::process::ChildStdin,
    output: BufReader<tokio::process::ChildStdout>,
    next: u64,
    /// Tool calls of the turn not yet shown: id and latest title (`tool_update`).
    tools: Vec<(String, String)>,
}

/// One `tool` activity per OpenCode tool call. ACP sends the call, then updates that repeat
/// or refine its title (`shell`, then `git status --short`): every titled event used to add
/// another activity, so the transcript listed each call two or three times. The activity now
/// carries the latest title and is emitted when the call ends (`flush_tools` shows the rest).
fn tool_update(pending: &mut Vec<(String, String)>, u: &Value, emit: &mut impl FnMut(Activity)) {
    // ACP always sends a toolCallId; keep the title of a malformed event under a shared key
    // rather than losing it, as the parser did before the dedupe.
    let id = u["toolCallId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .unwrap_or("tool");
    let done = ["completed", "failed"].iter().any(|s| u["status"] == *s);
    emit(Activity {
        kind: if done { "tool-end" } else { "tool-start" }.into(),
        text: json!({"id":id}).to_string(),
    });
    let slot = match pending.iter().position(|(known, _)| known == id) {
        Some(i) => i,
        None => {
            pending.push((id.to_owned(), String::new()));
            pending.len() - 1
        }
    };
    if let Some(title) = u["title"].as_str().filter(|t| !t.is_empty()) {
        pending[slot].1 = title.to_owned();
    }
    if done {
        let (_, title) = pending.remove(slot);
        if !title.is_empty() {
            emit(Activity {
                kind: "tool".into(),
                text: title,
            });
        }
    }
}

/// The calls a turn left without an end event still appear once, in the order they started.
fn flush_tools(pending: &mut Vec<(String, String)>, emit: &mut impl FnMut(Activity)) {
    for (_, title) in pending.drain(..) {
        if !title.is_empty() {
            emit(Activity {
                kind: "tool".into(),
                text: title,
            });
        }
    }
}

/// Cancellation and stream errors drop the pending RPC before its response; any titled calls
/// still in flight must reach the transcript exactly once.
fn settle_tools<T>(
    pending: &mut Vec<(String, String)>,
    result: &Result<T, String>,
    emit: &mut impl FnMut(Activity),
) {
    if result.is_err() {
        flush_tools(pending, emit);
    }
}
impl Client {
    async fn send(&mut self, v: Value) -> Result<(), String> {
        self.input
            .write_all(format!("{}\n", v).as_bytes())
            .await
            .map_err(|_| "OpenCode ACP disconnected".to_owned())
    }
    async fn rpc(
        &mut self,
        method: &str,
        params: Value,
        access: AccessMode,
        emit: &mut impl FnMut(Activity),
        turn: bool,
        text: &mut String,
    ) -> Result<Value, String> {
        self.next += 1;
        let id = self.next;
        let session_id = params["sessionId"].as_str().map(str::to_owned);
        self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            let mut line = vec![];
            let read = async {
                (&mut self.output)
                    .take(8_000_001)
                    .read_until(b'\n', &mut line)
                    .await
            };
            let n = if turn {
                read.await
            } else {
                tokio::time::timeout_at(deadline, read)
                    .await
                    .map_err(|_| "OpenCode ACP setup timed out; no prompt sent")?
            }
            .map_err(|_| "OpenCode ACP stream interrupted")?;
            if n == 0 || n > 8_000_000 || line.last() != Some(&b'\n') {
                return Err("OpenCode ACP stream is incomplete or oversized".into());
            }
            let v: Value =
                serde_json::from_slice(&line).map_err(|_| "Invalid OpenCode ACP frame")?;
            if v["method"] == "session/request_permission" {
                if !active_session(turn, session_id.as_deref(), &v["params"]) {
                    self.send(json!({"jsonrpc":"2.0","id":v["id"],"result":{"outcome":{"outcome":"cancelled"}}})).await?;
                    continue;
                }
                let tc = &v["params"]["toolCall"];
                let kind = tc["kind"].as_str().unwrap_or("other");
                let allowed = match access {
                    AccessMode::Autopilot => true,
                    AccessMode::Ask => {
                        crate::api_tools::permission(
                            "OpenCode action",
                            &format!(
                                "{}\n{}",
                                tc["title"].as_str().unwrap_or("Native tool"),
                                tc["rawInput"]
                            ),
                            emit,
                        )
                        .await?
                    }
                    _ => ["read", "search", "fetch"].contains(&kind),
                };
                let choice = v["params"]["options"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|o| o["kind"] == "allow_once")
                    .and_then(|o| o["optionId"].as_str());
                let outcome = if allowed {
                    choice
                        .map(|s| json!({"outcome":"selected","optionId":s}))
                        .unwrap_or(json!({"outcome":"cancelled"}))
                } else {
                    json!({"outcome":"cancelled"})
                };
                self.send(json!({"jsonrpc":"2.0","id":v["id"],"result":{"outcome":outcome}}))
                    .await?;
                continue;
            }
            if v["method"].is_string() && v.get("id").is_some() {
                self.send(json!({"jsonrpc":"2.0","id":v["id"],"error":{"code":-32601,"message":"Unsupported client action; no permission granted"}})).await?;
                continue;
            }
            if v["id"] == id && v.get("method").is_none() {
                flush_tools(&mut self.tools, emit);
                if v.get("error").is_some() {
                    let raw = v["error"].to_string();
                    if crate::limits::is_rate_limit(&raw) {
                        let current = now();
                        let timing = crate::limits::stated_reset(&raw, current)
                            .map(|at| {
                                format!(
                                    " Try again in {} seconds.",
                                    (at - current).max(1000) / 1000
                                )
                            })
                            .unwrap_or_default();
                        return Err(format!(
                            "{}OpenCode quota exhausted.{timing}",
                            crate::limits::RATE_LIMIT
                        ));
                    }
                    if raw.to_lowercase().contains("not found") {
                        return Err("OpenCode session not found".into());
                    }
                    return Err(format!(
                        "OpenCode ACP {} failed; verify native session, model and permissions",
                        method
                    ));
                }
                return Ok(v["result"].clone());
            }
            if v["method"] == "session/update"
                && active_session(turn, session_id.as_deref(), &v["params"])
            {
                let u = &v["params"]["update"];
                match u["sessionUpdate"].as_str().unwrap_or("") {
                    "agent_message_chunk" => {
                        if let Some(t) = u["content"]["text"].as_str() {
                            // Deltas, not a full-text replace per chunk: the daemon already
                            // appends them, and cloning the whole answer each time is quadratic.
                            append_chunk(text, t, emit);
                        }
                    }
                    "agent_thought_chunk" => {
                        if let Some(t) = u["content"]["text"].as_str() {
                            emit(Activity {
                                kind: "thinking".into(),
                                text: t.into(),
                            })
                        }
                    }
                    "tool_call" | "tool_call_update" => {
                        if u["sessionUpdate"] == "tool_call" {
                            providers::move_progress(text, emit);
                        }
                        tool_update(&mut self.tools, u, emit);
                    }
                    "available_commands_update"
                    | "config_option_update"
                    | "current_mode_update" => {}
                    "usage_update" => {
                        if let Some(used) = u["used"].as_u64() {
                            emit(Activity {
                                kind: "usage".into(),
                                text: used.to_string(),
                            });
                        }
                        if let Some(size) = u["size"].as_u64().filter(|size| *size > 0) {
                            emit(Activity {
                                kind: "window".into(),
                                text: size.to_string(),
                            });
                        }
                    }
                    _ => emit(Activity {
                        kind: "provider-event".into(),
                        text: u["sessionUpdate"]
                            .as_str()
                            .unwrap_or("OpenCode event")
                            .into(),
                    }),
                }
            }
        }
    }
}
fn append_chunk(text: &mut String, chunk: &str, emit: &mut impl FnMut(Activity)) {
    text.push_str(chunk);
    emit(Activity {
        kind: "delta".into(),
        text: chunk.into(),
    });
}

#[allow(clippy::too_many_arguments)]
async fn drive(
    client: &mut Client,
    mut cancel: watch::Receiver<bool>,
    emit: &mut impl FnMut(Activity),
    access: AccessMode,
    id: &str,
    workspace: &str,
    servers: Vec<Value>,
    model: Option<&str>,
    effort: &str,
    prompt: &str,
) -> Result<String, String> {
    let run = async {
        let mut ignored = String::new();
        let init = client
            .rpc(
                "initialize",
                json!({"protocolVersion":1,"clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false},"clientInfo":{"name":"Lumen","version":env!("CARGO_PKG_VERSION")}}),
                access,
                emit,
                false,
                &mut ignored,
            )
            .await?;
        if init["protocolVersion"] != 1 || init["agentCapabilities"]["loadSession"] != true {
            return Err("OpenCode ACP native session loading is unavailable".into());
        }
        client
            .rpc(
                "session/load",
                json!({"sessionId":id,"cwd":workspace,"mcpServers":servers}),
                access,
                emit,
                false,
                &mut ignored,
            )
            .await?;
        for (option, value) in [("model", model.unwrap_or("")), ("effort", effort)] {
            if value.is_empty() {
                continue;
            }
            let selected = client
                .rpc(
                    "session/set_config_option",
                    json!({"sessionId":id,"configId":option,"value":value}),
                    access,
                    emit,
                    false,
                    &mut ignored,
                )
                .await?;
            if !selected["configOptions"].as_array().is_some_and(|options| {
                options
                    .iter()
                    .any(|o| o["id"] == option && o["currentValue"] == value)
            }) {
                return Err(format!(
                    "OpenCode did not confirm the requested {option}; no prompt sent"
                ));
            }
        }
        emit(Activity {
            kind: "session".into(),
            text: id.to_owned(),
        });
        let mut text = String::new();
        let end = client
            .rpc(
                "session/prompt",
                json!({"sessionId":id,"prompt":crate::providers::wire_prompt(&Provider::Opencode, prompt)}),
                access,
                emit,
                true,
                &mut text,
            )
            .await?;
        if end["stopReason"] == "cancelled" {
            return Err("Cancelled".into());
        }
        if end["stopReason"] != "end_turn" {
            return Err("OpenCode turn stopped before completion; partial work retained".into());
        }
        if text.trim().is_empty() {
            return Err("OpenCode returned no assistant text".into());
        }
        Ok(text)
    };
    let result = tokio::select! {biased;_=cancel.changed()=>Err("Cancelled".into()),r=run=>r};
    settle_tools(&mut client.tools, &result, emit);
    if result.as_ref().is_err_and(|e| e == "Cancelled") {
        let _ = tokio::time::timeout(
            std::time::Duration::from_secs(1),
            client
                .send(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":id}})),
        )
        .await;
    }
    result
}

pub async fn execute(
    input: Invocation<'_>,
    cancel: watch::Receiver<bool>,
    mut emit: impl FnMut(Activity),
) -> Result<String, String> {
    let workspace = dunce::canonicalize(input.workspace).map_err(|_| "Project unavailable")?;
    let servers = servers(&input)?;
    let policy = rules(input.access, &servers);
    let id = if let Some(id) = input.resume {
        if !valid_session(id) {
            return Err("Invalid OpenCode native session".into());
        }
        let path = format!("/api/session/{id}");
        let old = metadata(&input, "GET", &path, None, cancel.clone()).await?;
        if old["location"]["directory"]
            .as_str()
            .and_then(|p| dunce::canonicalize(p).ok())
            .as_ref()
            != Some(&workspace)
        {
            return Err("OpenCode native session belongs to another workspace".into());
        }
        metadata(
            &input,
            "PATCH",
            &path,
            Some(json!({"permissions":policy})),
            cancel.clone(),
        )
        .await?;
        id.to_owned()
    } else {
        let s=metadata(&input,"POST","/api/session",Some(json!({"title":"Lumen session","location":{"directory":workspace},"permissions":policy})),cancel.clone()).await?;
        s["id"]
            .as_str()
            .filter(|s| valid_session(s))
            .ok_or("OpenCode returned no native session ID")?
            .to_owned()
    };
    let check = metadata(
        &input,
        "GET",
        &format!("/api/session/{id}"),
        None,
        cancel.clone(),
    )
    .await?;
    if check["permissions"] != policy {
        return Err(
            "OpenCode did not retain the requested session permissions; no prompt was sent".into(),
        );
    }
    let mut command = providers::command(&Provider::Opencode)?;
    providers::isolate(&mut command, &Provider::Opencode, input.config);
    command
        .current_dir(&workspace)
        .arg("acp")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut child =
        crate::proc::ServiceChild::spawn(command).map_err(|_| "Cannot start OpenCode ACP")?;
    let mut client = Client {
        input: child.stdin.take().ok_or("Missing ACP input")?,
        output: BufReader::new(child.stdout.take().ok_or("Missing ACP output")?),
        next: 0,
        tools: Vec::new(),
    };
    let result = drive(
        &mut client,
        cancel,
        &mut emit,
        input.access,
        &id,
        &workspace.to_string_lossy(),
        servers,
        input.model,
        input.effort,
        input.prompt,
    )
    .await;
    drop(client);
    child.finish(result.is_ok()).await?;
    result
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chunks_are_deltas_and_the_answer_is_linear() {
        let mut text = String::new();
        let mut seen = vec![];
        for i in 0..200 {
            append_chunk(&mut text, &format!("chunk {i}; "), &mut |a| seen.push(a));
        }
        assert_eq!(seen.len(), 200);
        assert!(seen.iter().all(|a| a.kind == "delta"));
        assert_eq!(seen.iter().map(|a| a.text.len()).sum::<usize>(), text.len());
        assert!(text.ends_with("chunk 199; "));
    }

    #[test]
    fn each_tool_call_is_one_activity_with_its_latest_title() {
        // The ACP sequence OpenCode 2.5 sends (15/12/2026): a call, then updates that repeat or
        // refine the title. It used to give "edit, edit" and "shell, git status, git status".
        let events = [
            json!({"sessionUpdate":"tool_call","toolCallId":"a","title":"edit","status":"pending"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"a","title":"edit","status":"completed"}),
            json!({"sessionUpdate":"tool_call","toolCallId":"b","title":"shell","status":"pending"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"b","title":"git status --short","status":"in_progress"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"b","title":"git status --short","status":"completed"}),
            json!({"sessionUpdate":"tool_call","toolCallId":"c","title":"read","status":"pending"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"c","status":"failed"}),
            // Cancelled turn: no end event.
            json!({"sessionUpdate":"tool_call","toolCallId":"d","title":"grep","status":"pending"}),
        ];
        let mut pending = vec![];
        let mut seen = vec![];
        for e in &events {
            tool_update(&mut pending, e, &mut |a| seen.push(a));
        }
        flush_tools(&mut pending, &mut |a| seen.push(a));
        let tools: Vec<_> = seen
            .iter()
            .filter(|a| a.kind == "tool")
            .map(|a| a.text.as_str())
            .collect();
        assert_eq!(tools, ["edit", "git status --short", "read", "grep"]);
        assert_eq!(seen.iter().filter(|a| a.kind == "tool-end").count(), 3);
        assert_eq!(seen.iter().filter(|a| a.kind == "tool-start").count(), 5);
        assert!(pending.is_empty());
    }

    #[test]
    fn interleaved_tool_updates_keep_each_call_title() {
        let events = [
            json!({"sessionUpdate":"tool_call","toolCallId":"a","title":"read","status":"pending"}),
            json!({"sessionUpdate":"tool_call","toolCallId":"b","title":"grep","status":"pending"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"b","title":"grep auth","status":"in_progress"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"b","title":"grep auth","status":"completed"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"a","title":"read main.rs","status":"completed"}),
        ];
        let mut pending = vec![];
        let mut seen = vec![];
        for e in &events {
            tool_update(&mut pending, e, &mut |a| seen.push(a));
        }
        let tools: Vec<_> = seen
            .iter()
            .filter(|a| a.kind == "tool")
            .map(|a| a.text.as_str())
            .collect();
        assert_eq!(tools, ["grep auth", "read main.rs"]);
        assert!(pending.is_empty());
    }

    #[test]
    fn tool_events_without_an_id_keep_one_title() {
        let mut pending = vec![];
        let mut seen = vec![];
        for update in [
            json!({"sessionUpdate":"tool_call","title":"unnamed","status":"pending"}),
            json!({"sessionUpdate":"tool_call_update","toolCallId":"","title":"renamed","status":"completed"}),
        ] {
            tool_update(&mut pending, &update, &mut |a| seen.push(a));
        }
        let tools: Vec<_> = seen
            .iter()
            .filter(|a| a.kind == "tool")
            .map(|a| a.text.as_str())
            .collect();
        assert_eq!(tools, ["renamed"]);
        assert!(pending.is_empty());
    }

    fn fake_acp(script: &str) -> (tokio::process::Child, Client) {
        let mut command = crate::proc::command("node");
        command
            .args(["-e", script])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let mut child = command.spawn().unwrap();
        let client = Client {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
            next: 0,
            tools: Vec::new(),
        };
        (child, client)
    }

    fn fake_preamble(cancel_log: Option<&std::path::Path>) -> String {
        let mut script = String::from(
            r#"const rl=require('readline').createInterface({input:process.stdin});
rl.on('line',(line)=>{const m=JSON.parse(line);
if(m.method==='initialize'){console.log(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{protocolVersion:1,agentCapabilities:{loadSession:true}}}));return;}
if(m.method==='session/load'){console.log(JSON.stringify({jsonrpc:'2.0',id:m.id,result:{}}));return;}
"#,
        );
        if let Some(path) = cancel_log {
            let path = serde_json::to_string(&path.to_string_lossy().to_string()).unwrap();
            script.push_str(&format!(
                "if(m.method==='session/cancel'){{require('fs').appendFileSync({path},JSON.stringify(m.params)+'\\n');return;}}\n"
            ));
        }
        script.push_str(
            r#"if(m.method==='session/prompt'){console.log(JSON.stringify({jsonrpc:'2.0',method:'session/update',params:{sessionId:'ses_test',update:{sessionUpdate:'tool_call',toolCallId:'t1',title:'search files',status:'pending'}}}));
"#,
        );
        script
    }

    fn cancel_marker(name: &str) -> std::path::PathBuf {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!(
            "lumen-acp-{name}-{}-{unique}.log",
            std::process::id()
        ))
    }

    async fn read_cancel_log(path: &std::path::Path) -> String {
        for _ in 0..40 {
            if let Ok(text) = std::fs::read_to_string(path) {
                if !text.is_empty() {
                    return text;
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        String::new()
    }

    #[tokio::test]
    async fn drive_flushes_a_pending_tool_on_cancellation() {
        let marker = cancel_marker("cancel");
        let preamble = fake_preamble(Some(&marker));
        let script = format!("{preamble}setInterval(()=>{{}},1000);return;}}else if(m.id){{console.log(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{}}}}));}}}});");
        let (mut child, mut client) = fake_acp(&script);
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let sink = seen.clone();
        let started = std::sync::Arc::new(tokio::sync::Notify::new());
        let started_emit = started.clone();
        let mut emit = |a: Activity| {
            if a.kind == "tool-start" {
                started_emit.notify_one();
            }
            sink.lock().unwrap().push(a);
        };
        let (tx, rx) = watch::channel(false);
        let cancel = tokio::spawn(async move {
            let _ =
                tokio::time::timeout(std::time::Duration::from_secs(5), started.notified()).await;
            let _ = tx.send(true);
        });
        let result = drive(
            &mut client,
            rx,
            &mut emit,
            AccessMode::Autopilot,
            "ses_test",
            "work",
            vec![],
            None,
            "",
            "hi",
        )
        .await;
        cancel.await.unwrap();
        assert_eq!(result.unwrap_err(), "Cancelled");
        {
            let seen = seen.lock().unwrap();
            let tools: Vec<_> = seen.iter().filter(|a| a.kind == "tool").collect();
            assert_eq!(tools.len(), 1);
            assert_eq!(tools[0].text, "search files");
        }
        assert!(client.tools.is_empty());
        let log = read_cancel_log(&marker).await;
        assert_eq!(log.trim(), r#"{"sessionId":"ses_test"}"#);
        let _ = std::fs::remove_file(&marker);
        drop(client);
        let _ = child.kill().await;
    }

    #[tokio::test]
    async fn drive_flushes_a_pending_tool_on_stream_error() {
        let marker = cancel_marker("stream-error");
        let preamble = fake_preamble(Some(&marker));
        let script = format!("{preamble}process.stdout.write('',()=>process.exit(0));return;}}else if(m.id){{console.log(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{}}}}));}}}});");
        let (mut child, mut client) = fake_acp(&script);
        let mut seen = Vec::new();
        let mut emit = |a: Activity| seen.push(a);
        let (_tx, rx) = watch::channel(false);
        let result = drive(
            &mut client,
            rx,
            &mut emit,
            AccessMode::Autopilot,
            "ses_test",
            "work",
            vec![],
            None,
            "",
            "hi",
        )
        .await;
        assert_eq!(
            result.unwrap_err(),
            "OpenCode ACP stream is incomplete or oversized"
        );
        let tools: Vec<_> = seen.iter().filter(|a| a.kind == "tool").collect();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].text, "search files");
        assert!(client.tools.is_empty());
        assert!(
            !marker.exists(),
            "a stream error must not send session/cancel"
        );
        drop(client);
        let _ = child.kill().await;
    }

    #[tokio::test]
    async fn drive_flushes_a_pending_tool_on_json_rpc_error() {
        let marker = cancel_marker("rpc-error");
        let preamble = fake_preamble(Some(&marker));
        let script = format!("{preamble}console.log(JSON.stringify({{jsonrpc:'2.0',id:m.id,error:{{code:-32000,message:'boom'}}}}));return;}}else if(m.id){{console.log(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{}}}}));}}}});");
        let (mut child, mut client) = fake_acp(&script);
        let mut seen = Vec::new();
        let mut emit = |a: Activity| seen.push(a);
        let (_tx, rx) = watch::channel(false);
        let result = drive(
            &mut client,
            rx,
            &mut emit,
            AccessMode::Autopilot,
            "ses_test",
            "work",
            vec![],
            None,
            "",
            "hi",
        )
        .await;
        assert_eq!(
            result.unwrap_err(),
            "OpenCode ACP session/prompt failed; verify native session, model and permissions"
        );
        let tools: Vec<_> = seen.iter().filter(|a| a.kind == "tool").collect();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].text, "search files");
        assert!(client.tools.is_empty());
        assert!(
            !marker.exists(),
            "a JSON-RPC error must not send session/cancel"
        );
        drop(client);
        let _ = child.kill().await;
    }

    #[tokio::test]
    async fn drive_shows_each_successful_tool_once() {
        let marker = cancel_marker("success");
        let preamble = fake_preamble(Some(&marker));
        let script = format!(
            "{preamble}console.log(JSON.stringify({{jsonrpc:'2.0',method:'session/update',params:{{sessionId:'ses_test',update:{{sessionUpdate:'tool_call_update',toolCallId:'t1',title:'git status --short',status:'completed'}}}}}}));\
console.log(JSON.stringify({{jsonrpc:'2.0',method:'session/update',params:{{sessionId:'ses_test',update:{{sessionUpdate:'agent_message_chunk',content:{{type:'text',text:'done'}}}}}}}}));\
console.log(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{stopReason:'end_turn'}}}}));return;}}else if(m.id){{console.log(JSON.stringify({{jsonrpc:'2.0',id:m.id,result:{{}}}}));}}}});"
        );
        let (mut child, mut client) = fake_acp(&script);
        let mut seen = Vec::new();
        let mut emit = |a: Activity| seen.push(a);
        let (_tx, rx) = watch::channel(false);
        let result = drive(
            &mut client,
            rx,
            &mut emit,
            AccessMode::Autopilot,
            "ses_test",
            "work",
            vec![],
            None,
            "",
            "hi",
        )
        .await;
        assert_eq!(result.unwrap(), "done");
        let tools: Vec<_> = seen.iter().filter(|a| a.kind == "tool").collect();
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].text, "git status --short");
        assert!(client.tools.is_empty());
        assert!(!marker.exists());
        drop(client);
        let _ = child.kill().await;
    }

    #[test]
    fn restricted_rules_deny_unknown_actions_and_subagents() {
        for m in [AccessMode::ReadOnly, AccessMode::FileEdits] {
            let r = rules(m, &[]);
            assert_eq!(r[0]["effect"], "deny");
            assert!(r
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v["action"] == "external_directory" && v["effect"] == "deny"));
            assert_eq!(
                r.as_array().unwrap().iter().any(|v| v["action"] == "edit"),
                m == AccessMode::FileEdits
            )
        }
        assert_eq!(rules(AccessMode::Ask, &[])[0]["effect"], "ask");
    }
    #[test]
    fn only_active_owned_session_can_emit_or_request_permission() {
        assert!(active_session(
            true,
            Some("ses_owned"),
            &json!({"sessionId":"ses_owned"})
        ));
        assert!(!active_session(
            false,
            Some("ses_owned"),
            &json!({"sessionId":"ses_owned"})
        ));
        assert!(!active_session(
            true,
            Some("ses_owned"),
            &json!({"sessionId":"ses_other"})
        ));
        assert!(!active_session(true, Some("ses_owned"), &json!({})));
        assert!(!active_session(true, None, &json!({})));
    }
}
