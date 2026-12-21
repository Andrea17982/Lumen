//! Advisory public metadata. No prompt, project, account, model ID or provider
//! credential goes to either service. Only the API reservation path can authorize spend.
use crate::models::{now, Provider};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

const HOUR: i64 = 3_600_000;
const MODELS: &str = "https://models.dev/api.json";
const AA: &str = "https://artificialanalysis.ai/api/v2/language/models/free";
const LIMIT: usize = 24 * 1024 * 1024;
const CACHE: &str = "intelligence-feeds-v1.json";

#[derive(Clone, Default, Serialize, Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Profile {
    pub input: Option<f64>,
    pub output: Option<f64>,
    pub cache_read: Option<f64>,
    #[serde(default)]
    pub cache_write: Option<f64>,
    #[serde(default)]
    pub output_limit: Option<u64>,
    pub tools: Option<bool>,
    pub reasoning: Option<bool>,
    pub context: Option<u64>,
    pub deprecated: bool,
    pub tiered: bool,
    pub coding: Option<f64>,
    pub intelligence: Option<f64>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Data {
    updated: i64,
    benchmark_at: i64,
    models: HashMap<String, Profile>,
    benchmarks: HashMap<String, Profile>,
}

#[derive(Default, Clone)]
pub(crate) struct Catalog(Arc<Data>);

// A daemon serves a single data root. Keep the root in the key for isolation.
static MEMORY: Mutex<Option<(PathBuf, Catalog)>> = Mutex::new(None);
struct Attempt {
    root: PathBuf,
    finished: std::time::Instant,
    result: Result<(), String>,
}

static REFRESH: tokio::sync::Mutex<Option<Attempt>> = tokio::sync::Mutex::const_new(None);

fn age(timestamp: i64) -> i64 {
    now()
        .checked_sub(timestamp)
        .filter(|n| *n >= 0)
        .unwrap_or(i64::MAX)
}

impl Catalog {
    pub(crate) fn load(root: &Path) -> Self {
        let mut slot = MEMORY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((path, catalog)) = slot.as_ref() {
            if path == root {
                return catalog.clone();
            }
        }
        let path = root.join(CACHE);
        let catalog = fs::symlink_metadata(&path)
            .ok()
            .filter(|m| m.is_file() && m.len() <= LIMIT as u64)
            .and_then(|_| fs::read(path).ok())
            .and_then(|bytes| serde_json::from_slice::<Data>(&bytes).ok())
            .map(|data| Catalog(Arc::new(data)))
            .unwrap_or_default();
        *slot = Some((root.to_owned(), catalog.clone()));
        catalog
    }

    pub(crate) fn status(&self) -> Value {
        json!({
            "updatedAt":self.0.updated,
            "benchmarkAt":self.0.benchmark_at,
            "models":self.0.models.len(),
            "benchmarks":self.0.benchmarks.len(),
            "stale":age(self.0.updated) >= 48*HOUR,
            "benchmarkStale":age(self.0.benchmark_at) >= 7*24*HOUR,
        })
    }

    pub(crate) fn lookup(&self, provider: &Provider, id: &str) -> Profile {
        let lab = match provider {
            Provider::Gpt | Provider::Openaiapi => "openai",
            Provider::Claude | Provider::Anthropicapi => "anthropic",
            Provider::Antigravity | Provider::Googleapi => "google",
            _ => return Profile::default(),
        };
        let id = id.strip_prefix("models/").unwrap_or(id);
        let key = format!("{lab}/{id}");
        let mut profile = if age(self.0.updated) < 48 * HOUR {
            self.0.models.get(&key).cloned().unwrap_or_default()
        } else {
            Profile::default()
        };
        // AA uses hyphens for decimal separators. Never strip a release date,
        // reasoning variant or quantization suffix to guess an equivalent.
        if age(self.0.benchmark_at) < 7 * 24 * HOUR {
            if let Some(score) = self.0.benchmarks.get(&key.replace('.', "-")) {
                profile.coding = score.coding;
                profile.intelligence = score.intelligence;
            }
        }
        profile
    }
}

fn number(value: &Value, max: f64) -> Option<f64> {
    value.as_f64().filter(|v| (0.0..=max).contains(v))
}

fn models(value: &Value) -> HashMap<String, Profile> {
    let mut result = HashMap::new();
    for lab in ["openai", "anthropic", "google"] {
        let Some(list) = value[lab]["models"].as_object() else {
            continue;
        };
        for (id, model) in list.iter().take(2000) {
            if id.is_empty() || id.len() > 160 || model["id"].as_str() != Some(id.as_str()) {
                continue;
            }
            let cost = &model["cost"];
            let profile = Profile {
                input: number(&cost["input"], 100_000.0),
                output: number(&cost["output"], 100_000.0),
                cache_read: number(&cost["cache_read"], 100_000.0),
                cache_write: number(&cost["cache_write"], 100_000.0),
                output_limit: model["limit"]["output"].as_u64().filter(|n| *n > 0),
                tools: model["tool_call"].as_bool(),
                reasoning: model["reasoning"].as_bool(),
                context: model["limit"]["context"].as_u64().filter(|n| *n > 0),
                deprecated: model["status"] == "deprecated",
                // Refuse to treat a new pricing scheme as flat-rate. Preserve
                // the base rates for display even when Auto must skip an ID.
                tiered: cost.as_object().is_none_or(|fields| {
                    fields.iter().any(|(k, v)| {
                        !matches!(
                            k.as_str(),
                            "input" | "output" | "cache_read" | "cache_write"
                        ) || number(v, 100_000.).is_none()
                    })
                }),
                ..Profile::default()
            };
            if profile.input.is_some() || profile.context.is_some() || profile.tools.is_some() {
                result.insert(format!("{lab}/{id}"), profile);
            }
        }
    }
    result
}

fn benchmarks(value: &Value) -> HashMap<String, Profile> {
    let mut result = HashMap::new();
    for item in value["data"].as_array().into_iter().flatten().take(10_000) {
        let creator = &item["model_creator"];
        let lab = creator["slug"]
            .as_str()
            .or_else(|| creator["name"].as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let lab = match lab.as_str() {
            "openai" | "anthropic" | "google" => lab.as_str(),
            "google deepmind" | "google-deepmind" => "google",
            _ => continue,
        };
        let Some(id) = item["slug"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 160)
        else {
            continue;
        };
        let eval = &item["evaluations"];
        let coding = number(&eval["artificial_analysis_coding_index"], 100.);
        let intelligence = number(&eval["artificial_analysis_intelligence_index"], 100.);
        if coding.is_some() || intelligence.is_some() {
            result.insert(
                format!("{lab}/{}", id.replace('.', "-")),
                Profile {
                    coding,
                    intelligence,
                    ..Profile::default()
                },
            );
        }
    }
    result
}

// Publish only a complete set from one index version, never a partial refresh.
#[derive(Default)]
struct Pages {
    scores: HashMap<String, Profile>,
    version: Option<f64>,
    total: Option<u64>,
}
impl Pages {
    fn append(&mut self, page: u64, value: &Value) -> Option<bool> {
        let meta = &value["pagination"];
        let total = meta["total_pages"].as_u64()?;
        let version = value["intelligence_index_version"].as_f64()?;
        if total > 10
            || page > total
            || meta["page"].as_u64()? != page
            || meta["has_more"].as_bool()? != (page < total)
            || *self.total.get_or_insert(total) != total
            || *self.version.get_or_insert(version) != version
            || value["data"].as_array()?.is_empty()
        {
            return None;
        }
        self.scores.extend(benchmarks(value));
        Some(page == total)
    }
}
async fn indices(key: &str) -> Option<HashMap<String, Profile>> {
    let mut pages = Pages::default();
    for page in 1..=10 {
        let response = get(AA, Some((key, page))).await?;
        if pages.append(page, &response)? {
            return Some(pages.scores);
        }
    }
    None
}

async fn get(url: &'static str, key: Option<(&str, u64)>) -> Option<Value> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .https_only(true)
        .no_proxy()
        .timeout(Duration::from_secs(30))
        .build()
        .ok()?;
    let mut request = client.get(url);
    if let Some((key, page)) = key {
        if url != AA {
            return None;
        }
        let mut secret = reqwest::header::HeaderValue::from_str(key).ok()?;
        secret.set_sensitive(true);
        request = request.query(&[("page", page)]).header("x-api-key", secret);
    }
    let mut response = request.send().await.ok()?;
    if !response.status().is_success()
        || response
            .content_length()
            .is_some_and(|size| size > LIMIT as u64)
    {
        return None;
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > LIMIT - bytes.len() {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    tokio::task::spawn_blocking(move || serde_json::from_slice(&bytes).ok())
        .await
        .ok()?
}

fn save(root: &Path, data: Data) -> Result<(), String> {
    let temp = root.join(format!(".feeds-{}.tmp", uuid::Uuid::new_v4()));
    let bytes = serde_json::to_vec(&data).map_err(|_| "Invalid feed data")?;
    if bytes.len() > LIMIT {
        return Err("Feed cache too large".into());
    }
    if let Err(error) = fs::write(&temp, bytes).and_then(|_| fs::rename(&temp, root.join(CACHE))) {
        let _ = fs::remove_file(temp);
        return Err(format!("Cannot save Intelligence feeds ({})", error.kind()));
    }
    *MEMORY.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((root.to_owned(), Catalog(Arc::new(data))));
    Ok(())
}

pub(crate) async fn refresh(root: &Path, force: bool) -> Result<(), String> {
    let mut previous = REFRESH.lock().await;
    if let Some(last) = previous.as_ref() {
        let hold = if !force && last.result.is_err() {
            1800
        } else {
            30
        };
        if last.root == root && last.finished.elapsed().as_secs() < hold {
            return last.result.clone();
        }
    }
    let data = Catalog::load(root).0;
    let prices = force || age(data.updated) >= 12 * HOUR;
    let scores = (force || age(data.benchmark_at) >= 24 * HOUR)
        && std::env::var_os("ARTIFICIAL_ANALYSIS_API_KEY").is_some_and(|s| !s.is_empty());
    if !prices && !scores {
        return Ok(());
    }
    let result = download(root, (*data).clone(), prices, scores).await;
    *previous = Some(Attempt {
        root: root.into(),
        finished: std::time::Instant::now(),
        result: result.clone(),
    });
    result
}

async fn download(root: &Path, mut data: Data, prices: bool, scores: bool) -> Result<(), String> {
    let mut changed = false;
    let mut errors = Vec::new();
    if prices {
        let current = get(MODELS, None)
            .await
            .as_ref()
            .map(models)
            .unwrap_or_default();
        if current.is_empty() {
            errors.push("Models.dev unavailable")
        } else {
            data.models = current;
            data.updated = now();
            changed = true;
        }
    }
    if scores {
        if let Some(key) = std::env::var("ARTIFICIAL_ANALYSIS_API_KEY")
            .ok()
            .filter(|k| !k.trim().is_empty())
        {
            let current = tokio::time::timeout(Duration::from_secs(60), indices(&key))
                .await
                .ok()
                .flatten()
                .unwrap_or_default();
            if current.is_empty() {
                errors.push("Artificial Analysis unavailable")
            } else {
                data.benchmarks = current;
                data.benchmark_at = now();
                changed = true;
            }
        }
    }
    if changed {
        save(root, data)?
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Data {
        Data {
            updated: now(),
            benchmark_at: now(),
            models: models(&json!({"openai":{"models":{
                "gpt-6.2-sol":{"id":"gpt-6.2-sol","cost":{"input":3,"output":12,"cache_read":0.25,"tiers":[{}]},"reasoning":true,"tool_call":true,"limit":{"context":200000}},
                "wrong":{"id":"other","cost":{"input":1}},
                "bad":{"id":"bad","cost":{"input":-1}}
            }}})),
            benchmarks: benchmarks(
                &json!({"data":[{"slug":"gpt-6-2-sol","model_creator":{"name":"OpenAI"},"evaluations":{"artificial_analysis_intelligence_index":65,"artificial_analysis_coding_index":150}}]}),
            ),
        }
    }

    #[test]
    fn free_index_requires_complete_consistent_pages() {
        let mut pages = Pages::default();
        let response = |page: u64, version: u64| {
            json!({
                "intelligence_index_version":version,
                "pagination":{"page":page,"total_pages":2,"has_more":page==1},
                "data":[{"slug":format!("sol-{page}"),"model_creator":{"name":"OpenAI"},
                    "evaluations":{"artificial_analysis_coding_index":80}}]
            })
        };
        assert_eq!(pages.append(1, &response(1, 5)), Some(false));
        assert_eq!(pages.append(2, &response(1, 5)), None);
        assert_eq!(pages.append(2, &response(2, 6)), None);
        assert_eq!(pages.append(2, &response(2, 5)), Some(true));
        assert_eq!(pages.scores.len(), 2);
    }

    #[test]
    fn exact_provider_only_and_no_guessed_variants() {
        let c = Catalog(Arc::new(fixture()));
        assert_eq!(c.status()["models"], 1);
        let p = c.lookup(&Provider::Gpt, "gpt-6.2-sol");
        assert_eq!(p.input, Some(3.));
        assert!(p.tiered);
        assert_eq!(p.intelligence, Some(65.));
        assert!(p.coding.is_none());
        assert!(c
            .lookup(&Provider::Claude, "gpt-6.2-sol")
            .intelligence
            .is_none());
        assert!(c
            .lookup(&Provider::Openaiapi, "gpt-6.2-sol-high")
            .input
            .is_none());
    }

    #[test]
    fn public_rates_reject_nonstandard_pricing() {
        let rows = models(&json!({"anthropic":{"models":{
            "flat":{"id":"flat","limit":{"output":4096},"cost":{"input":3,"output":15,"cache_write":3.75}},
            "variant":{"id":"variant","cost":{"input":3,"output":15,"regional_fee":1}},
            "bad":{"id":"bad","cost":{"input":3,"output":15,"cache_write":-1}}
        }}}));
        let flat = &rows["anthropic/flat"];
        assert_eq!(flat.output_limit, Some(4096));
        assert_eq!(flat.cache_write, Some(3.75));
        assert!(!flat.tiered);
        assert!(rows["anthropic/variant"].tiered);
        assert!(rows["anthropic/bad"].tiered);
    }

    #[test]
    fn stale_prices_expire_before_benchmarks() {
        let mut d = fixture();
        d.updated -= 48 * HOUR;
        let c = Catalog(Arc::new(d));
        let p = c.lookup(&Provider::Gpt, "gpt-6.2-sol");
        assert!(p.input.is_none());
        assert_eq!(p.intelligence, Some(65.));
        assert_eq!(age(i64::MAX), i64::MAX);
    }

    #[test]
    fn disk_cache_survives_restart_and_handles_invalid_data() {
        let root = std::env::temp_dir().join(crate::models::id());
        fs::create_dir(&root).unwrap();
        fs::write(root.join(CACHE), b"invalid").unwrap();
        assert_eq!(Catalog::load(&root).status()["models"], 0);
        save(&root, fixture()).unwrap();
        save(&root, fixture()).unwrap();
        *MEMORY.lock().unwrap() = None;
        assert_eq!(Catalog::load(&root).status()["models"], 1);
        fs::remove_dir_all(&root).unwrap();
    }
}
