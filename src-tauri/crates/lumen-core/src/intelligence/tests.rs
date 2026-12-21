use super::*;
use crate::test_support::Fixture;

/// Reproducible, offline development probe. No provider or real workspace.
#[tokio::test]
#[ignore = "manual performance measurement"]
async fn local_performance_probe() {
    let f = Fixture::new();
    let db = &f.core.store;
    let session = db.create(f.root.to_string_lossy().into()).unwrap();
    db.with(|c| {
        c.execute("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<5000) INSERT INTO messages SELECT CAST(i AS TEXT),?1,CASE WHEN i%2=1 THEN 'user' ELSE 'assistant' END,'Explain the test result and the change to the project.','[]',i FROM n", [&session.id])?;
        c.execute("INSERT INTO host_events(session,message,payload) SELECT session_id,id,'{\"kind\":\"delta\",\"text\":\"!\"}' FROM messages WHERE role='assistant' AND created_at>4800", [])?;
        Ok(())
    }).unwrap();
    let models = [model("gpt-6.2-sol"), model("gpt-6.3-astra")];
    update(&f.core, |r| {
        for i in 0..2000 {
            r.samples.push(Sample {
                at: now(),
                model: key(&Provider::Gpt, &models[i % 2].id),
                category: "edit".into(),
                effort: String::new(),
                tier: 2,
                synthetic: false,
                ok: true,
                verified: true,
                ms: 200,
                usd: None,
            });
        }
    });
    let options = Fixture::options(AccessMode::ReadOnly);
    for pass in 0..4 {
        let start = std::time::Instant::now();
        let rows = db.messages(&session.id).unwrap();
        assert_eq!(rows.len(), 5000);
        assert!(rows.last().unwrap().text.ends_with('!'));
        let messages = start.elapsed().as_micros();
        let start = std::time::Instant::now();
        let (_, history) = crate::turns::build_prompt(&f.core, &session, &[], &options)
            .await
            .unwrap();
        assert!(history.contains("earlier turns were omitted"));
        let prompt = start.elapsed().as_micros();
        let start = std::time::Instant::now();
        for _ in 0..10 {
            assert!(candidate(&f.core, &models, "edit").is_none());
        }
        println!(
            "probe pass={pass} messages_us={messages} prompt_us={prompt} rank10_us={}",
            start.elapsed().as_micros()
        );
    }
}

#[tokio::test]
async fn failed_registry_write_discards_uncommitted_evidence() {
    let f = Fixture::new();
    persist(&f.core, |r| r.seen.insert("saved".into(), 1)).unwrap();
    f.core.store.with(|db|db.execute_batch("CREATE TRIGGER fail BEFORE INSERT ON intelligence BEGIN SELECT RAISE(ABORT,'full'); END;")).unwrap();
    assert!(persist(&f.core, |r| r.seen.clear()).is_err());
    assert_eq!(
        read(&f.core, |r| r.seen.get("saved").copied()).unwrap(),
        Some(1)
    );
}

fn model(name: &str) -> ModelInfo {
    ModelInfo {
        id: name.to_string(),
        resolved_id: None,
        name: name.to_string(),
        description: String::new(),
        efforts: vec![],
        default_effort: String::new(),
        is_default: false,
    }
}
fn account() -> Account {
    Account {
        id: "a".into(),
        provider: Provider::Gpt,
        name: "one".into(),
    }
}
fn candidate(core: &Core, models: &[ModelInfo], category: &str) -> Option<Decision> {
    choose(
        core,
        &account(),
        &models[0],
        models,
        category,
        2,
        "",
        &AutoPolicy::Default,
    )
    .map(|p| p.1)
}

#[test]
fn offline_learning_separates_categories_and_rolls_back() {
    let f = Fixture::new();
    let core = &f.core;
    let models = [model("gpt-6.2-sol"), model("gpt-6.3-astra")];
    discover(core, &account(), &models);
    let add = |id: usize, ok: bool, n: usize| {
        update(core, |r| {
            for _ in 0..n {
                r.samples.push(Sample {
                    at: now(),
                    model: key(&Provider::Gpt, &models[id].id),
                    category: "edit".into(),
                    effort: String::new(),
                    tier: 2,
                    synthetic: false,
                    ok,
                    verified: true,
                    ms: 200,
                    usd: None,
                });
            }
        });
    };
    add(0, false, 2);
    add(1, true, 2);
    assert!(candidate(core, &models, "edit").is_none());
    add(0, false, 10);
    add(1, true, 10);
    let d = candidate(core, &models, "edit").unwrap();
    assert_eq!(d.model, "gpt/gpt-6.3-astra");
    assert!(candidate(core, &models, "review").is_none());
    proposed(core, d.clone());
    let ctx = CoreRef(core);
    assert_eq!(
        intelligence_status(ctx).unwrap()["models"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    intelligence_rollback(ctx, d.model).unwrap();
    assert!(candidate(core, &models, "edit").is_none());
    persist(core, |r| r.blocked.clear()).unwrap();
    add(0, true, 35);
    add(1, false, 35);
    assert!(candidate(core, &models, "edit").is_none());
    assert!(reserve(core, 1).unwrap());
    intelligence_reset(ctx).unwrap();
    assert!(!reserve(core, 1).unwrap());
    assert_eq!(intelligence_status(ctx).unwrap()["models"], json!([]));
}

#[test]
fn new_family_needs_evidence_and_official_availability() {
    let f = Fixture::new();
    let core = &f.core;
    let models = [model("gpt-6.2-sol"), model("comet-1")];
    let price = json!({"input":2,"output":5,"tools":true,"tiered":false,"deprecated":false});
    let data = json!({"updated":now(),"benchmark_at":now(),"models":{"openai/gpt-6.2-sol":price,"openai/comet-1":price},"benchmarks":{
        "openai/gpt-6-2-sol":{"coding":60,"tiered":false,"deprecated":false},
        "openai/comet-1":{"coding":75,"tiered":false,"deprecated":false}
    }});
    std::fs::write(f.root.join("intelligence-feeds-v1.json"), data.to_string()).unwrap();
    assert!(candidate(core, &models, "edit").is_none());
    core.settings.lock().unwrap().intelligence_online = true;
    assert!(candidate(core, &models[..1], "edit").is_none());
    assert_eq!(
        candidate(core, &models, "edit").unwrap().model,
        "gpt/comet-1"
    );
    assert!(candidate(core, &models, "question").is_none());
    core.settings.lock().unwrap().intelligence = false;
    assert!(candidate(core, &models, "edit").is_none());
}

#[tokio::test]
async fn network_and_benchmark_spending_require_consent() {
    let f = Fixture::new();
    assert!(intelligence_refresh(CoreRef(&f.core)).await.is_err());
    assert!(!reserve(&f.core, 0).unwrap());
    for _ in 0..10 {
        assert!(reserve(&f.core, 255).unwrap());
    }
    assert!(!reserve(&f.core, 255).unwrap());
}
