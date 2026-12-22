//! Local model evidence. Only provider catalogs grant availability; feeds are advisory.
mod bench;
pub(crate) use lumen_intelligence as feeds;
mod rank;
mod repair;
pub(crate) use repair::Repair;
#[cfg(test)]
mod tests;

use crate::{models::*, settings::AppSettings, Core, CoreRef};
use rusqlite::OptionalExtension;

use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

pub(crate) use rank::choose;

pub use lumen_intelligence::rank::Strategy;
use lumen_intelligence::rank::{key, Decision, Registry, Sample};

/// One cache per daemon. Acquire this lock before the store lock. Never retain
/// a failed write in memory, even when SQLite reports an error on commit.
fn cached(core: &Core) -> Result<std::sync::MutexGuard<'_, Option<Registry>>, String> {
    let mut slot = core
        .intelligence
        .lock()
        .map_err(|_| "Intelligence cache unavailable")?;
    if slot.is_none() {
        let raw: Option<String> = core.store.with(|db| {
            db.query_row("SELECT data FROM intelligence WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()
        })?;
        *slot = Some(match raw {
            None => Registry::default(),
            Some(raw) => serde_json::from_str(&raw).map_err(|_| "Invalid Intelligence data")?,
        });
    }
    Ok(slot)
}
fn read<T>(core: &Core, f: impl FnOnce(&Registry) -> T) -> Result<T, String> {
    let slot = cached(core)?;
    Ok(f(slot.as_ref().expect("loaded registry")))
}
fn persist<T>(core: &Core, f: impl FnOnce(&mut Registry) -> T) -> Result<T, String> {
    let mut slot = cached(core)?;
    let mut state = slot.take().expect("loaded registry");
    let result = f(&mut state);
    state
        .samples
        .drain(..state.samples.len().saturating_sub(2000));
    state.history.truncate(80);
    let data = serde_json::to_string(&state).map_err(|e| e.to_string())?;
    core.store
        .with(|db| db.execute("INSERT OR REPLACE INTO intelligence VALUES(1,?)", [data]))?;
    *slot = Some(state);
    Ok(result)
}
fn update(core: &Core, f: impl FnOnce(&mut Registry)) {
    if let Err(e) = persist(core, f) {
        eprintln!("Lumen Intelligence: {e}");
    }
}
fn named(m: &ModelInfo) -> bool {
    !matches!(m.resolved_model(), "" | "auto" | "default") && m.resolved_model().len() <= 160
}
pub(crate) fn discover(core: &Core, a: &Account, models: &[ModelInfo]) {
    if !core.settings.lock().is_ok_and(|s| s.intelligence) {
        return;
    }
    let at = now();
    // A cached catalog can be consulted many times in a single turn.
    if read(core, |r| {
        models.iter().filter(|m| named(m)).take(512).all(|m| {
            r.seen
                .get(&key(&a.provider, m.resolved_model()))
                .is_some_and(|last| (0..300_000).contains(&(at - last)))
        })
    })
    .unwrap_or(false)
    {
        return;
    }
    update(core, |r| {
        r.seen.retain(|_, t| at - *t < 90 * 86400000);
        for m in models.iter().filter(|m| named(m)).take(512) {
            if r.seen.len() < 2048 || r.seen.contains_key(&key(&a.provider, m.resolved_model())) {
                r.seen.insert(key(&a.provider, m.resolved_model()), at);
            }
        }
    })
}
pub(crate) fn proposed(core: &Core, d: Decision) {
    update(core, |r| {
        if r.history
            .iter()
            .find(|h| h.category == d.category && h.previous == d.previous)
            .is_none_or(|h| h.model != d.model || h.reason != d.reason || d.at - h.at > 86400000)
        {
            r.history.insert(0, d);
        }
    })
}
pub(crate) struct Observation {
    model: String,
    category: String,
    tier: i32,
    effort: String,
}
impl Observation {
    pub fn begin(
        core: &Core,
        plan: &Plan,
        models: &[ModelInfo],
        request: &str,
        tier: i32,
    ) -> Option<Self> {
        let prefs = core.settings.lock().ok()?;
        if !prefs.intelligence || !prefs.intelligence_learning {
            return None;
        }
        let m = models
            .iter()
            .find(|m| Some(&m.id) == plan.model.as_ref() && named(m))?;
        Some(Self {
            model: key(&plan.provider, m.resolved_model()),
            category: crate::router::task_kind(request).into(),
            tier,
            effort: plan.effort.clone(),
        })
    }
    pub fn finish(self, core: &Core, out: &Message, checks: Option<bool>, elapsed: u64) {
        if !core
            .settings
            .lock()
            .is_ok_and(|s| s.intelligence && s.intelligence_learning)
        {
            return;
        }
        let mut usd = None;
        let mut pending = BTreeSet::new();
        for a in out.activity.iter().filter(|a| a.kind == "api-cost") {
            if let Ok(v) = serde_json::from_str::<Value>(&a.text) {
                let Some(id) = v["requestId"].as_str() else {
                    continue;
                };
                if v["status"] == "reserved" {
                    pending.insert(id.to_owned());
                }
                if v["status"] == "reported" {
                    pending.remove(id);
                    if let Some(cost) = v["estimatedUsd"].as_f64() {
                        *usd.get_or_insert(0.0) += cost;
                    }
                }
            }
        }
        let verified = checks.is_some();
        let ok = !out.text.trim().is_empty() && checks.unwrap_or(true);
        update(core, |r| {
            r.samples.push(Sample {
                at: now(),
                model: self.model,
                category: self.category,
                tier: self.tier,
                effort: self.effort,
                synthetic: false,
                ok,
                verified,
                ms: elapsed,
                usd: if pending.is_empty() { usd } else { None },
            })
        })
    }
}
#[crate::command]
pub fn intelligence_status(core: CoreRef<'_>) -> Result<Value, String> {
    let online = core.settings.lock().is_ok_and(|s| s.intelligence_online);
    let feed = feeds::Catalog::load(&core.root);
    read(&core, |r| {
        let mut counts = BTreeMap::new();
        for s in &r.samples {
            let c = counts.entry(&s.model).or_insert([0u32; 3]);
            if s.synthetic {
                c[2] += 1;
            } else {
                c[0] += 1;
                c[1] += u32::from(s.ok);
            }
        }
        let models=r.seen.keys().filter_map(|k|{
            let (p,id)=k.split_once('/')?;
            let profile=feed.lookup(&Provider::from_id(p)?,id);
            let [runs,successes,tests]=counts.get(k).copied().unwrap_or_default();
            Some(json!({"model":k,"runs":runs,"successes":successes,"tests":tests,"input":profile.input,"output":profile.output,"coding":profile.coding}))
        }).collect::<Vec<_>>();
        json!({"feed":feed.status(),"error":r.error.as_ref().filter(|_|online).or(r.bench_error.as_ref()),"history":r.history,"blocked":r.blocked,"models":models})
    })
}
#[crate::command]
pub fn intelligence_reset(core: CoreRef<'_>) -> Result<(), String> {
    let mut slot = core
        .intelligence
        .lock()
        .map_err(|_| "Intelligence cache unavailable")?;
    core.store
        .with(|db| db.execute("DELETE FROM intelligence", []))?;
    *slot = None;
    Ok(())
}
#[crate::command]
pub fn intelligence_rollback(core: CoreRef<'_>, model: String) -> Result<(), String> {
    persist(&core, |r| {
        if !r.history.iter().any(|d| d.model == model) {
            return Err("Unknown promotion".to_string());
        }
        r.blocked.insert(model);
        Ok(())
    })?
}
async fn refresh(core: &Core, force: bool) -> Result<(), String> {
    if !core
        .settings
        .lock()
        .is_ok_and(|s| s.intelligence && s.intelligence_online)
    {
        return Err("Online updates disabled".into());
    }
    let result = feeds::refresh(&core.root, force).await;
    if read(core, |r| r.error.clone())? != result.clone().err() {
        update(core, |r| r.error = result.clone().err());
    }
    result
}
#[crate::command]
pub async fn intelligence_refresh(core: CoreRef<'_>) -> Result<(), String> {
    refresh(&core, true).await
}

fn reserve(core: &Core, limit: u8) -> Result<bool, String> {
    let day = now() / 86400000;
    core.store.with(|db| {
        db.execute(
            "INSERT OR IGNORE INTO intelligence_budget VALUES(?,0)",
            [day],
        )?;
        db.execute(
            "UPDATE intelligence_budget SET used=used+1 WHERE day=? AND used<?",
            rusqlite::params![day, limit.min(10)],
        )
        .map(|n| n == 1)
    })
}
async fn evaluate(core: &Core, prefs: &AppSettings) -> Result<(), String> {
    if prefs.intelligence_benchmarks == 0 || !core.jobs.lock().is_ok_and(|j| j.is_empty()) {
        return Ok(());
    }
    let Ok(_permit) = core.inference.try_acquire() else {
        return Ok(());
    };
    let recent = read(core, |r| r.probes.clone())?;
    let usage = crate::read_usage(core)?;
    let mut candidates = Vec::new();
    for a in core
        .store
        .accounts()?
        .into_iter()
        .filter(|a| bench::supported(&a.provider))
    {
        if core.limits.cooling(&a.id, now())
            || core.logins.recent(&a.id) == Some(true)
            || usage.iter().any(|u| {
                u.account_id == a.id
                    && crate::router::usage_pressure(u, now()).is_some_and(|p| p >= 1000.0)
            })
        {
            continue;
        }
        // Never initiate a login or discovery solely for a background quiz.
        if !core.catalogs.lock().is_ok_and(|c| {
            c.get(&a.id)
                .is_some_and(|(at, _)| at.elapsed().as_secs() < 300)
        }) {
            continue;
        }
        let Ok(models) = crate::models_for(core, &a, false, None).await else {
            continue;
        };
        for m in models.into_iter().filter(named) {
            if matches!(m.id.as_str(), "default" | "auto") || !crate::ollama::valid_model(&m.id) {
                continue;
            }
            let model = key(&a.provider, m.resolved_model());
            let last = recent.get(&model).copied().unwrap_or_default();
            if now() - last > 7 * 86400000 {
                candidates.push((last, model, a.clone(), m.id));
            }
        }
    }
    let Some((_, model, a, id)) = candidates.into_iter().min_by_key(|c| c.0) else {
        return Ok(());
    };
    let limit = core
        .settings
        .lock()
        .ok()
        .filter(|s| s.intelligence)
        .map_or(0, |s| s.intelligence_benchmarks);
    if !reserve(core, limit)? {
        return Ok(());
    }
    persist(core, |r| {
        r.probes.retain(|_, at| now() - *at < 7 * 86400000);
        r.probes.insert(model.clone(), now());
    })?;
    let results = bench::run(&core.root, &a, &id).await?;
    if core
        .settings
        .lock()
        .is_ok_and(|s| s.intelligence && s.intelligence_benchmarks > 0)
    {
        update(core, |r| {
            r.bench_error = None;
            for (category, ok) in results {
                r.samples.push(Sample {
                    at: now(),
                    model: model.clone(),
                    category: category.into(),
                    synthetic: true,
                    ok,
                    verified: true,
                    tier: 0,
                    effort: String::new(),
                    ms: 0,
                    usd: None,
                });
            }
        })
    }
    Ok(())
}
pub(crate) fn start(core: &Arc<Core>) {
    let weak = Arc::downgrade(core);
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let Some(core) = weak.upgrade() else { break };
            if core.stopping.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            let Ok(prefs) = core.settings.lock().map(|s| s.clone()) else {
                continue;
            };
            if !prefs.intelligence {
                continue;
            }
            if prefs.intelligence_online {
                let _ = refresh(&core, false).await;
            }
            if evaluate(&core, &prefs).await.is_err() {
                update(&core, |r| {
                    r.bench_error = Some("Synthetic evaluation unavailable".into())
                });
            }
        }
    });
}
