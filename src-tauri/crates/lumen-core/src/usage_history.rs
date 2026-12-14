use crate::{models::*, store::Store, CoreRef};
use rusqlite::params;
use serde_json::{json, Value};

const TABLE: &str = "CREATE TABLE IF NOT EXISTS usage_history(
    at INTEGER NOT NULL, account TEXT NOT NULL, name TEXT NOT NULL, agent TEXT NOT NULL,
    project TEXT, reported INTEGER, estimate INTEGER, quota REAL);
    CREATE INDEX IF NOT EXISTS usage_history_at ON usage_history(at);";

pub(crate) fn stage(
    core: &crate::Core,
    a: &Account,
    s: &Session,
    reported: Option<u64>,
    prompt: u64,
) {
    if !crate::license::pro_active(&core.root) {
        return;
    }
    let comparable = a.provider != Provider::Opencode;
    let actual = reported.filter(|_| comparable);
    let estimate = (comparable && actual.is_none() && prompt > 0).then_some(prompt);
    if let Err(error) = append(
        &core.store,
        a,
        Some(&s.workspace),
        actual,
        estimate,
        None,
        now(),
    ) {
        eprintln!("Could not record local usage history: {error}");
    }
}

pub(crate) fn quota(core: &crate::Core, usage: &AccountUsage) -> Result<(), String> {
    if !crate::license::pro_active(&core.root) {
        return Ok(());
    }
    let a = crate::account(core, &usage.account_id)?;
    let peak = usage
        .windows
        .iter()
        .map(|w| w.used_percent)
        .reduce(f64::max);
    append(&core.store, &a, None, None, None, peak, usage.updated_at)
}

fn append(
    store: &Store,
    a: &Account,
    project: Option<&str>,
    reported: Option<u64>,
    estimate: Option<u64>,
    quota: Option<f64>,
    at: i64,
) -> Result<(), String> {
    store.with(|c| {
        c.execute_batch(TABLE)?;
        c.execute(
            "DELETE FROM usage_history WHERE at < ?1",
            [at.saturating_sub(90 * 86_400_000)],
        )?;
        c.execute(
            "INSERT INTO usage_history VALUES(?,?,?,?,?,?,?,?)",
            params![
                at,
                a.id,
                a.name,
                a.provider.id(),
                project,
                reported,
                estimate,
                quota
            ],
        )?;
        Ok(())
    })
}

#[crate::command]
fn usage_history(core: CoreRef<'_>, days: u32) -> Result<Vec<Value>, String> {
    if !crate::license::pro_active(&core.root) {
        return Err("Pro required".into());
    }
    if !matches!(days, 7 | 30 | 90) {
        return Err("Invalid period".into());
    }
    read(&core.store, now() - i64::from(days) * 86_400_000)
}

fn read(store: &Store, since: i64) -> Result<Vec<Value>, String> {
    store.with(|c|{
        c.execute_batch(TABLE)?;
        let mut stmt=c.prepare("SELECT date(at/1000,'unixepoch','localtime'),account,name,agent,project,
          sum(reported),sum(estimate),max(quota),sum(reported IS NULL AND estimate IS NULL AND quota IS NULL)
          FROM usage_history WHERE at>=? GROUP BY 1,2,3,4,5 ORDER BY 1 DESC,3,5")?;
        let rows=stmt.query_map([since],|r|Ok(json!({
            "day":r.get::<_,String>(0)?,"account":r.get::<_,String>(1)?,"name":r.get::<_,String>(2)?,
            "agent":r.get::<_,String>(3)?,"project":r.get::<_,Option<String>>(4)?,
            "reported":r.get::<_,Option<i64>>(5)?,"estimate":r.get::<_,Option<i64>>(6)?,
            "quota":r.get::<_,Option<f64>>(7)?,"missing":r.get::<_,i64>(8)?
        })))?;
        rows.collect()
    })
}

#[test]
fn distinguishes_zero_estimates_missing_and_account_quota() {
    let store = Store::open(std::path::Path::new(":memory:")).unwrap();
    let a = Account {
        id: "1".into(),
        name: "test".into(),
        provider: Provider::Gpt,
    };
    for (p, r, e, q) in [
        (Some("app"), Some(0), None, None),
        (Some("app"), None, Some(12), None),
        (Some("app"), None, None, None),
        (None, None, None, Some(85.0)),
    ] {
        append(&store, &a, p, r, e, q, 10).unwrap();
    }
    assert!(read(&store, 11).unwrap().is_empty());
    let rows = read(&store, 0).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0]["quota"], 85.0);
    assert_eq!(rows[1]["reported"], 0);
    assert_eq!(rows[1]["estimate"], 12);
    assert_eq!(rows[1]["missing"], 1);
}
