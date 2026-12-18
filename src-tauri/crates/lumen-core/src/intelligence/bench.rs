//! A single synthetic aptitude probe. The caller durably reserves one invocation
//! before calling run. No retry, project input, executable answer or API fallback.
use crate::{
    models::{Account, Provider},
    ollama, ollama_agent,
};
use serde_json::{json, Value};
use std::{path::Path, process::Stdio, time::Duration};
use tokio::io::AsyncWriteExt;

const TIMEOUT: Duration = Duration::from_secs(60);
const ASK: &str = r#"Solve these independent exercises without tools. Return only one JSON object with the named keys. Use JSON numbers unless specified.
git: From a clean tree with commits A-B-C, reverting B succeeds. How many commits are now reachable from HEAD, including HEAD?
review: The guard 'if (i > n) return;' precedes a zero-based array read at i, with n=37 elements and unsigned i. Give the first out-of-bounds index that slips through.
refactor: A refactor must preserve f(x) = x < 0 ? -x : x % 4. Give an array of outputs for [-7,0,9,12].
edit: Implement stable deduplication keeping the LAST occurrence of each item. Give the resulting array for [4,1,3,1,4,2].
question: A capacity-2 LRU cache starts empty. For the reads A,B,A,C,B,A, how many misses occur?
research: From these controlled trials, compute the median runtime in ms for build X on Linux, excluding failed runs. Linux X: 11 ok, 31 fail, 7 ok, 19 ok, 9 ok. Mac X: 5 ok. Linux Y: 21 ok."#;

type Scores = Vec<(&'static str, bool)>;

fn score(reply: &str) -> Result<Scores, String> {
    let reply = reply.trim();
    let content = reply
        .strip_prefix("```json")
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(reply);
    let answer: Value = serde_json::from_str(content).map_err(|_| "Invalid benchmark reply")?;
    let expected = [
        ("git", json!(4)),
        ("review", json!(37)),
        ("refactor", json!([7, 0, 1, 0])),
        ("edit", json!([3, 1, 4, 2])),
        ("question", json!(5)),
        ("research", json!(10)),
    ];
    if !expected.iter().any(|(key, _)| answer.get(key).is_some()) {
        return Err("Missing benchmark answers".into());
    }
    Ok(expected
        .into_iter()
        .map(|(key, value)| (key, answer[key] == value))
        .collect())
}

pub(crate) fn supported(p: &Provider) -> bool {
    matches!(p, Provider::Claude | Provider::Gpt | Provider::Ollama)
}

pub(crate) async fn run(data: &Path, account: &Account, model: &str) -> Result<Scores, String> {
    if !supported(&account.provider)
        || !ollama::valid_model(model)
        || matches!(model, "auto" | "default")
    {
        return Err("Unsupported benchmark target".into());
    }
    let reply = if account.provider == Provider::Ollama {
        let address =
            std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
        tokio::time::timeout(TIMEOUT, local(&address, model))
            .await
            .map_err(|_| "Benchmark timed out")??
    } else {
        native(data, account, model).await?
    };
    score(&reply)
}

async fn local(address: &str, model: &str) -> Result<String, String> {
    let (http, base) = ollama::local_http_at(address)?;
    ollama_agent::local_model(model, &Value::Null)?;
    let show = ollama_agent::post(&http, &base, "api/show", &json!({"model":model}))
        .await?
        .json::<Value>()
        .await
        .map_err(|_| "Invalid Ollama model")?;
    ollama_agent::local_model(model, &show)?;
    let body = json!({"model":model,"prompt":ASK,"stream":false,"format":"json",
                     "options":{"temperature":0,"num_predict":1024}});
    let reply = ollama_agent::post(&http, &base, "api/generate", &body)
        .await?
        .json::<Value>()
        .await
        .map_err(|_| "Invalid Ollama reply")?;
    reply["response"]
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| "No Ollama answer".into())
}

// Require the isolation flags even on older CLIs. If unsupported, skip the
// measurement rather than retrying in an ordinary project session.
fn arguments(p: &Provider) -> &'static [&'static str] {
    match p {
        Provider::Claude => &[
            "--print",
            "--output-format",
            "text",
            "--safe-mode",
            "--strict-mcp-config",
            "--no-session-persistence",
            "--permission-mode",
            "dontAsk",
            "--tools",
            "",
            "--max-turns",
            "1",
        ],
        Provider::Gpt => &[
            "exec",
            "--ephemeral",
            "--ignore-user-config",
            "--ignore-rules",
            "--skip-git-repo-check",
            "--no-subagents",
            "--sandbox",
            "read-only",
            "--disable",
            "shell_tool",
            "--disable",
            "unified_exec",
            "--disable",
            "hooks",
            "--disable",
            "plugins",
            "--disable",
            "apps",
            "--disable",
            "memories",
            "--enable",
            "skip_host_skill_discovery",
            "-c",
            "forced_login_method=chatgpt",
            "-c",
            "web_search=disabled",
            "-c",
            "project_doc_max_bytes=0",
        ],
        _ => &[],
    }
}

async fn native(data: &Path, account: &Account, model: &str) -> Result<String, String> {
    let flight = crate::login_check::begin(&account.id).ok_or("Account busy")?;
    let p = &account.provider;
    let mut command = crate::providers::command(p)?;
    crate::providers::isolate(&mut command, p, &crate::config_dir_at(data, account));
    let dir = std::env::temp_dir().join(format!("lumen-probe-{}", crate::models::id()));
    std::fs::create_dir(&dir).map_err(|_| "Cannot isolate benchmark")?;
    let child = command
        .args(arguments(p))
        .args(["--model", model])
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn();
    let mut child = child.map_err(|_| {
        let _ = std::fs::remove_dir(&dir);
        "Cannot start benchmark"
    })?;
    let sent = match child.stdin.take() {
        Some(mut pipe) => {
            tokio::time::timeout(Duration::from_secs(5), pipe.write_all(ASK.as_bytes()))
                .await
                .is_ok_and(|r| r.is_ok())
        }
        None => false,
    };
    // Keep single-flight ownership through credential renewal after a timeout.
    let output = crate::proc::output_unkilled(child, TIMEOUT, crate::proc::LINGER, move |_| {
        let _ = std::fs::remove_dir(dir);
        drop(flight);
    })
    .await
    .ok_or("Benchmark timed out")?;
    if !sent || !output.status.success() {
        return Err("Benchmark CLI failed".into());
    }
    String::from_utf8(output.stdout).map_err(|_| "Invalid CLI output".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_are_scored_independently_and_never_executed() {
        let answer = r#"{"git":4,"review":37,"refactor":[7,0,1,0],"edit":[3,1,4,2],"question":5,"research":10}"#;
        let scores = score(answer).unwrap();
        assert_eq!(scores.len(), 6);
        assert!(scores.iter().all(|(_, ok)| *ok));
        let partial = score(r#"{"review":37,"git":"4","edit":"run me"}"#).unwrap();
        assert_eq!(partial.iter().filter(|(_, ok)| *ok).count(), 1);
        assert!(partial.contains(&("review", true)));
        for invalid in ["", "{}", "[]", "quota exhausted", r#"{"error":"unknown"}"#] {
            assert!(score(invalid).is_err());
        }
    }

    #[test]
    fn no_paid_or_emergency_provider_and_no_project_tools() {
        for p in [
            Provider::Openaiapi,
            Provider::Googleapi,
            Provider::Anthropicapi,
            Provider::Opencode,
            Provider::Cursor,
            Provider::Droid,
            Provider::Antigravity,
        ] {
            assert!(!supported(&p));
        }
        let claude = arguments(&Provider::Claude);
        assert!(claude.contains(&"--safe-mode"));
        assert!(claude.windows(2).any(|w| w == ["--tools", ""]));
        let codex = arguments(&Provider::Gpt);
        assert!(codex.contains(&"--ignore-user-config"));
        assert!(codex.windows(2).any(|w| w == ["--disable", "shell_tool"]));
    }

    #[tokio::test]
    async fn local_probe_uses_only_the_fixture_and_has_no_tools() {
        use axum::{routing::post, Json, Router};
        let app = Router::new()
            .route(
                "/api/show",
                post(|| async { Json(json!({"capabilities":["completion"]})) }),
            )
            .route(
                "/api/generate",
                post(|Json(body): Json<Value>| async move {
                    assert_eq!(body["model"], "fixture");
                    assert_eq!(body["prompt"], ASK);
                    assert!(body.get("tools").is_none());
                    assert_eq!(body["options"]["num_predict"], 1024);
                    Json(json!({"response":r#"{"git":4}"#}))
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let answer = local(&endpoint, "fixture").await.unwrap();
        assert!(score(&answer).unwrap().contains(&("git", true)));
        server.abort();
    }

    #[tokio::test]
    async fn refuses_remote_ollama_before_inference() {
        assert!(local("https://example.org", "model")
            .await
            .unwrap_err()
            .contains("loopback"));
        assert!(local("http://127.0.0.1", "model:cloud")
            .await
            .unwrap_err()
            .contains("Cloud"));
    }
}
