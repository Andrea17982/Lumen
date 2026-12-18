use super::*;
use crate::test_support::Fixture;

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
    registry(core, true, |r| r.blocked.clear()).unwrap();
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
