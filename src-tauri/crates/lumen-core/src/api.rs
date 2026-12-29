//! Official HTTPS APIs. Secrets stay in the OS keychain; budget reservations survive crashes.
use crate::{models::*, providers::Invocation};
use futures_util::StreamExt;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::Path;
use tokio::sync::watch;

const SERVICE: &str = "io.github.andrea17982.lumen.api";
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub model: String,
    pub auto_enabled: bool,
    pub budget_usd: f64,
    pub input_per_million: f64,
    pub output_per_million: f64,
    pub max_output_tokens: u32,
    pub rates_confirmed: bool,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct State {
    pub config: Config,
    pub key_saved: bool,
    pub spent_usd: f64,
}
fn db(root: &Path) -> Result<Connection, String> {
    let c =
        Connection::open(root.join("api.sqlite")).map_err(|_| "API budget database unavailable")?;
    c.busy_timeout(std::time::Duration::from_secs(5))
        .map_err(|_| "API budget database busy")?;
    c.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE IF NOT EXISTS config(account TEXT PRIMARY KEY,value TEXT NOT NULL); CREATE TABLE IF NOT EXISTS charges(id TEXT PRIMARY KEY,account TEXT NOT NULL,model TEXT NOT NULL,micros INTEGER NOT NULL,status TEXT NOT NULL);").map_err(|_|"API budget database unavailable")?;
    Ok(c)
}
pub(crate) fn config(root: &Path, id: &str) -> Result<Config, String> {
    let raw: Option<String> = db(root)?
        .query_row("SELECT value FROM config WHERE account=?", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(|_| "Cannot read API settings")?;
    raw.map(|s| serde_json::from_str(&s).map_err(|_| "Invalid API settings".into()))
        .unwrap_or(Ok(Config::default()))
}
fn spent(c: &Connection, id: &str) -> Result<i64, String> {
    c.query_row(
        "SELECT coalesce(sum(micros),0) FROM charges WHERE account=?",
        [id],
        |r| r.get(0),
    )
    .map_err(|_| "Cannot read API budget".into())
}
fn entry(id: &str) -> Result<keyring::Entry, String> {
    uuid::Uuid::parse_str(id).map_err(|_| "Invalid API account")?;
    keyring::Entry::new(SERVICE, id).map_err(|_| "OS keychain unavailable".into())
}
pub fn has_key(id: &str) -> Result<bool, String> {
    match entry(id)?.get_password() {
        Ok(_) => Ok(true),
        Err(keyring::Error::NoEntry) => Ok(false),
        Err(_) => Err("OS keychain is locked or unavailable".into()),
    }
}
pub fn forget_key(id: &str) -> Result<(), String> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("Cannot remove the API key from the OS keychain".into()),
    }
}
fn key(id: &str) -> Result<String, String> {
    entry(id)?
        .get_password()
        .map_err(|_| "Save the API key in Accounts; the OS keychain must be unlocked".into())
}
pub fn eligible(root: &Path, a: &Account) -> bool {
    if a.provider == Provider::Unleashedapi {
        return has_key(&a.id).unwrap_or(false);
    }
    config(root, &a.id).is_ok_and(|c| {
        c.auto_enabled
            && validate(&c).is_ok()
            && has_key(&a.id).unwrap_or(false)
            && db(root)
                .and_then(|d| spent(&d, &a.id))
                .is_ok_and(|s| s < money(c.budget_usd).unwrap_or(0))
    })
}
pub(crate) fn root(config: &Path) -> Result<&Path, String> {
    config
        .parent()
        .and_then(Path::parent)
        .ok_or("Invalid API account directory".into())
}
fn money(v: f64) -> Result<i64, String> {
    if !v.is_finite() || v < 0.0 || v > 1_000_000.0 {
        return Err("Use a finite non-negative USD amount up to 1,000,000".into());
    }
    Ok((v * 1_000_000.0).ceil() as i64)
}
fn validate(c: &Config) -> Result<(), String> {
    if c.model.is_empty()
        || c.model.len() > 100
        || !c
            .model
            .chars()
            .all(|x| x.is_ascii_alphanumeric() || "-._:/[]".contains(x))
    {
        return Err("Choose an exact API model ID".into());
    }
    if !c.rates_confirmed
        || money(c.budget_usd)? <= 0
        || !(256..=32768).contains(&c.max_output_tokens)
    {
        return Err("Confirm this model's official rates, a positive budget and an output limit between 256 and 32768".into());
    }
    money(c.input_per_million)?;
    money(c.output_per_million)?;
    Ok(())
}
fn cost(c: &Config, input: u64, output: u64) -> Result<i64, String> {
    let a = (input as u128)
        .checked_mul(money(c.input_per_million)? as u128)
        .ok_or("API cost overflow")?;
    let b = (output as u128)
        .checked_mul(money(c.output_per_million)? as u128)
        .ok_or("API cost overflow")?;
    i64::try_from((a + b).div_ceil(1_000_000)).map_err(|_| "API cost overflow".into())
}

/// Cache reads are 0.1x and writes 1.25x the base input rate (Anthropic's public
/// multipliers; a conservative 0.1x also covers models billed at 0.05x).
fn cached_cost(
    c: &Config,
    uncached: u64,
    cache_read: u64,
    cache_write: u64,
    output: u64,
) -> Result<i64, String> {
    let base = money(c.input_per_million)? as u128;
    let read_rate = base / 10;
    let write_rate = base.saturating_mul(5) / 4;
    let a = (uncached as u128)
        .checked_mul(base)
        .ok_or("API cost overflow")?;
    let b = (cache_read as u128)
        .checked_mul(read_rate)
        .ok_or("API cost overflow")?;
    let d = (cache_write as u128)
        .checked_mul(write_rate)
        .ok_or("API cost overflow")?;
    let e = (output as u128)
        .checked_mul(money(c.output_per_million)? as u128)
        .ok_or("API cost overflow")?;
    i64::try_from((a + b + d + e).div_ceil(1_000_000)).map_err(|_| "API cost overflow".into())
}
/// Only Auto may use a second ID. Recheck permissions and freshness on each
/// request under the same transaction as the user-confirmed budget.
fn public_rates(
    c: &Config,
    provider: &Provider,
    id: &str,
    p: &crate::intelligence::feeds::Profile,
) -> Option<Config> {
    let (input, output) = (p.input?, p.output?);
    if !c.auto_enabled
        || !c.rates_confirmed
        || p.tools != Some(true)
        || p.deprecated
        || p.tiered
        || p.output_limit? < u64::from(c.max_output_tokens)
        || (*provider == Provider::Anthropicapi
            && (p.cache_read? > input * 0.1 || p.cache_write? > input * 1.25))
        || input <= 0.0
        || output <= 0.0
        || input > c.input_per_million
        || output > c.output_per_million
    {
        return None;
    }
    let result = Config {
        model: id.to_owned(),
        input_per_million: input,
        output_per_million: output,
        ..c.clone()
    };
    validate(&result).ok()?;
    Some(result)
}
pub(crate) fn alternatives(
    root: &Path,
    a: &Account,
    settings: &crate::settings::AppSettings,
    c: &Config,
    m: &ModelInfo,
) -> bool {
    settings.intelligence
        && settings.intelligence_online
        && settings.intelligence_api_pricing
        && public_rates(
            c,
            &a.provider,
            &m.id,
            &crate::intelligence::feeds::Catalog::load(root).lookup(&a.provider, &m.id),
        )
        .is_some()
}
#[cfg(test)]
fn reserve(
    root: &Path,
    id: &str,
    model: &str,
    input: u64,
    output_limit: (u32, u32),
    automatic: bool,
) -> Result<(String, Config, i64), String> {
    reserve_for(root, id, model, input, output_limit, automatic, None)
}
fn reserve_for(
    root: &Path,
    id: &str,
    model: &str,
    input: u64,
    output_limit: (u32, u32),
    automatic: bool,
    account: Option<&Account>,
) -> Result<(String, Config, i64), String> {
    let mut d = db(root)?;
    let tx = d
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(|_| "API budget is busy")?;
    let raw: String = tx
        .query_row("SELECT value FROM config WHERE account=?", [id], |r| {
            r.get(0)
        })
        .map_err(|_| "Configure API pricing and budget in Accounts")?;
    let mut c: Config = serde_json::from_str(&raw).map_err(|_| "Invalid API settings")?;
    validate(&c)?;
    if automatic && !c.auto_enabled {
        return Err("API use in Auto is disabled".into());
    }
    if c.model != model {
        const WRONG_MODEL:&str="API pricing belongs to another model. Update its rates in Accounts before switching models.";
        let a = account
            .filter(|a| automatic && a.id == id)
            .ok_or(WRONG_MODEL)?;
        let settings = crate::settings::AppSettings::load(root);
        if !(settings.intelligence
            && settings.intelligence_online
            && settings.intelligence_api_pricing)
        {
            return Err(WRONG_MODEL.into());
        }
        let profile = crate::intelligence::feeds::Catalog::load(root).lookup(&a.provider, model);
        c = public_rates(&c, &a.provider, model, &profile).ok_or(WRONG_MODEL)?;
    }
    if c.max_output_tokens != output_limit.0 || !(1..=output_limit.0).contains(&output_limit.1) {
        return Err(
            "API output limit changed while preparing the request; retry with the saved settings"
                .into(),
        );
    }
    let amount = cost(&c, input, output_limit.1 as u64)?;
    if spent(&tx, id)?
        .checked_add(amount)
        .ok_or("API budget overflow")?
        > money(c.budget_usd)?
    {
        return Err(
            "API budget exhausted or insufficient for this request's upper-bound reservation"
                .into(),
        );
    }
    let request = crate::models::id();
    tx.execute(
        "INSERT INTO charges VALUES(?,?,?,?, 'reserved')",
        params![request, id, model, amount],
    )
    .map_err(|_| "Cannot reserve API budget")?;
    tx.commit().map_err(|_| "Cannot reserve API budget")?;
    Ok((request, c, amount))
}
#[crate::command]
pub fn get_api_settings(core: crate::CoreRef<'_>, id: String) -> Result<State, String> {
    let a = crate::account(&core, &id)?;
    if !a.provider.is_api() {
        return Err("Not an API account".into());
    }
    Ok(State {
        config: config(&core.root, &id)?,
        key_saved: has_key(&id)?,
        spent_usd: spent(&db(&core.root)?, &id)? as f64 / 1e6,
    })
}
#[crate::command]
pub fn save_api_settings(
    core: crate::CoreRef<'_>,
    id: String,
    value: Config,
) -> Result<(), String> {
    let a = crate::account(&core, &id)?;
    if !a.provider.is_metered_api() {
        return Err("Only metered APIs have local pricing settings".into());
    }
    validate(&value)?;
    db(&core.root)?.execute("INSERT INTO config VALUES(?,?) ON CONFLICT(account) DO UPDATE SET value=excluded.value",params![&id,serde_json::to_string(&value).map_err(|_|"Invalid API settings")?]).map_err(|_|"Cannot save API settings")?;
    core.catalogs
        .lock()
        .map_err(|_| "Catalog lock failed")?
        .remove(&id);
    Ok(())
}
#[crate::command]
pub fn save_api_key(core: crate::CoreRef<'_>, id: String, secret: String) -> Result<(), String> {
    let a = crate::account(&core, &id)?;
    if !a.provider.is_api() {
        return Err("Not an API account".into());
    }
    let secret = secret.trim();
    if secret.is_empty() || secret.len() > 4096 || !secret.bytes().all(|x| x.is_ascii_graphic()) {
        return Err("Invalid API key format".into());
    }
    entry(&id)?
        .set_password(secret)
        .map_err(|_| "Cannot save the API key in the OS keychain")?;
    core.catalogs
        .lock()
        .map_err(|_| "Catalog lock failed")?
        .remove(&id);
    Ok(())
}
fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(std::time::Duration::from_secs(15))
        .timeout(std::time::Duration::from_secs(600))
        .build()
        .map_err(|_| "HTTPS client unavailable".into())
}
fn base(p: &Provider) -> String {
    #[cfg(debug_assertions)]
    if std::env::var_os("LUMEN_TEST_DATA_DIR").is_some() {
        if let Ok(raw) = std::env::var("LUMEN_TEST_API_BASE") {
            if let Ok(url) = reqwest::Url::parse(&raw) {
                if url.scheme() == "http"
                    && url.host_str() == Some("127.0.0.1")
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.path() == "/"
                    && url.query().is_none()
                    && url.fragment().is_none()
                {
                    return format!(
                        "{}{}/",
                        url,
                        serde_json::to_value(p).unwrap().as_str().unwrap()
                    );
                }
            }
        }
    }
    match p {
        Provider::Unleashedapi => "https://api.unleashedapi.com/v1/",
        Provider::Openaiapi => "https://api.openai.com/v1/",
        Provider::Anthropicapi => "https://api.anthropic.com/v1/",
        Provider::Googleapi => "https://generativelanguage.googleapis.com/v1beta/",
        _ => unreachable!(),
    }
    .into()
}

fn auth(r: reqwest::RequestBuilder, p: &Provider, key: &str) -> reqwest::RequestBuilder {
    match p {
        Provider::Openaiapi | Provider::Unleashedapi => r.bearer_auth(key),
        Provider::Anthropicapi => r
            .header("x-api-key", key)
            .header("anthropic-version", "2026-10-21"),
        Provider::Googleapi => r.header("x-goog-api-key", key),
        _ => unreachable!(),
    }
}
async fn json_response(response: reqwest::Response) -> Result<Value, String> {
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16(){401=>"API authentication failed; check the key in Accounts".into(),403=>"API permission denied by the provider".into(),429=>format!("{}Official API rate limit or quota exhausted",crate::limits::RATE_LIMIT),_=>format!("Official API rejected the request (HTTP {}). Check model access and request limits.",status.as_u16())});
    }
    let mut bytes = vec![];
    let mut stream = response.bytes_stream();
    while let Some(b) = stream.next().await {
        let b = b.map_err(|_| "API response interrupted")?;
        if bytes.len() + b.len() > 8 * 1024 * 1024 {
            return Err("API response exceeds 8 MB".into());
        }
        bytes.extend_from_slice(&b)
    }
    serde_json::from_slice(&bytes).map_err(|_| "Official API returned invalid JSON".into())
}
fn unleashed_model(id: &str, m: &Value) -> ModelInfo {
    let efforts: Vec<String> = m["reasoning_efforts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 32 && s.bytes().all(|c| c.is_ascii_lowercase()))
        .map(str::to_owned)
        .collect();
    let default_effort = m["reasoning_default"]
        .as_str()
        .filter(|s| efforts.iter().any(|e| e == s))
        .unwrap_or_default()
        .into();
    ModelInfo {
        id: id.into(),
        name: id.into(),
        description: "UnleashedAPI".into(),
        resolved_id: None,
        efforts,
        default_effort,
        is_default: false,
    }
}

pub async fn unleashed_usage(id: &str) -> Result<AccountUsage, String> {
    let p = Provider::Unleashedapi;
    let request = client()?
        .get(format!("{}usage", base(&p)))
        .timeout(std::time::Duration::from_secs(8));
    let raw = auth(request, &p, &key(id)?)
        .send()
        .await
        .map_err(|_| "UnleashedAPI usage unavailable")?;
    let data = json_response(raw).await?;
    let windows: Vec<_> = [("five_hour", 300), ("weekly", 10080), ("monthly", 43200)]
        .into_iter()
        .filter_map(|(name, window_minutes)| {
            let used_percent = data[name]["pct"]
                .as_f64()
                .filter(|v| (0.0..=100.0).contains(v))?;
            Some(UsageWindow {
                used_percent,
                window_minutes,
                resets_at: 0,
                group: None,
            })
        })
        .collect();
    if windows.is_empty() {
        return Err("UnleashedAPI returned no quota windows".into());
    }
    Ok(AccountUsage {
        account_id: id.into(),
        windows,
        updated_at: now(),
        source: "UnleashedAPI".into(),
    })
}

pub async fn models(a: &Account, dir: &Path) -> Result<Vec<ModelInfo>, String> {
    let cfg = config(root(dir)?, &a.id)?;
    if a.provider.is_metered_api() {
        validate(&cfg)?;
    }
    let secret = key(&a.id)?;
    let p = &a.provider;
    let mut url = format!("{}models", base(p));
    let http = client()?;
    let mut rows = vec![];
    for page in 0..20 {
        let response = json_response(
            auth(http.get(&url), p, &secret)
                .send()
                .await
                .map_err(|_| "Official API model catalog unavailable")?,
        )
        .await?;
        let items = response[if *p == Provider::Googleapi {
            "models"
        } else {
            "data"
        }]
        .as_array()
        .ok_or("API catalog has no model list")?;
        for m in items {
            let id = m[if *p == Provider::Googleapi {
                "name"
            } else {
                "id"
            }]
            .as_str()
            .unwrap_or("")
            .trim_start_matches("models/");

            if id.is_empty() {
                continue;
            }
            if *p == Provider::Googleapi
                && !m["supportedGenerationMethods"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|x| x == "generateContent"))
            {
                continue;
            }
            if *p == Provider::Unleashedapi {
                rows.push(unleashed_model(id, m));
                continue;
            }
            rows.push(ModelInfo {
                resolved_id: None,
                id: id.into(),
                name: m["display_name"]
                    .as_str()
                    .or(m["displayName"].as_str())
                    .unwrap_or(id)
                    .into(),
                description: "Official API · prices and budget configured in Accounts".into(),
                efforts: vec![],
                default_effort: String::new(),
                is_default: id == cfg.model,
            });
        }
        let next = if *p == Provider::Googleapi {
            response["nextPageToken"]
                .as_str()
                .map(|t| ("pageToken", t.to_owned()))
        } else if response["has_more"] == true {
            response["last_id"]
                .as_str()
                .map(|t| ("after_id", t.to_owned()))
        } else {
            None
        };
        if let Some((name, token)) = next {
            if page == 19 {
                return Err("API model catalog pagination limit reached".into());
            }
            let mut u = reqwest::Url::parse(&format!("{}models", base(p))).unwrap();
            u.query_pairs_mut().append_pair(name, &token);
            url = u.into();
        } else {
            break;
        }
    }
    if rows.is_empty() || (p.is_metered_api() && !rows.iter().any(|m| m.is_default)) {
        return Err("No API models available for this key".into());
    }
    Ok(rows)
}

pub(crate) struct Client<'a> {
    data: &'a Path,
    account: &'a Account,
    model: &'a str,
    http: reqwest::Client,
    secret: String,
    effort: &'a str,
    automatic: bool,
}

impl<'a> Client<'a> {
    pub(crate) fn new(
        data: &'a Path,
        account: &'a Account,
        model: &'a str,
        automatic: bool,
    ) -> Result<Self, String> {
        Ok(Self {
            data,
            account,
            model,
            http: client()?,
            secret: key(&account.id)?,
            effort: "",
            automatic,
        })
    }

    pub(crate) async fn step(
        &self,
        history: &[Value],
        tools: &[Value],
        max: Option<u32>,
        mut emit: impl FnMut(Activity),
    ) -> Result<(Value, crate::api_wire::Turn), String> {
        let c = config(self.data, &self.account.id)?;
        let prepaid = self.account.provider == Provider::Unleashedapi;
        let limit = if prepaid {
            32768
        } else {
            validate(&c)?;
            c.max_output_tokens
        };
        let max = max.unwrap_or(limit).min(limit);
        let (path, mut body) =
            crate::api_wire::request(&self.account.provider, self.model, history, tools, max)?;
        if prepaid && !self.effort.is_empty() {
            body["reasoning"] = json!({"effort":self.effort});
        }
        // Text-only inputs: bytes plus protocol/tool framing bound token counts conservatively.
        let bytes = serde_json::to_vec(&body).map_err(|_| "Invalid API request")?;
        if bytes.len() > 8 * 1024 * 1024 {
            return Err("API request exceeds 8 MB; compact the conversation".into());
        }
        let size = bytes.len() as u64;
        let url = format!("{}{}", base(&self.account.provider), path);
        let post = auth(self.http.post(url), &self.account.provider, &self.secret)
            .header("content-type", "application/json")
            .body(bytes);
        if prepaid {
            let response = json_response(
                post.send()
                    .await
                    .map_err(|_| "UnleashedAPI request interrupted")?,
            )
            .await?;
            let turn = crate::api_wire::response(&self.account.provider, &response)?;
            return Ok((response, turn));
        }
        // A cache write costs 1.25x the base input rate; reserve at that ceiling only when
        // this request actually carries the cache breakpoint.
        let caching = self.account.provider == Provider::Anthropicapi
            && history.len() > 1
            && !tools.is_empty();
        let bound = (size + 8192) * if caching { 5 } else { 4 } / 4;
        let configured = c.model == self.model;
        let (request, c, reserved) = reserve_for(
            self.data,
            &self.account.id,
            self.model,
            bound,
            (c.max_output_tokens, max),
            self.automatic,
            Some(self.account),
        )?;
        let activity = |value: i64, status: &str| {
            Activity{kind:"api-cost".into(),text:json!({"requestId":request,"model":self.model,"estimatedUsd":value as f64/1e6,"status":status,"source":if configured {"user-confirmed model rates"}else{"Models.dev · Auto"}}).to_string()}
        };
        emit(activity(reserved, "reserved"));
        let raw = post
            .send()
            .await
            .map_err(|_| "Official API request interrupted; its budget reservation is retained")?;
        if [400, 401, 403, 404, 422, 429].contains(&raw.status().as_u16()) {
            db(self.data)?
                .execute(
                    "UPDATE charges SET micros=0,status='rejected' WHERE id=?",
                    [&request],
                )
                .map_err(|_| "Cannot release rejected API reservation")?;
            emit(activity(0, "rejected"));
        }
        let response = json_response(raw).await?;
        let turn = crate::api_wire::response(&self.account.provider, &response)?;
        if let Some((i, o)) = turn.usage {
            // Anthropic's cache multipliers are known; other providers are charged at the base
            // input rate until their own cache rates are configured, so the ledger never
            // under-estimates the budget.
            let actual = if self.account.provider == Provider::Anthropicapi {
                let read = turn.cache.map(|c| c.read).unwrap_or(0);
                let write = turn.cache.map(|c| c.write).unwrap_or(0);
                cached_cost(
                    &c,
                    i.saturating_sub(read).saturating_sub(write),
                    read,
                    write,
                    o,
                )?
            } else {
                cost(&c, i, o)?
            };
            db(self.data)?
                .execute(
                    "UPDATE charges SET micros=?,status='reported' WHERE id=?",
                    params![actual, request],
                )
                .map_err(|_| "Cannot record API usage")?;
            emit(activity(actual, "reported"));
        }
        if let Some(cache) = turn.cache {
            emit(Activity {
                kind: "cache".into(),
                text: json!({"read": cache.read, "write": cache.write}).to_string(),
            });
        }
        Ok((response, turn))
    }
}

/// Benchmark-only ledger setup: the budget of every account is the run's remaining cap.
#[cfg(test)]
pub(crate) fn bench_configure(
    root: &Path,
    id: &str,
    model: &str,
    input_per_million: f64,
    output_per_million: f64,
    cap_usd: f64,
) -> Result<(), String> {
    let d = db(root)?;
    let all: i64 = d
        .query_row("SELECT coalesce(sum(micros),0) FROM charges", [], |r| {
            r.get(0)
        })
        .map_err(|_| "Cannot read API budget")?;
    let remaining = (cap_usd - all as f64 / 1e6).max(0.);
    let c = Config {
        model: model.into(),
        auto_enabled: false,
        budget_usd: spent(&d, id)? as f64 / 1e6 + remaining,
        input_per_million,
        output_per_million,
        max_output_tokens: 768,
        rates_confirmed: true,
    };
    d.execute(
        "INSERT OR REPLACE INTO config VALUES(?,?)",
        params![id, serde_json::to_string(&c).map_err(|e| e.to_string())?],
    )
    .map_err(|_| "Cannot save API settings")?;
    Ok(())
}

/// Price only opted-in, ready API accounts using their confirmed model rates.
pub(crate) fn rlm_price(root: &Path, account: &Account) -> Option<(String, f64)> {
    if !account.provider.is_metered_api() || !eligible(root, account) {
        return None;
    }
    let config = config(root, &account.id).ok()?;
    Some((
        config.model,
        config.input_per_million + config.output_per_million,
    ))
}

pub async fn execute(
    input: Invocation<'_>,
    mut cancel: watch::Receiver<bool>,
    mut emit: impl FnMut(Activity) + Send,
) -> Result<String, String> {
    let data = root(input.config)?;
    let model = input.model.ok_or("Select an API model")?;
    let mut client = Client::new(data, input.account, model, input.automatic)?;
    client.effort = input.effort;
    let browser = input.browser.ok_or("Browser scope unavailable")?;
    use crate::{
        api_tools, code_mode,
        settings::{AppSettings, CodeMode},
    };
    let mut hub = tokio::sync::Mutex::new(crate::shared_tools::Hub::default());
    let prefs = AppSettings::load(data);
    let mut policy = code_mode::CodePolicy::new(
        prefs.code_mode == CodeMode::On,
        prefs.code_mode == CodeMode::Auto,
    );
    let effort = crate::rlm::Effort::for_turn(input.effort, prefs.rlm_effort);
    let endpoint = std::env::var("OLLAMA_HOST").unwrap_or_else(|_| "http://127.0.0.1:11434".into());
    // One turn context, so documents retained from classic results stay readable after Auto
    // switches to scripts.
    let rlm = std::sync::Arc::new(crate::rlm::Turn::from_invocation(
        &input, data, &endpoint, effort,
    ));
    let mut sandbox = None;
    let code_cancel = cancel.clone();
    let run = async {
        hub.get_mut().connect(&input, browser, &mut emit).await?;
        let mut prompt = input.prompt.to_owned();
        if policy.active {
            if let Some(sources) = input.rlm {
                prompt.push_str(&sources.hint());
            }
        }
        let mut history = crate::api_wire::initial(&input.account.provider, &prompt);
        let mut text = String::new();
        let mut call_ids = std::collections::HashSet::new();
        for _ in 0..32 {
            hub.get_mut()
                .refresh(input.access, browser, &mut emit)
                .await;
            let code = policy.active;
            let mut tools = crate::browser::tools().as_array().unwrap().clone();
            tools.extend(hub.get_mut().tools.clone());
            tools.extend(crate::api_tools::definitions(input.access));
            let mut aliases = std::collections::HashMap::new();
            for (index, tool) in tools.iter_mut().enumerate() {
                let name = tool["name"]
                    .as_str()
                    .ok_or("Shared tool has no name")?
                    .to_owned();
                if !code
                    && (name.len() > 64
                        || !name
                            .chars()
                            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
                {
                    let alias = format!("lumen_alias_{index}");
                    aliases.insert(alias.clone(), name);
                    tool["name"] = json!(alias);
                }
            }
            let advertised = if code {
                vec![code_mode::definition_with_context(&tools, effort)]
            } else {
                tools.clone()
            };
            let (response, turn) = client.step(&history, &advertised, None, &mut emit).await?;
            if let Some((i, _)) = turn.usage {
                emit(Activity {
                    kind: "usage".into(),
                    text: i.to_string(),
                });
            }
            if !turn.text.is_empty() {
                text.push_str(&turn.text);
                emit(Activity {
                    kind: "replace".into(),
                    text: text.clone(),
                });
            }
            if let Some(error) = turn.error {
                return Err(error);
            }
            crate::api_wire::append_assistant(&input.account.provider, &mut history, &response);
            if turn.calls.is_empty() {
                if text.trim().is_empty() {
                    return Err("API returned no assistant text".into());
                }
                return Ok(text);
            }
            // Reject a repeated provider call ID before executing any action in that batch.
            for call in &turn.calls {
                if !call.id.is_empty() && !call_ids.insert(call.id.clone()) {
                    return Err("API repeated a tool call ID; no action from the repeated batch was executed".into());
                }
            }
            let mut results = vec![];
            let mut retained = false;
            let mut last_tool = String::new();
            for call in turn.calls {
                let name = aliases.get(&call.name).unwrap_or(&call.name);
                emit(Activity {
                    kind: "tool".into(),
                    text: name.clone(),
                });
                let mut result = if code && name == code_mode::TOOL {
                    if let Some(code) = call.args["code"].as_str() {
                        if sandbox.is_none() {
                            sandbox = Some(
                                code_mode::Session::new(code_cancel.clone())?.with_rlm(rlm.clone()),
                            );
                        }
                        sandbox
                            .as_ref()
                            .unwrap()
                            .dispatch(&input, browser, &hub, &tools, code, &mut emit)
                            .await
                            .0
                    } else {
                        code_mode::result("Code Mode requires a string in code", true)
                    }
                } else if let Some(script) = code
                    .then(|| code_mode::direct_script(name, &call.args, &tools))
                    .flatten()
                {
                    if sandbox.is_none() {
                        sandbox = Some(
                            code_mode::Session::new(code_cancel.clone())?.with_rlm(rlm.clone()),
                        );
                    }
                    sandbox
                        .as_ref()
                        .unwrap()
                        .dispatch(&input, browser, &hub, &tools, &script, &mut emit)
                        .await
                        .0
                } else if code || name == code_mode::TOOL {
                    code_mode::result("Tool was not advertised for this turn", true)
                } else {
                    api_tools::dispatch(&input, browser, &hub, name, &call.args, &mut emit).await
                };
                if policy.retains() {
                    retained |= rlm.retain_tool_text(name, &mut result);
                }
                last_tool.clone_from(name);
                results.push((call, result));
            }
            if let Some(notice) = policy.after_round(retained, &last_tool) {
                if let Some((_, result)) = results.last_mut() {
                    code_mode::append_notice(result, &notice.text);
                }
                emit(notice);
            }
            crate::api_wire::append_results(&input.account.provider, &mut history, results);
        }
        Err("API tool-step limit reached; continue explicitly".into())
    };
    let result = tokio::select! {biased;_=cancel.changed()=>Err("Cancelled".into()),r=run=>r};
    let cleanup = hub.get_mut().close().await;
    if result.is_ok() {
        cleanup?
    }
    result
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unleashed_effort_comes_only_from_the_plan_catalog() {
        let model = unleashed_model(
            "example",
            &json!({"reasoning_efforts":["off","low","high",null],"reasoning_default":"high"}),
        );
        assert_eq!(model.efforts, ["off", "low", "high"]);
        assert_eq!(crate::resolve_effort(&model, ""), "high");
        assert_eq!(crate::resolve_effort(&model, "off"), "off");
        assert!(crate::catalog::validate(&[model], Some("example"), "max").is_err());
        let plain = unleashed_model("plain", &json!({"reasoning_default":"high"}));
        assert!(plain.efforts.is_empty() && plain.default_effort.is_empty());
    }

    #[test]
    fn public_rate_switch_is_bounded_by_account_and_output_limit() {
        let c = Config {
            model: "sol".into(),
            auto_enabled: true,
            rates_confirmed: true,
            budget_usd: 2.,
            input_per_million: 2.,
            output_per_million: 10.,
            max_output_tokens: 4096,
        };
        let mut p = crate::intelligence::feeds::Profile {
            tools: Some(true),
            input: Some(2.),
            output: Some(9.),
            output_limit: Some(4096),
            ..Default::default()
        };
        let rates = |p: &crate::intelligence::feeds::Profile| {
            public_rates(&c, &Provider::Openaiapi, "astra", p)
        };
        assert_eq!(rates(&p).unwrap().model, "astra");
        assert!(public_rates(&c, &Provider::Anthropicapi, "astra", &p).is_none());
        p.output_limit = Some(1024);
        assert!(rates(&p).is_none());
        p.output_limit = Some(4096);
        p.input = Some(2.01);
        assert!(rates(&p).is_none());
        p.input = Some(1.);
        p.tiered = true;
        assert!(rates(&p).is_none());
        p.tiered = false;
        p.output = None;
        assert!(rates(&p).is_none());
    }
    #[test]
    fn cache_reads_are_cheaper_and_writes_cost_more_than_uncached_input() {
        let c = Config {
            input_per_million: 2.0,
            output_per_million: 10.0,
            ..Config::default()
        };
        let base = cost(&c, 1_000_000, 0).unwrap();
        let read = cached_cost(&c, 0, 1_000_000, 0, 0).unwrap();
        let write = cached_cost(&c, 0, 0, 1_000_000, 0).unwrap();
        assert_eq!(base, 2_000_000);
        assert_eq!(read, 200_000);
        assert_eq!(write, 2_500_000);
    }
    #[test]
    fn rlm_budget_reserves_only_the_bounded_output_and_requires_auto_consent() {
        let f = crate::test_support::Fixture::new();
        let mut config = Config {
            model: "test".into(),
            auto_enabled: false,
            budget_usd: 0.001,
            input_per_million: 1.,
            output_per_million: 10.,
            max_output_tokens: 4096,
            rates_confirmed: true,
        };
        let ledger = db(&f.root).unwrap();
        let save = |config: &Config| {
            ledger
                .execute(
                    "INSERT OR REPLACE INTO config VALUES('a',?)",
                    [serde_json::to_string(config).unwrap()],
                )
                .unwrap();
        };
        save(&config);
        assert!(reserve(&f.root, "a", "test", 10, (4096, 64), true).is_err());
        assert_eq!(spent(&ledger, "a").unwrap(), 0);
        config.auto_enabled = true;
        save(&config);
        let (_, _, bounded) = reserve(&f.root, "a", "test", 10, (4096, 64), true).unwrap();
        assert_eq!(bounded, 650);
        assert!(reserve(&f.root, "a", "test", 10, (4096, 64), true).is_err());
    }

    #[test]
    fn switching_requires_current_opt_in_on_every_reservation() {
        let f = crate::test_support::Fixture::new();
        bench_configure(&f.root, "a", "sol", 2., 10., 1.).unwrap();
        let mut c = config(&f.root, "a").unwrap();
        c.auto_enabled = true;
        db(&f.root)
            .unwrap()
            .execute(
                "UPDATE config SET value=? WHERE account='a'",
                [serde_json::to_string(&c).unwrap()],
            )
            .unwrap();
        let a = Account {
            id: "a".into(),
            name: "test".into(),
            provider: Provider::Openaiapi,
        };
        let data = json!({"updated":now(),"benchmark_at":0,"models":{"openai/astra":{"input":1.5,"output":9.0,"tools":true,"outputLimit":32768,"deprecated":false,"tiered":false}},"benchmarks":{}});
        std::fs::write(f.root.join("intelligence-feeds-v1.json"), data.to_string()).unwrap();
        let attempt = |auto| {
            reserve_for(
                &f.root,
                "a",
                "astra",
                100,
                (c.max_output_tokens, 64),
                auto,
                Some(&a),
            )
        };
        assert!(attempt(true).is_err());
        let mut settings = crate::settings::AppSettings {
            intelligence_online: true,
            intelligence_api_pricing: true,
            ..Default::default()
        };
        settings.save(&f.root).unwrap();
        assert!(attempt(false).is_err());
        assert_eq!(attempt(true).unwrap().1.output_per_million, 9.);
        assert_eq!(config(&f.root, "a").unwrap().model, "sol");
        settings.intelligence_online = false;
        settings.save(&f.root).unwrap();
        assert!(attempt(true).is_err());
    }
    #[test]
    fn reservations_are_durable_and_pricing_bound() {
        let f = crate::test_support::Fixture::new();
        let c = Config {
            model: "test".into(),
            auto_enabled: true,
            budget_usd: 0.1,
            input_per_million: 1.,
            output_per_million: 10.,
            max_output_tokens: 4096,
            rates_confirmed: true,
        };
        db(&f.root)
            .unwrap()
            .execute(
                "INSERT INTO config VALUES('a',?)",
                [serde_json::to_string(&c).unwrap()],
            )
            .unwrap();
        assert!(reserve(&f.root, "a", "wrong", 10, (4096, 4096), false).is_err());
        assert!(reserve(&f.root, "a", "test", 10, (4096, 4096), false).is_ok());
        assert!(reserve(&f.root, "a", "test", 10, (4096, 4096), false).is_ok());
        assert!(reserve(&f.root, "a", "test", 10, (4096, 4096), false).is_err());
        assert!(spent(&db(&f.root).unwrap(), "a").unwrap() > 80_000);
        assert!(reserve(&f.root, "a", "test", 10, (256, 256), false)
            .unwrap_err()
            .contains("output limit changed"));
        assert!(money(f64::NAN).is_err());
        assert!(money(-1.).is_err());
    }
    #[test]
    fn concurrent_reservations_cannot_overspend() {
        let f = crate::test_support::Fixture::new();
        let c = Config {
            model: "test".into(),
            auto_enabled: true,
            budget_usd: 0.1,
            input_per_million: 1.,
            output_per_million: 10.,
            max_output_tokens: 4096,
            rates_confirmed: true,
        };
        db(&f.root)
            .unwrap()
            .execute(
                "INSERT INTO config VALUES('a',?)",
                [serde_json::to_string(&c).unwrap()],
            )
            .unwrap();
        let handles = (0..8)
            .map(|_| {
                let root = f.root.clone();
                std::thread::spawn(move || {
                    reserve(&root, "a", "test", 10, (4096, 4096), true).is_ok()
                })
            })
            .collect::<Vec<_>>();
        assert_eq!(
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .filter(|ok| *ok)
                .count(),
            2
        );
        assert!(spent(&db(&f.root).unwrap(), "a").unwrap() <= 100_000);
    }
}
