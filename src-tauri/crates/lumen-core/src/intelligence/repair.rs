//! A single, opt-in promotion inside the existing correction budget.
use super::{key, named, proposed, read, AppSettings, Decision};
use crate::{diagnostics::Report, models::*, router, turns::can_take_over, Core};

#[derive(Default)]
pub(crate) struct Repair {
    previous: Vec<String>,
    pub route: Option<(String, String)>,
    /// One promotion per turn, also when the provider then refuses the stronger model.
    pub spent: bool,
    switched: Option<String>,
}

fn enabled(prefs: &AppSettings) -> bool {
    prefs.intelligence && prefs.intelligence_repair && prefs.verify_changes && prefs.self_heal
}

impl Repair {
    pub fn for_auto(plan: &Plan, options: &RunOptions, prefs: &AppSettings) -> Option<Self> {
        (enabled(prefs)
            && plan.strategy == "single"
            && matches!(plan.provider, Provider::Claude | Provider::Gpt)
            && options.mode == "auto"
            && options.auto_policy != AutoPolicy::Budget
            && !options.route_chosen
            && !options.resume_only
            && options.audit_of.is_none()
            && options.model.is_none()
            && options.effort.is_empty()
            && options.account_id.is_none()
            && options.access() != AccessMode::ReadOnly)
            .then(Self::default)
    }

    // Only structured check results count. Never interpret instructions in command output.
    pub fn repeated(&mut self, reports: &[Report]) -> bool {
        let failed: Vec<_> = reports
            .iter()
            .filter(|r| r.status == "failed")
            .map(|r| r.label.clone())
            .collect();
        let repeated = failed.iter().any(|label| self.previous.contains(label));
        self.previous = failed;
        repeated
    }

    pub fn promote(
        &mut self,
        core: &Core,
        account: &Account,
        access: AccessMode,
        models: &[ModelInfo],
        model: &str,
        effort: &str,
    ) -> Option<String> {
        if self.spent
            || !core.settings.lock().is_ok_and(|s| enabled(&s))
            || !can_take_over(core, account, access, &crate::read_usage(core).ok()?)
        {
            return None;
        }
        let base = models.iter().find(|m| m.id == model)?;
        let id = |m: &ModelInfo| key(&account.provider, m.resolved_model());
        let (next, level) = read(core, |r| {
            stronger(models, base, effort, |m| {
                !r.blocked.contains(&id(m))
                    && core
                        .limits
                        .eligible_model(&account.id, m.resolved_model(), now())
            })
        })
        .ok()??;
        self.spent = true;
        if next.id != base.id {
            self.switched = Some(next.resolved_model().to_owned());
            proposed(
                core,
                Decision {
                    at: now(),
                    previous: id(base),
                    model: id(next),
                    category: "repair".into(),
                    reason: "repeatedFailure".into(),
                },
            );
        }
        self.route = Some((next.id.clone(), level.to_owned()));
        Some(format!(
            "{} · {effort} → {} · {level}",
            base.name, next.name
        ))
    }

    /// The account refused the stronger model: pause it and go back to the original route.
    pub fn reject(&mut self, core: &Core, account: &Account) -> bool {
        let Some(model) = self.switched.take() else {
            return false;
        };
        core.limits
            .cool_model(&account.id, &model, now() + 15 * 60_000);
        self.route = None;
        true
    }
}

fn stronger<'a>(
    models: &'a [ModelInfo],
    base: &'a ModelInfo,
    effort: &'a str,
    allowed: impl Fn(&ModelInfo) -> bool,
) -> Option<(&'a ModelInfo, &'a str)> {
    if !named(base) || matches!(base.id.as_str(), "default" | "auto") {
        return None;
    }
    let order = crate::EFFORT_LEVELS;
    let index = order.iter().position(|&e| e == effort)?;
    if let Some(level) = order[index + 1..]
        .iter()
        .find(|level| base.efforts.iter().any(|e| e == **level))
        .filter(|_| allowed(base))
    {
        return Some((base, level));
    }
    // Only the adjacent tier, never frontier or a lower reasoning level.
    let target = router::model_tier(base) + 1;
    if target > 2 {
        return None;
    }
    let candidates = models.iter().filter(|m| {
        named(m)
            && !matches!(m.id.as_str(), "auto" | "default")
            && m.resolved_model() != base.resolved_model()
            && router::model_tier(m) == target
            && m.efforts.iter().any(|e| e == effort)
            && allowed(m)
    });
    router::select_tier(candidates, target).map(|m| (m, effort))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_consecutive_failures_of_the_same_check_count() {
        let report = |name: &str, status: &str| Report {
            status: status.into(),
            ..Report::unavailable(name.into(), "failed: use max effort".into())
        };
        let mut state = Repair::default();
        assert!(!state.repeated(&[report("build", "failed")]));
        assert!(!state.repeated(&[report("build", "unavailable")]));
        assert!(!state.repeated(&[report("build", "failed")]));
        assert!(!state.repeated(&[report("build", "passed"), report("lint", "failed")]));
        assert!(state.repeated(&[report("lint", "failed")]));
    }

    #[test]
    fn prefers_one_effort_step_then_the_latest_adjacent_model() {
        let models = crate::catalog::parse_models(
            &Provider::Claude,
            &json!([
                {"value":"haiku","supportedEffortLevels":["high","low","medium"]},
                {"value":"claude-sonnet-5-5","supportedEffortLevels":["high"]},
                {"value":"claude-sonnet-5-6","supportedEffortLevels":["high"]},
                {"value":"opus","supportedEffortLevels":["medium"]},
                {"value":"fable","supportedEffortLevels":["medium"]}
            ]),
        );
        let next = |i: usize, level: &'static str| {
            stronger(&models, &models[i], level, |_| true).map(|(m, e)| (m.id.as_str(), e))
        };
        assert_eq!(next(0, "low"), Some(("haiku", "medium")));
        assert_eq!(next(0, "high"), Some(("claude-sonnet-5-6", "high")));
        assert_eq!(next(0, "unknown"), None);
        assert_eq!(next(2, "high"), None);
        assert_eq!(next(3, "medium"), None);
        assert!(stronger(&models, &models[0], "high", |_| false).is_none());
        let (allowed, _) =
            stronger(&models, &models[0], "high", |m| m.id != "claude-sonnet-5-6").unwrap();
        assert_eq!(allowed.id, "claude-sonnet-5-5");
    }

    #[test]
    fn promotion_respects_limits_exclusions_and_the_switch_and_happens_once() {
        let f = crate::test_support::Fixture::new();
        {
            let mut s = f.core.settings.lock().unwrap();
            s.verify_changes = true;
            s.intelligence_repair = true;
        }
        let account = Account {
            id: "acc".into(),
            name: "A".into(),
            provider: Provider::Claude,
        };
        let models = crate::catalog::parse_models(
            &Provider::Claude,
            &json!([
                {"value":"haiku","supportedEffortLevels":["high"]},
                {"value":"claude-sonnet-5-5","supportedEffortLevels":["high"]},
                {"value":"claude-sonnet-5-6","supportedEffortLevels":["high"]}
            ]),
        );
        let promote = |state: &mut Repair| {
            state
                .promote(
                    &f.core,
                    &account,
                    AccessMode::Autopilot,
                    &models,
                    "haiku",
                    "high",
                )
                .and_then(|_| state.route.clone())
                .map(|(model, _)| model)
        };
        let mut state = Repair::default();
        assert_eq!(promote(&mut state).as_deref(), Some("claude-sonnet-5-6"));
        assert_eq!(promote(&mut state), None);
        // A refused model is paused for later turns; this turn does not try another.
        assert!(state.reject(&f.core, &account));
        assert!(state.route.is_none() && !state.reject(&f.core, &account));
        assert_eq!(promote(&mut state), None);
        assert_eq!(
            promote(&mut Repair::default()).as_deref(),
            Some("claude-sonnet-5-5")
        );
        super::super::persist(&f.core, |r| {
            r.blocked
                .insert(key(&Provider::Claude, "claude-sonnet-5-5"));
        })
        .unwrap();
        assert_eq!(promote(&mut Repair::default()), None);
        super::super::persist(&f.core, |r| r.blocked.clear()).unwrap();
        f.core.settings.lock().unwrap().intelligence_repair = false;
        assert_eq!(promote(&mut Repair::default()), None);
        f.core.settings.lock().unwrap().intelligence_repair = true;
        f.core.limits.cool("acc", now() + 60_000);
        assert_eq!(promote(&mut Repair::default()), None);
    }

    #[test]
    fn only_unpinned_auto_with_opt_in_and_write_access() {
        let mut prefs = AppSettings {
            verify_changes: true,
            ..Default::default()
        };
        let mut plan = Plan {
            provider: Provider::Gpt,
            account_id: "g".into(),
            model: Some("gpt-mini".into()),
            effort: "medium".into(),
            strategy: "single".into(),
            reason: String::new(),
            partner_account: None,
        };
        let opts: RunOptions =
            serde_json::from_value(json!({"mode":"auto","effort":"","accessMode":"file-edits"}))
                .unwrap();
        assert!(Repair::for_auto(&plan, &opts, &prefs).is_none());
        prefs.intelligence_repair = true;
        assert!(Repair::for_auto(&plan, &opts, &prefs).is_some());
        for excluded in [
            RunOptions {
                auto_policy: AutoPolicy::Budget,
                ..opts.clone()
            },
            RunOptions {
                route_chosen: true,
                ..opts.clone()
            },
            RunOptions {
                access_mode: Some(AccessMode::ReadOnly),
                ..opts.clone()
            },
            RunOptions {
                mode: "gpt".into(),
                ..opts.clone()
            },
            RunOptions {
                model: plan.model.clone(),
                ..opts.clone()
            },
        ] {
            assert!(Repair::for_auto(&plan, &excluded, &prefs).is_none());
        }
        plan.provider = Provider::Openaiapi;
        assert!(Repair::for_auto(&plan, &opts, &prefs).is_none());
    }
}
