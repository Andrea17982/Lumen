//! Personal Auto: Lumen remembers which model and reasoning the user keeps or picks instead of
//! Auto's proposal, for each kind and difficulty of request, across every project. Recent
//! choices count more than old ones, so the proposal follows the user as their habits change.
//! A preference never blocks a turn: an unavailable account or model falls back to routing.
use crate::models::Account;
use rusqlite::params;
use serde::{Deserialize, Serialize};

/// A choice loses half its weight in this time.
const HALF_LIFE_MS: f64 = 30.0 * 24.0 * 3_600_000.0;
/// Weight a choice needs before it changes the proposal; one fresh choice is enough.
const MIN_SCORE: f64 = 0.5;
/// Rows kept: older choices have almost no weight left.
const KEEP: i64 = 2_000;

/// A model and reasoning level on an account.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Pick {
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub effort: String,
    /// Model class (`router::model_tier`) and reasoning grade (`router::effort_grade`).
    pub tier: i32,
    pub grade: i32,
    pub manual: bool,
}

impl Pick {
    pub(crate) fn same_choice(&self, other: &Pick) -> bool {
        self.provider == other.provider && self.model == other.model && self.effort == other.effort
    }
}

/// What kind of request, how difficult, what Auto proposed and what the user ran.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub at: i64,
    pub kind: String,
    pub tier: i32,
    pub effort: i32,
    pub recommended: Pick,
    pub chosen: Pick,
}

/// How Auto adapts its proposal for a request.
#[derive(Clone, Debug, PartialEq)]
pub enum Preference {
    /// The user's choice for this kind and difficulty of request.
    Exact(Pick),
    /// No choice for exactly this request yet: the user's usual shift from Auto's proposal for
    /// this kind of request, in model classes and reasoning grades.
    Shift { tier: i32, grade: i32 },
}

fn weight(at: i64, now: i64) -> f64 {
    let age = (now - at).max(0) as f64;
    0.5f64.powf(age / HALF_LIFE_MS)
}

/// The user's preference for a request of `kind` rated `tier` and `effort`, or none.
pub fn preference(
    history: &[Choice],
    kind: &str,
    tier: i32,
    effort: i32,
    now: i64,
) -> Option<Preference> {
    exact(history, kind, tier, effort, now)
        .map(Preference::Exact)
        .or_else(|| shift(history, kind, tier, now))
}

/// The leading choice for exactly this kind and difficulty, if it clearly leads.
pub fn exact(history: &[Choice], kind: &str, tier: i32, effort: i32, now: i64) -> Option<Pick> {
    let mut scores: Vec<(Pick, f64, i64)> = Vec::new();
    for c in history
        .iter()
        .filter(|c| c.kind == kind && c.tier == tier && c.effort == effort)
    {
        let w = weight(c.at, now);
        match scores.iter_mut().find(|(p, _, _)| p.same_choice(&c.chosen)) {
            Some((pick, score, at)) => {
                *score += w;
                if c.at >= *at {
                    // The latest account and grades for the same choice.
                    *pick = c.chosen.clone();
                    *at = c.at;
                }
            }
            None => scores.push((c.chosen.clone(), w, c.at)),
        }
    }
    scores.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.cmp(&a.2)));
    let (first, score, _) = scores.first()?;
    let clear = scores
        .get(1)
        .is_none_or(|(_, second, _)| score - second > 1e-9);
    (*score >= MIN_SCORE && clear).then(|| first.clone())
}

/// The weighted average shift from Auto's proposal for this kind of request at nearby
/// difficulties, rounded to whole classes and grades.
pub fn shift(history: &[Choice], kind: &str, tier: i32, now: i64) -> Option<Preference> {
    let (mut total, mut tiers, mut grades) = (0.0, 0.0, 0.0);
    for c in history
        .iter()
        .filter(|c| c.kind == kind && (c.tier - tier).abs() <= 1)
    {
        let w = weight(c.at, now);
        total += w;
        tiers += w * (c.chosen.tier - c.recommended.tier) as f64;
        grades += w * (c.chosen.grade - c.recommended.grade) as f64;
    }
    if total < 1.0 - 1e-9 {
        return None;
    }
    let (tier, grade) = (
        (tiers / total).round() as i32,
        (grades / total).round() as i32,
    );
    (tier != 0 || grade != 0).then_some(Preference::Shift { tier, grade })
}

/// The reasoning level for a grade, as Auto names it; `resolve_effort` maps it to the model.
pub fn effort_name(grade: i32) -> &'static str {
    ["low", "medium", "high", "xhigh"][grade.clamp(0, 3) as usize]
}

pub(crate) fn record(store: &crate::store::Store, choice: &Choice) -> Result<(), String> {
    let recommended = serde_json::to_string(&choice.recommended).map_err(|e| e.to_string())?;
    let chosen = serde_json::to_string(&choice.chosen).map_err(|e| e.to_string())?;
    store.with(|c| {
        c.execute(
            "INSERT INTO auto_choices(at,kind,tier,effort,recommended,chosen) VALUES(?1,?2,?3,?4,?5,?6)",
            params![choice.at, choice.kind, choice.tier, choice.effort, recommended, chosen],
        )?;
        c.execute(
            "DELETE FROM auto_choices WHERE id NOT IN (SELECT id FROM auto_choices ORDER BY id DESC LIMIT ?1)",
            [KEEP],
        )?;
        Ok(())
    })
}

/// Every remembered choice; a row this version cannot read is skipped.
pub(crate) fn history(store: &crate::store::Store) -> Result<Vec<Choice>, String> {
    let rows = store.with(|c| {
        let mut q = c.prepare(
            "SELECT at,kind,tier,effort,recommended,chosen FROM auto_choices ORDER BY id",
        )?;
        let rows = q.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i32>(2)?,
                r.get::<_, i32>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, String>(5)?,
            ))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()
    })?;
    let total = rows.len();
    let choices: Vec<Choice> = rows
        .into_iter()
        .filter_map(|(at, kind, tier, effort, recommended, chosen)| {
            Some(Choice {
                at,
                kind,
                tier,
                effort,
                recommended: serde_json::from_str(&recommended).ok()?,
                chosen: serde_json::from_str(&chosen).ok()?,
            })
        })
        .collect();
    if choices.len() < total {
        eprintln!(
            "Lumen: {} remembered Auto choices could not be read and were skipped",
            total - choices.len()
        );
    }
    Ok(choices)
}

/// How many choices Lumen remembers, for Settings.
#[crate::command]
pub fn auto_choices_count(core: crate::CoreRef<'_>) -> Result<u32, String> {
    core.inner()
        .store
        .with(|c| c.query_row("SELECT COUNT(*) FROM auto_choices", [], |r| r.get(0)))
}

/// Forget every remembered choice: Auto proposes from the request alone again.
#[crate::command]
pub fn reset_auto_choices(core: crate::CoreRef<'_>) -> Result<(), String> {
    core.inner()
        .store
        .with(|c| c.execute("DELETE FROM auto_choices", []))
        .map(|_| ())
}

/// The account a remembered pick runs on now: only the account the user picked, never
/// another subscription or API key of the same provider.
pub fn account_for<'a>(pick: &Pick, accounts: &'a [Account]) -> Option<&'a Account> {
    accounts
        .iter()
        .find(|a| a.id == pick.account_id && a.provider.id() == pick.provider)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 3_600_000;
    const NOW: i64 = 400 * DAY;

    fn pick(model: &str, effort: &str, tier: i32, grade: i32) -> Pick {
        Pick {
            provider: "gpt".into(),
            account_id: "a".into(),
            model: model.into(),
            effort: effort.into(),
            tier,
            grade,
            manual: false,
        }
    }

    fn choice(at: i64, kind: &str, tier: i32, recommended: Pick, chosen: Pick) -> Choice {
        Choice {
            at,
            kind: kind.into(),
            tier,
            effort: 3,
            recommended,
            chosen,
        }
    }

    #[test]
    fn one_override_changes_the_proposal_for_the_same_request() {
        let ultra = pick("astra", "ultra", 3, 3);
        let sol = pick("sol", "high", 2, 2);
        let history = [choice(NOW - DAY, "refactor", 3, ultra.clone(), sol.clone())];
        assert_eq!(
            preference(&history, "refactor", 3, 3, NOW),
            Some(Preference::Exact(sol))
        );
        // Another kind of request learns nothing from it.
        assert_eq!(preference(&history, "git", 3, 3, NOW), None);
    }

    #[test]
    fn repeated_choices_win_and_recent_ones_weigh_more() {
        let low = pick("haiku", "low", 0, 0);
        let medium = pick("haiku", "medium", 0, 1);
        // Two old acceptances of low, then one recent pick of medium.
        let history = [
            choice(NOW - 200 * DAY, "git", 0, low.clone(), low.clone()),
            choice(NOW - 190 * DAY, "git", 0, low.clone(), low.clone()),
            choice(NOW - DAY, "git", 0, low.clone(), medium.clone()),
        ];
        assert_eq!(exact(&history, "git", 0, 3, NOW), Some(medium.clone()));
        // Many recent acceptances of low bring Auto back.
        let mut back = history.to_vec();
        for d in 0..3 {
            back.push(choice(
                NOW - d * 3_600_000,
                "git",
                0,
                low.clone(),
                low.clone(),
            ));
        }
        assert_eq!(exact(&back, "git", 0, 3, NOW), Some(low));
    }

    #[test]
    fn a_tie_or_a_faded_choice_keeps_auto() {
        let a = pick("a", "low", 1, 0);
        let b = pick("b", "low", 1, 0);
        let tie = [
            choice(NOW, "edit", 1, a.clone(), a.clone()),
            choice(NOW, "edit", 1, a.clone(), b.clone()),
        ];
        assert_eq!(exact(&tie, "edit", 1, 3, NOW), None);
        let faded = [choice(NOW - 365 * DAY, "edit", 1, a.clone(), b)];
        assert_eq!(exact(&faded, "edit", 1, 3, NOW), None);
    }

    #[test]
    fn nearby_difficulties_teach_a_shift() {
        let rec = pick("astra", "xhigh", 3, 3);
        let chosen = pick("sol", "high", 2, 2);
        let history = [
            choice(NOW, "refactor", 3, rec.clone(), chosen.clone()),
            choice(
                NOW,
                "refactor",
                2,
                pick("sol", "high", 2, 2),
                pick("sol", "medium", 2, 1),
            ),
        ];
        // Tier 2 with a different effort grade: no exact row, the average shift applies.
        assert_eq!(
            preference(&history, "refactor", 2, 1, NOW),
            Some(Preference::Shift {
                tier: -1,
                grade: -1
            })
        );
        // A single choice that has started to fade is not enough weight for a shift elsewhere.
        assert_eq!(shift(&history[..1], "refactor", 2, NOW + 40 * DAY), None);
        // Accepting Auto's proposals teaches no shift.
        let kept = [
            choice(NOW, "edit", 1, rec.clone(), rec.clone()),
            choice(NOW, "edit", 1, rec.clone(), rec),
        ];
        assert_eq!(shift(&kept, "edit", 1, NOW), None);
    }

    #[test]
    fn a_pick_runs_only_on_the_account_the_user_picked() {
        let accounts = vec![
            Account {
                id: "c".into(),
                name: "Claude".into(),
                provider: crate::models::Provider::Claude,
            },
            Account {
                id: "g2".into(),
                name: "ChatGPT".into(),
                provider: crate::models::Provider::Gpt,
            },
        ];
        // The picked account "a" is gone: another ChatGPT account is not used instead.
        assert!(account_for(&pick("sol", "high", 2, 2), &accounts).is_none());
        let mut same = pick("sol", "high", 2, 2);
        same.account_id = "g2".into();
        assert_eq!(account_for(&same, &accounts).unwrap().id, "g2");
        let mut gone = pick("sol", "high", 2, 2);
        gone.provider = "cursor".into();
        assert!(account_for(&gone, &accounts).is_none());
    }

    #[test]
    fn choices_survive_the_store_and_reset_forgets_them() {
        let store = crate::store::Store::open(std::path::Path::new(":memory:")).unwrap();
        let c = choice(
            NOW,
            "git",
            0,
            pick("haiku", "low", 0, 0),
            pick("haiku", "medium", 0, 1),
        );
        record(&store, &c).unwrap();
        assert_eq!(history(&store).unwrap(), vec![c]);
        store
            .with(|c| c.execute("DELETE FROM auto_choices", []))
            .unwrap();
        assert!(history(&store).unwrap().is_empty());
    }
}
