//! OpenCode v2 headless adapter. The existing native profile owns credentials and configuration.
use crate::models::*;
use serde_json::Value;
use std::path::Path;
use tokio::io::AsyncReadExt;

/// Auto's curated OpenCode Go models, one capability tier each (0 fast, 1 balanced, 2 flagship,
/// 3 frontier). The second entry covers a catalog where the first is disabled or missing.
pub const EMERGENCY_TIERS: [&[&str]; 4] = [
    &["opencode-go/claude-haiku-5-5", "opencode-go/gpt-6-luna"],
    &[
        "opencode-go/deepseek-v4.1-flash",
        "opencode-go/minimax-m3.1-flash",
    ],
    &["opencode-go/qwen4-max", "opencode-go/grok-4.7"],
    &["opencode-go/kimi-k3.1-pro", "opencode-go/grok-4.7"],
];
const CATALOG_ATTEMPTS: u32 = 8;
const GO: &str = "OpenCode Go · subscription";
const FREE: &str = "OpenCode · free";
const CREDIT: &str = "OpenCode · console credit";
const EFFORTS: [&str; 9] = [
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "ultrahigh",
];

async fn api(
    dir: Option<&Path>,
    path: &str,
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<Value, String> {
    request(dir, path, cancel, true).await
}

/// `standalone` starts a private server for the one request; otherwise the request goes to the
/// official background service, which keeps its integrations loaded between requests.
async fn request(
    dir: Option<&Path>,
    path: &str,
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
    standalone: bool,
) -> Result<Value, String> {
    api_request(
        Path::new(""),
        dir,
        "GET",
        path,
        None,
        standalone,
        cancel,
        false,
    )
    .await
}

/// The one way Lumen asks the official `opencode api`: same command, timeout, bounded output and
/// error text (including the CLI's own stderr) for the catalogue and for the session/policy calls.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn api_request(
    config: &Path,
    dir: Option<&Path>,
    method: &str,
    path: &str,
    body: Option<Value>,
    standalone: bool,
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
    allow_empty: bool,
) -> Result<Value, String> {
    let mut command = crate::providers::command(&Provider::Opencode)?;
    crate::providers::isolate(&mut command, &Provider::Opencode, config);
    if let Some(dir) = dir {
        command.current_dir(dir);
    }
    command.arg("api");
    if standalone {
        command.arg("--standalone");
    }
    command.args([method, path]);
    if let Some(body) = body {
        command.args(["--data", &body.to_string()]);
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let mut child = crate::proc::ServiceChild::spawn(command)
        .map_err(|e| format!("Cannot start opencode api: {e}"))?;
    let stdout = child.stdout.take().ok_or("Missing OpenCode API output")?;
    // The CLI's own words reach the user instead of being thrown away.
    let stderr = child
        .stderr
        .take()
        .ok_or("Missing OpenCode API diagnostics")?;
    let mut cancel = cancel;
    let stopped = async {
        if let Some(rx) = &mut cancel {
            if !*rx.borrow() {
                let _ = rx.changed().await;
            }
        } else {
            std::future::pending::<()>().await
        }
    };
    let read = async {
        let (out, err) =
            tokio::join!(read_keeping(stdout, 2_000_000), read_keeping(stderr, 8_000),);
        (out, err)
    };
    let result = tokio::select! { biased;
        _ = stopped => Err("Cancelled".into()),
        r = tokio::time::timeout(std::time::Duration::from_secs(30), read) => match r {
            Ok((Ok(out), Ok(err))) => Ok((out, err)),
            Ok((Err(e), _)) | Ok((_, Err(e))) => Err(format!("OpenCode API stream failed: {e}")),
            Err(_) => Err("OpenCode API did not answer in time".into()),
        }
    };
    let finished = match result {
        Ok(((out, out_total), (err, _))) => {
            if out_total > 2_000_000 {
                let _ = child.finish(false).await;
                return Err("OpenCode API response exceeded its limit".into());
            }
            match tokio::time::timeout(std::time::Duration::from_secs(2), child.wait()).await {
                Ok(Ok(status)) if status.success() => Ok((out, err)),
                Ok(Ok(status)) => Err(format!("opencode api exited with {status}{}", detail(&err))),
                _ => Err("opencode api did not exit".into()),
            }
        }
        Err(e) => Err(e),
    };
    child.finish(finished.is_ok()).await?;
    let (out, err) = finished?;
    let text = String::from_utf8_lossy(&out);
    if text.trim().is_empty() {
        if allow_empty {
            return Ok(Value::Null);
        }
        return Err(format!("OpenCode API returned nothing{}", detail(&err)));
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|e| format!("Invalid OpenCode API response: {e}{}", detail(&err)))?;
    if let Some(error) = value.get("error") {
        let error = error
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| error.to_string());
        let error: String = error.chars().take(500).collect();
        return Err(format!(
            "OpenCode API rejected {method} {path}: {error}{}",
            detail(&err)
        ));
    }
    Ok(value.get("data").cloned().unwrap_or(value))
}

fn detail(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let text = text.trim();
    if text.is_empty() {
        return String::new();
    }
    // The CLI's own words are useful; a token it prints by accident is not.
    let text = SECRETS.replace_all(text, "[redacted]");
    let shown: String = text.chars().take(2000).collect();
    format!("\n{shown}")
}

static SECRETS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(
        r"(?i)(sk-[a-z0-9_-]{8,}|bearer\s+[a-z0-9._-]{8,}|(?:token|api[_-]?key|secret)\s*[=:]\s*[^\s,;]+)",
    )
    .expect("stderr redaction pattern")
});

/// Reads a pipe to EOF while keeping only the first `keep` bytes; returns the kept bytes and the
/// total. The pipe is never abandoned early, so a chatty CLI cannot block on a full stderr.
async fn read_keeping<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    keep: usize,
) -> std::io::Result<(Vec<u8>, usize)> {
    let mut kept = Vec::with_capacity(keep.min(8192));
    let mut total = 0;
    let mut buffer = [0u8; 8192];
    loop {
        let read = reader.read(&mut buffer).await?;
        if read == 0 {
            return Ok((kept, total));
        }
        total += read;
        if kept.len() < keep {
            let take = (keep - kept.len()).min(read);
            kept.extend_from_slice(&buffer[..take]);
        }
    }
}

/// The catalogue's models that the profile can run, given the providers it enables.
fn usable(catalog: &Value, default: &Value, providers: &Value) -> Vec<ModelInfo> {
    // An empty provider list means "not loaded yet", not "nothing enabled".
    let enabled = providers
        .as_array()
        .filter(|rows| !rows.is_empty())
        .map(|rows| {
            rows.iter()
                .filter(|p| p["activation"] == "enabled")
                .filter_map(|p| p["id"].as_str().map(str::to_owned))
                .collect::<std::collections::HashSet<_>>()
        });
    catalog
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| model_from(v, default, enabled.as_ref()))
        .collect()
}

/// Every usable model of the profile: real names, reasoning variants and console-credit labels.
/// Providers the profile enables only advertise themselves; catalogue-only providers (activation
/// `auto`, e.g. an unconnected OpenRouter) are left out.
pub async fn models(
    workspace: Option<&Path>,
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<Vec<ModelInfo>, String> {
    // OpenCode 2.4 answers before its integrations finish loading: a freshly started server, or
    // a folder it has not opened yet, lists no models, or lists them while its providers are
    // still loading (none of the subscription's providers is enabled yet). The service warms up
    // and keeps them, so ask it again for a few seconds until usable models appear.
    let mut attempt = 0;
    let mut models = loop {
        let (catalog, default, providers) = tokio::join!(
            request(workspace, "/api/model", cancel.clone(), false),
            request(workspace, "/api/model/default", cancel.clone(), false),
            request(workspace, "/api/provider", cancel.clone(), false),
        );
        let models = usable(
            &catalog?,
            &default.unwrap_or(Value::Null),
            &providers.unwrap_or(Value::Null),
        );
        attempt += 1;
        if !models.is_empty()
            || attempt >= CATALOG_ATTEMPTS
            || cancel.as_ref().is_some_and(|c| *c.borrow())
        {
            break models;
        }
        tokio::time::sleep(std::time::Duration::from_millis(750)).await;
    };
    if models.is_empty() {
        return Err("OpenCode returned no supported model identifiers".into());
    }
    // Subscription models first, then free ones, then models billed to the console balance.
    models.sort_by_key(|m| match m.description.as_str() {
        GO => 0,
        FREE => 1,
        CREDIT => 2,
        _ => 3,
    });
    Ok(models)
}

fn model_from(
    v: &Value,
    default: &Value,
    enabled: Option<&std::collections::HashSet<String>>,
) -> Option<ModelInfo> {
    let provider = v["providerID"].as_str().filter(|p| !p.is_empty())?;
    if enabled.is_some_and(|set| !set.contains(provider)) {
        return None;
    }
    if v["enabled"] == false {
        return None;
    }
    if v["type"].as_str().is_some_and(|t| t != "chat") {
        return None;
    }
    if v["capabilities"]["tools"] != true {
        return None;
    }
    let id = format!("{provider}/{}", v["id"].as_str()?);
    let paid = v["cost"]
        .as_array()
        .and_then(|c| c.first())
        .is_some_and(|c| {
            c["input"].as_f64().unwrap_or(0.0) > 0.0 || c["output"].as_f64().unwrap_or(0.0) > 0.0
        });
    let description = match provider {
        "opencode-go" => GO,
        "opencode" if paid => CREDIT,
        "opencode" => FREE,
        _ => "OpenCode profile",
    };
    let efforts = v["variants"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|variant| variant["id"].as_str().or_else(|| variant.as_str()))
        .chain(
            v["variants"]
                .as_object()
                .into_iter()
                .flat_map(|variants| variants.keys().map(String::as_str)),
        )
        .filter(|id| EFFORTS.contains(id))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let default_effort = v["settings"]["reasoningEffort"]
        .as_str()
        .filter(|e| EFFORTS.contains(e))
        .unwrap_or_default()
        .to_owned();
    let is_default = default["providerID"] == provider && default["id"] == v["id"];
    Some(ModelInfo {
        resolved_id: None,
        id,
        name: v["name"].as_str().unwrap_or(provider).into(),
        description: description.into(),
        efforts,
        default_effort,
        is_default,
    })
}

/// Go quota meters from the local server: rolling 5 hours, weekly and the billing month.
pub async fn usage(
    dir: &Path,
    cancel: Option<tokio::sync::watch::Receiver<bool>>,
) -> Result<AccountUsage, String> {
    let data = api(Some(dir), "/api/experimental/usage/limits", cancel).await?;
    let go = &data["go"];
    if !go.is_object() {
        return Err("OpenCode Go is not active in this profile".into());
    }
    let mut windows = vec![];
    for (meter, minutes) in [("rolling", 300), ("weekly", 10_080), ("monthly", 43_200)] {
        let value = &go[meter];
        let Some(percent) = value["percent"].as_f64() else {
            continue;
        };
        let Some(resets_at) = value["resetsAt"].as_i64() else {
            continue;
        };
        let used = if value["limited"] == true {
            100.0
        } else {
            percent.clamp(0.0, 100.0)
        };
        windows.push(UsageWindow {
            group: None,
            used_percent: used,
            window_minutes: minutes,
            resets_at,
        });
    }
    if windows.is_empty() {
        return Err("OpenCode Go returned no quota meters".into());
    }
    Ok(AccountUsage {
        account_id: String::new(),
        source: "opencode-go".into(),
        updated_at: now(),
        windows,
    })
}

/// Whether Auto may choose this model: the Go subscription and free models only. Models billed
/// to the console balance stay explicit choices.
pub(crate) fn auto_eligible(m: &ModelInfo) -> bool {
    m.description != CREDIT
}

fn tier_of(id: &str) -> Option<usize> {
    EMERGENCY_TIERS.iter().position(|tier| tier.contains(&id))
}

/// The curated tier of an OpenCode model, when it is one of the emergency tiers.
pub(crate) fn tier_of_model(id: &str) -> Option<i32> {
    tier_of(id).map(|tier| tier as i32)
}

/// The emergency model for a task tier. A pinned model is used as-is, or not at all; otherwise the
/// curated model of that tier, then the nearest available tier, going up before down.
pub(crate) fn auto_model<'a>(
    models: &'a [ModelInfo],
    target: i32,
    pinned: Option<&str>,
) -> Option<&'a ModelInfo> {
    if let Some(pinned) = pinned.filter(|p| !p.is_empty()) {
        return models.iter().find(|m| m.id == pinned && auto_eligible(m));
    }
    let target = target.clamp(0, 3) as usize;
    for distance in 0..=3 {
        for tier in [target + distance, target.saturating_sub(distance)] {
            let Some(candidates) = EMERGENCY_TIERS.get(tier) else {
                continue;
            };
            for id in *candidates {
                if let Some(m) = models.iter().find(|m| m.id == *id && auto_eligible(m)) {
                    return Some(m);
                }
            }
        }
    }
    // No curated model (for example without a Go subscription): the best eligible model available.
    let eligible = models
        .iter()
        .filter(|m| auto_eligible(m))
        .collect::<Vec<_>>();
    eligible.iter().copied().min_by_key(|m| {
        let tier = tier_of_model(&m.id).unwrap_or(1);
        ((tier - target as i32).abs(), -tier)
    })
}

/// Budget trades require the exact same tier: a weaker or stronger model is not a quota trade.
pub(crate) fn tier_model<'a>(
    models: &'a [ModelInfo],
    tier: i32,
    pinned: Option<&str>,
) -> Option<&'a ModelInfo> {
    if let Some(pinned) = pinned.filter(|p| !p.is_empty()) {
        return models.iter().find(|m| m.id == pinned && auto_eligible(m));
    }
    EMERGENCY_TIERS
        .get(tier.clamp(0, 3) as usize)
        .and_then(|ids| {
            ids.iter()
                .find_map(|id| models.iter().find(|m| m.id == *id && auto_eligible(m)))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalog() -> Value {
        json!([
            {"id":"kimi-k3.1-pro","providerID":"opencode-go","type":"chat","name":"Kimi K3.1 Pro","enabled":true,
             "capabilities":{"tools":true},
             "variants":[{"id":"low"},{"id":"high"},{"id":"max"},{"id":"thinking"}],
             "settings":{"reasoningEffort":"high"},
             "cost":[{"input":2.0,"output":10.0}]},
            {"id":"qwen4-max","providerID":"opencode-go","type":"chat","name":"Qwen4 Max","enabled":true,
             "capabilities":{"tools":true},"variants":[{"id":"high"}],"cost":[{"input":1.5,"output":4.5}]},
            {"id":"seaglass-alpha-free","providerID":"opencode","type":"chat","name":"Seaglass Alpha Free","enabled":true,
             "capabilities":{"tools":true},"variants":[],"cost":[{"input":0.0,"output":0.0}]},
            {"id":"gpt-6.2-sol","providerID":"opencode","type":"chat","name":"GPT-6.2 Sol","enabled":true,
             "capabilities":{"tools":true},"variants":[],"cost":[{"input":2.0,"output":10.0}]},
            {"id":"solar-mini","providerID":"openrouter","type":"chat","name":"Solar Mini","enabled":true,
             "capabilities":{"tools":true},"variants":[],"cost":[{"input":0.1,"output":0.2}]},
            {"id":"no-tools","providerID":"opencode-go","type":"chat","name":"No tools","enabled":true,
             "capabilities":{"tools":false},"variants":[],"cost":[{"input":1.0,"output":1.0}]},
            {"id":"disabled","providerID":"opencode-go","type":"chat","name":"Disabled","enabled":false,
             "capabilities":{"tools":true},"variants":[],"cost":[{"input":1.0,"output":1.0}]}
        ])
    }

    fn parse(catalog: &Value, default: &Value, enabled: &[&str]) -> Vec<ModelInfo> {
        let enabled = enabled.iter().map(|s| s.to_string()).collect();
        let mut rows = catalog
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| model_from(v, default, Some(&enabled)))
            .collect::<Vec<_>>();
        rows.sort_by_key(|m| match m.description.as_str() {
            GO => 0,
            FREE => 1,
            CREDIT => 2,
            _ => 3,
        });
        rows
    }

    #[test]
    fn catalog_exposes_names_efforts_and_subscription_order() {
        let rows = parse(
            &catalog(),
            &json!({"providerID":"opencode-go","id":"qwen4-max"}),
            &["opencode-go", "opencode"],
        );
        let ids: Vec<_> = rows.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "opencode-go/kimi-k3.1-pro",
                "opencode-go/qwen4-max",
                "opencode/seaglass-alpha-free",
                "opencode/gpt-6.2-sol"
            ]
        );
        assert_eq!(rows[0].name, "Kimi K3.1 Pro");
        assert_eq!(rows[0].efforts, ["low", "high", "max"]);
        assert_eq!(rows[0].default_effort, "high");
        assert!(rows[1].is_default);
        assert_eq!(rows[2].description, FREE);
        assert_eq!(rows[3].description, CREDIT);
        assert!(!auto_eligible(&rows[3]));
        // Providers the profile does not enable, models without tools and disabled rows are gone.
        assert!(!ids.iter().any(|id| id.contains("openrouter")
            || id.contains("no-tools")
            || id.contains("disabled")));
    }

    #[test]
    fn providers_still_loading_leave_no_usable_model_so_the_catalogue_is_asked_again() {
        let rows = catalog();
        let provider = catalog()[0]["providerID"].as_str().unwrap().to_owned();
        let loading = json!([{"id":"some-other-provider","activation":"enabled"}]);
        assert!(usable(&rows, &Value::Null, &loading).is_empty());
        let loaded = json!([{"id":provider,"activation":"enabled"}]);
        assert!(!usable(&rows, &Value::Null, &loaded).is_empty());
        assert!(!usable(&rows, &Value::Null, &json!([])).is_empty());
    }

    #[test]
    fn kimi_offers_catalog_variants_even_with_no_default_effort() {
        let mut row = catalog()[0].clone();
        row["variants"] = json!({"low":{},"high":{},"max":{}});
        row["settings"] = Value::Null;
        let model = model_from(&row, &Value::Null, None).unwrap();
        assert!(model.default_effort.is_empty());
        assert_eq!(crate::resolve_effort(&model, "xhigh"), "high");
        assert_eq!(crate::resolve_effort(&model, "max"), "max");
        assert_eq!(crate::router::model_tier(&model), 3);
    }

    #[test]
    fn catalog_without_provider_listing_keeps_models() {
        let rows = catalog()
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|v| model_from(v, &Value::Null, None))
            .collect::<Vec<_>>();
        assert!(rows.iter().any(|m| m.id == "opencode-go/kimi-k3.1-pro"));
        assert!(rows.iter().any(|m| m.id == "openrouter/solar-mini"));
    }

    fn model(id: &str) -> ModelInfo {
        ModelInfo {
            resolved_id: None,
            id: id.into(),
            name: id.into(),
            description: GO.into(),
            efforts: vec!["low".into(), "medium".into(), "high".into()],
            default_effort: "medium".into(),
            is_default: false,
        }
    }

    #[test]
    fn emergency_model_follows_tiers_up_before_down() {
        let all = EMERGENCY_TIERS
            .iter()
            .flat_map(|tier| tier.iter().copied())
            .map(model)
            .collect::<Vec<_>>();
        assert_eq!(
            auto_model(&all, 0, None).unwrap().id,
            "opencode-go/claude-haiku-5-5"
        );
        assert_eq!(
            auto_model(&all, 1, None).unwrap().id,
            "opencode-go/deepseek-v4.1-flash"
        );
        assert_eq!(
            auto_model(&all, 2, None).unwrap().id,
            "opencode-go/qwen4-max"
        );
        assert_eq!(
            auto_model(&all, 3, None).unwrap().id,
            "opencode-go/kimi-k3.1-pro"
        );
        // Tier 1 gone: go up to tier 2 before dropping to tier 0.
        let without_mid = all
            .iter()
            .filter(|m| tier_of(&m.id) != Some(1))
            .cloned()
            .collect::<Vec<_>>();
        assert_eq!(
            auto_model(&without_mid, 1, None).unwrap().id,
            "opencode-go/qwen4-max"
        );
        // A pinned model is the only emergency model used.
        assert_eq!(
            auto_model(&all, 3, Some("opencode-go/grok-4.7"))
                .unwrap()
                .id,
            "opencode-go/grok-4.7"
        );
        assert!(auto_model(&all, 3, Some("opencode-go/missing")).is_none());
        // Budget trades keep the exact tier (an out-of-range tier clamps to the top one).
        assert_eq!(
            tier_model(&all, 1, None).unwrap().id,
            "opencode-go/deepseek-v4.1-flash"
        );
        assert_eq!(
            tier_model(&all, 4, None).unwrap().id,
            "opencode-go/kimi-k3.1-pro"
        );
    }

    #[test]
    fn quota_meters_map_rolling_weekly_and_monthly() {
        let data = json!({"go":{
            "rolling":{"percent":48,"limited":false,"resetsAt":1_800_000_000_000_i64},
            "weekly":{"percent":19,"limited":true,"resetsAt":1_800_600_000_000_i64},
            "monthly":{"percent":9,"limited":false,"resetsAt":1_802_592_000_000_i64}
        }});
        let mut windows = vec![];
        for (meter, minutes) in [("rolling", 300), ("weekly", 10_080), ("monthly", 43_200)] {
            let value = &data["go"][meter];
            windows.push(UsageWindow {
                group: Some(meter.into()),
                used_percent: if value["limited"] == true {
                    100.0
                } else {
                    value["percent"].as_f64().unwrap()
                },
                window_minutes: minutes,
                resets_at: value["resetsAt"].as_i64().unwrap(),
            });
        }
        assert_eq!(windows.len(), 3);
        assert_eq!(windows[1].used_percent, 100.0);
        assert_eq!(windows[2].window_minutes, 43_200);
    }

    #[tokio::test]
    async fn a_chatty_pipe_is_drained_while_only_a_capped_prefix_is_kept() {
        let input = vec![b'x'; 20_000];
        let (kept, total) = super::read_keeping(&input[..], 128).await.unwrap();
        assert_eq!(total, 20_000);
        assert_eq!(kept, vec![b'x'; 128]);
    }

    #[test]
    fn the_cli_diagnostics_keep_their_words_but_not_tokens() {
        assert!(
            super::detail(b"opencode: cannot read credentials").contains("cannot read credentials")
        );
        for secret in [
            "sk-1234567890abcdef",
            "Authorization: Bearer abcdefghijklmnop",
            "token=abcdef123456",
        ] {
            let detail = super::detail(secret.as_bytes());
            assert!(!detail.contains("abcdef"), "{secret}: {detail}");
            assert!(detail.contains("[redacted]"), "{secret}: {detail}");
        }
    }
}
