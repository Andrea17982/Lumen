use super::*;
use crate::{resolve_effort, router};
use feeds::Profile;

#[derive(Default)]
struct Evidence {
    profile: Profile,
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
struct Context<'a> {
    category: &'a str,
    tier: i32,
    effort: &'a str,
    policy: &'a AutoPolicy,
    prefs: &'a AppSettings,
    feed: feeds::Catalog,
}
impl Context<'_> {
    fn evidence(&self, r: &Registry, p: &Provider, m: &ModelInfo) -> Evidence {
        let id = key(p, m.resolved_model());
        let effort = resolve_effort(m, self.effort);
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
            if !self.prefs.intelligence_learning || s.tier != self.tier || s.effort != effort {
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
    fn compare(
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
        let (z, margin, min) = match self.prefs.intelligence_strategy {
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
                && (!matches!(self.prefs.intelligence_strategy, Strategy::Conservative)
                    || next.quiz == Some(true))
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
            && matches!(self.prefs.intelligence_strategy, Strategy::Experimental)
        {
            return Some((10, "benchmark"));
        }
        None
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn choose(
    core: &Core,
    account: &Account,
    base: &ModelInfo,
    models: &[ModelInfo],
    category: &str,
    tier: i32,
    effort: &str,
    policy: &AutoPolicy,
) -> Option<(ModelInfo, Decision)> {
    let prefs = core.settings.lock().ok()?.clone();
    if !prefs.intelligence
        || matches!(
            account.provider,
            Provider::Opencode | Provider::Cursor | Provider::Droid
        )
        || !named(base)
    {
        return None;
    }
    let ctx = Context {
        category,
        tier,
        effort,
        policy,
        prefs: &prefs,
        feed: if prefs.intelligence_online {
            feeds::Catalog::load(&core.root)
        } else {
            Default::default()
        },
    };
    let p = &account.provider;
    let config = if p.is_api() {
        Some(crate::api::config(&core.root, &account.id).ok()?)
    } else {
        None
    };
    registry(core, false, |r| {
        let mut original = ctx.evidence(r, p, base);
        if let Some(cfg) = config {
            original.profile.input = Some(cfg.input_per_million);
            original.profile.output = Some(cfg.output_per_million);
        }
        let grade = router::effort_grade(&resolve_effort(base, effort));
        let (_, reason, m) = models
            .iter()
            .filter(|m| {
                named(m)
                    && m.resolved_model() != base.resolved_model()
                    && router::effort_grade(&resolve_effort(m, effort)) >= grade
            })
            .filter_map(|m| {
                let next = ctx.evidence(r, p, m);
                let same = router::model_tier(m) == router::model_tier(base);
                if !same && *policy == AutoPolicy::Budget && !p.is_api() {
                    return None;
                }
                let (score, why) = ctx.compare(&original, &next, p.is_api(), same)?;
                // A previously unknown family still triggers the retained-difficulty
                // confirmation. Never infer a downgrade from price or a quiz alone.
                if router::model_tier(m) < tier.min(router::model_tier(base))
                    && (score < 50 || router::model_tier(m) != 1)
                {
                    return None;
                }
                Some((score, why, m))
            })
            .max_by_key(|(score, _, m)| (*score, m.is_default))?;
        Some((
            m.clone(),
            Decision {
                at: now(),
                model: key(p, m.resolved_model()),
                previous: key(p, base.resolved_model()),
                category: category.into(),
                reason: reason.into(),
            },
        ))
    })
    .ok()
    .flatten()
}
