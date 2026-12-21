use super::{Catalog, Profile};
use lumen_models::{now, AutoPolicy, ModelInfo, Provider};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Strategy {
    Conservative,
    #[default]
    Balanced,
    Experimental,
}

#[derive(Default, Serialize, Deserialize)]
pub struct Registry {
    #[serde(default)]
    pub probes: BTreeMap<String, i64>,
    pub seen: BTreeMap<String, i64>,
    pub samples: Vec<Sample>,
    pub history: Vec<Decision>,
    pub blocked: BTreeSet<String>,
    pub error: Option<String>,
    pub bench_error: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Sample {
    pub at: i64,
    pub model: String,
    pub category: String,
    pub effort: String,
    pub tier: i32,
    pub synthetic: bool,
    pub ok: bool,
    pub verified: bool,
    pub ms: u64,
    pub usd: Option<f64>,
}
#[derive(Serialize, Deserialize, Clone)]
pub struct Decision {
    pub at: i64,
    pub model: String,
    pub previous: String,
    pub category: String,
    pub reason: String,
}
pub fn key(p: &Provider, id: &str) -> String {
    format!("{}/{id}", p.id())
}
#[derive(Default)]
pub struct Evidence {
    pub profile: Profile,
    attempts: usize,
    passed: usize,
    quiz: Option<bool>,
    speed: Option<f64>,
    cost: Option<f64>,
    blocked: bool,
}
impl Evidence {
    fn quality(&self, category: &str) -> Option<f64> {
        if matches!(category, "edit" | "review" | "refactor" | "git") {
            self.profile.coding
        } else {
            self.profile.intelligence
        }
    }
    // Wilson interval, not raw percentages from tiny samples.
    fn interval(&self, z: f64) -> (f64, f64) {
        if self.attempts == 0 {
            return (0., 1.);
        }
        let n = self.attempts as f64;
        let p = self.passed as f64 / n;
        let center = p + z * z / (2. * n);
        let width = z * ((p * (1. - p) + z * z / (4. * n)) / n).sqrt();
        (
            (center - width) / (1. + z * z / n),
            (center + width) / (1. + z * z / n),
        )
    }
}
pub struct Context<'a> {
    pub category: &'a str,
    pub tier: i32,
    pub policy: &'a AutoPolicy,
    pub learning: bool,
    pub strategy: Strategy,
    pub feed: Catalog,
}
impl Context<'_> {
    pub fn evidence(&self, r: &Registry, p: &Provider, m: &ModelInfo, effort: &str) -> Evidence {
        let id = key(p, m.resolved_model());

        let mut e = Evidence {
            profile: self.feed.lookup(p, m.resolved_model()),
            blocked: r.blocked.contains(&id),
            ..Default::default()
        };
        let mut durations = vec![];
        let mut spend = 0.;
        let mut billed = 0;
        let mut matched = 0;
        let cutoff = now() - 30 * 86400000;
        for s in r
            .samples
            .iter()
            .rev()
            .filter(|s| s.at >= cutoff && s.model == id && s.category == self.category)
        {
            if s.synthetic {
                e.quiz.get_or_insert(s.ok);
                continue;
            }
            if !self.learning || s.tier != self.tier || s.effort != effort {
                continue;
            }
            matched += 1;
            if s.verified {
                e.attempts += 1;
                e.passed += usize::from(s.ok);
            }
            if s.ok {
                durations.push(s.ms);
            }
            if let Some(cost) = s.usd {
                spend += cost;
                billed += 1;
            }
            if durations.len() >= 30 {
                break;
            }
        }
        if durations.len() >= 8 {
            durations.sort_unstable();
            e.speed = Some(durations[durations.len() / 2] as f64);
            if billed == matched {
                e.cost = Some(spend / durations.len() as f64);
            }
        }
        e
    }
    pub fn compare(
        &self,
        base: &Evidence,
        next: &Evidence,
        api: bool,
        same_tier: bool,
    ) -> Option<(i32, &'static str)> {
        if next.blocked
            || next.profile.deprecated
            || next.profile.tools == Some(false)
            || next
                .profile
                .context
                .zip(base.profile.context)
                .is_some_and(|(new, old)| new < old)
            || (base.profile.reasoning == Some(true) && next.profile.reasoning == Some(false))
        {
            return None;
        }
        let (z, margin, min) = match self.strategy {
            Strategy::Conservative => (1.96, 8., 12),
            Strategy::Balanced => (1.64, 5., 8),
            Strategy::Experimental => (1.28, 3., 5),
        };
        let observed = base.attempts >= min && next.attempts >= min;
        let (lo, hi) = base.interval(z);
        let (new_lo, new_hi) = next.interval(z);
        if observed && new_hi < lo {
            return None;
        }
        let better = observed && new_lo > hi;
        let delta = next
            .quality(self.category)
            .zip(base.quality(self.category))
            .map(|(n, b)| n - b);
        let savings = next.cost.zip(base.cost).or_else(|| {
            let (n, b) = (&next.profile, &base.profile);
            Some((n.input? + n.output?, b.input? + b.output?))
        });
        if api && savings.is_none_or(|(n, b)| n > b) {
            return None;
        }

        if better {
            return Some((
                100 + (new_lo * 50.) as i32,
                if base.passed * 2 < base.attempts {
                    "regression"
                } else {
                    "quality"
                },
            ));
        }
        if next.quiz == Some(false) && base.quiz == Some(true) {
            return None;
        }
        if let Some(gain) = delta {
            if gain >= margin
                && (!matches!(self.strategy, Strategy::Conservative) || next.quiz == Some(true))
            {
                return Some((50 + gain as i32, "benchmark"));
            }
            if gain < 0. {
                return None;
            }
        }
        let comparable = delta.is_some() || (observed && new_lo >= lo && new_hi >= hi);
        if comparable && api && savings.is_some_and(|(n, b)| n <= 0.85 * b && b > 0.) {
            return Some((40, "cost"));
        }
        if comparable
            && same_tier
            && *self.policy != AutoPolicy::Quality
            && next.speed.zip(base.speed).is_some_and(|(n, b)| n < 0.8 * b)
        {
            return Some((30, "speed"));
        }
        if same_tier
            && next.quiz == Some(true)
            && base.quiz == Some(false)
            && matches!(self.strategy, Strategy::Experimental)
        {
            return Some((10, "benchmark"));
        }
        None
    }
}
