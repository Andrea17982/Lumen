use super::*;
use crate::{resolve_effort, router};
use lumen_intelligence::rank::Context;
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
            Provider::Opencode | Provider::Unleashedapi | Provider::Cursor | Provider::Droid
        )
        || !named(base)
    {
        return None;
    }
    let ctx = Context {
        category,
        tier,
        policy,
        learning: prefs.intelligence_learning,
        strategy: prefs.intelligence_strategy,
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
    read(core, |r| {
        let mut original = ctx.evidence(r, p, base, &resolve_effort(base, effort));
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
                let next = ctx.evidence(r, p, m, &resolve_effort(m, effort));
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
