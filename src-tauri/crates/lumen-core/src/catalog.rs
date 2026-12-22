//! Model/effort discovery through official local CLI metadata protocols; never starts a turn.
use crate::{models::*, providers};
use serde_json::{json, Value};
use std::path::Path;
use tokio::io::{AsyncReadExt, AsyncWriteExt, BufReader};

pub fn parse_models(provider: &Provider, rows: &Value) -> Vec<ModelInfo> {
    let mut models: Vec<ModelInfo> = rows
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| {
            if v["hidden"] == true {
                return None;
            }
            let id = if *provider == Provider::Gpt || matches!(provider, Provider::Antigravity) {
                v["model"].as_str().or_else(|| v["id"].as_str())
            } else {
                v["value"].as_str()
            }?;
            if *provider == Provider::Antigravity && !id.to_lowercase().starts_with("gemini-") {
                return None;
            }
            let efforts = if *provider == Provider::Gpt {
                v["supportedReasoningEfforts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e["reasoningEffort"].as_str().map(str::to_owned))
                    .collect()
            } else {
                v["supportedEffortLevels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str().map(str::to_owned))
                    .collect()
            };
            let resolved_id = v["resolvedModel"]
                .as_str()
                .map(str::trim)
                .filter(|resolved| !resolved.is_empty() && *resolved != id);
            let name = if *provider == Provider::Claude && id == "default" {
                resolved_id.unwrap_or("Claude Code account default")
            } else {
                v["displayName"].as_str().unwrap_or(id)
            };
            Some(ModelInfo {
                id: id.into(),
                resolved_id: resolved_id.map(str::to_owned),
                name: name.into(),
                description: v["description"].as_str().unwrap_or("").into(),
                efforts,
                default_effort: v["defaultReasoningEffort"].as_str().unwrap_or("").into(),
                is_default: v["isDefault"].as_bool().unwrap_or(id == "default"),
            })
        })
        .collect();
    if *provider == Provider::Claude {
        // Isolated profiles can report just "Opus" even when initialize resolves a version.
        // Keep aliases for saved routes, and prefer an explicit row's own effort metadata.
        for i in 0..models.len() {
            let m = &mut models[i];
            let id = m.resolved_model().to_owned();
            let Some((family, version)) =
                id.strip_prefix("claude-").and_then(|s| s.split_once('-'))
            else {
                continue;
            };
            if !version.starts_with(|c: char| c.is_ascii_digit()) {
                continue;
            }
            if m.name.eq_ignore_ascii_case(family)
                && version.split('-').all(|part| part.parse::<u16>().is_ok())
            {
                m.name = format!("{} {}", m.name, version.replace('-', "."));
            } else if !m.name.contains(|c: char| c.is_ascii_digit()) {
                m.name = format!("{} ({id})", m.name);
            }
            if m.id == family && !models.iter().any(|other| other.id == id) {
                let mut exact = models[i].clone();
                exact.id = id;
                exact.resolved_id = None;
                exact.is_default = false;
                models.push(exact);
            }
        }
    }
    models
}

/// Bounded, owned CLI metadata discovery; no model turn or credential reading.
pub(crate) async fn headless_models_output(
    provider: &Provider,
    args: &[&str],
) -> Result<String, String> {
    let mut c = providers::command(provider)?;
    providers::isolate(&mut c, provider, Path::new(""));
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    cli_output(c, None).await
}
pub(crate) async fn cli_output(
    c: tokio::process::Command,
    mut cancel: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<String, String> {
    let mut child = crate::proc::ServiceChild::spawn(c)
        .map_err(|_| "Cannot start official CLI metadata request")?;
    let mut bytes = vec![];
    let mut stdout = child
        .stdout
        .take()
        .ok_or("Missing CLI metadata output")?
        .take(2_000_001);
    let stopped = async {
        if let Some(rx) = &mut cancel {
            if !*rx.borrow() {
                let _ = rx.changed().await;
            }
        } else {
            std::future::pending::<()>().await
        }
    };
    let result = tokio::select! {biased;_=stopped=>Err("Cancelled".into()),r=tokio::time::timeout(std::time::Duration::from_secs(30),stdout.read_to_end(&mut bytes))=>{
        if matches!(r,Ok(Ok(_)))&&bytes.len()<=2_000_000&&matches!(tokio::time::timeout(std::time::Duration::from_secs(2),child.wait()).await,Ok(Ok(s)) if s.success()){Ok(String::from_utf8_lossy(&bytes).into_owned())}else{Err("Official CLI metadata request failed or exceeded its limit".into())}
    }};
    child.finish(result.is_ok()).await?;
    result
}

pub async fn discover(
    account: &Account,
    dir: &Path,
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<Vec<ModelInfo>, String> {
    discover_observed(account, dir, cancel, |_| {}).await
}

pub(crate) async fn discover_observed(
    account: &Account,
    dir: &Path,
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
    mut observe: impl FnMut(&'static str),
) -> Result<Vec<ModelInfo>, String> {
    observe("catalog-start");
    if account.provider.is_api() {
        return crate::api::models(account, dir).await;
    }
    if account.provider == Provider::Cursor {
        return crate::cursor::models().await;
    }
    if account.provider == Provider::Droid {
        return Ok(crate::droid::models());
    }
    if account.provider == Provider::Opencode {
        return crate::opencode::models(None, None).await;
    }
    if matches!(account.provider, Provider::Antigravity) {
        let mut c = providers::command(&account.provider)?;
        providers::isolate(&mut c, &account.provider, dir);
        c.env("NO_BROWSER", "true");
        // A timed-out listing must not leave the CLI running.
        c.kill_on_drop(true);
        let args: &[&str] = &["models"];
        let output =
            tokio::time::timeout(std::time::Duration::from_secs(30), c.args(args).output())
                .await
                .map_err(|_| "Google model list timed out".to_string())?
                .map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "{} could not list models. Complete official CLI login and try again.",
                account.provider.binary()
            ));
        }
        let text = String::from_utf8_lossy(&output.stdout);
        let parsed: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let rows = if parsed.is_array() {
            parsed.as_array().cloned().unwrap_or_default()
        } else if parsed["models"].is_array() {
            parsed["models"].as_array().cloned().unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut models = parse_models(&account.provider, &Value::Array(rows));
        if models.is_empty() {
            // agy prints "id<TAB>display name" rows after a progress line.
            let tabbed = text.lines().any(|l| l.contains('\t'));
            models = text
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty() && !line.starts_with('#'))
                .filter(|line| !tabbed || line.contains('\t'))
                .map(|line| ModelInfo {
                    resolved_id: None,
                    id: line
                        .split_whitespace()
                        .next()
                        .unwrap_or(line)
                        .trim_matches('*')
                        .to_string(),
                    name: line.split('\t').nth(1).unwrap_or(line).trim().to_string(),
                    description: String::new(),
                    efforts: vec![],
                    default_effort: String::new(),
                    is_default: false,
                })
                .collect();
        }
        models.retain(|m| m.id.to_lowercase().starts_with("gemini-"));
        models.retain(|m| m.id.to_lowercase().starts_with("gemini-"));
        if models.is_empty() {
            return Err(
                "Google CLI returned no selectable models. Update the CLI or complete sign-in."
                    .into(),
            );
        }
        models[0].is_default = true;
        return Ok(models);
    }
    let mut c = providers::command(&account.provider)?;
    providers::isolate(&mut c, &account.provider, dir);
    c.current_dir(dir)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    if account.provider == Provider::Gpt {
        c.args(["app-server", "--listen", "stdio://"]);
    } else {
        c.args([
            "--print",
            "--verbose",
            "--input-format",
            "stream-json",
            "--output-format",
            "stream-json",
            "--strict-mcp-config",
            "--tools",
            "",
            "--setting-sources",
            "",
        ]);
    }
    native_query(c, &account.provider, cancel, observe).await
}

pub(crate) async fn native_query(
    c: tokio::process::Command,
    provider: &Provider,
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
    mut observe: impl FnMut(&'static str),
) -> Result<Vec<ModelInfo>, String> {
    if cancel.as_ref().is_some_and(|rx| *rx.borrow()) {
        return Err("Cancelled".into());
    }
    #[cfg(not(windows))]
    let mut c = c;
    observe("spawn-start");
    #[cfg(not(windows))]
    let mut child = c
        .spawn()
        .map_err(|e| format!("Cannot load the official model catalog: {e}"))?;
    #[cfg(windows)]
    let mut child = crate::metadata_windows::MetadataChild::spawn(c)
        .map_err(|e| format!("Cannot supervise the official model catalog: {e}"))?;
    observe("process-started");
    let mut stdin = child
        .stdin
        .take()
        .ok_or("Model catalog stdin unavailable")?;
    let mut stdout = BufReader::new(
        child
            .stdout
            .take()
            .ok_or("Model catalog stdout unavailable")?,
    );
    let stderr = child
        .stderr
        .take()
        .ok_or("Model catalog stderr unavailable")?;
    let diagnostics = tokio::spawn(async move {
        let mut reader = BufReader::new(stderr);
        loop {
            match crate::proc::line(&mut reader, 64 * 1024).await {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(e) if e.kind() == std::io::ErrorKind::InvalidData => continue,
                Err(_) => break,
            }
        }
    });
    let query = async {
        let init = if *provider == Provider::Gpt {
            json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"lumen","title":"Lumen","version":env!("CARGO_PKG_VERSION")}}})
        } else {
            json!({"type":"control_request","request_id":"lumen-models","request":{"subtype":"initialize"}})
        };
        stdin
            .write_all(format!("{init}\n").as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        observe("initialize-written");
        let mut models = vec![];
        let mut page_id = 2_i64;
        loop {
            let line=crate::proc::line(&mut stdout, 16*1024*1024).await.map_err(|e|e.to_string())?.ok_or("The CLI closed its model catalog. Update the official CLI and check the account login.")?;
            let Ok(v) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if *provider == Provider::Claude {
                if v["type"] == "control_response" && v["response"]["request_id"] == "lumen-models"
                {
                    observe("initialize-acknowledged");
                    if v["response"]["subtype"] == "error" {
                        return Err(
                            "Claude rejected model discovery. Check CLI version and login.".into(),
                        );
                    }
                    return Ok(parse_models(provider, &v["response"]["response"]["models"]));
                }
            } else if v["id"] == 1 {
                observe("initialize-acknowledged");
                if v.get("error").is_some() {
                    return Err(
                        "Codex rejected model catalog initialization. Update the CLI.".into(),
                    );
                }
                stdin.write_all(format!("{}\n{}\n",json!({"method":"initialized"}),json!({"id":page_id,"method":"model/list","params":{"limit":100,"includeHidden":false}})).as_bytes()).await.map_err(|e|e.to_string())?;
            } else if v["id"] == page_id {
                if v.get("error").is_some() {
                    return Err(
                        "Codex could not list models. Check CLI version and official login.".into(),
                    );
                }
                models.extend(parse_models(provider, &v["result"]["data"]));
                if let Some(cursor) = v["result"]["nextCursor"].as_str() {
                    page_id += 1;
                    if page_id > 102 {
                        return Err("The CLI returned too many model catalog pages".into());
                    }
                    let request = json!({"id":page_id,"method":"model/list","params":{"limit":100,"cursor":cursor,"includeHidden":false}});
                    stdin
                        .write_all(format!("{request}\n").as_bytes())
                        .await
                        .map_err(|e| e.to_string())?;
                } else {
                    return Ok(models);
                }
            }
        }
    };
    #[cfg(windows)]
    let cleanup_cancel = cancel.clone();
    let interrupted = async move {
        if let Some(mut rx) = cancel {
            if *rx.borrow() {
                return;
            }
            let _ = rx.changed().await;
        } else {
            std::future::pending::<()>().await
        }
    };
    let result = tokio::select! {biased;_=interrupted=>Err("Cancelled".into()),result=tokio::time::timeout(std::time::Duration::from_secs(45),query)=>result.map_err(|_|"Official model catalog timed out. Check CLI installation and login.".to_string()).and_then(|r|r)};
    observe("query-ended");
    drop(stdin);
    #[cfg(windows)]
    let cleanup = child.finish(result.is_ok(), cleanup_cancel).await;
    #[cfg(not(windows))]
    providers::terminate(&mut child).await;
    diagnostics.abort();
    observe("cleanup-ended");
    #[cfg(windows)]
    {
        let cleanup = cleanup?;
        observe(if cleanup.graceful {
            "graceful-root-exit"
        } else {
            "forced-job-cleanup"
        });
        if cleanup.cancelled {
            return Err("Cancelled".into());
        }
    }
    let models = result?;
    if models.is_empty() {
        return Err("The official CLI returned no selectable models. Sign in or update the CLI, then refresh.".into());
    }
    Ok(models)
}

pub fn validate(models: &[ModelInfo], model: Option<&str>, effort: &str) -> Result<(), String> {
    let selected=model.filter(|m|!m.is_empty()).map(|id|models.iter().find(|m|m.id==id).ok_or("The selected model is no longer in this account's official catalog. Refresh models.")).transpose()?;
    if !effort.is_empty() {
        let selected = selected
            .or_else(|| models.iter().find(|m| m.is_default))
            .or_else(|| models.first())
            .ok_or("No model available")?;
        if !selected.efforts.iter().any(|e| e == effort) {
            return Err("This reasoning level is not supported by the selected model. Choose an official level or Provider default.".into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn antigravity_catalog_only_exposes_google_models() {
        let rows = serde_json::json!([{"id":"claude-opus"},{"id":"gpt-sol"},{"id":"gemini-3.8-flash-high"}]);
        let models = super::parse_models(&crate::models::Provider::Antigravity, &rows);
        assert_eq!(models.len(), 1);
        assert_eq!(models[0].id, "gemini-3.8-flash-high");
    }

    use super::*;
    #[test]
    fn claude_versions_are_selectable_without_guessing_account_access() {
        let models = parse_models(
            &Provider::Claude,
            &json!([
                {"value":"haiku","displayName":"Haiku","resolvedModel":"claude-haiku-5-5","supportedEffortLevels":["low"]},
                {"value":"opus","displayName":"Opus","resolvedModel":"claude-opus-5-6"},
                {"value":"claude-opus-5-5","displayName":"Opus 5.5"},
                {"value":"claude-opus-5-6","displayName":"Opus 5.6","supportedEffortLevels":["high"]},
                {"value":"sonnet","displayName":"Sonnet"}
            ]),
        );
        assert_eq!(models[0].name, "Haiku 5.5");
        assert_eq!(models.len(), 6);
        assert!(validate(&models, Some("claude-haiku-5-5"), "low").is_ok());
        assert!(validate(&models, Some("claude-haiku-5-5"), "high").is_err());
        assert!(validate(&models, Some("claude-opus-5-5"), "").is_ok());
        assert!(validate(&models, Some("claude-opus-5-6"), "high").is_ok());
        assert!(validate(&models, Some("claude-sonnet-5-6"), "").is_err());
    }
    #[test]
    fn official_efforts_are_preserved() {
        let m = parse_models(
            &Provider::Gpt,
            &json!([{"model":"gpt-fixture","displayName":"GPT fixture","supportedReasoningEfforts":[{"reasoningEffort":"low"},{"reasoningEffort":"ultra"}],"defaultReasoningEffort":"low","isDefault":true}]),
        );
        assert_eq!(m[0].efforts, vec!["low", "ultra"]);
        assert!(validate(&m, Some("gpt-fixture"), "high").is_err());
        assert!(validate(&m, Some("gpt-fixture"), "ultra").is_ok());
    }
    #[test]
    fn claude_does_not_invent_levels() {
        let m = parse_models(
            &Provider::Claude,
            &json!([{"value":"opus[1m]","displayName":"Opus","supportedEffortLevels":["medium","max"]},{"value":"legacy","displayName":"Legacy"}]),
        );
        assert_eq!(m[0].efforts, vec!["medium", "max"]);
        assert!(m[1].efforts.is_empty());
        assert!(validate(&m, Some("missing"), "").is_err());
    }
}
