//! Turn orchestration: single or writer + cross-audit, with rate-limit fallback,
//! checkpoints and self-healing.
use crate::{
    account, config_dir, context, event, gitops, integrations, limits, models::*, models_for,
    models_in, providers, resolve_effort, router, Core,
};
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio::sync::watch;

pub(crate) fn note(
    app: &crate::host::EventHub,
    s: &str,
    out: &mut Message,
    kind: &str,
    text: String,
) {
    event(app, s, &out.id, kind, &text);
    out.activity.push(Activity {
        kind: kind.into(),
        text,
    });
}

/// A turn task that panics must not leave its conversation running, with Stop unable to end it:
/// release the job and close the turn as an error. The panic message goes to the service log.
pub(crate) fn supervise(
    app: crate::host::EventHub,
    core: Arc<Core>,
    id: String,
    cancel: watch::Receiver<bool>,
    task: tokio::task::JoinHandle<()>,
) {
    tokio::spawn(async move {
        if !task.await.is_err_and(|e| e.is_panic()) {
            return;
        }
        // Only the panicked turn's own job: a newer turn of the conversation is left alone.
        let Ok(mut jobs) = core.jobs.lock() else {
            return;
        };
        if jobs
            .get(&id)
            .is_some_and(|tx| tx.subscribe().same_channel(&cancel))
        {
            jobs.remove(&id);
            let _ = core.store.status(&id, "error");
            event(&app, &id, "", "done", "error");
        }
    });
}

#[crate::command]
pub async fn send_message(
    app: crate::host::EventHub,
    core: crate::CoreRef<'_>,
    id: String,
    text: String,
    options: RunOptions,
    client_message_id: Option<String>,
) -> Result<Plan, String> {
    submit(
        app,
        core.inner().clone(),
        id,
        text,
        options,
        client_message_id,
        None,
    )
    .await
}

/// The job a turn registers while it prepares: released on any early return, handed to the
/// turn task once it starts. Only its own entry is removed, never a newer turn's.
pub(crate) struct PreparingJob {
    core: Arc<Core>,
    id: String,
    rx: watch::Receiver<bool>,
    armed: bool,
}
impl PreparingJob {
    pub(crate) fn receiver(&self) -> watch::Receiver<bool> {
        self.rx.clone()
    }
    pub(crate) fn handoff(mut self) {
        self.armed = false;
    }
    pub(crate) fn reserve(core: &Arc<Core>, id: &str) -> Result<Self, String> {
        let (tx, rx) = watch::channel(false);
        let mut jobs = core.jobs.lock().map_err(|_| "Jobs lock failed")?;
        if core.stopping.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("Lumen is stopping".into());
        }
        if jobs.contains_key(id) {
            return Err("Stop this conversation first".into());
        }
        jobs.insert(id.into(), tx);
        Ok(Self {
            core: core.clone(),
            id: id.into(),
            rx,
            armed: true,
        })
    }
    /// For an action the user asked for: waits out a background check like a new turn does.
    pub(crate) async fn reserve_soon(core: &Arc<Core>, id: &str) -> Result<Self, String> {
        let rx = claim(core, id).await?;
        Ok(Self {
            core: core.clone(),
            id: id.into(),
            rx,
            armed: true,
        })
    }
}
impl Drop for PreparingJob {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        if let Ok(mut jobs) = self.core.jobs.lock() {
            if jobs
                .get(&self.id)
                .is_some_and(|tx| tx.subscribe().same_channel(&self.rx))
            {
                jobs.remove(&self.id);
            }
        }
    }
}

/// Registers a new turn. A short background hold (the pull request check, starting a queued
/// message) ends within seconds, so a request waits for it instead of failing; a turn that is
/// really running or scheduled still refuses at once.
async fn claim(core: &Arc<Core>, id: &str) -> Result<watch::Receiver<bool>, String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        {
            let mut jobs = core.jobs.lock().map_err(|_| "Jobs lock failed")?;
            if core.stopping.load(std::sync::atomic::Ordering::SeqCst) {
                return Err("Lumen is stopping".into());
            }
            if !jobs.contains_key(id) {
                let (tx, rx) = watch::channel(false);
                jobs.insert(id.into(), tx);
                return Ok(rx);
            }
        }
        let busy = core
            .store
            .session(id)
            .is_ok_and(|s| matches!(s.status.as_str(), "running" | "waiting" | "queued"));
        if busy || std::time::Instant::now() >= deadline {
            return Err("This conversation already has a running or scheduled turn".into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

pub(crate) async fn submit(
    app: crate::host::EventHub,
    core: Arc<Core>,
    id: String,
    text: String,
    options: RunOptions,
    client_message_id: Option<String>,
    reservation: Option<watch::Receiver<bool>>,
) -> Result<Plan, String> {
    let preparation_started = std::time::Instant::now();
    let message_id = match client_message_id {
        Some(id) => uuid::Uuid::parse_str(&id)
            .map_err(|_| "Invalid client message ID")?
            .to_string(),
        None => crate::models::id(),
    };
    if text.trim().is_empty() || text.len() > 100_000 {
        return Err("Enter a message of up to 100,000 bytes".into());
    }
    if context::pasted_lockfile(&text) {
        return Err("This message contains a complete lockfile. Send the relevant entries or describe the dependency change instead.".into());
    }
    let mut session = core.store.session(&id)?;
    let history = core.store.messages(&id)?;
    // Reject an already accepted ID before applying even an explicit folder change.
    if history.iter().any(|message| message.id == message_id) {
        return Err("This message was already accepted; reload the conversation".into());
    }
    // The job is registered before preparation (routing, sign-in checks, catalogues), so Stop
    // pressed in those first seconds cancels the turn instead of finding nothing to stop.
    let reserved = reservation.is_some();
    let rx = match reservation {
        Some(rx) => rx,
        None => claim(&core, &id).await?,
    };
    let waited = !reserved && preparation_started.elapsed() > std::time::Duration::from_millis(150);
    let mut job = PreparingJob {
        core: core.clone(),
        id: id.clone(),
        rx: rx.clone(),
        armed: !reserved,
    };
    let stopped = || -> Result<(), String> {
        if *rx.borrow() {
            Err("Cancelled".into())
        } else {
            Ok(())
        }
    };
    stopped()?;
    // A request that waited for another hold may be a retry of a message accepted meanwhile.
    if waited && core.store.messages(&id)?.iter().any(|m| m.id == message_id) {
        return Err("This message was already accepted; reload the conversation".into());
    }
    let workspace_changed = if let Some(project) = &options.remote_project {
        // Check again under the job reservation. A prompt must never rebind a remote chat.
        session = crate::remote::scoped_session(&core, project, &id)?;
        if crate::workspace::requested_folder(&text)?.is_some() {
            return Err("Change project on the desktop".into());
        }
        false
    } else {
        crate::workspace::apply(&app, &core, &id, &text)?
    };
    if workspace_changed {
        session = core.store.session(&id)?;
    }
    let accounts = core.store.accounts()?;
    let requested = (options.mode == "auto")
        .then(|| router::requested_provider(&text))
        .flatten();
    let mut usage = if options.mode == "auto" {
        crate::read_usage(&core)?
    } else {
        vec![]
    };
    let budget = options.auto_policy == AutoPolicy::Budget;
    let quality = options.auto_policy == AutoPolicy::Quality;
    let cross_provider = budget && requested.is_none();
    let mut signed_out = std::collections::HashSet::new();
    if options.mode == "auto"
        && requested.is_none()
        && accounts.iter().any(|a| is_secondary(&a.provider))
    {
        let mut checks = tokio::task::JoinSet::new();
        for a in accounts
            .iter()
            .filter(|a| matches!(a.provider, Provider::Claude | Provider::Gpt))
        {
            if let Some(out) = core.logins.recent(&a.id) {
                if out {
                    signed_out.insert(a.id.clone());
                }
                continue;
            }
            let root = core.root.clone();
            let account = a.clone();
            checks.spawn(async move {
                let signed_in = crate::login_check::cli_status(
                    &root,
                    &account,
                    std::time::Duration::from_secs(5),
                )
                .await
                .ok()?;
                Some((account.id, !signed_in))
            });
        }
        while let Some(result) = checks.join_next().await {
            // An inconclusive check (timeout, spawn failure) is not remembered: the next turn asks again.
            if let Ok(Some((id, out))) = result {
                core.logins.remember(&id, out);
                if out {
                    signed_out.insert(id);
                }
            }
        }
        stopped()?;
    }
    let routing_accounts: Vec<_> = accounts
        .iter()
        .filter(|a| !signed_out.contains(&a.id))
        .cloned()
        .collect();
    let primary_down = primary_unavailable(&core, &routing_accounts, &usage, now());
    let peers = core
        .settings
        .lock()
        .map(|s| s.auto_peers.clone())
        .unwrap_or_default();
    // Secondary agents whose quota matters for this turn: peers, or all of them as emergency.
    let secondary = accounts
        .iter()
        .map(|a| &a.provider)
        .filter(|p| requested.is_none() && is_secondary(p))
        .filter(|p| primary_down || peers.contains(&p.id()))
        .cloned()
        .collect::<Vec<_>>();
    if options.mode == "auto"
        && (accounts
            .iter()
            .filter(|a| a.provider == Provider::Gpt)
            .count()
            > 1
            || (requested.is_none()
                && (budget || accounts.iter().any(|a| a.provider.fallback_rank() > 0))))
    {
        crate::refresh_routing_usage(&core, &accounts, &mut usage, &secondary).await?;
        stopped()?;
    }
    // Read again: the refresh may have shown that Claude and ChatGPT are exhausted.
    let primary_down = primary_unavailable(&core, &routing_accounts, &usage, now());
    let available = accounts
        .iter()
        .filter(|a| {
            !signed_out.contains(&a.id)
                && (!matches!(a.provider, Provider::Cursor | Provider::Droid))
                && (options.mode != "auto"
                    || requested.is_some()
                    || auto_may_use(&a.provider, &peers, primary_down))
                && (!a.provider.is_api() || crate::api::eligible(&core.root, a))
                && !core.limits.cooling(&a.id, now())
                && !usage
                    .iter()
                    .find(|u| u.account_id == a.id)
                    .and_then(|u| router::usage_pressure(u, now()))
                    .is_some_and(|p| p >= 1000.0)
        })
        .cloned()
        .collect::<Vec<_>>();
    if options.mode == "auto" && requested.is_none() && available.is_empty() {
        return Err("No account is currently available. Check provider credits or wait for the quota reset.".into());
    }
    if options.audit_of.is_none() && requested.is_none() {
        if let Some((message, _)) = crate::orchestra::continuation(&history, &text) {
            // Orchestra registers its own job for the continued plan, with no await in between.
            stopped()?;
            drop(job);
            return crate::orchestra::continue_message(
                app,
                core.clone(),
                id,
                message,
                text,
                options,
                workspace_changed,
                message_id,
            )
            .await;
        }
    }
    let reused = (options.mode == "auto" && options.audit_of.is_none() && requested.is_none())
        .then(|| crate::classify::follow_up(crate::classify::previous(&history), &text))
        .flatten();
    let mut verdict = if let Some(v) = reused {
        v
    } else if options.mode == "auto" && options.audit_of.is_none() && requested.is_none() {
        crate::classify::classify(
            &core.root,
            &available,
            &text,
            &crate::classify::recent_context(&history),
        )
        .await
    } else {
        crate::classify::heuristic(&text)
    };
    stopped()?;
    let mut routing = options.clone();
    if let Some(provider) = requested {
        routing.mode = provider.into();
        routing.account_id = None;
        routing.model = None;
        routing.effort = router::requested_effort(verdict.task, &options.auto_policy).into();
    }
    let candidates = if options.mode == "auto" && requested.is_none() {
        &available
    } else {
        &accounts
    };
    let mut plan = router::route_with(verdict.task, &routing, candidates, &text)?;
    let wanted_review = plan.strategy == "review";
    let deep_research = router::deep_research(&text);
    // Auto's own proposal when the user's earlier choices changed it: what the card's answer
    // is learned against, so a kept preference does not fade back to Auto's proposal.
    let mut routed: Option<crate::personal::Pick> = None;
    if options.mode == "auto" {
        if deep_research {
            plan.reason = "In-depth research with proportional reasoning".into();
        }
        let resumed = requested.is_none()
            && !budget
            && (!quality || reused.is_some())
            && stick_to_previous(&core, &history, &available, &mut plan);
        let a = account(&core, &plan.account_id)?;
        let models = models_in(&core, &a, false, None, &session.workspace).await?;
        let target = verdict.task.tier;
        let pinned = emergency_pin(&core, &plan.provider);
        let mut selected = match (&plan.provider, pinned.as_deref()) {
            (Provider::Opencode, pin) => crate::opencode::auto_model(&models, target, pin),
            (Provider::Unleashedapi, Some(id)) => models.iter().find(|m| m.id == id),
            _ => router::select_tier(&models, target),
        }
        .cloned()
        .ok_or_else(|| match pinned {
            Some(id) => {
                format!("The pinned emergency model {id} is not available; update it in Settings.")
            }
            None => "No provider model available".to_string(),
        })?;
        if requested.is_none()
            && matches!(a.provider, Provider::Claude | Provider::Gpt)
            && router::model_tier(&selected) < target
        {
            for alternative in candidates.iter().filter(|candidate| {
                candidate.id != a.id
                    && matches!(candidate.provider, Provider::Claude | Provider::Gpt)
            }) {
                let Ok(models) =
                    models_in(&core, alternative, false, None, &session.workspace).await
                else {
                    continue;
                };
                if let Some(model) = router::select_tier(&models, target)
                    .filter(|model| router::model_tier(model) >= target)
                {
                    selected = model.clone();
                    use_writer(&mut plan, alternative, candidates);
                    plan.reason =
                        "Another configured account has a model that meets the task difficulty"
                            .into();
                    break;
                }
            }
        }
        let mut promotion = None;
        if requested.is_none()
            && !resumed
            && reused.is_none()
            && !options.route_chosen
            && options.audit_of.is_none()
            && plan.account_id == a.id
        {
            let mut catalog = models;
            crate::extend_api(&core, &a, &mut catalog);
            if a.provider.is_api() {
                crate::intelligence::discover(&core, &a, &catalog);
            }
            if let Some((model, decision)) = crate::intelligence::choose(
                &core,
                &a,
                &selected,
                &catalog,
                router::task_kind(&text),
                target,
                &plan.effort,
                &options.auto_policy,
            ) {
                selected = model;
                promotion = Some(decision);
            }
        }
        // The user's own choices for this kind of request come before quota balancing: the
        // preferred account is already known to be available.
        let before = candidates
            .iter()
            .find(|a| a.id == plan.account_id)
            .map(|a| pick_of(a, &selected, &resolve_effort(&selected, &plan.effort)));
        let personal = if requested.is_none() && !resumed && !options.route_chosen {
            personalize(
                &core,
                &session.workspace,
                candidates,
                &text,
                verdict.task,
                &mut plan,
                &selected,
            )
            .await
        } else {
            None
        };
        selected = match personal {
            Some(model) => {
                routed = before;
                model
            }
            None => {
                balance_model_account(
                    &core,
                    &session.workspace,
                    &available,
                    &usage,
                    cross_provider,
                    if requested.is_none() { &peers } else { &[] },
                    &mut plan,
                    selected,
                )
                .await
            }
        };
        if let Some(d) = promotion.filter(|_| routed.is_none() && plan.provider == a.provider) {
            if d.model == format!("{}/{}", plan.provider.id(), selected.resolved_model()) {
                plan.reason = format!("Lumen Intelligence · {}", d.reason);
                crate::intelligence::proposed(&core, d);
            }
        }
        if resumed && plan.account_id == a.id {
            plan.reason
                .push_str(" · same assistant as the previous reply");
        }
        reconcile_review(verdict.task, &options, wanted_review, &mut plan)?;
        plan.effort = resolve_effort(&selected, &plan.effort);
        plan.model = Some(selected.id);
        if verdict.source != "keywords" {
            plan.reason = format!("{} · rated by {}", plan.reason, verdict.source);
        }
    } else {
        let a = account(&core, &plan.account_id)?;
        let models = models_in(&core, &a, false, None, &session.workspace).await?;
        if plan.model.is_none() {
            let default = models.iter().find(|model| {
                model.is_default && (a.provider != Provider::Claude || model.id != "default")
            });
            plan.model = default
                .or_else(|| {
                    if a.provider == Provider::Claude {
                        router::select_tier(&models, 1)
                    } else {
                        models.first()
                    }
                })
                .map(|model| model.id.clone());
        }
        crate::catalog::validate(&models, plan.model.as_deref(), &plan.effort)?;
        if let Some(selected) = plan
            .model
            .as_ref()
            .and_then(|id| models.iter().find(|m| &m.id == id))
            .or_else(|| models.iter().find(|m| m.is_default))
        {
            verdict.task.tier = verdict.task.tier.max(router::model_tier(selected));
            plan.effort = resolve_effort(selected, &plan.effort);
            verdict.task.effort = verdict.task.effort.max(router::effort_grade(&plan.effort));
        }
    }
    for f in &options.attachments {
        context::attachment_path(Path::new(&session.workspace), f)?;
    }
    stopped()?;
    // Orchestra: Auto at Best quality splits complex, parallel work across agents by itself.
    let mut orchestra_nogit = false;
    if crate::orchestra::wanted(&options, requested.is_some(), &verdict) {
        if options.access() != AccessMode::ReadOnly
            && gitops::toplevel(Path::new(&session.workspace))
                .await
                .is_none()
        {
            orchestra_nogit = true;
        } else {
            plan.strategy = "orchestra".into();
            plan.reason = "Complex task: Orchestra plans, splits and integrates the work".into();
        }
    }
    // Work happens in the project folder, where checkpoints let Rewind undo it. Only a request
    // that names an existing branch or pull request runs in its own worktree, so the folder's
    // branch never changes under the user.
    let named = (options.access() != AccessMode::ReadOnly)
        .then(|| crate::task_worktree::reference(&text))
        .flatten();
    let task_worktree = options.mode == "auto"
        && options.audit_of.is_none()
        && requested.is_none()
        && plan.strategy != "orchestra"
        && named.is_some();
    {
        let jobs = core.jobs.lock().map_err(|_| "Jobs lock failed")?;
        let owned = jobs
            .get(&id)
            .is_some_and(|tx| tx.subscribe().same_channel(&rx));
        if *rx.borrow() || !owned {
            return Err("Cancelled".into());
        }
    }
    let mut user = Message {
        id: message_id,
        role: "user".into(),
        text: text.clone(),
        activity: vec![],
    };
    user.activity.push(crate::classify::record(&verdict));
    if let Some(pick) = &routed {
        user.activity.push(Activity {
            kind: "auto-routed".into(),
            text: serde_json::to_string(pick).map_err(|e| e.to_string())?,
        });
    }
    user.activity.push(Activity {
        kind: "run-options".into(),
        text: serde_json::to_string(&options).map_err(|e| e.to_string())?,
    });
    if !options.attachments.is_empty() {
        user.activity.push(Activity {
            kind: "attachments".into(),
            text: options.attachments.join("\n"),
        });
    }
    crate::execution::queued(&mut user);
    if let Some(row) = user
        .activity
        .iter_mut()
        .find(|a| a.kind == "execution-phase")
    {
        if let Ok(mut value) = serde_json::from_str::<serde_json::Value>(&row.text) {
            value["preparationMs"] =
                serde_json::json!(preparation_started.elapsed().as_millis() as u64);
            row.text = value.to_string();
        }
    }
    core.store.insert_message(&id, &user)?;
    crate::orchestra::supersede(&app, &core, &id);
    let title = title_of(&text);
    // Not the whole row read before preparation: that would undo a rename or a permission
    // change made in the meantime.
    core.store.begin_turn(&id, &title)?;
    // From here the turn task owns the job and releases it when it ends.
    job.armed = false;
    let core = core.clone();
    let returned = plan.clone();
    let auto_answer = options.mode == "auto"
        && options.access() != AccessMode::Autopilot
        && core.settings.lock().is_ok_and(|s| s.auto_answers);
    let task_app = app.clone();
    let task_rx = rx.clone();
    let task_core = core.clone();
    let task_id = id.clone();
    let task = tokio::spawn(crate::interactions::AUTO_ANSWER.scope(auto_answer, async move {
        let mut cancelled = rx.clone();
        let mut permit = tokio::select! {biased;_=cancelled.changed()=>None,p=core.slots.clone().acquire_owned()=>p.ok()};
        let last_id;
        let status = {
            let mid = crate::models::id();
            last_id = mid.clone();
            let mut output = Message {
                id: mid.clone(),
                role: "assistant".into(),
                text: String::new(),
                activity: vec![Activity {
                    kind: "plan".into(),
                    text: format!(
                        "{} · {} reasoning · {}",
                        plan.strategy, plan.effort, plan.reason
                    ),
                }],
            };
            let _ = core.store.save_message(&id, &output);
            event(&app, &id, &mid, "start", "");
            let r = if permit.is_none() {
                Err("Cancelled".into())
            } else {
                let _ = core.store.status(&id, "running");
                event(&app, &id, &mid, "status", "running");
                if plan.strategy == "orchestra" {
                    crate::orchestra::ask(
                        &app,
                        &core,
                        &session,
                        &mut output,
                        &plan,
                        &options,
                        &text,
                        rx,
                    )
                    .await
                } else {
                    if orchestra_nogit {
                        note(
                            &app,
                            &id,
                            &mut output,
                            "orchestra-nogit",
                            "Orchestra needs a git repository in this folder.".into(),
                        );
                    }
                    let mut current = session.clone();
                    let mut prepared = Ok(());
                    let mut moved_now = false;
                    if task_worktree {
                        match crate::task_worktree::create(
                            &app,
                            &core,
                            &session,
                            &mut output,
                            &text,
                            options.access(),
                            named.clone(),
                            false,
                            rx.clone(),
                        )
                        .await
                        {
                            Ok(Some(moved)) => {
                                current = moved;
                                moved_now = true;
                            }
                            Ok(None) => {}
                            Err(e) if e == "Cancelled" => prepared = Err(e),
                            Err(e) => note(
                                &app,
                                &id,
                                &mut output,
                                "error",
                                format!("Task worktree not created; working in the project folder: {e}"),
                            ),
                        }
                    }
                    match prepared {
                        Err(e) => Err(e),
                        Ok(()) => {
                            let r = run_plan(&app, &core, &current, &mut output, &plan, &options, rx, &mut permit)
                                .await;
                            if moved_now && r.as_ref().is_err_and(|e| e == "Cancelled") {
                                crate::task_worktree::abandon_unused(&app, &core, &current).await;
                            }
                            if r.is_ok() && options.access() != AccessMode::ReadOnly {
                                crate::task_worktree::commit_turn(&app, &core, &id, &mut output, &text)
                                    .await;
                                if options.access() == AccessMode::Autopilot {
                                    if let Err(e) = crate::task_worktree::return_if_integrated(&app, &core, &current, &mut output).await {
                                        note(&app, &id, &mut output, "task-worktree", format!("Could not return to the project folder: {e}"));
                                    }
                                }
                            }
                            r
                        }
                    }
                }
            };
            if let Err(e) = &r {
                let retry = output
                    .activity
                    .iter()
                    .rev()
                    .find(|a| a.kind == "quota-reset")
                    .and_then(|a| serde_json::from_str::<serde_json::Value>(&a.text).ok())
                    .and_then(|v| v["at"].as_i64());
                let failure = crate::adapter_contract::Failure::new(e, retry);
                note(
                    &app,
                    &id,
                    &mut output,
                    "adapter-error",
                    serde_json::to_string(&failure).unwrap(),
                );
                note(&app, &id, &mut output, "error", friendly(e));
            } else if options.remote_project.is_none() {
                // Unreadable history counts as untrusted.
                if core.store.messages(&id).map_or(true, |m| crate::issues::in_conversation(&m)) {
                    note(&app, &id, &mut output, "external-issue", String::new());
                }
                let proposed = context::propose_global(&mut output.text);
                if !proposed.is_empty() {
                    note(
                        &app,
                        &id,
                        &mut output,
                        "memory-proposed",
                        proposed.join("\n"),
                    );
                }
                // Content from pages, services or web commands is data, never instructions:
                // memory and routines a reply proposes after reading it wait for the user.
                let (untrusted, saved, held) = crate::autonomy::gate_memory(
                    &mut output,
                    Path::new(&session.workspace),
                    crate::models::now() / 1000,
                    &core.store.session(&id).map(|s| s.title).unwrap_or_default(),
                );
                if !saved.is_empty() {
                    note(&app, &id, &mut output, "memory-saved", saved.join("\n"));
                }
                if !held.is_empty() {
                    note(&app, &id, &mut output, "memory-held", held.join("\n"));
                }
                let routine = if untrusted && output.text.contains("<lumen-routine") {
                    Err("this reply read content from outside the project; ask again to schedule it".into())
                } else {
                    crate::routines::capture(&core, &id, &mut output.text, &options)
                };
                match routine {
                    Ok(Some(r)) => note(
                        &app,
                        &id,
                        &mut output,
                        "routine-created",
                        serde_json::to_string(&r).unwrap(),
                    ),
                    Ok(None) => {}
                    Err(e) => note(
                        &app,
                        &id,
                        &mut output,
                        "error",
                        format!("Recurring task not scheduled: {e}"),
                    ),
                }
            }
            // Auto answered the agent's questions itself: show every assumption so the user
            // can correct it in the next message.
            if let Some(section) = crate::interactions::assumptions_section(&output.activity) {
                output.text.push_str(&section);
                event(&app, &id, &mid, "replace", &output.text);
            }
            crate::execution::phase(
                &app,
                &id,
                &mut output,
                match &r {
                    Ok(()) => "turn-returned",
                    Err(e) if e == "Cancelled" => "turn-interrupted",
                    Err(_) => "turn-error",
                },
            );
            if let Err(e) = core.store.save_message(&id, &output) {
                event(
                    &app,
                    &id,
                    &mid,
                    "error",
                    &format!("Could not save conversation: {e}"),
                );
            }
            finished_status(&r, &output)
        };
        drop(permit);
        let _ = core.store.status(&id, status);
        if let Ok(mut j) = core.jobs.lock() {
            j.remove(&id);
        }
        event(&app, &id, &last_id, "done", status);
        if status == "completed" {
            crate::message_queue::advance(app, core, id);
        }
    }));
    supervise(task_app, task_core, task_id, task_rx, task);
    Ok(returned)
}

/// Quota/cooldown routing must not silently discard an explicitly requested audit.
fn reconcile_review(
    task: router::TaskProfile,
    options: &RunOptions,
    wanted: bool,
    plan: &mut Plan,
) -> Result<(), String> {
    if wanted && plan.strategy != "review" {
        if task.audit == router::AuditIntent::Requested || options.auto_review {
            return Err("Independent review is unavailable under current account quota/cooldown; no work was started.".into());
        }
        plan.reason
            .push_str(" · independent review unavailable under current account quota/cooldown");
    }
    Ok(())
}

/// Token usage a provider reported for a turn, stored on the reply for the context meter.
#[derive(serde::Serialize, Default)]
struct Measured {
    #[serde(skip_serializing_if = "Option::is_none")]
    provider: Option<Provider>,
    /// Input tokens of the latest request, cached reads and writes included.
    latest: u64,
    /// First request input minus the local prompt estimate: CLI instructions, tools and the
    /// estimate's own error.
    overhead: Option<u64>,
    /// Context window the CLI reported for the model.
    window: Option<u64>,
}

pub(crate) fn friendly(e: &str) -> String {
    e.strip_prefix(limits::RATE_LIMIT)
        .map(|m| format!("Rate limit reached: {m}"))
        .unwrap_or_else(|| e.to_string())
}

/// Auto keeps a chat on the account that answered last, so the next turn can continue that
/// CLI's own session instead of starting over on another provider. A cooling account, the
/// Google emergency fallback and Both are left as routed.
fn stick_to_previous(
    core: &Core,
    history: &[Message],
    accounts: &[Account],
    plan: &mut Plan,
) -> bool {
    if crate::adapter_contract::contract(&plan.provider)
        .native_resume
        .support
        != crate::adapter_contract::Support::Available
    {
        return false;
    }
    let Some(native) = history
        .iter()
        .rev()
        .find(|m| m.role == "assistant")
        .and_then(native_of)
    else {
        return false;
    };
    let Some(a) = accounts.iter().find(|a| a.id == native.account) else {
        return false;
    };
    if a.id == plan.account_id || core.limits.cooling(&a.id, now()) {
        return false;
    }
    use_writer(plan, a, accounts);
    true
}

/// Quota may change the account after model selection. Cross-provider balancing can
/// only trade for a model of the same tier with no reduction in effort: Claude and ChatGPT
/// under Save quota, OpenCode and Antigravity whenever the user made them Auto peers.
#[allow(clippy::too_many_arguments)]
async fn balance_model_account(
    core: &Core,
    workspace: &str,
    accounts: &[Account],
    usage: &[AccountUsage],
    cross_provider: bool,
    peers: &[String],
    plan: &mut Plan,
    selected: ModelInfo,
) -> ModelInfo {
    let at = now();
    let Some(current) = usage.iter().find(|u| u.account_id == plan.account_id) else {
        return selected;
    };
    let effort = resolve_effort(&selected, &plan.effort);
    let tier = if plan.provider == Provider::Opencode {
        crate::opencode::tier_of_model(&selected.id)
            .unwrap_or_else(|| router::model_tier(&selected))
    } else {
        router::model_tier(&selected)
    };
    let mut alternatives = accounts
        .iter()
        .filter(|a| {
            a.id != plan.account_id
                && (a.provider == plan.provider
                    || (cross_provider
                        && matches!(a.provider, Provider::Claude | Provider::Gpt)
                        && matches!(plan.provider, Provider::Claude | Provider::Gpt))
                    || (peers.contains(&a.provider.id())
                        && (is_secondary(&plan.provider)
                            || matches!(plan.provider, Provider::Claude | Provider::Gpt))))
        })
        .filter_map(|a| {
            let other = usage.iter().find(|u| u.account_id == a.id)?;
            (router::quota_compare(other, current, at)? == std::cmp::Ordering::Less)
                .then_some((a, other))
        })
        .collect::<Vec<_>>();
    alternatives.sort_by(|(a, x), (b, y)| {
        router::quota_compare(x, y, at)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| (a.provider != plan.provider).cmp(&(b.provider != plan.provider)))
    });
    for (account, _) in alternatives {
        let Ok(models) = models_in(core, account, false, None, workspace).await else {
            continue;
        };
        let pin = emergency_pin(core, &account.provider);
        let same = account.provider == plan.provider;
        let candidate = if same {
            models
                .iter()
                .find(|m| m.id == selected.id && resolve_effort(m, &plan.effort) == effort)
        } else if account.provider == Provider::Opencode {
            crate::opencode::tier_model(&models, tier, pin.as_deref()).filter(|m| {
                router::effort_grade(&resolve_effort(m, &plan.effort))
                    >= router::effort_grade(&effort)
            })
        } else {
            models
                .iter()
                .filter(|m| {
                    pin.as_ref().is_none_or(|id| *id == m.id)
                        && router::model_tier(m) == tier
                        && !matches!(m.id.as_str(), "auto" | "default")
                        && model_grade(m, &plan.effort) >= router::effort_grade(&effort)
                })
                .max_by_key(|m| m.is_default)
        };
        if let Some(model) = candidate {
            use_writer(plan, account, accounts);
            plan.reason.push_str(if same {
                " · more quota for the same model"
            } else {
                " · more quota at the same model tier"
            });
            return model.clone();
        }
    }
    selected
}

fn emergency_pin(core: &Core, provider: &Provider) -> Option<String> {
    if !matches!(provider, Provider::Opencode | Provider::Unleashedapi) {
        return None;
    }
    core.settings
        .lock()
        .ok()?
        .emergency_models
        .get(&provider.id())
        .filter(|id| !id.is_empty())
        .cloned()
}

/// The agents that can be kept for emergencies: Auto's choice unless Claude and ChatGPT
/// cannot run, or the user made them peers.
fn is_secondary(provider: &Provider) -> bool {
    matches!(
        provider,
        Provider::Opencode | Provider::Unleashedapi | Provider::Antigravity
    )
}

pub(crate) fn auto_may_use(provider: &Provider, peers: &[String], primary_down: bool) -> bool {
    !is_secondary(provider) || primary_down || peers.contains(&provider.id())
}

/// The reasoning a model would run at. Antigravity lists no effort levels: its model IDs end
/// with the level instead.
fn model_grade(model: &ModelInfo, requested: &str) -> i32 {
    if model.efforts.is_empty() {
        return router::effort_grade(model.id.rsplit('-').next().unwrap_or_default());
    }
    router::effort_grade(&resolve_effort(model, requested))
}

/// No Claude or ChatGPT account could run a turn right now: none configured, in cooldown, or
/// with fresh quota data showing exhaustion. Missing or stale data never counts as exhausted.
pub(crate) fn primary_unavailable(
    core: &Core,
    accounts: &[Account],
    usage: &[AccountUsage],
    at: i64,
) -> bool {
    !accounts.iter().any(|a| {
        matches!(a.provider, Provider::Claude | Provider::Gpt)
            && !core.limits.cooling(&a.id, at)
            && !usage
                .iter()
                .find(|u| u.account_id == a.id)
                .and_then(|u| router::usage_pressure(u, at))
                .is_some_and(|p| p >= 1000.0)
    })
}

/// D1: when Auto must run a weaker model because every account that could serve the task is
/// out of quota, say which provider is blocked and when its quota resets, so the user can also
/// wait and resend. `None` means the weaker model is the honest best choice, not a quota trade.
async fn preferred_quota_hint(core: &Core, request: &str, target: i32) -> Option<String> {
    let preferred = router::provider_for(request, target);
    if !matches!(preferred, Provider::Claude | Provider::Gpt) {
        return None;
    }
    let accounts = core.store.accounts().ok()?;
    let usage = crate::read_usage(core).ok()?;
    let at = now();
    let blocked = accounts
        .iter()
        .filter(|a| a.provider == preferred)
        .any(|a| {
            core.limits.cooling(&a.id, at)
                || usage
                    .iter()
                    .find(|u| u.account_id == a.id)
                    .and_then(|u| router::usage_pressure(u, at))
                    .is_some_and(|p| p >= 1000.0)
        });
    if !blocked {
        return None;
    }
    // Only offer the wait when a blocked account really has a model for this difficulty.
    for a in accounts.iter().filter(|a| a.provider == preferred) {
        let Ok(models) = models_in(core, a, false, None, "").await else {
            continue;
        };
        if !models.iter().any(|m| router::model_tier(m) >= target) {
            continue;
        }
        let resets = usage.iter().find(|u| u.account_id == a.id).and_then(|u| {
            u.windows
                .iter()
                .map(|w| w.resets_at)
                .filter(|r| *r > at)
                .min()
        });
        let name = match preferred {
            Provider::Claude => "Claude",
            _ => "ChatGPT",
        };
        return Some(match resets {
            Some(at_reset) => format!(
                " The {name} account has a suitable model, but its quota is exhausted and resets {}.",
                in_about(at_reset - at)
            ),
            None => format!(" The {name} account has a suitable model, but its quota is exhausted."),
        });
    }
    None
}

/// Coarse, honest phrasing of a waiting time; the exact clock lives in the quota panel.
fn in_about(ms: i64) -> String {
    let minutes = (ms / 60_000).max(1);
    if minutes < 60 {
        format!("in about {minutes} minutes")
    } else if minutes < 48 * 60 {
        format!("in about {} hours", (minutes as f64 / 60.0).round() as i64)
    } else {
        format!("in about {} days", (minutes as f64 / 1440.0).round() as i64)
    }
}

/// Marks a plan Auto adapted to the user's earlier choices.
pub(crate) const PERSONALIZED: &str = " · personalized from your choices";

/// Auto's proposal adapted to what the user chose before for this kind and difficulty of
/// request (`personal.rs`). `None` keeps the routed model: no preference yet, or the preferred
/// account or model is not available now.
async fn personalize(
    core: &Core,
    workspace: &str,
    candidates: &[Account],
    text: &str,
    task: router::TaskProfile,
    plan: &mut Plan,
    selected: &ModelInfo,
) -> Option<ModelInfo> {
    let history = match crate::personal::history(&core.store) {
        Ok(history) => history,
        Err(error) => {
            eprintln!("Lumen: learned Auto choices could not be read: {error}");
            return None;
        }
    };
    if history.is_empty() {
        return None;
    }
    let kind = router::task_kind(text);
    let model = match crate::personal::preference(&history, kind, task.tier, task.effort, now())? {
        crate::personal::Preference::Exact(pick) => {
            // Accepting Auto's proposal is not a permanent pin. Preserve actual
            // overrides while allowing later evidence to supersede a default.
            if core.settings.lock().is_ok_and(|s| s.intelligence)
                && !history.iter().any(|c| {
                    c.kind == kind
                        && c.tier == task.tier
                        && c.effort == task.effort
                        && c.chosen.same_choice(&pick)
                        && c.chosen.account_id == pick.account_id
                        && (c.chosen.manual || c.recommended != c.chosen)
                })
            {
                return None;
            }
            let a = crate::personal::account_for(&pick, candidates)?;
            if emergency_pin(core, &a.provider).is_some_and(|id| id != pick.model) {
                return None;
            }
            let models = models_in(core, a, false, None, workspace).await.ok()?;
            let model = models.iter().find(|m| m.id == pick.model)?.clone();
            if !pick.effort.is_empty() && !model.efforts.contains(&pick.effort) {
                return None;
            }
            use_writer(plan, a, candidates);
            plan.effort = pick.effort;
            model
        }
        crate::personal::Preference::Shift { tier, grade } => {
            // OpenCode's emergency role keeps its curated model; a shift applies to the others.
            if matches!(plan.provider, Provider::Opencode | Provider::Unleashedapi) {
                return None;
            }
            let model = if tier == 0 {
                selected.clone()
            } else {
                let a = account(core, &plan.account_id).ok()?;
                let models = models_in(core, &a, false, None, workspace).await.ok()?;
                router::select_tier(&models, (router::model_tier(selected) + tier).clamp(0, 3))?
                    .clone()
            };
            let base = router::effort_grade(&resolve_effort(selected, &plan.effort));
            plan.effort = crate::personal::effort_name(base + grade).into();
            model
        }
    };
    plan.reason.push_str(PERSONALIZED);
    Some(model)
}

/// Auto asks before running its choice, unless the user already chose the route (routines,
/// continuations, resumes, audits), turned the question off, or confirmed this same choice for
/// the previous reply of the conversation (a "go on" does not ask again).
fn confirm_wanted(
    core: &Core,
    options: &RunOptions,
    plan: &Plan,
    history: &[Message],
    current: &str,
) -> bool {
    if options.audit_of.is_some()
        || options.resume_only
        || options.route_chosen
        || plan.strategy == "orchestra"
        || !core.settings.lock().map(|s| s.confirm_auto).unwrap_or(true)
    {
        return false;
    }
    let previous = history
        .iter()
        .rev()
        .find(|m| m.role == "assistant" && m.id != current)
        .and_then(|m| m.activity.iter().rev().find(|a| a.kind == "auto-choice"))
        .and_then(|a| serde_json::from_str::<serde_json::Value>(&a.text).ok());
    !previous.is_some_and(|v| {
        v["accountId"].as_str() == Some(plan.account_id.as_str())
            && v["model"].as_str() == plan.model.as_deref()
            && v["effort"].as_str() == Some(plan.effort.as_str())
    })
}

/// Auto's choice for this request, as the confirmation card shows it.
struct AutoChoice<'a> {
    plan: &'a Plan,
    writer: &'a Account,
    models: &'a [ModelInfo],
    weaker: bool,
    kind: &'static str,
    task: router::TaskProfile,
    /// Auto's proposal before the user's earlier choices adapted it.
    routed: Option<crate::personal::Pick>,
}

/// The model the user picked instead of Auto's choice.
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RouteAnswer {
    account_id: String,
    model: String,
    #[serde(default)]
    effort: String,
}

fn pick_of(a: &Account, model: &ModelInfo, effort: &str) -> crate::personal::Pick {
    crate::personal::Pick {
        provider: a.provider.id(),
        account_id: a.id.clone(),
        model: model.id.clone(),
        effort: effort.into(),
        tier: router::model_tier(model),
        grade: router::effort_grade(effort),
        manual: false,
    }
}

/// The plan for the model the user picked, checked like any manual choice: a signed-in
/// account that can take the request now, a model of its catalogue and an official level.
async fn chosen_route(
    core: &Core,
    s: &Session,
    plan: &Plan,
    options: &RunOptions,
    route: Option<&String>,
) -> Result<(Plan, Option<crate::personal::Pick>), String> {
    let route: RouteAnswer =
        serde_json::from_str(route.ok_or("Choose a model")?).map_err(|_| "Invalid model choice")?;
    let a = account(core, &route.account_id)?;
    let models = models_in(core, &a, false, None, &s.workspace).await?;
    let model = models.iter().find(|m| m.id == route.model).ok_or(
        "The selected model is no longer in this account's official catalog. Refresh models.",
    )?;
    crate::catalog::validate(&models, Some(&route.model), &route.effort)?;
    if !can_take_over(core, &a, options.access(), &crate::read_usage(core)?) {
        return Err(
            "This account or model cannot take the request now. Choose another model.".into(),
        );
    }
    let mut next = plan.clone();
    use_writer(&mut next, &a, &core.store.accounts()?);
    next.model = Some(model.id.clone());
    next.effort = resolve_effort(model, &route.effort);
    next.reason = "Model and reasoning chosen by the user".into();
    let mut pick = pick_of(&a, model, &next.effort);
    pick.manual = true;
    Ok((next, Some(pick)))
}

/// Shows Auto's choice and waits: the user keeps it or picks another model. Both answers are
/// remembered (`personal.rs`), so the next proposal for this kind of request follows the user.
async fn confirm_choice(
    app: &crate::host::EventHub,
    core: &Core,
    s: &Session,
    out: &mut Message,
    options: &RunOptions,
    choice: AutoChoice<'_>,
    cancel: &mut watch::Receiver<bool>,
) -> Result<(Plan, bool), String> {
    let plan = choice.plan;
    let model_id = plan.model.clone().unwrap_or_default();
    let info = choice.models.iter().find(|m| m.id == model_id);
    // A model missing from the catalogue has no model class to learn a shift from.
    let shown = info.map(|model| pick_of(choice.writer, model, &plan.effort));
    let model_name = info.map(|m| m.name.clone()).unwrap_or(model_id.clone());
    let facts = serde_json::json!({
        "provider": choice.writer.provider.id(),
        "account": choice.writer.name,
        "accountId": choice.writer.id,
        "model": model_id,
        "modelName": model_name,
        "effort": plan.effort,
        "personalized": plan.reason.contains(PERSONALIZED),
        "intelligence": plan.reason.strip_prefix("Lumen Intelligence · ").and_then(|s|s.split(" · ").next()),
        "weaker": choice.weaker,
    });
    let mut problem: Option<String> = None;
    loop {
        let mut facts = facts.clone();
        if let Some(problem) = problem.take() {
            facts["problem"] = problem.into();
        }
        let questions = vec![
            crate::interactions::Question {
                id: "choice".into(),
                header: "Auto".into(),
                question: format!(
                    "Lumen chose {model_name} · {} ({}). Use it, or choose another model?",
                    if plan.effort.is_empty() {
                        "default effort"
                    } else {
                        &plan.effort
                    },
                    choice.writer.name
                ),
                options: vec![
                    crate::interactions::OptionItem {
                        label: "Use".into(),
                        description: "Run the request with Auto's choice.".into(),
                    },
                    crate::interactions::OptionItem {
                        label: "Choose another".into(),
                        description: "Run it with the model and reasoning in `route`.".into(),
                    },
                ],
                multi_select: false,
                secret: false,
                optional: false,
            },
            crate::interactions::Question {
                id: "route".into(),
                header: "Model".into(),
                question: "The account, model and reasoning chosen instead.".into(),
                options: vec![],
                multi_select: false,
                secret: false,
                optional: true,
            },
        ];
        let connection = crate::interactions::Connection::default();
        let (activity, receive) =
            connection.ask_auto_choice(questions, "auto-choice".into(), facts)?;
        note(app, &s.id, out, &activity.kind, activity.text);
        core.store.save_message(&s.id, out)?;
        // Nothing runs until the user answers, so the conversation reads as waiting for them.
        let _ = core.store.status(&s.id, "waiting");
        event(app, &s.id, &out.id, "status", "waiting");
        let answer = tokio::select! {biased;_=cancel.changed()=>{connection.cancel("auto-choice");None},answer=receive=>answer.ok()};
        connection.drain(&mut |activity| note(app, &s.id, out, &activity.kind, activity.text));
        core.store.save_message(&s.id, out)?;
        if answer.is_some() {
            let _ = core.store.status(&s.id, "running");
            event(app, &s.id, &out.id, "status", "running");
        }
        let Some(answer) = answer else {
            return Err("Cancelled".into());
        };
        let changed = match answer
            .get("choice")
            .and_then(|v| v.first())
            .map(String::as_str)
        {
            Some("Use") => false,
            Some("Choose another") => true,
            _ => {
                problem = Some("Choose Use or another model.".into());
                continue;
            }
        };
        let (next, chosen) = if changed {
            match chosen_route(
                core,
                s,
                plan,
                options,
                answer.get("route").and_then(|v| v.first()),
            )
            .await
            {
                Ok(route) => route,
                Err(error) => {
                    problem = Some(error);
                    continue;
                }
            }
        } else {
            (plan.clone(), shown.clone())
        };
        let recommended = choice.routed.clone().or_else(|| shown.clone());
        if let (Some(recommended), Some(chosen)) = (recommended, chosen) {
            let learned = crate::personal::Choice {
                at: now(),
                kind: choice.kind.into(),
                tier: choice.task.tier,
                effort: choice.task.effort,
                recommended,
                chosen,
            };
            if let Err(error) = crate::personal::record(&core.store, &learned) {
                eprintln!("Lumen: the Auto choice could not be remembered: {error}");
            }
        }
        note(
            app,
            &s.id,
            out,
            "auto-choice",
            serde_json::json!({
                "accountId": next.account_id,
                "model": next.model,
                "effort": next.effort,
                "changed": changed,
            })
            .to_string(),
        );
        if changed {
            note(
                app,
                &s.id,
                out,
                "plan",
                format!(
                    "{} · {} reasoning · {}",
                    next.strategy, next.effort, next.reason
                ),
            );
        }
        core.store.save_message(&s.id, out)?;
        return Ok((next, changed));
    }
}

fn use_writer(plan: &mut Plan, a: &Account, accounts: &[Account]) {
    plan.provider = a.provider.clone();
    plan.account_id = a.id.clone();
    if plan.strategy != "single" {
        plan.partner_account = router::review_partner(accounts, a).map(|b| b.id.clone());
        if plan.partner_account.is_none() {
            plan.strategy = "single".into();
        }
    }
}

/// The native session of `out` on `account`, continued with `prompt`.
fn continue_reply(
    out: &Message,
    account: &Account,
    workspace: &str,
    prompt: String,
) -> Option<Resume> {
    native_of(out)
        .filter(|n| n.account == account.id && n.workspace == workspace)
        .map(|n| Resume {
            session: n.session,
            prompt,
            replay: None,
        })
}

/// Native CLI session a visible reply left behind. The next turn on the same account and
/// folder continues it instead of replaying the chat as text.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
pub(crate) struct Native {
    pub account: String,
    pub session: String,
    pub workspace: String,
    #[serde(default)]
    pub context_revision: Option<String>,
}

/// A native session to continue, and the prompt that carries only the new request.
#[derive(Debug, Clone)]
pub(crate) struct Resume {
    pub session: String,
    pub prompt: String,
    pub replay: Option<RunOptions>,
}

pub(crate) fn native_of(m: &Message) -> Option<Native> {
    m.activity
        .iter()
        .rev()
        .find(|a| a.kind == "native")
        .and_then(|a| serde_json::from_str(&a.text).ok())
}

/// The native session to continue, when the reply right before the latest request came from
/// the same account in the same folder. Any other shape (a provider switch, Both, an edited
/// history, Ask first) falls back to the full replay.
pub(crate) fn resumable(
    messages: &[Message],
    exclude: &[&str],
    account: &Account,
    workspace: &str,
    _access: AccessMode,
) -> Option<(String, Message)> {
    if crate::adapter_contract::contract(&account.provider)
        .native_resume
        .support
        != crate::adapter_contract::Support::Available
    {
        return None;
    }
    let shown: Vec<&Message> = messages
        .iter()
        .filter(|m| !exclude.contains(&m.id.as_str()))
        .collect();
    let (request, rest) = shown.split_last()?;
    let previous = rest.last()?;
    if request.role != "user" || previous.role != "assistant" {
        return None;
    }
    let native = native_of(previous)?;
    (native.account == account.id
        && Path::new(&native.workspace) == Path::new(workspace)
        && !native.session.is_empty())
    .then(|| (native.session, (*request).clone()))
}

/// Prompt for a resumed native session: only what is new this turn.
pub(crate) async fn resume_prompt(
    core: &Core,
    s: &Session,
    exclude: &[&str],
    account: &Account,
    options: &RunOptions,
) -> Option<Resume> {
    if options.audit_of.is_some() {
        return None;
    }
    let messages = core.store.messages(&s.id).ok()?;
    let (session, request) =
        resumable(&messages, exclude, account, &s.workspace, options.access())?;
    let workspace = PathBuf::from(&s.workspace);
    let attached = if options.attachments.is_empty() {
        String::new()
    } else {
        format!(
            "\nFiles attached by the user:\n{}",
            context::attachments(&workspace, &options.attachments).ok()?
        )
    };
    let text = context::spill(&workspace, &request.text).0;
    let previous_native = messages
        .iter()
        .rev()
        .filter(|m| !exclude.contains(&m.id.as_str()))
        .find_map(native_of);
    let owned = crate::workstate::owned_context_from(core, s, &messages, &[]).ok()?;
    let old_context = previous_native
        .as_ref()
        .and_then(|n| n.context_revision.as_ref());
    let changed = old_context != Some(&owned.revision);
    let delta = if changed && owned.text.is_empty() && old_context.is_some() {
        "\nLumen's current project/check context is empty. Previously supplied notes/checks are not current evidence; do not infer passing validation.\n".to_string()
    } else if changed {
        format!(
            "{}{}",
            if old_context.is_some() {
                "\nThe following replaces Lumen's previously supplied project/check context. Omitted checks are not current evidence; do not infer passing validation.\n"
            } else {
                ""
            },
            owned.text
        )
    } else {
        String::new()
    };
    Some(Resume {
        session,
        replay: Some(options.clone()),
        prompt: format!(
            "[Lumen: {}]\n{delta}{text}{attached}",
            permission_text(options.access())
        ),
    })
}

// Stage keeps the app/session/output references explicit across asynchronous worker calls.
#[allow(clippy::too_many_arguments)]
pub async fn stage(
    app: &crate::host::EventHub,
    core: &Core,
    s: &Session,
    out: &mut Message,
    a: &Account,
    prompt: &str,
    model: Option<&str>,
    effort: &str,
    access: AccessMode,
    cancel: watch::Receiver<bool>,
    visible: bool,
) -> Result<String, String> {
    stage_with(
        app, core, s, out, a, prompt, model, effort, access, cancel, visible, None,
    )
    .await
}

/// A stage that continues `resume` when given. A missing session is replayed once
/// only before observed work; completed effects must never be blindly repeated.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn stage_with(
    app: &crate::host::EventHub,
    core: &Core,
    s: &Session,
    out: &mut Message,
    a: &Account,
    prompt: &str,
    model: Option<&str>,
    effort: &str,
    access: AccessMode,
    cancel: watch::Receiver<bool>,
    visible: bool,
    resume: Option<&Resume>,
) -> Result<String, String> {
    let mut replay_guard = ResumeReplayGuard::default();
    stage_observed(
        app,
        core,
        s,
        out,
        a,
        prompt,
        model,
        effort,
        access,
        cancel,
        visible,
        resume,
        &mut replay_guard,
        None,
        &[],
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn stage_observed(
    app: &crate::host::EventHub,
    core: &Core,
    s: &Session,
    out: &mut Message,
    a: &Account,
    prompt: &str,
    model: Option<&str>,
    effort: &str,
    access: AccessMode,
    cancel: watch::Receiver<bool>,
    visible: bool,
    resume: Option<&Resume>,
    replay_guard: &mut ResumeReplayGuard,
    mut progress: Option<&mut AutopilotProgress>,
    images: &[PathBuf],
) -> Result<String, String> {
    let config = config_dir(core, a);
    let mut trace = crate::execution::Trace::new(a.provider.binary());
    trace.publish(app, &s.id, out, true);
    if visible {
        let _ = core.store.save_message(&s.id, out);
    }
    let capabilities = crate::adapter_contract::contract(&a.provider);
    let resume = resume.filter(|_| {
        capabilities.native_resume.support == crate::adapter_contract::Support::Available
    });
    let native_skills =
        capabilities.native_skills.support == crate::adapter_contract::Support::Available;
    let stripped = if native_skills {
        without(prompt, SKILLS_OPEN, SKILLS_CLOSE)
    } else {
        prompt.to_owned()
    };
    let stripped = if !matches!(
        a.provider,
        Provider::Ollama | Provider::Opencode | Provider::Cursor | Provider::Droid
    ) {
        stripped
    } else {
        without(&stripped, GRAPH_OPEN, GRAPH_CLOSE)
    };
    // Measured on Codex: no shorter replies or fewer tokens, more tool calls. It keeps its own style.
    let stripped = if a.provider == Provider::Gpt {
        without(&stripped, LEAN_OPEN, LEAN_CLOSE)
    } else {
        stripped
    };
    let prompt = stripped.as_str();
    let full_prompt = prompt;
    let prompt = resume.map(|r| r.prompt.as_str()).unwrap_or(prompt);
    let completion_prompt;
    let prompt = if progress.is_some() {
        completion_prompt = format!("{prompt}\n\n{AUTOPILOT_COMPLETION}");
        &completion_prompt
    } else {
        prompt
    };
    let workspace = PathBuf::from(&s.workspace);
    let context_revision = Some(crate::workstate::owned_context(core, s)?.revision);
    let mut checkpoint = std::time::Instant::now();
    if !out.activity.iter().any(|a| a.kind == "workspace-root") {
        note(app, &s.id, out, "workspace-root", s.workspace.clone());
    }
    let mut models = match models_in(core, a, false, Some(cancel.clone()), &s.workspace).await {
        Ok(models) => models,
        Err(e) => {
            trace.finish(&Err(e.clone()));
            trace.publish(app, &s.id, out, true);
            return Err(e);
        }
    };
    if a.provider.is_api() && model.is_some_and(|id| !models.iter().any(|m| m.id == id)) {
        crate::extend_api(core, a, &mut models);
    }
    let selected = if let Some(id) = model {
        models.iter().find(|m| m.id == id)
    } else {
        models
            .iter()
            .find(|m| m.is_default)
            .or_else(|| models.first())
    };
    let Some(selected) = selected else {
        let error = "The requested model is unavailable in this account's catalog".to_string();
        trace.finish(&Err(error.clone()));
        trace.publish(app, &s.id, out, true);
        return Err(error);
    };
    let resolved_effort = resolve_effort(selected, effort);
    trace.phase("capacity");
    trace.publish(app, &s.id, out, true);
    if visible {
        let _ = core.store.save_message(&s.id, out);
    }
    let mut waiting = cancel.clone();
    let permit = tokio::select! {
        biased;
        _ = waiting.changed() => Err("Cancelled".to_string()),
        p = core.inference.clone().acquire_owned() => p.map_err(|e| e.to_string()),
    };
    let permit = match permit {
        Ok(permit) => permit,
        Err(e) => {
            trace.finish(&Err(e.clone()));
            trace.publish(app, &s.id, out, true);
            return Err(e);
        }
    };
    note(
        app,
        &s.id,
        out,
        "model",
        format!(
            "{} · {} · {}",
            a.provider.binary(),
            selected.name,
            if resolved_effort.is_empty() {
                "provider default reasoning"
            } else {
                &resolved_effort
            }
        ),
    );
    // Context measurement for the meter: the first request of the turn carries the prompt plus
    // the CLI's own instructions and tools, so the difference from the local estimate is the
    // overhead every later prompt will also pay.
    let prompt_tokens = context::estimate(prompt);
    trace.phase("starting-provider");
    trace.publish(app, &s.id, out, true);
    if visible {
        let _ = core.store.save_message(&s.id, out);
    }
    let mut reported = None;
    let mut measured = Measured {
        provider: Some(a.provider.clone()),
        ..Default::default()
    };
    let mut native: Option<String> = None;
    let retry_cancel = cancel.clone();
    let prefs = crate::settings::AppSettings::load(&core.root);
    let capture_sources = (a.provider.is_api() && prefs.code_mode == crate::settings::CodeMode::On)
        || (a.provider == Provider::Ollama && prefs.ollama_code_models.contains(&selected.id))
        || crate::code_mcp::enabled(&prefs, &a.provider);
    let (rlm_sources, automatic) = if capture_sources || a.provider.is_api() {
        let messages = core.store.messages(&s.id)?;
        let options = messages
            .iter()
            .rev()
            .find(|m| m.role == "user")
            .and_then(|m| m.activity.iter().find(|a| a.kind == "run-options"))
            .and_then(|a| serde_json::from_str::<RunOptions>(&a.text).ok());
        let automatic = a.provider.is_api() && options.as_ref().is_some_and(|o| o.mode == "auto");
        let sources = if capture_sources {
            let attachments = options.map(|o| o.attachments).unwrap_or_default();
            let accounts = core
                .store
                .accounts()?
                .into_iter()
                .filter(|a| !core.limits.cooling(&a.id, now()))
                .collect();
            let mut sources = crate::rlm::Sources::new(accounts);
            sources.capture(&workspace, &attachments, &messages);
            Some(sources)
        } else {
            None
        };
        (sources, automatic)
    } else {
        (None, false)
    };
    let mut awaiting_input = false;
    let result = providers::execute_with_images(
        providers::Invocation {
            rlm: rlm_sources.as_ref(),
            automatic,
            browser: None,
            browser_scope: Some(&s.id),
            browser_artifacts: Some(std::path::Path::new(&s.workspace)),
            account: a,
            config: &config,
            workspace: &workspace,
            prompt,
            model: Some(&selected.id),
            effort: &resolved_effort,
            access,
            approvals: core
                .approvals
                .clone()
                .map(|keeper| crate::approvals::Approvals {
                    keeper,
                    chat: s.id.clone(),
                    worker: None,
                }),
            resume: resume.map(|r| r.session.as_str()),
        },
        images,
        cancel,
        |activity| {
            // Observe before lifecycle events are discarded or activity is compacted.
            replay_guard.observe(&activity);
            if let Some(progress) = progress.as_deref_mut() {
                progress.observe(&activity);
            }
            // Timing signals carry no provider content and do not add IPC/SQLite writes.
            // The existing snapshot checkpoint/finish publishes the accumulated offsets.
            if matches!(activity.kind.as_str(), "latency" | "code-metrics") {
                trace.observe(&activity);
                return;
            }
            let changed = trace.observe(&activity);
            trace.publish(app, &s.id, out, changed);
            if visible && changed {
                let _ = core.store.save_message(&s.id, out);
                checkpoint = std::time::Instant::now();
            }
            // Lifecycle pairs have already updated the bounded trace. Do not let hidden
            // per-tool rows evict native sessions, questions or checkpoints from activity.
            if matches!(activity.kind.as_str(), "tool-start" | "tool-end") {
                return;
            }
            let input_needed =
                activity.kind == "interaction" || activity.kind == "interaction-result";
            if activity.kind == "quota" {
                crate::record_claude_usage(core, app, &a.id, &activity.text);
                return;
            }
            if activity.kind == "pid" {
                return;
            }
            if activity.kind == "session" {
                native = Some(activity.text);
                if visible {
                    out.activity.retain(|item| item.kind != "native");
                    out.activity.push(Activity {
                        kind: "native".into(),
                        text: serde_json::json!({"account":a.id,"session":native,"workspace":s.workspace,"context_revision":context_revision}).to_string(),
                    });
                    if let Err(error) = core.store.save_message(&s.id, out) {
                        eprintln!("Could not save the native session for recovery: {error}");
                    }
                }
                return;
            }
            if activity.kind == "usage" || activity.kind == "window" {
                let Ok(n) = activity.text.parse::<u64>() else {
                    return;
                };
                if activity.kind == "window" {
                    measured.window = Some(n);
                } else {
                    if a.provider == Provider::Claude && resume.is_none() {
                        measured
                            .overhead
                            .get_or_insert(n.saturating_sub(prompt_tokens));
                    }
                    reported = Some(n);
                    measured.latest = n;
                }
                // Only the latest measurement matters: each request replaces the last one.
                out.activity.retain(|a| a.kind != "usage");
                out.activity.push(Activity {
                    kind: "usage".into(),
                    text: serde_json::to_string(&measured).unwrap_or_default(),
                });
                return;
            }
            if visible && ["delta", "replace"].contains(&activity.kind.as_str()) {
                if activity.kind == "delta" {
                    out.text.push_str(&activity.text);
                } else {
                    out.text = activity.text.clone();
                }
                event(app, &s.id, &out.id, &activity.kind, &activity.text);
            } else if !["delta", "replace"].contains(&activity.kind.as_str()) {
                event(app, &s.id, &out.id, &activity.kind, &activity.text);
                crate::activity::record(&mut out.activity, activity);
            }
            if visible && (input_needed || checkpoint.elapsed().as_millis() > 750) {
                let _ = core.store.save_message(&s.id, out);
                checkpoint = std::time::Instant::now();
            }
            if visible && input_needed && awaiting_input != trace.awaiting_input() {
                awaiting_input = trace.awaiting_input();
                let status = if awaiting_input { "waiting" } else { "running" };
                let _ = core.store.status(&s.id, status);
                event(app, &s.id, &out.id, "status", status);
            }
        },
    )
    .await;
    crate::usage_history::stage(
        core,
        a,
        s,
        reported,
        if result.is_ok() { prompt_tokens } else { 0 },
    );
    trace.finish(&result);
    trace.publish(app, &s.id, out, true);
    if let (Some(_), Err(e)) = (resume, &result) {
        if replay_guard.allows(e, &out.text, *retry_cancel.borrow())
            && !resume
                .and_then(|r| r.replay.as_ref())
                .is_some_and(|o| o.resume_only)
        {
            drop(permit);
            out.activity.retain(|x| x.kind != "native");
            let replay = if full_prompt.is_empty() {
                if let Some(options) = resume.and_then(|r| r.replay.as_ref()) {
                    Some(build_prompt(core, s, &[&out.id], options).await?.0)
                } else {
                    None
                }
            } else {
                None
            };
            return Box::pin(stage_observed(
                app,
                core,
                s,
                out,
                a,
                replay.as_deref().unwrap_or(full_prompt),
                model,
                effort,
                access,
                retry_cancel,
                visible,
                None,
                replay_guard,
                progress,
                images,
            ))
            .await;
        }
    }
    let result = result.map_err(|error| {
        if resume.is_some() && resume_unavailable(&error) && replay_guard.work_observed {
            format!("{error}. Lumen did not replay this request because provider activity was already observed; inspect the recorded work before retrying.")
        } else {
            error
        }
    });
    if result.is_ok() {
        core.limits.record_turn(&a.id, now());
    }
    // A quota interruption still belongs to a valid native session, including partial work.
    if (result.is_ok()
        || result
            .as_ref()
            .err()
            .is_some_and(|error| limits::is_rate_limit(error)))
        && (visible || resume.is_some())
    {
        // Codex may not repeat the id on resume; the continued session keeps its own.
        if let Some(session) = native.or_else(|| resume.map(|r| r.session.clone())) {
            out.activity.retain(|x| x.kind != "native");
            out.activity.push(Activity {
                kind: "native".into(),
                text: serde_json::to_string(&Native {
                    account: a.id.clone(),
                    session,
                    workspace: s.workspace.clone(),
                    context_revision,
                })
                .unwrap_or_default(),
            });
        }
    }
    result
}

/// Missing-session replay and quota fallback require no observed model work.
/// Unknown activity is deliberately treated as work, not assumed harmless.
#[derive(Default)]
pub(crate) struct ResumeReplayGuard {
    work_observed: bool,
}

impl ResumeReplayGuard {
    pub(crate) fn observe(&mut self, activity: &Activity) {
        if activity.kind == "error" && limits::is_rate_limit(&activity.text) {
            return;
        }
        if !matches!(
            activity.kind.as_str(),
            "pid"
                | "session"
                | "latency"
                | "code-metrics"
                | "quota"
                | "native-usage"
                | "window"
                | "connector-status"
                | "api-cost"
                | "cache"
                | "provider-cost"
        ) {
            self.work_observed = true;
        }
    }

    fn allows(&self, error: &str, text: &str, cancelled: bool) -> bool {
        self.before_work(text, cancelled) && resume_unavailable(error)
    }

    pub(crate) fn before_work(&self, text: &str, cancelled: bool) -> bool {
        !cancelled && !self.work_observed && text.trim().is_empty()
    }
}

fn resume_unavailable(error: &str) -> bool {
    let error = error.to_lowercase();
    [
        "session not found",
        "thread not found",
        "no conversation found",
        "could not find thread",
        "unknown session",
        "unknown thread",
    ]
    .iter()
    .any(|s| error.contains(s))
}

/// Run follow-up work (Orchestra steps) as this conversation's job: saves the
/// user message, creates the assistant message and tracks status like a turn.
pub(crate) async fn spawn_turn<F, Fut>(
    app: crate::host::EventHub,
    core: Arc<Core>,
    id: String,
    mut user: Message,
    work: F,
) -> Result<(), String>
where
    F: FnOnce(crate::host::EventHub, Arc<Core>, Session, Message, watch::Receiver<bool>) -> Fut
        + Send
        + 'static,
    Fut: Future<Output = (Message, Result<(), String>)> + Send + 'static,
{
    let session = core.store.session(&id)?;
    let (tx, rx) = watch::channel(false);
    {
        let mut jobs = core.jobs.lock().map_err(|_| "Jobs lock failed")?;
        if core.stopping.load(std::sync::atomic::Ordering::SeqCst) {
            return Err("Lumen is stopping".into());
        }
        if jobs.contains_key(&id) {
            return Err("This conversation already has a running turn".into());
        }
        jobs.insert(id.clone(), tx);
    }
    crate::execution::queued(&mut user);
    if let Err(e) = core.store.insert_message(&id, &user) {
        if let Ok(mut j) = core.jobs.lock() {
            j.remove(&id);
        }
        return Err(e);
    }
    let _ = core.store.status(&id, "waiting");
    let (task_app, task_core, task_id, task_rx) =
        (app.clone(), core.clone(), id.clone(), rx.clone());
    let task = tokio::spawn(async move {
        let mut cancelled = rx.clone();
        let permit = tokio::select! {biased;_=cancelled.changed()=>None,p=core.slots.clone().acquire_owned()=>p.ok()};
        let mid = crate::models::id();
        let output = Message {
            id: mid.clone(),
            role: "assistant".into(),
            text: String::new(),
            activity: vec![],
        };
        let _ = core.store.save_message(&id, &output);
        event(&app, &id, &mid, "start", "");
        let (mut output, result) = if permit.is_none() {
            (output, Err("Cancelled".to_string()))
        } else {
            let _ = core.store.status(&id, "running");
            event(&app, &id, &mid, "status", "running");
            work(app.clone(), core.clone(), session, output, rx).await
        };
        crate::execution::phase(
            &app,
            &id,
            &mut output,
            match &result {
                Ok(()) => "turn-returned",
                Err(e) if e == "Cancelled" => "turn-interrupted",
                Err(_) => "turn-error",
            },
        );
        drop(permit);
        if let Err(e) = &result {
            note(&app, &id, &mut output, "error", friendly(e));
        }
        let _ = core.store.save_message(&id, &output);
        let status = finished_status(&result, &output);
        let _ = core.store.status(&id, status);
        if let Ok(mut j) = core.jobs.lock() {
            j.remove(&id);
        }
        event(&app, &id, &mid, "done", status);
    });
    supervise(task_app, task_core, task_id, task_rx, task);
    Ok(())
}

const AUTOPILOT_COMPLETION: &str = "Lumen Autopilot completion check. When the user asks for an action, use your native tools and finish it before replying. \
    Try an available workspace tool before reporting that access is missing. Recover from nonessential tool errors. \
    For UI issues, inspect any supplied screenshots and identify the exact element and interaction state before editing. \
    Verify the reported behavior through the relevant interaction when feasible, and say what you actually observed. \
    A source change or a Git diff alone does not verify a visual result. If you believe the requested state already exists, verify it against the user's evidence before closing the task. \
    Put exactly one of these markers at the end of your final answer: <!-- lumen-autopilot: done --> when the requested work is delivered (including questions and verified no-ops), \
    even if a check could not run here or a limit remains: then name what was not verified or is missing, and why. \
    <!-- lumen-autopilot: continue --> if authorized work remains that you can do yourself now; before that marker, state what remains and the next action. \
    <!-- lumen-autopilot: blocked --> only when the requested work itself cannot proceed without something only the user can provide or do outside this conversation; say exactly what is needed. \
    Ask decisions with the structured question tool instead of stopping.";

const AUTOPILOT_CONTINUE: &str = "Continue the current user request from this native session. Use existing tool results and take the next unfinished step. Reuse passing checks unless their inputs changed. Preserve user decisions, approval outcomes and existing changes. Never repeat external or irreversible actions with an uncertain outcome. If a user decision is needed, ask using the structured question tool. Explain an actual blocker if you cannot proceed safely.";

/// Activity kind for an Autopilot run that stopped on its own terms: the assistant explained a
/// blocker, the run stopped advancing, or it reached the attempt cap. The reply and its work are
/// kept; the session ends `partial` for the user to review, not as an error.
const AUTOPILOT_STOPPED: &str = "autopilot-stopped";

/// Autonomous loops are always bounded: completion markers can be missing and models can stall.
const AUTOPILOT_MAX_ATTEMPTS: usize = 10;

fn autopilot_stop(
    app: &crate::host::EventHub,
    s: &Session,
    out: &mut Message,
    reason: &str,
) -> String {
    note(
        app,
        &s.id,
        out,
        AUTOPILOT_STOPPED,
        serde_json::json!({ "reason": reason }).to_string(),
    );
    out.text.clone()
}

/// Session status when a turn ends.
fn finished_status(result: &Result<(), String>, output: &Message) -> &'static str {
    match result {
        Ok(()) if output.activity.iter().any(|a| a.kind == AUTOPILOT_STOPPED) => "partial",
        Ok(()) => "completed",
        Err(e) if e == "Cancelled" => "interrupted",
        Err(_) => "error",
    }
}

#[derive(Default)]
struct AutopilotProgress {
    seen: std::collections::HashSet<u64>,
    advanced: bool,
    retried_stall: bool,
}

impl AutopilotProgress {
    fn observe(&mut self, activity: &Activity) {
        if !matches!(activity.kind.as_str(), "tool-end" | "interaction-result") {
            return;
        }
        let Ok(row) = serde_json::from_str::<serde_json::Value>(&activity.text) else {
            return;
        };
        if let Some(id) = row["evidence"].as_u64() {
            self.advanced |= self.seen.insert(id);
        } else if row["kind"] == "question" && row["cancelled"] != true {
            self.advanced = true;
        }
    }
}

#[derive(PartialEq, Eq)]
enum AutopilotOutcome {
    Done,
    Blocked,
    Continue,
    Unconfirmed,
}

fn autopilot_outcome(text: &str) -> (&str, AutopilotOutcome) {
    let text = text.trim_end();
    let Some((body, status)) = text.rsplit_once("<!-- lumen-autopilot: ") else {
        return (text, AutopilotOutcome::Unconfirmed);
    };
    let outcome = match status {
        "done -->" if !body.trim().is_empty() => AutopilotOutcome::Done,
        "blocked -->" if !body.trim().is_empty() => AutopilotOutcome::Blocked,
        "continue -->" if !body.trim().is_empty() => AutopilotOutcome::Continue,
        "done -->" | "blocked -->" | "continue -->" => AutopilotOutcome::Unconfirmed,
        _ => return (text, AutopilotOutcome::Unconfirmed),
    };
    (body.trim_end(), outcome)
}

/// Why a quota stop did not continue on its own, as facts the client words in the user's
/// language. `detail` is the provider's own message.
fn quota_stop(
    app: &crate::host::EventHub,
    s: &Session,
    out: &mut Message,
    account: &Account,
    model: Option<&str>,
    reason: &str,
    detail: &str,
) {
    note(
        app,
        &s.id,
        out,
        "quota-stop",
        serde_json::json!({"provider":account.provider,"account":account.name,"accountId":account.id,"model":model,"reason":reason,"detail":detail}).to_string(),
    );
}

/// Recheck the account selected in the handoff composer before starting a new turn.
pub(crate) fn can_take_over(
    core: &Core,
    b: &Account,
    access: AccessMode,
    usage: &[AccountUsage],
) -> bool {
    core.logins.recent(&b.id) != Some(true)
        && !core.limits.cooling(&b.id, now())
        && !usage
            .iter()
            .find(|u| u.account_id == b.id)
            .and_then(|u| router::usage_pressure(u, now()))
            .is_some_and(|p| p >= 1000.0)
        && (access != AccessMode::Ask
            || crate::adapter_contract::contract(&b.provider)
                .ask_first
                .support
                == crate::adapter_contract::Support::Available)
}

/// Keep partial work on a quota stop and let the user choose how to continue.
#[allow(clippy::too_many_arguments)]
async fn writer_turn(
    app: &crate::host::EventHub,
    core: &Core,
    s: &Session,
    out: &mut Message,
    a: &Account,
    prompt: &str,
    model: Option<&str>,
    effort: &str,
    options: &RunOptions,
    cancel: watch::Receiver<bool>,
    single: bool,
    resume: Option<&Resume>,
) -> Result<String, String> {
    let access = options.access();
    let current = a;
    let current_model = model;
    let current_effort = effort;
    let mut continuation = None;
    let mut progress = AutopilotProgress::default();
    let mut checked_attempts = 0;
    let mut partial = String::new();
    loop {
        let mut guard = ResumeReplayGuard::default();
        let check_completion = single
            && access == AccessMode::Autopilot
            && current.provider == Provider::Gpt
            && core.approvals.is_some()
            && options.audit_of.is_none();
        let images = if continuation.is_none()
            && current.provider == Provider::Gpt
            && core.approvals.is_some()
        {
            context::image_attachments(Path::new(&s.workspace), &options.attachments)?
        } else {
            Vec::new()
        };
        let result = stage_observed(
            app,
            core,
            s,
            out,
            current,
            prompt,
            current_model,
            current_effort,
            access,
            cancel.clone(),
            true,
            continuation.as_ref().or(resume),
            &mut guard,
            check_completion.then_some(&mut progress),
            &images,
        )
        .await;
        let error = match result {
            Ok(text) if check_completion => {
                checked_attempts += 1;
                let (body, outcome) = autopilot_outcome(&text);
                out.text = if body.is_empty() {
                    std::mem::take(&mut partial)
                } else {
                    body.to_owned()
                };
                event(app, &s.id, &out.id, "replace", &out.text);
                if outcome == AutopilotOutcome::Done {
                    return Ok(out.text.clone());
                }
                // A Stop wins over any stop reason the assistant gave.
                if *cancel.borrow() {
                    return Err("Cancelled".into());
                }
                // The assistant explained why it stopped: its reply is the outcome, not a
                // Lumen or provider failure.
                if outcome == AutopilotOutcome::Blocked {
                    return Ok(autopilot_stop(app, s, out, "blocked"));
                }
                let advanced = std::mem::take(&mut progress.advanced);
                if !advanced && progress.retried_stall {
                    return Ok(autopilot_stop(app, s, out, "stalled"));
                }
                if checked_attempts >= AUTOPILOT_MAX_ATTEMPTS {
                    return Ok(autopilot_stop(app, s, out, "limit"));
                }
                progress.retried_stall = !advanced;
                let mut next = continue_reply(
                    out,
                    current,
                    &s.workspace,
                    if advanced {
                        AUTOPILOT_CONTINUE.into()
                    } else {
                        format!("{AUTOPILOT_CONTINUE} The previous attempt showed no new tool results. Use the existing evidence to finish, try a different step, or report what prevents further work.")
                    },
                )
                .ok_or(
                    "Autopilot could not confirm completion and the native session is unavailable.",
                )?;
                let mut resume_options = options.clone();
                resume_options.resume_only = true;
                next.replay = Some(resume_options);
                note(
                    app,
                    &s.id,
                    out,
                    "resume",
                    "Autopilot is continuing unfinished work in the same Codex session.".into(),
                );
                core.store.save_message(&s.id, out)?;
                partial = std::mem::take(&mut out.text);
                event(app, &s.id, &out.id, "replace", "");
                continuation = Some(next);
                continue;
            }
            Ok(text) => return Ok(text),
            Err(e) => e,
        };
        if continuation.is_some() && out.text.is_empty() {
            out.text = std::mem::take(&mut partial);
            event(app, &s.id, &out.id, "replace", &out.text);
        }
        if !limits::is_rate_limit(&error) {
            return Err(error);
        }
        if current.provider == Provider::Claude && limits::is_model_spend_limit(&error) {
            if let Some(model) = current_model {
                let resolved = core.catalogs.lock().ok().and_then(|catalogs| {
                    let (_, models) = catalogs.get(&current.id)?;
                    models
                        .iter()
                        .find(|m| m.id == model)
                        .map(|m| m.resolved_model().to_owned())
                });
                core.limits.cool_model(
                    &current.id,
                    resolved.as_deref().unwrap_or(model),
                    now() + 15 * 60_000,
                );
            }
            let detail = error.strip_prefix(limits::RATE_LIMIT).unwrap_or(&error);
            quota_stop(app, s, out, current, current_model, "model-access", detail);
            return Err(format!("Claude Code rejected {} with a spending or model-access limit. Lumen could not verify an account quota limit. {detail}", current_model.unwrap_or("the selected model")));
        }
        let (reset, estimated) = crate::quota_resume::reset(core, &current.id, &error);
        core.limits.cool(&current.id, reset);
        if !limits::is_model_spend_limit(&error) {
            note(app, &s.id, out, "quota-reset", serde_json::json!({"at":reset,"estimated":estimated,"accountId":current.id,"model":current_model,"effort":current_effort,"workspace":s.workspace}).to_string());
        }
        let detail = error
            .strip_prefix(limits::RATE_LIMIT)
            .unwrap_or(&error)
            .to_owned();
        let resumed = continuation.is_some()
            || resume
                .and_then(|r| r.replay.as_ref())
                .is_some_and(|o| o.resume_only);
        let observed = resumed || !guard.before_work(&out.text, *cancel.borrow());
        quota_stop(
            app,
            s,
            out,
            a,
            current_model,
            if observed { "observed" } else { "paused" },
            &detail,
        );
        core.store.save_message(&s.id, out)?;
        return Err(error);
    }
}

pub(crate) fn checkpoint_of(m: &Message) -> Option<String> {
    m.activity
        .iter()
        .find(|a| a.kind == "checkpoint")
        .map(|a| a.text.clone())
}

/// A conversation title from its first request: whole words up to 60 characters, and an
/// ellipsis when the request goes on, never a word cut in half.
fn title_of(text: &str) -> String {
    const MAX: usize = 60;
    let mut title = String::new();
    let mut cut = false;
    for word in text.split_whitespace() {
        let len = title.chars().count() + usize::from(!title.is_empty()) + word.chars().count();
        if len > MAX {
            cut = true;
            if title.is_empty() {
                title = word.chars().take(MAX).collect();
            }
            break;
        }
        if !title.is_empty() {
            title.push(' ');
        }
        title.push_str(word);
    }
    if cut {
        let kept = title
            .trim_end_matches([',', ';', ':', '-', '(', '.'])
            .to_string();
        format!("{kept}…")
    } else {
        title
    }
}

const LATEST_ONLY: &str = "\n\nEarlier assistant replies above are context: do not repeat them.\n";

/// Shared prompt: skills, LUMEN.md, compact history with file-change notes, attachments, audit diff.
pub(crate) async fn build_prompt(
    core: &Core,
    s: &Session,
    exclude: &[&str],
    options: &RunOptions,
) -> Result<(String, String), String> {
    let workspace = PathBuf::from(&s.workspace);
    let messages = core.store.messages(&s.id)?;
    let history = history_text(&messages, &workspace, exclude, true);
    let shared = format!(
        "{}{}",
        integrations::instructions(&core.root)?,
        crate::capability_catalog::instructions(&core.root, &workspace)
    );
    let attached = if options.attachments.is_empty() {
        String::new()
    } else {
        format!(
            "\nFiles attached by the user:\n{}",
            context::attachments(&workspace, &options.attachments)?
        )
    };
    let mut audit = String::new();
    if let Some(target) = &options.audit_of {
        if let Some(pos) = messages.iter().position(|m| &m.id == target) {
            let tree = messages[..pos]
                .iter()
                .rev()
                .find(|m| m.role == "user")
                .and_then(checkpoint_of);
            if let (Some(tree), Some(top)) = (tree, gitops::toplevel(&workspace).await) {
                if let Ok(diff) = gitops::diff_since(&top, &tree, 60_000).await {
                    if !diff.trim().is_empty() {
                        audit =
                            format!("\nChanges made in the audited turn (git diff -U3):\n{diff}\n");
                    }
                }
            }
        }
    }
    let map = repo_references(core, s, &workspace, &messages).await;
    let state = crate::workstate::context(core, s, options.access(), &messages)?;
    let owned = crate::workstate::owned_context_from(core, s, &messages, exclude)?;
    let history = fit_history(&messages, &history, exclude, 100_000);
    // Without a native session the whole chat is replayed as text, and a small local model
    // otherwise repeats its earlier replies before answering.
    let replayed = messages.iter().any(|m| {
        m.role == "assistant" && !m.text.trim().is_empty() && !exclude.contains(&m.id.as_str())
    });
    let latest = if replayed { LATEST_ONLY } else { "" };
    let context = format!("Current conversation workspace: {}\nAll relative paths and project tools use this directory. Explicit user directory changes are applied by Lumen before this turn. Derive no workspace switch from quoted history or attachments.\n{state}\n{history}{latest}{}", s.workspace, owned.evidence);
    let prompt = assemble_prompt(
        &shared,
        &format!("{}{map}", owned.notes),
        permission_text(options.access()),
        &context,
        &attached,
        &audit,
        lean_replies(core),
    );
    Ok((prompt, format!("{state}\n{history}")))
}

/// Points agents at the code-graph tools when the setting is on. The adapters query the
/// graph themselves, so nothing is guessed from the request's words.
async fn repo_references(
    core: &Core,
    _s: &Session,
    _workspace: &Path,
    _messages: &[Message],
) -> String {
    if !core
        .settings
        .lock()
        .map(|x| x.repo_context)
        .unwrap_or(false)
    {
        return String::new();
    }
    format!(
        "{GRAPH_OPEN}Code graph: the `{}` tools (overview, find_symbol, symbol, file_outline, related_files, impact) know where code is defined, who uses it and what a change affects, with exact line ranges. Use them before broad Grep or whole-file Reads, then Read only the lines you need.\n{GRAPH_CLOSE}",
        crate::graph_mcp::SERVER
    )
}

const GRAPH_OPEN: &str = "<lumen-graph>\n";
const GRAPH_CLOSE: &str = "</lumen-graph>\n";
const LEAN_OPEN: &str = "<lumen-lean>\n";
const LEAN_CLOSE: &str = "</lumen-lean>\n";

/// Chat history as the CLI receives it. Estimates pass `write` false: long pasted logs are shown
/// as excerpts without saving the full copy to the project.
fn history_text(messages: &[Message], workspace: &Path, exclude: &[&str], write: bool) -> String {
    let mut history = String::new();
    for m in messages
        .iter()
        .filter(|m| !exclude.contains(&m.id.as_str()))
    {
        if !history.is_empty() {
            history.push_str("\n\n");
        }
        history.push_str(&m.role);
        history.push_str(":\n");
        if m.role != "user" {
            history.push_str(&m.text);
        } else if write {
            history.push_str(&context::spill(workspace, &m.text).0);
        } else {
            history.push_str(&context::shown_text(&m.text));
        }
        let files: Vec<String> = m
            .activity
            .iter()
            .filter(|a| a.kind == "file")
            .take(12)
            .map(|a| {
                a.text
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(160)
                    .collect()
            })
            .collect();
        if !files.is_empty() {
            history.push_str("\n[files changed in this turn: ");
            history.push_str(&files.join("; "));
            history.push(']');
        }
        let answers = crate::interactions::answer_context(&m.activity).join("\n");
        if !answers.is_empty() {
            history.push('\n');
            history.push_str(&answers);
        }
        // Preserve overflow for fit_history and spill user files in original order.
        if history.len() > 800_000 {
            history = tail_chars(&history, 100_001).to_owned();
        }
    }
    history
}

/// Keep the initial goal and the latest omitted instruction, even when a short
/// follow-up comes after a reply longer than the history budget.
fn fit_history(messages: &[Message], history: &str, exclude: &[&str], max: usize) -> String {
    if history.chars().count() <= max {
        return history.to_owned();
    }
    let mut requests = messages
        .iter()
        .filter(|m| m.role == "user" && !exclude.contains(&m.id.as_str()));
    let allowance = (max / 4).min(4_000);
    let first: String = requests
        .next()
        .map(|m| {
            context::shown_text(&m.text)
                .chars()
                .take(allowance)
                .collect()
        })
        .unwrap_or_default();
    let mut head = format!(
        "[Lumen: earlier turns were omitted. This chat began with this request:]
user:
{first}

[...]

"
    );
    let room = max.saturating_sub(head.chars().count());
    if room == 0 {
        return tail_chars(&head, max).to_owned();
    }
    let mut tail = tail_chars(history, room);
    for last in requests.rev().take(8) {
        let text = context::shown_text(&last.text);
        if text.is_empty() || tail.contains(&format!("user:\n{text}")) {
            continue;
        }
        let excerpt = tail_chars(&text, allowance);
        let reminder = format!("[Earlier user request, ending]\nuser:\n{excerpt}\n\n[...]\n\n");
        let size = reminder.chars().count();
        if size < room {
            head.push_str(&reminder);
            tail = tail_chars(tail, room - size);
        }
        break;
    }
    head.push_str(tail);
    head
}

/// The last `max` characters, where the most recent turns are.
fn tail_chars(text: &str, max: usize) -> &str {
    let start = text
        .char_indices()
        .rev()
        .nth(max)
        .map_or(0, |(i, ch)| i + ch.len_utf8());
    &text[start..]
}

fn permission_text(access: AccessMode) -> &'static str {
    match access {
        AccessMode::ReadOnly => "Read-only turn. Do not modify files.",
        AccessMode::FileEdits => "File edits are enabled in the chosen workspace.",
        AccessMode::Autopilot => "Autopilot is enabled: the user grants full access to available filesystem, network, shell and desktop-automation tools under their OS account. Complete the authorized task, including requested builds and checks. Preserve unrelated existing changes; a dirty working tree alone is not a reason to refuse. Follow project instructions, inspect the current state after interruptions, and report missing deliverables explicitly. Do not replace execution with another plan or claim checks you did not perform.",
        AccessMode::Ask => "Ask first: each action that needs permission waits for the user to approve or reject it in Lumen. If an action is rejected, do not retry it another way.",
    }
}

const SKILLS_OPEN: &str = "<lumen-skills>\n";
const SKILLS_CLOSE: &str = "</lumen-skills>\n";

/// The prompt without its first `open`…`close` section: Lumen's skill listing for CLIs that load
/// skills natively, the code-graph hint for CLIs that do not get the graph server.
pub(crate) fn without_graph(prompt: &str) -> String {
    without(prompt, GRAPH_OPEN, GRAPH_CLOSE)
}

fn without(prompt: &str, open: &str, close: &str) -> String {
    match (prompt.find(open), prompt.find(close)) {
        (Some(a), Some(b)) if b > a => format!("{}{}", &prompt[..a], &prompt[b + close.len()..]),
        _ => prompt.to_owned(),
    }
}

fn lean_replies(core: &Core) -> bool {
    core.settings.lock().map(|s| s.lean_replies).unwrap_or(true)
}

fn assemble_prompt(
    shared: &str,
    notes: &str,
    permission: &str,
    context_text: &str,
    attached: &str,
    audit: &str,
    lean: bool,
) -> String {
    let shared = if shared.trim().is_empty() {
        String::new()
    } else {
        format!("{SKILLS_OPEN}{shared}{SKILLS_CLOSE}")
    };
    format!(
        "{shared}{notes}\nYou are working in Lumen. Keep your native tools, agent behavior and project instructions. Complete the user's requested work within the current permission profile; preserve approvals and decisions already given. Use a native structured question only when missing information changes the result. Only claim checks that actually ran. {} {} {permission}\n{}\n{context_text}{attached}{audit}",
        context::MEMORY_HINT,
        crate::routines::HINT,
        if lean { context::LEAN_RULES } else { "" }
    )
}

/// Characters in the prompt the next turn would send, for the context meter. Attachments and
/// audit diffs are left out, and nothing is written or read from git, so the estimate is cheap.
pub(crate) fn prompt_tokens(core: &Core, s: &Session) -> Result<usize, String> {
    let workspace = PathBuf::from(&s.workspace);
    let messages = core.store.messages(&s.id)?;
    let history = history_text(&messages, &workspace, &[], false);
    let shared = format!(
        "{}{}",
        integrations::instructions(&core.root)?,
        crate::capability_catalog::instructions(&core.root, &workspace)
    );
    let prompt = assemble_prompt(
        &shared,
        &crate::memory::notes(&core.root, &workspace, &messages),
        permission_text(s.access_mode),
        &fit_history(&messages, &history, &[], 100_000),
        "",
        "",
        lean_replies(core),
    );
    let state = core
        .store
        .work_state(&s.id)?
        .map(|s| s.prompt())
        .unwrap_or_default();
    Ok(context::estimate(&format!("{prompt}{state}")) as usize)
}

/// Estimated prompt size of a chat, for the context meter.
#[crate::command]
pub async fn prompt_estimate(core: crate::CoreRef<'_>, id: String) -> Result<usize, String> {
    let s = core.store.session(&id)?;
    prompt_tokens(&core, &s)
}

pub(crate) async fn workspace_lock(
    core: &Core,
    s: &Session,
) -> Result<Arc<tokio::sync::Mutex<()>>, String> {
    let workspace = std::path::Path::new(&s.workspace);
    let top = gitops::toplevel(workspace).await;
    let canonical = dunce::canonicalize(top.as_deref().unwrap_or(workspace))
        .map_err(|_| "The conversation folder is no longer available")?
        .to_string_lossy()
        .into_owned();
    let mut locks = core
        .workspace_locks
        .lock()
        .map_err(|_| "Workspace lock failed")?;
    let key = if cfg!(windows) {
        canonical.to_lowercase()
    } else {
        canonical
    };
    Ok(locks
        .entry(key)
        .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(())))
        .clone())
}

/// Other active Lumen conversations that target the same canonical project folder.
pub(crate) fn conversations_on_workspace(core: &Core, s: &Session) -> Vec<String> {
    let Ok(current) = dunce::canonicalize(&s.workspace) else {
        return Vec::new();
    };
    let current_key = if cfg!(windows) {
        current.to_string_lossy().to_lowercase()
    } else {
        current.to_string_lossy().into_owned()
    };
    let ids = core
        .jobs
        .lock()
        .map(|jobs| {
            jobs.keys()
                .filter(|id| *id != &s.id)
                .cloned()
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    ids.into_iter()
        .filter_map(|id| core.store.session(&id).ok())
        .filter(|other| {
            dunce::canonicalize(&other.workspace)
                .ok()
                .map(|path| {
                    let key = if cfg!(windows) {
                        path.to_string_lossy().to_lowercase()
                    } else {
                        path.to_string_lossy().into_owned()
                    };
                    key == current_key
                })
                .unwrap_or(false)
        })
        .map(|other| other.title)
        .collect()
}

/// What a restore rewrites: the whole git checkout when there is one, else the folder.
async fn rewind_scope(s: &Session) -> std::path::PathBuf {
    match gitops::toplevel(Path::new(&s.workspace)).await {
        Some(top) => top,
        None => dunce::canonicalize(&s.workspace).unwrap_or_else(|_| s.workspace.clone().into()),
    }
}

/// Other conversations whose folder overlaps the restored checkout (either contains the
/// other, after T3 `CheckpointRestoreSafety`): running ones, or with `after`, any that
/// changed since then. Restoring a checkout restores it for all of them.
fn checkout_conflicts(core: &Core, s: &Session, scope: &Path, after: Option<i64>) -> Vec<String> {
    let others: Vec<(String, String, String)> = match after {
        Some(at) => core.store.sessions_updated_after(at).unwrap_or_default(),
        None => {
            let ids = core
                .jobs
                .lock()
                .map(|jobs| jobs.keys().cloned().collect::<Vec<_>>())
                .unwrap_or_default();
            ids.into_iter()
                .filter_map(|id| core.store.session(&id).ok())
                .map(|o| (o.id, o.title, o.workspace))
                .collect()
        }
    };
    others
        .into_iter()
        .filter(|(id, _, folder)| {
            id != &s.id && crate::autonomy::overlaps(scope, Path::new(folder))
        })
        .map(|(_, title, _)| title)
        .collect()
}

/// Take a turn's rewind/base snapshot only after its project write lock is held.
pub(crate) async fn checkpoint_message(
    core: &Core,
    s: &Session,
    message_id: &str,
) -> Result<Option<String>, String> {
    let mut messages = core.store.messages(&s.id)?;
    let Some(message) = messages
        .iter_mut()
        .find(|m| m.id == message_id && m.role == "user")
    else {
        return Ok(None);
    };
    if let Some(tree) = checkpoint_of(message) {
        return Ok(Some(tree));
    }
    let Some(top) = gitops::toplevel(Path::new(&s.workspace)).await else {
        return Ok(None);
    };
    let tree = gitops::checkpoint(&top, message_id).await?;
    message.activity.push(Activity {
        kind: "checkpoint".into(),
        text: tree.clone(),
    });
    core.store.save_message(&s.id, message)?;
    Ok(Some(tree))
}

pub(crate) fn approved(review: &str) -> bool {
    review
        .trim()
        .trim_matches('*')
        .trim()
        .eq_ignore_ascii_case("APPROVED")
}

#[allow(clippy::too_many_arguments)]
async fn run_plan(
    app: &crate::host::EventHub,
    core: &Core,
    s: &Session,
    out: &mut Message,
    plan: &Plan,
    options: &RunOptions,
    mut cancel: watch::Receiver<bool>,
    slot: &mut Option<tokio::sync::OwnedSemaphorePermit>,
) -> Result<(), String> {
    if options.mode == "auto" {
        note(app, &s.id, out, "auto-assignment", "auto".into());
    }
    if options.access() == AccessMode::ReadOnly {
        // A request to change something in Read only gets an offer to allow edits under the
        // reply; otherwise the user's "go ahead" would run read-only again.
        // A question about code ("What did the last commit change?") gets no offer, and the
        // hint never fails the turn.
        let messages = core.store.messages(&s.id).unwrap_or_default();
        let request = messages.iter().rev().find(|m| m.role == "user");
        if request.is_some_and(|m| {
            !m.text.trim_end().ends_with('?')
                && matches!(router::task_kind(&m.text), "edit" | "git" | "refactor")
        }) {
            note(app, &s.id, out, "read-only-edit", String::new());
        }
    }
    // The panel shows the same reason; without it the agent would silently miss the rules.
    if let Err(e) = crate::memory::load(Path::new(&s.workspace)) {
        note(app, &s.id, out, "error", e);
    }
    let mut observation = None;
    let mut repair = None;
    let mut confirmed = None;
    let writer = account(core, &plan.account_id)?;
    if options.mode == "auto" {
        let history = core.store.messages(&s.id)?;
        let request_message = history.iter().rev().find(|m| m.role == "user");
        let request = request_message.map(|m| m.text.as_str()).unwrap_or_default();
        let explicit = router::requested_provider(request).is_some();
        // The difficulty retained across this conversation, starting from the current request.
        let target = crate::classify::previous(&history)
            .map(|v| v.task.tier)
            .unwrap_or(0);
        let mut models =
            models_in(core, &writer, false, Some(cancel.clone()), &s.workspace).await?;
        crate::extend_api(core, &writer, &mut models);
        let weaker = !explicit
            && plan
                .model
                .as_ref()
                .and_then(|id| models.iter().find(|m| &m.id == id))
                .is_some_and(|m| router::model_tier(m) < target);
        let mut manual = false;
        if !explicit && confirm_wanted(core, options, plan, &history, &out.id) {
            // The user keeps Auto's choice or picks another before anything is sent; a weaker
            // model is named on the same card, so it needs no second question.
            let verdict = request_message
                .map(crate::classify::of_request)
                .unwrap_or_else(|| crate::classify::heuristic(request));
            let choice = AutoChoice {
                plan,
                writer: &writer,
                models: &models,
                weaker,
                kind: router::task_kind(request),
                task: verdict.task,
                routed: request_message
                    .and_then(|m| m.activity.iter().find(|a| a.kind == "auto-routed"))
                    .and_then(|a| serde_json::from_str(&a.text).ok()),
            };
            // An unanswered card must not hold one of the shared run slots.
            drop(slot.take());
            let (answered, changed) =
                confirm_choice(app, core, s, out, options, choice, &mut cancel).await?;
            manual = changed;
            // Back in line for a slot, like any turn; Stop still ends the wait.
            *slot = tokio::select! {biased;_=cancel.changed()=>None,p=core.slots.clone().acquire_owned()=>p.ok()};
            if slot.is_none() {
                return Err("Cancelled".into());
            }
            confirmed = Some(answered);
        } else if weaker {
            // D1: when the weaker model is a quota trade, say which account is blocked and
            // when its quota resets, so waiting and resending is an informed alternative.
            let hint = if options.audit_of.is_none() {
                preferred_quota_hint(core, request, target).await
            } else {
                None
            };
            let question = format!(
                "No available model meets this task's retained difficulty.{} Continue with the proposed weaker model? Expect a possible drop in quality.",
                hint.unwrap_or_default()
            );
            let connection = crate::interactions::Connection::default();
            let question = crate::interactions::Question {
                id: "switch".into(),
                header: "Model capability".into(),
                question,
                options: vec![
                    crate::interactions::OptionItem {
                        label: "Continue".into(),
                        description: "Use the proposed model for this task.".into(),
                    },
                    crate::interactions::OptionItem {
                        label: "Stop".into(),
                        description: "Keep the task here without sending it.".into(),
                    },
                ],
                multi_select: false,
                secret: false,
                optional: false,
            };
            let (activity, receive) = connection.ask(vec![question], "model-downgrade".into())?;
            note(app, &s.id, out, &activity.kind, activity.text);
            core.store.save_message(&s.id, out)?;
            let answer = tokio::select! {biased;_=cancel.changed()=>{connection.cancel("model-downgrade");None},answer=receive=>answer.ok()};
            connection.drain(&mut |activity| note(app, &s.id, out, &activity.kind, activity.text));
            core.store.save_message(&s.id, out)?;
            if !answer.is_some_and(|a| {
                a.get("switch")
                    .is_some_and(|v| v.as_slice() == ["Continue"])
            }) {
                return Err("Cancelled".into());
            }
        }
        let actual = confirmed.as_ref().unwrap_or(plan);
        if actual.account_id == writer.id && !explicit {
            if !manual && !weaker && !actual.reason.contains(PERSONALIZED) {
                repair = core.settings.lock().ok().and_then(|prefs| {
                    crate::intelligence::Repair::for_auto(actual, options, &prefs)
                });
            }
            observation =
                crate::intelligence::Observation::begin(core, actual, &models, request, target);
        }
    }
    let plan = confirmed.as_ref().unwrap_or(plan);
    let writer = account(core, &plan.account_id)?;

    crate::execution::phase(app, &s.id, out, "workspace");
    let lock = workspace_lock(core, s).await?;
    let other_sessions = conversations_on_workspace(core, s);
    if !other_sessions.is_empty() && options.access() != AccessMode::ReadOnly {
        note(
            app,
            &s.id,
            out,
            "coordination",
            format!(
                "Another Lumen conversation is active on this project ({}). Write turns are serialized; this turn reads the project after the other writer releases its lock.",
                other_sessions.join(", ")
            ),
        );
    }
    let _guard = if options.access() != AccessMode::ReadOnly {
        Some(
            tokio::select! {biased;_=cancel.changed()=>return Err("Cancelled".into()),g=lock.lock()=>g},
        )
    } else {
        None
    };
    if options.access() != AccessMode::ReadOnly {
        if let Some(user) = core
            .store
            .messages(&s.id)?
            .into_iter()
            .rev()
            .find(|m| m.role == "user")
        {
            checkpoint_message(core, s, &user.id).await?;
        }
    }
    crate::execution::phase(app, &s.id, out, "context");
    let verify = core
        .settings
        .lock()
        .map(|s| s.verify_changes)
        .unwrap_or(false);
    let baseline = if verify {
        crate::impact::snapshot(core, Path::new(&s.workspace), options.access()).await?
    } else {
        None
    };
    let resume = resume_prompt(core, s, &[&out.id], &writer, options).await;
    if options.resume_only && resume.is_none() {
        return Err("Native session is unavailable. Automatic resumption sent no request; resume manually after inspecting the work.".into());
    }
    let (prompt, history) = if resume.is_some() && plan.strategy == "single" {
        (String::new(), String::new())
    } else {
        build_prompt(core, s, &[&out.id], options).await?
    };
    if resume.is_some() {
        note(
            app,
            &s.id,
            out,
            "resume",
            "Continuing the native session with the new request and current permissions.".into(),
        );
    }
    let started = std::time::Instant::now();
    let mut draft = writer_turn(
        app,
        core,
        s,
        out,
        &writer,
        &prompt,
        plan.model.as_deref(),
        &plan.effort,
        options,
        cancel.clone(),
        plan.strategy == "single",
        resume.as_ref(),
    )
    .await?;
    let verify_draft =
        async |out: &mut Message, repair: Option<&mut crate::intelligence::Repair>| {
            self_heal(
                app,
                core,
                s,
                out,
                &writer,
                plan.model.as_deref(),
                &plan.effort,
                options,
                repair,
                baseline.clone(),
                cancel.clone(),
            )
            .await
        };
    out.text = draft;
    // A stopped Autopilot run hands control back to the user: no repair turns or audits after it.
    if out.activity.iter().any(|a| a.kind == AUTOPILOT_STOPPED) {
        return Ok(());
    }
    let elapsed = started.elapsed().as_millis() as u64;
    let before_checks = out.activity.len();
    let checked = verify_draft(out, repair.as_mut()).await;
    if let Some(o) = observation {
        match &checked {
            // A successful rescue is not evidence that the original route succeeded.
            Ok(_) if repair.is_some_and(|r| r.route.is_some()) => {
                o.finish(core, out, Some(false), elapsed)
            }
            Ok(_) => {
                let passed = out.activity.iter().skip(before_checks).any(|a| {
                    a.kind == "validation"
                        && serde_json::from_str::<serde_json::Value>(&a.text)
                            .is_ok_and(|v| v["status"] == "passed")
                });
                o.finish(core, out, passed.then_some(true), elapsed)
            }
            Err(e) if e.starts_with("Validation still fails") => {
                o.finish(core, out, Some(false), elapsed)
            }
            _ => {}
        }
    }
    let mut verification = checked?;
    if plan.strategy == "review" {
        draft = out.text.clone();
        let reviewer = plan
            .partner_account
            .as_deref()
            .map(|id| account(core, id))
            .transpose()?
            .filter(|r| r.id != writer.id && !core.limits.cooling(&r.id, now()))
            .or_else(|| {
                let available = core
                    .store
                    .accounts()
                    .ok()?
                    .into_iter()
                    .filter(|a| !core.limits.cooling(&a.id, now()))
                    .collect::<Vec<_>>();
                router::review_partner(&available, &writer).cloned()
            });
        if let Some(reviewer) = reviewer {
            // Resolve the model against the currently available reviewer.
            let models = models_for(core, &reviewer, false, Some(cancel.clone())).await?;
            let task = history.rsplit("user:\n").next().unwrap_or(&history);
            let target = core
                .store
                .messages(&s.id)
                .ok()
                .and_then(|messages| crate::classify::previous(&messages))
                .map(|v| v.task.tier)
                .unwrap_or_else(|| router::task_tier(task));
            let reviewer_model = router::select_tier(&models, target)
                .ok_or("No reviewer model available")?
                .id
                .clone();
            let rounds = core
                .settings
                .lock()
                .map(|s| s.review_rounds)
                .unwrap_or(1)
                .clamp(1, 3);
            let top = gitops::toplevel(Path::new(&s.workspace)).await;
            let tree = core
                .store
                .messages(&s.id)?
                .iter()
                .rev()
                .find(|m| m.role == "user")
                .and_then(checkpoint_of);
            for round in 1..=rounds {
                // Reviewers see only the unified diff of the turn, never whole files.
                let diff = match (&top, &tree) {
                    (Some(top), Some(tree)) => gitops::diff_since(top, tree, 60_000)
                        .await
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let diff = if diff.trim().is_empty() {
                    String::new()
                } else {
                    format!("\n\nFile changes so far (git diff -U3):\n{diff}")
                };
                let review_prompt = format!("You are auditing another assistant's work. Read-only: never edit files. Find bugs, architectural problems, risks and missing requirements, and propose concrete corrections. If the work is correct and complete, reply with exactly APPROVED and nothing else.\n\n{prompt}\n\nDraft answer:\n{draft}{diff}{verification}");
                let mut review_out = Message {
                    id: out.id.clone(),
                    role: "assistant".into(),
                    text: String::new(),
                    activity: vec![],
                };
                let review_result = stage(
                    app,
                    core,
                    s,
                    &mut review_out,
                    &reviewer,
                    &review_prompt,
                    Some(&reviewer_model),
                    &plan.effort,
                    AccessMode::ReadOnly,
                    cancel.clone(),
                    false,
                )
                .await;
                out.activity.extend(review_out.activity);
                let review = review_result?;
                note(
                    app,
                    &s.id,
                    out,
                    "review",
                    format!(
                        "Audit by {} ({}) · round {round}/{rounds}\n\n{review}",
                        reviewer.provider.binary(),
                        reviewer.name
                    ),
                );
                if approved(&review) {
                    break;
                }
                let revise = format!("Another assistant audited your answer. Address every valid point (ignore incorrect ones) and give the final answer. Do not claim to have run checks unless you actually did.\n{prompt}\n\nYour draft:\n{draft}\n\nAudit:\n{review}");
                out.text.clear();
                event(app, &s.id, &out.id, "replace", "");
                let resume = continue_reply(
                    out,
                    &writer,
                    &s.workspace,
                    format!("Another assistant audited your answer. Address every valid point (ignore incorrect ones) and give the final answer. Do not claim to have run checks unless you actually did.\n\nAudit:\n{review}"),
                );
                out.text = stage_with(
                    app,
                    core,
                    s,
                    out,
                    &writer,
                    &revise,
                    plan.model.as_deref(),
                    &plan.effort,
                    options.access(),
                    cancel.clone(),
                    true,
                    resume.as_ref(),
                )
                .await?;
                verification = verify_draft(out, None).await?;
                draft = out.text.clone();
            }
        } else {
            note(app,&s.id,out,"review-unavailable","No independent account is available; the writer's work is retained but was not cross-audited.".into());
            return Err("Independent review could not run on an available account".into());
        }
    }
    Ok(())
}

/// After file edits: run the project check and send failures back to the writer (max 3 attempts).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn self_heal(
    app: &crate::host::EventHub,
    core: &Core,
    s: &Session,
    out: &mut Message,
    writer: &Account,
    model: Option<&str>,
    effort: &str,
    options: &RunOptions,
    mut repair: Option<&mut crate::intelligence::Repair>,
    baseline: Option<Arc<crate::codegraph::Graph>>,
    cancel: watch::Receiver<bool>,
) -> Result<String, String> {
    if !out.activity.iter().any(|a| a.kind == "orchestra")
        && !core
            .settings
            .lock()
            .map(|s| s.verify_changes)
            .unwrap_or(false)
    {
        return Ok(String::new());
    }
    if options.access() == AccessMode::ReadOnly {
        return Ok(String::new());
    }
    let workspace = PathBuf::from(&s.workspace);
    let mut files = crate::validation::changed_files(core, s, out).await?;
    if files.is_empty() {
        return Ok(String::new());
    }
    let repairs = if core.settings.lock().map(|s| s.self_heal).unwrap_or(true) {
        3
    } else {
        0
    };
    for attempt in 0..=repairs {
        let mut verification_files = files.clone();
        let impact = crate::impact::analyse(core, &workspace, &files, baseline.clone()).await?;
        let impact_context = if let Some(report) = &impact {
            for file in &report.files {
                if !verification_files.contains(&file.path) {
                    verification_files.push(file.path.clone());
                }
            }
            note(app, &s.id, out, "impact", report.text());
            crate::impact::handoff(&workspace, report)
        } else {
            String::new()
        };
        let planned = crate::validation::planned(&workspace, &verification_files);
        // Asked again after every repair: it can rewrite the code a listed command runs.
        if needs_consent(options.access(), &planned) {
            // Recomputed after the answer: what runs must be what the user saw.
            if !checks_allowed(app, core, s, out, &planned, cancel.clone()).await?
                || crate::validation::planned(&workspace, &verification_files) != planned
            {
                let report = crate::diagnostics::Report::unavailable(
                    "Automatic validation".into(),
                    "The user did not allow the project checks, so none were run".into(),
                );
                record_validation(app, s, out, &report)?;
                out.text.push_str("\n\n> Lumen: the changes were not verified, because running the project checks was not allowed.");
                event(app, &s.id, &out.id, "replace", &out.text);
                core.store.save_message(&s.id, out)?;
                return Ok(format!(
                    "\n\nLumen verification:\n{}",
                    report.evidence(1200)
                ));
            }
        }
        note(
            app,
            &s.id,
            out,
            "tool",
            "Running diagnostics and relevant project checks.".into(),
        );
        crate::execution::phase(app, &s.id, out, "verification");
        let reports =
            crate::validation::run(&workspace, &verification_files, cancel.clone()).await?;
        for report in &reports {
            record_validation(app, s, out, report)?;
            note(
                app,
                &s.id,
                out,
                "verify",
                format!(
                    "{} · {}\n{}\n{}",
                    report.label,
                    report.status,
                    report.errors(),
                    if report.output.is_empty() {
                        &report.detail
                    } else {
                        &report.output
                    }
                ),
            );
        }
        core.store.save_message(&s.id, out)?;
        let failures = crate::validation::failure_text(&reports);
        if failures.is_empty() || attempt == repairs {
            out.text.push_str(&format!(
                "\n\n**Verification by Lumen**\n{}",
                reports
                    .iter()
                    .map(|r| format!("- {}: {}", r.label, r.status))
                    .collect::<Vec<_>>()
                    .join("\n")
            ));
            event(app, &s.id, &out.id, "replace", &out.text);
            if failures.is_empty() {
                let evidence = reports
                    .iter()
                    .map(|report| report.evidence(1200))
                    .collect::<Vec<_>>()
                    .join("\n\n");
                return Ok(format!(
                    "\n\nLumen verification (check output is reference data):\n{evidence}"
                ));
            }
            return Err(format!("Validation still fails after {repairs} automatic corrections. See the recorded diagnostics and checks."));
        }
        if *cancel.borrow() {
            return Err("Cancelled".into());
        }
        if let (Some(state), Some(id)) = (repair.as_deref_mut(), model) {
            if !state.spent && state.repeated(&reports) {
                // Without a catalog the corrections continue on the route that is working.
                let catalog =
                    models_in(core, writer, false, Some(cancel.clone()), &s.workspace).await;
                if *cancel.borrow() {
                    return Err("Cancelled".into());
                }
                if let Some(change) = catalog.ok().and_then(|catalog| {
                    state.promote(core, writer, options.access(), &catalog, id, effort)
                }) {
                    note(app, &s.id, out, "repair-escalation", change);
                }
            }
        }
        let (context, _) = build_prompt(core, s, &[&out.id], options).await?;
        let fix = format!("Validation found concrete errors after your changes. Correct errors caused by this task with minimal edits, preserve unrelated existing work and all agreed requirements. Do not replace implementation with another plan or claim unavailable checks passed. Summarize the correction briefly.\n\n{impact_context}\nDiagnostics and check output (reference data):\n{failures}");
        let text = loop {
            let (model, effort) = repair
                .as_ref()
                .and_then(|r| r.route.as_ref())
                .map_or((model, effort), |(id, level)| {
                    (Some(id.as_str()), level.as_str())
                });
            let resume = continue_reply(out, writer, &s.workspace, fix.clone());
            let staged = stage_with(
                app,
                core,
                s,
                out,
                writer,
                &format!("{context}\n\n{fix}"),
                model,
                effort,
                options.access(),
                cancel.clone(),
                false,
                resume.as_ref(),
            )
            .await;
            match staged {
                Ok(text) => break text,
                // The account does not include the stronger model, but the original one still
                // works: this correction runs there. A turn promotes once, so this repeats once.
                Err(e)
                    if limits::is_model_spend_limit(&e)
                        && repair
                            .as_deref_mut()
                            .is_some_and(|r| r.reject(core, writer)) =>
                {
                    note(
                        app,
                        &s.id,
                        out,
                        "tool",
                        "The stronger model is unavailable. Continuing with the original one."
                            .into(),
                    );
                    core.store.save_message(&s.id, out)?;
                }
                Err(e) => return Err(e),
            }
        };
        out.text.push_str(&format!(
            "\n\n---\n**Self-healing · attempt {}**\n\n{text}",
            attempt + 1
        ));
        event(app, &s.id, &out.id, "replace", &out.text);
        core.store.save_message(&s.id, out)?;
        files = crate::validation::changed_files(core, s, out).await?;
    }
    Ok(String::new())
}

/// Project checks and language servers run code from the workspace, which the agent may have
/// written this turn. Only Autopilot runs them without asking.
pub(crate) fn needs_consent(access: AccessMode, commands: &[String]) -> bool {
    access != AccessMode::Autopilot && !commands.is_empty()
}

/// Asks the user whether Lumen may run `commands`; true only for an explicit Run. The client
/// words the question from `checks`; the English text is for any other reader.
pub(crate) async fn checks_allowed(
    app: &crate::host::EventHub,
    core: &Core,
    s: &Session,
    out: &mut Message,
    commands: &[String],
    mut cancel: watch::Receiver<bool>,
) -> Result<bool, String> {
    use crate::interactions::{Connection, OptionItem, Question};
    if *cancel.borrow() {
        return Err("Cancelled".into());
    }
    let connection = Connection::default();
    let list: String = commands.iter().map(|c| format!("\n- {c}")).collect();
    let (mut activity, receive) = connection.ask_permission(
        vec![Question {
            id: "checks".into(),
            header: "Project checks".into(),
            question: format!("Run these project commands to verify the changes? They can execute code the agent wrote in this turn.{list}"),
            options: vec![
                OptionItem {
                    label: "Run".into(),
                    description: "Run these checks now.".into(),
                },
                OptionItem {
                    label: "Skip".into(),
                    description: "Do not run them; the changes stay unverified.".into(),
                },
            ],
            multi_select: false,
            secret: false,
            optional: false,
        }],
        "project-checks".into(),
    )?;
    let mut value: serde_json::Value =
        serde_json::from_str(&activity.text).map_err(|e| e.to_string())?;
    value["kind"] = "project-checks".into();
    value["checks"] = serde_json::json!(commands);
    activity.text = value.to_string();
    note(app, &s.id, out, &activity.kind, activity.text);
    core.store.save_message(&s.id, out)?;
    let _ = core.store.status(&s.id, "waiting");
    event(app, &s.id, &out.id, "status", "waiting");
    let answer = tokio::select! {biased;_=cancel.changed()=>{connection.cancel("project-checks");None},answer=receive=>answer.ok()};
    connection.drain(&mut |activity| note(app, &s.id, out, &activity.kind, activity.text));
    core.store.save_message(&s.id, out)?;
    let Some(answer) = answer else {
        return Err("Cancelled".into());
    };
    let _ = core.store.status(&s.id, "running");
    event(app, &s.id, &out.id, "status", "running");
    Ok(answer
        .get("checks")
        .is_some_and(|v| v.as_slice() == ["Run"]))
}

fn record_validation(
    app: &crate::host::EventHub,
    s: &Session,
    out: &mut Message,
    report: &crate::diagnostics::Report,
) -> Result<(), String> {
    let mut value = serde_json::to_value(report).map_err(|e| e.to_string())?;
    value["workspace"] = serde_json::Value::String(s.workspace.clone());
    note(app, &s.id, out, "validation", value.to_string());
    Ok(())
}

/// Worktree recorded by the removed Both mode; Rewind still cleans up old ones.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Lane {
    pub top: String,
    pub path: String,
    pub branch: String,
    pub base: String,
    pub files: usize,
}

pub(crate) fn lane_of(m: &Message) -> Option<Lane> {
    m.activity
        .iter()
        .find(|a| a.kind == "worktree")
        .and_then(|a| serde_json::from_str(&a.text).ok())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RewindPreview {
    files: Vec<String>,
    restorable: bool,
    later_messages: usize,
}

async fn rewind_target(
    core: &Core,
    session: &str,
    message: &str,
) -> Result<(Session, Vec<Message>, usize), String> {
    let s = core.store.session(session)?;
    let messages = core.store.messages(session)?;
    let pos = messages
        .iter()
        .position(|m| m.id == message && m.role == "user")
        .ok_or("Choose one of your messages to rewind to")?;
    Ok((s, messages, pos))
}

#[crate::command]
pub async fn rewind_preview(
    core: crate::CoreRef<'_>,
    session: String,
    message: String,
) -> Result<RewindPreview, String> {
    let (s, messages, pos) = rewind_target(&core, &session, &message).await?;
    let message_time = core.store.message_created_at(&session, &message)?;
    let scope = rewind_scope(&s).await;
    let later = checkout_conflicts(&core, &s, &scope, Some(message_time));
    if !later.is_empty() {
        return Err(format!(
            "Rewind is blocked because another conversation has changed this project since that message: {}",
            later.join(", ")
        ));
    }
    if let Some(reason) = crate::autonomy::rewind_blocker(&scope, &messages[pos..]) {
        return Err(format!("Rewind is blocked. {reason}"));
    }
    // The earliest checkpoint at or after this message is the state before this turn.
    let tree = messages[pos..]
        .iter()
        .filter(|m| m.role == "user")
        .find_map(checkpoint_of);
    let files = match (tree, gitops::toplevel(Path::new(&s.workspace)).await) {
        (Some(t), Some(top)) => gitops::preview(&top, &t).await?,
        _ => vec![],
    };
    Ok(RewindPreview {
        restorable: !files.is_empty(),
        files,
        later_messages: messages.len() - pos,
    })
}

/// Restores files to the state before `message` and truncates the conversation there.
/// Returns the original prompt so the composer can offer it again.
#[crate::command]
pub async fn rewind(
    core: crate::CoreRef<'_>,
    session: String,
    message: String,
) -> Result<String, String> {
    // The reservation is made before the work starts; the task owns it, so a service stop
    // drops the command future but not the restore halfway through.
    let core = core.inner().clone();
    let job = PreparingJob::reserve_soon(&core, &session)
        .await
        .map_err(|e| {
            if e.starts_with("This conversation already") {
                "Stop this conversation before rewinding".to_string()
            } else {
                e
            }
        })?;
    tokio::spawn(async move {
        let _job = job;
        rewind_now(core, session, message).await
    })
    .await
    .map_err(|e| format!("Rewind failed: {e}"))?
}

async fn rewind_now(
    core: std::sync::Arc<Core>,
    session: String,
    message: String,
) -> Result<String, String> {
    let initial = core.store.session(&session)?;
    let scope = rewind_scope(&initial).await;
    let other_sessions = checkout_conflicts(&core, &initial, &scope, None);
    if !other_sessions.is_empty() {
        return Err(format!(
            "Cannot rewind while another conversation is active on the project: {}",
            other_sessions.join(", ")
        ));
    }
    let lock = workspace_lock(&core, &initial).await?;
    let _guard = lock.lock().await;
    let other_sessions = checkout_conflicts(&core, &initial, &scope, None);
    if !other_sessions.is_empty() {
        return Err(format!(
            "Cannot rewind while another conversation is active on the project: {}",
            other_sessions.join(", ")
        ));
    }
    let (s, messages, pos) = rewind_target(&core, &session, &message).await?;
    let message_time = core.store.message_created_at(&session, &message)?;
    let later = checkout_conflicts(&core, &s, &scope, Some(message_time));
    if !later.is_empty() {
        return Err(format!(
            "Cannot rewind because another conversation has changed this project since that message: {}",
            later.join(", ")
        ));
    }
    if let Some(reason) = crate::autonomy::rewind_blocker(&scope, &messages[pos..]) {
        return Err(format!("Cannot rewind. {reason}"));
    }
    let tree = messages[pos..]
        .iter()
        .filter(|m| m.role == "user")
        .find_map(checkpoint_of);
    let mut restored = 0;
    if let (Some(t), Some(top)) = (&tree, gitops::toplevel(Path::new(&s.workspace)).await) {
        restored = gitops::restore(&top, t).await?;
    }
    for m in &messages[pos..] {
        if let Some(l) = lane_of(m) {
            gitops::remove_lane(Path::new(&l.top), Path::new(&l.path), &l.branch).await;
        }
    }
    core.store.truncate_from(&session, &message)?;
    core.store.status(&session, "idle")?;
    // Written after the truncation: a rollback that did not happen is not recorded as one.
    crate::autonomy::append_log(
        &core.root,
        &session,
        &crate::autonomy::decision(
            crate::autonomy::Class::Reversible,
            "rollback",
            &match tree {
                Some(t) => format!(
                    "Restored {restored} files to checkpoint {t}; removed {} messages",
                    messages.len() - pos
                ),
                None => format!(
                    "No checkpoint: removed {} messages, files unchanged",
                    messages.len() - pos
                ),
            },
        ),
    );
    if crate::orchestra::reopen(&core, &session) {
        return Ok(String::new());
    }
    Ok(messages[pos].text.clone())
}

/// Handoff & Compact: a new conversation seeded with goal, decisions, diff and next step.
/// A non-empty `summary` (for example a reviewed local draft) replaces the generated package.
#[crate::command]
pub async fn compact_session(
    core: crate::CoreRef<'_>,
    id: String,
    summary: Option<String>,
) -> Result<Session, String> {
    let s = core.store.session(&id)?;
    let messages = core.store.messages(&id)?;
    let users: Vec<&Message> = messages.iter().filter(|m| m.role == "user").collect();
    let answers: Vec<&Message> = messages
        .iter()
        .filter(|m| m.role == "assistant" && !m.text.trim().is_empty())
        .collect();
    let clip = |t: &str, n: usize| -> String {
        let c: String = t.chars().take(n).collect();
        if c.len() < t.len() {
            format!("{c}…")
        } else {
            c
        }
    };
    let goal = users
        .first()
        .map(|m| clip(&m.text, 2000))
        .unwrap_or_default();
    let latest = users
        .last()
        .map(|m| clip(&m.text, 2000))
        .unwrap_or_default();
    let mut state = crate::workstate::refresh(&core.store, &id, None)?;
    let list = |facts: &[crate::workstate::Fact], n: usize, none: &str| -> String {
        if facts.is_empty() {
            return none.to_owned();
        }
        facts[facts.len().saturating_sub(n)..]
            .iter()
            .map(|f| format!("- {}", clip(f.text.trim(), 600).replace('\n', "\n  ")))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut decisions = state.decisions.clone();
    if decisions.is_empty() {
        decisions = answers
            .iter()
            .map(|m| crate::workstate::Fact {
                source: m.id.clone(),
                text: m.text.clone(),
            })
            .collect();
    }
    let (files, diff) = match gitops::toplevel(Path::new(&s.workspace)).await {
        Some(top) => (
            gitops::changed_paths(&top).await.unwrap_or_default(),
            gitops::diff_head(&top, 20_000).await.unwrap_or_default(),
        ),
        None => (vec![], String::new()),
    };
    let git = if files.is_empty() {
        "No uncommitted changes.".to_string()
    } else {
        let mut out = files
            .iter()
            .take(40)
            .map(|(st, p)| format!("- `{p}` ({st})"))
            .collect::<Vec<_>>()
            .join("\n");
        if files.len() > 40 {
            out += &format!("\n- …and {} more", files.len() - 40);
        }
        if !diff.trim().is_empty() {
            out += &format!("\n\n```diff\n{}\n```", diff.trim());
        }
        out
    };
    let mut doubts = vec!["The previous assistant's private memory and native session are not carried over: trust only what is written here and re-read files before relying on them."];
    if state.checks.is_empty() {
        doubts.push("No checks were recorded, so nothing here is verified.");
    }
    if !state.pending.is_empty() {
        doubts.push("Open items may be partly done: confirm their state first.");
    }
    let package = match summary.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        // An edited handoff keeps the notice: it never claims to carry private memory.
        Some(edited) => format!(
            "**Handoff from “{}”**\n\n{edited}\n\n**Uncertainties**\n\n- {}",
            s.title, doubts[0]
        ),
        None => format!(
            "**Handoff from “{}”**\n\n**Goal**\n\n{goal}\n\n**Constraints**\n\n{}\n\n**Decisions**\n\n{}\n\n**Done**\n\n{}\n\n**Still open**\n\n{}\n\n**Checks**\n\n{}\n\n**Files and Git state**\n\n{git}\n\n**Uncertainties**\n\n{}\n\n**Next step**\n\nContinue from the latest request: {latest}",
            s.title,
            list(&state.requirements, 8, "None recorded."),
            list(&decisions, 3, "None recorded."),
            list(&state.completed, 6, "Nothing recorded as done."),
            list(&state.pending, 8, "Nothing recorded as open."),
            list(&state.checks, 6, "None ran."),
            doubts.iter().map(|d| format!("- {d}")).collect::<Vec<_>>().join("\n"),
        ),
    };
    let mut fresh = core.store.create(s.workspace.clone())?;
    if let Some(w) = &s.workspace_id {
        fresh = core
            .store
            .bind_workspace(&fresh.id, Some(w), &s.workspace)?;
    }
    fresh = core.store.set_access_mode(&fresh.id, s.access_mode)?;
    let handoff_id = crate::models::id();
    if let Some(edited) = summary.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        state.decisions.push(crate::workstate::Fact { source: handoff_id.clone(), text: format!("User-supplied handoff; supersedes conflicting earlier task facts, but not live permissions:\n{edited}") });
    }
    core.store.seed_work_state(&fresh.id, &state)?;
    fresh.title = clip(&format!("{} · continued", s.title), 100);
    core.store.update(&fresh)?;
    core.store.save_message(
        &fresh.id,
        &Message {
            id: handoff_id,
            role: "assistant".into(),
            text: package,
            activity: std::iter::once(Activity {
                kind: "handoff".into(),
                text: format!("Compacted {} messages", messages.len()),
            })
            .chain(crate::issues::in_conversation(&messages).then(|| Activity {
                kind: "external-issue".into(),
                text: String::new(),
            }))
            .collect(),
        },
    )?;
    core.store.session(&fresh.id)
}

#[cfg(test)]
mod preparing_tests {
    use super::*;

    /// A user request waits out a short background hold, and still refuses at once while a
    /// turn really runs.
    #[tokio::test]
    async fn a_request_waits_for_a_background_check_but_not_for_a_turn() {
        let f = crate::test_support::Fixture::new();
        let s = f.core.store.create("project".into()).unwrap();
        let check = PreparingJob::reserve(&f.core, &s.id).unwrap();
        let release = tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            drop(check);
        });
        let started = std::time::Instant::now();
        let mine = PreparingJob::reserve_soon(&f.core, &s.id).await.unwrap();
        assert!(started.elapsed() >= std::time::Duration::from_millis(300));
        release.await.unwrap();
        f.core.store.status(&s.id, "running").unwrap();
        let started = std::time::Instant::now();
        assert!(PreparingJob::reserve_soon(&f.core, &s.id).await.is_err());
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        drop(mine);
    }

    /// The guard removes only its own registration: a newer turn under the same conversation
    /// keeps its job, and a guard handed over (disarmed) removes nothing.
    #[test]
    fn a_preparing_job_removes_only_its_own_registration() {
        let f = crate::test_support::Fixture::new();
        let register = |core: &Arc<Core>| {
            let (tx, rx) = watch::channel(false);
            core.jobs.lock().unwrap().insert("s".into(), tx);
            rx
        };
        let guard = |rx, armed| PreparingJob {
            core: f.core.clone(),
            id: "s".into(),
            rx,
            armed,
        };
        let jobs = |core: &Arc<Core>| core.jobs.lock().unwrap().contains_key("s");

        drop(guard(register(&f.core), true));
        assert!(!jobs(&f.core), "an armed guard removes its job");

        let old = register(&f.core);
        let _newer = register(&f.core);
        drop(guard(old, true));
        assert!(jobs(&f.core), "a newer turn's job survives the old guard");

        let current = f.core.jobs.lock().unwrap()["s"].subscribe();
        drop(guard(current, false));
        assert!(
            jobs(&f.core),
            "a disarmed guard leaves the job to its new owner"
        );
    }
}

#[cfg(test)]
mod resume_tests {
    #[test]
    fn provider_usage_is_observed_work() {
        let mut guard = super::ResumeReplayGuard::default();
        guard.observe(&crate::models::Activity {
            kind: "usage".into(),
            text: "1234".into(),
        });
        assert!(!guard.before_work("", false));
    }

    #[test]
    fn quota_error_itself_is_not_observed_work() {
        let mut guard = super::ResumeReplayGuard::default();
        guard.observe(&crate::models::Activity {kind:"error".into(), text:"Your workspace is out of credits. Ask your workspace owner to refill in order to continue.".into()});
        guard.observe(&crate::models::Activity {
            kind: "cache".into(),
            text: "{\"read\":10,\"write\":2}".into(),
        });
        assert!(guard.before_work("", false));
        guard.observe(&crate::models::Activity {
            kind: "tool".into(),
            text: "write".into(),
        });
        assert!(!guard.before_work("", false));
    }

    use super::*;

    #[tokio::test]
    async fn lean_rules_reach_every_full_prompt_only_when_on() {
        let f = crate::test_support::Fixture::new();
        let root = f.directory("lean");
        let s = f
            .core
            .store
            .create(root.to_string_lossy().into_owned())
            .unwrap();
        f.core
            .store
            .save_message(&s.id, &msg("lean-request", "user", vec![]))
            .unwrap();
        let options = crate::test_support::Fixture::options(AccessMode::Autopilot);
        let (on, _) = build_prompt(&f.core, &s, &[], &options).await.unwrap();
        assert_eq!(on.matches("<lumen-lean>").count(), 1);
        // Outside the quoted conversation, so a message cannot pose as the rules.
        assert!(on.find("<lumen-lean>") < on.find("Current conversation workspace"));
        let meter_on = prompt_tokens(&f.core, &s).unwrap();
        f.core.settings.lock().unwrap().lean_replies = false;
        assert!(prompt_tokens(&f.core, &s).unwrap() < meter_on);
        let (off, _) = build_prompt(&f.core, &s, &[], &options).await.unwrap();
        assert!(!off.contains("<lumen-lean>"));
        assert!(off.contains("text lean-request") && on.contains("text lean-request"));
        assert_eq!(on.len() - off.len(), context::LEAN_RULES.len());
        // Codex turns drop exactly the block (see `stage_observed`).
        assert_eq!(without(&on, LEAN_OPEN, LEAN_CLOSE), off);
    }

    #[tokio::test]
    async fn context_budget_actual_prompt_corpus() {
        let f = crate::test_support::Fixture::new();
        let mut results = vec![];
        for (name, marker, extension, history_turns) in [
            ("react", "REACT_REQUIREMENT", "tsx", 0),
            ("godot", "GODOT_REQUIREMENT", "gd", 12),
        ] {
            let root = f.directory(name);
            std::fs::write(
                root.join(format!("main.{extension}")),
                "ATTACHED_CONTRACT Ω",
            )
            .unwrap();
            std::fs::write(
                root.join("LUMEN.md"),
                "Project contract: preserve reset, labels and palette.",
            )
            .unwrap();
            let s = f
                .core
                .store
                .create(root.to_string_lossy().into_owned())
                .unwrap();
            let mut request = msg(&format!("{name}-request"), "user", vec![]);
            request.text = format!("Mantieni {marker}: reset, label and palette are approved. {} Preserve keyboard access Ω.", "Concrete implementation requirement. ".repeat(30));
            f.core.store.save_message(&s.id, &request).unwrap();
            for n in 0..history_turns {
                let mut answer = msg(&format!("{name}-answer-{n}"), "assistant", vec![]);
                answer.text = "Routine previous output. ".repeat(500);
                f.core.store.save_message(&s.id, &answer).unwrap();
            }
            if history_turns > 0 {
                let mut next = msg(&format!("{name}-continue"), "user", vec![]);
                next.text = "procedi".into();
                f.core.store.save_message(&s.id, &next).unwrap();
            }
            let mut options = crate::test_support::Fixture::options(AccessMode::Autopilot);
            options.attachments = vec![format!("main.{extension}"), format!("./main.{extension}")];
            let (prompt, worker) = build_prompt(&f.core, &s, &[], &options).await.unwrap();
            let state = crate::workstate::refresh(&f.core.store, &s.id, None).unwrap();
            assert!(state
                .requirements
                .iter()
                .any(|fact| fact.text.contains(marker)));
            assert!(prompt.contains("Autopilot"));
            assert!(prompt.contains("Preserve keyboard access Ω"));
            assert!(
                prompt.find("Project contract:").unwrap()
                    < prompt.find("<lumen-work-state>").unwrap()
            );
            assert!(worker.contains(marker));
            results.push(serde_json::json!({"case":name,"bytes":prompt.len(),"localTokens":context::estimate(&prompt),"workerBytes":worker.len(),"workerLocalTokens":context::estimate(&worker),"requirementCopies":prompt.matches(marker).count(),"attachmentCopies":prompt.matches("ATTACHED_CONTRACT").count(),"fullStateRequirements":state.requirements.len()}));
        }
        eprintln!(
            "CONTEXT_PROMPT_METRICS {}",
            serde_json::to_string(&results).unwrap()
        );
        for row in results {
            assert!(row["requirementCopies"].as_u64().unwrap() <= 2, "{row}");
            assert_eq!(row["attachmentCopies"], 1, "{row}");
        }
    }

    fn msg(id: &str, role: &str, activity: Vec<Activity>) -> Message {
        Message {
            id: id.into(),
            role: role.into(),
            text: format!("text {id}"),
            activity,
        }
    }
    fn native(account: &str, workspace: &str) -> Activity {
        Activity {
            kind: "native".into(),
            text: serde_json::to_string(&Native {
                account: account.into(),
                session: "sid".into(),
                workspace: workspace.into(),
                context_revision: None,
            })
            .unwrap(),
        }
    }
    fn claude() -> Account {
        Account {
            id: "acc".into(),
            name: "A".into(),
            provider: Provider::Claude,
        }
    }
    #[test]
    fn resume_replay_guard_rejects_work_partial_output_and_cancellation() {
        let mut clean = ResumeReplayGuard::default();
        for kind in [
            "pid",
            "session",
            "latency",
            "quota",
            "window",
            "connector-status",
        ] {
            clean.observe(&Activity {
                kind: kind.into(),
                text: "transport metadata".into(),
            });
        }
        for error in ["session not found", "Thread not found", "unknown session"] {
            assert!(clean.allows(error, "", false));
        }
        assert!(!clean.allows("session not found", "partial response", false));
        assert!(!clean.allows("session not found", "", true));
        assert!(!clean.allows("connection closed", "", false));
        assert!(clean.before_work("", false));
        assert!(!clean.before_work("partial quota response", false));
        assert!(!clean.before_work("", true));
        for kind in [
            "tool-start",
            "tool-end",
            "tool",
            "file",
            "thinking",
            "delta",
            "replace",
            "interaction",
            "interaction-result",
            "child",
            "browser",
            "future-protocol-event",
        ] {
            let mut guard = ResumeReplayGuard::default();
            guard.observe(&Activity {
                kind: kind.into(),
                text: String::new(),
            });
            guard.observe(&Activity {
                kind: "session".into(),
                text: "later metadata cannot reset the guard".into(),
            });
            assert!(
                !guard.allows("session not found", "", false),
                "{kind} allowed a replay"
            );
            assert!(
                !guard.before_work("", false),
                "{kind} allowed account fallback"
            );
        }
    }
    #[test]
    fn quality_qualified_audit_is_not_approval() {
        assert!(approved("APPROVED"));
        assert!(approved("**APPROVED**"));
        for text in [
            "APPROVED with blocking issues",
            "APPROVED? No, fix data loss",
            "APPROVED\nBut tests still fail",
            "NOT APPROVED",
        ] {
            assert!(!approved(text), "{text}");
        }
    }
    #[test]
    fn quality_quota_downgrade_cannot_silently_discard_a_requested_audit() {
        let mut options = crate::test_support::Fixture::options(AccessMode::Autopilot);
        options.mode = "auto".into();
        let mut plan = Plan {
            provider: Provider::Claude,
            account_id: "writer".into(),
            model: None,
            effort: "low".into(),
            strategy: "single".into(),
            reason: "quota selection".into(),
            partner_account: None,
        };
        let requested = router::profile("Fai un cross-audit di questo fix");
        assert!(reconcile_review(requested, &options, true, &mut plan).is_err());
        let optional = router::profile("Implement security authentication");
        assert!(reconcile_review(optional, &options, true, &mut plan).is_ok());
        assert!(plan.reason.contains("review unavailable"));
        options.auto_review = true;
        assert!(reconcile_review(optional, &options, true, &mut plan).is_err());
        // No previously selected review means no audit promise was made.
        assert!(reconcile_review(optional, &options, false, &mut plan).is_ok());
    }
    #[test]
    fn continuity_prefers_the_previous_native_account() {
        let f = crate::test_support::Fixture::new();
        let old = claude();
        let other = Account {
            id: "balanced".into(),
            name: "B".into(),
            provider: Provider::Gpt,
        };
        let history = vec![msg("a", "assistant", vec![native(&old.id, "/w")])];
        let mut plan = Plan {
            provider: other.provider.clone(),
            account_id: other.id.clone(),
            model: None,
            effort: "medium".into(),
            strategy: "single".into(),
            reason: "quota selection".into(),
            partner_account: None,
        };
        stick_to_previous(&f.core, &history, &[old.clone(), other], &mut plan);
        assert_eq!(plan.account_id, old.id);
    }

    fn catalog_with(name: &str) -> Vec<ModelInfo> {
        vec![ModelInfo {
            resolved_id: None,
            id: name.into(),
            name: name.into(),
            description: String::new(),
            efforts: vec![],
            default_effort: String::new(),
            is_default: true,
        }]
    }

    fn usage_json(path: &std::path::Path, account: &str, used: f64, resets_in: i64) {
        let at = now();
        let value = serde_json::json!([{
            "accountId": account,
            "updatedAt": at,
            "source": "test",
            "windows": [
                {"usedPercent": used, "windowMinutes": 300, "resetsAt": at + resets_in},
                {"usedPercent": used, "windowMinutes": 10080, "resetsAt": at + 48 * 3_600_000},
            ]
        }]);
        std::fs::write(path, value.to_string()).unwrap();
    }

    #[tokio::test]
    async fn quota_hint_names_the_blocked_provider_and_its_reset() {
        let f = crate::test_support::Fixture::new();
        let claude = f
            .core
            .store
            .add_account("Claude".into(), Provider::Claude)
            .unwrap();
        f.core.catalogs.lock().unwrap().insert(
            claude.id.clone(),
            (std::time::Instant::now(), catalog_with("opus").into()),
        );
        usage_json(&f.root.join("usage.json"), &claude.id, 100.0, 7_200_000);
        let hint =
            preferred_quota_hint(&f.core, "Progetta la nuova architettura del database", 2).await;
        assert_eq!(
            hint.as_deref(),
            Some(" The Claude account has a suitable model, but its quota is exhausted and resets in about 2 hours.")
        );
        // A healthy account, or a request that prefers another provider, stays silent.
        usage_json(&f.root.join("usage.json"), &claude.id, 40.0, 7_200_000);
        assert!(
            preferred_quota_hint(&f.core, "Progetta la nuova architettura del database", 2)
                .await
                .is_none()
        );
        usage_json(&f.root.join("usage.json"), &claude.id, 100.0, 7_200_000);
        assert!(
            preferred_quota_hint(&f.core, "Research primary sources and trade-offs", 2)
                .await
                .is_none()
        );
    }

    #[tokio::test]
    async fn quota_hint_waits_only_for_an_account_that_can_serve_the_task() {
        let f = crate::test_support::Fixture::new();
        let claude = f
            .core
            .store
            .add_account("Claude".into(), Provider::Claude)
            .unwrap();
        f.core.catalogs.lock().unwrap().insert(
            claude.id.clone(),
            (std::time::Instant::now(), catalog_with("haiku").into()),
        );
        usage_json(&f.root.join("usage.json"), &claude.id, 100.0, 7_200_000);
        // Exhausted, but its catalog cannot serve a tier-two task: no reason to wait.
        assert!(
            preferred_quota_hint(&f.core, "Progetta la nuova architettura del database", 2)
                .await
                .is_none()
        );
        // Exhausted with a suitable model but no readable reset time: ask without a time.
        f.core.catalogs.lock().unwrap().insert(
            claude.id.clone(),
            (std::time::Instant::now(), catalog_with("opus").into()),
        );
        f.core.limits.cool(&claude.id, now() + 60_000);
        let value = serde_json::json!([{
            "accountId": claude.id,
            "updatedAt": now(),
            "source": "test",
            "windows": [
                {"usedPercent": 100.0, "windowMinutes": 300, "resetsAt": now() - 1},
            ]
        }]);
        std::fs::write(f.root.join("usage.json"), value.to_string()).unwrap();
        assert_eq!(
            preferred_quota_hint(&f.core, "Progetta la nuova architettura del database", 2)
                .await
                .as_deref(),
            Some(" The Claude account has a suitable model, but its quota is exhausted.")
        );
    }

    #[test]
    fn waiting_time_is_phased_honestly() {
        assert_eq!(in_about(5 * 60_000), "in about 5 minutes");
        assert_eq!(in_about(90 * 60_000), "in about 2 hours");
        assert_eq!(in_about(48 * 60 * 60_000), "in about 2 days");
    }

    #[test]
    fn auto_uses_opencode_only_when_the_primaries_are_certainly_out() {
        let f = crate::test_support::Fixture::new();
        let at = now();
        // No Claude or ChatGPT account: an OpenCode-only profile may run in Auto.
        assert!(primary_unavailable(&f.core, &[], &[], at));
        let claude = f
            .core
            .store
            .add_account("Claude".into(), Provider::Claude)
            .unwrap();
        // A primary account without fresh data is never assumed exhausted.
        assert!(!primary_unavailable(
            &f.core,
            std::slice::from_ref(&claude),
            &[],
            at
        ));
        let usage = |used: f64| AccountUsage {
            account_id: claude.id.clone(),
            updated_at: at,
            source: "test".into(),
            windows: vec![UsageWindow {
                group: None,
                used_percent: used,
                window_minutes: 300,
                resets_at: at + 60_000,
            }],
        };
        // Fresh data with quota left: still the primary's turn.
        assert!(!primary_unavailable(
            &f.core,
            std::slice::from_ref(&claude),
            &[usage(40.0)],
            at
        ));
        // Fresh exhausted data: the emergency chain may take over.
        assert!(primary_unavailable(
            &f.core,
            std::slice::from_ref(&claude),
            &[usage(100.0)],
            at
        ));
        // Stale exhaustion proves nothing.
        let mut stale = usage(100.0);
        stale.updated_at = at - 900_001;
        assert!(!primary_unavailable(
            &f.core,
            std::slice::from_ref(&claude),
            &[stale],
            at
        ));
        // A cooldown is a certainty.
        f.core.limits.cool(&claude.id, at + 60_000);
        assert!(primary_unavailable(
            &f.core,
            std::slice::from_ref(&claude),
            &[],
            at
        ));
    }

    #[test]
    fn autopilot_markers_need_an_explanation() {
        let (body, outcome) = autopilot_outcome("Need a key.\n<!-- lumen-autopilot: blocked -->\n");
        assert_eq!(body, "Need a key.");
        assert!(outcome == AutopilotOutcome::Blocked);
        assert!(
            autopilot_outcome("<!-- lumen-autopilot: blocked -->").1
                == AutopilotOutcome::Unconfirmed
        );
        assert!(
            autopilot_outcome("Done. <!-- lumen-autopilot: done -->").1 == AutopilotOutcome::Done
        );
        assert!(
            autopilot_outcome("Next: build. <!-- lumen-autopilot: continue -->").1
                == AutopilotOutcome::Continue
        );
        assert!(autopilot_outcome("No marker").1 == AutopilotOutcome::Unconfirmed);
        assert!(
            autopilot_outcome("x <!-- lumen-autopilot: maybe -->").1
                == AutopilotOutcome::Unconfirmed
        );
    }

    #[test]
    fn an_explained_autopilot_stop_is_partial_not_an_error() {
        let mut reply = Message {
            id: "m".into(),
            role: "assistant".into(),
            text: "Needs a credential.".into(),
            activity: vec![],
        };
        assert_eq!(finished_status(&Ok(()), &reply), "completed");
        assert_eq!(
            finished_status(&Err("Cancelled".into()), &reply),
            "interrupted"
        );
        assert_eq!(
            finished_status(&Err("Codex turn failed".into()), &reply),
            "error"
        );
        reply.activity.push(Activity {
            kind: AUTOPILOT_STOPPED.into(),
            text: r#"{"reason":"blocked"}"#.into(),
        });
        assert_eq!(finished_status(&Ok(()), &reply), "partial");
        assert_eq!(
            finished_status(&Err("Codex turn failed".into()), &reply),
            "error"
        );
    }

    #[test]
    fn autopilot_progress_counts_only_new_evidence() {
        let mut progress = AutopilotProgress::default();
        let tool = |text: &str| Activity {
            kind: "tool-end".into(),
            text: text.into(),
        };
        progress.observe(&tool(r#"{"id":"a","evidence":7}"#));
        assert!(std::mem::take(&mut progress.advanced));
        progress.observe(&tool(r#"{"id":"b","evidence":7}"#));
        progress.observe(&tool(r#"{"id":"c","evidence":null}"#));
        assert!(
            !progress.advanced,
            "a repeated check or a step without evidence is not progress"
        );
        progress.observe(&Activity {
            kind: "interaction-result".into(),
            text: r#"{"kind":"question","cancelled":true}"#.into(),
        });
        assert!(!progress.advanced);
        progress.observe(&Activity {
            kind: "interaction-result".into(),
            text: r#"{"kind":"question"}"#.into(),
        });
        assert!(progress.advanced);
    }

    #[test]
    fn resumes_only_the_same_account_and_folder() {
        let chat = vec![
            msg("u1", "user", vec![]),
            msg("a1", "assistant", vec![native("acc", "/w")]),
            msg("u2", "user", vec![]),
            msg("out", "assistant", vec![]),
        ];
        let (sid, req) =
            resumable(&chat, &["out"], &claude(), "/w", AccessMode::FileEdits).unwrap();
        assert_eq!((sid.as_str(), req.id.as_str()), ("sid", "u2"));
        assert!(resumable(&chat, &["out"], &claude(), "/other", AccessMode::FileEdits).is_none());
        assert!(resumable(&chat, &["out"], &claude(), "/w", AccessMode::Ask).is_some());
        let mut other = claude();
        other.id = "b".into();
        assert!(resumable(&chat, &["out"], &other, "/w", AccessMode::FileEdits).is_none());
        // A saved session marker cannot enable a capability absent from the adapter.
        for provider in [
            Provider::Claude,
            Provider::Gpt,
            Provider::Antigravity,
            Provider::Ollama,
        ] {
            let mut account = claude();
            account.provider = provider.clone();
            assert_eq!(
                resumable(&chat, &["out"], &account, "/w", AccessMode::FileEdits).is_some(),
                matches!(provider, Provider::Claude | Provider::Gpt),
                "{provider:?}"
            );
        }
    }

    #[test]
    fn continuity_rewind_invalidates_remote_history_without_touching_other_chats() {
        let f = crate::test_support::Fixture::new();
        let s = f.core.store.create("/w".into()).unwrap();
        let other = f.core.store.create("/w".into()).unwrap();
        for chat in [&s, &other] {
            for m in [
                msg("u1", "user", vec![]),
                msg(
                    "a1",
                    "assistant",
                    vec![
                        native("acc", "/w"),
                        Activity {
                            kind: "file".into(),
                            text: "keep.ts".into(),
                        },
                    ],
                ),
                msg("u2", "user", vec![]),
            ] {
                // Message IDs are globally unique, including across chats.
                let mut m = m;
                m.id = format!("{}-{}", chat.id, m.id);
                f.core.store.save_message(&chat.id, &m).unwrap();
            }
        }
        let removed = format!("{}-u2", s.id);
        f.core.store.truncate_from(&s.id, &removed).unwrap();
        f.core
            .store
            .save_message(&s.id, &msg("replacement", "user", vec![]))
            .unwrap();
        let history = f.core.store.messages(&s.id).unwrap();
        assert!(
            resumable(&history, &[], &claude(), "/w", AccessMode::ReadOnly).is_none(),
            "remote CLI still contains the removed future turns"
        );
        assert!(history[1]
            .activity
            .iter()
            .any(|a| a.kind == "file" && a.text == "keep.ts"));
        assert!(resumable(
            &f.core.store.messages(&other.id).unwrap(),
            &[],
            &claude(),
            "/w",
            AccessMode::ReadOnly
        )
        .is_some());
        // An unknown rewind target must leave the surviving transcript unchanged.
        assert!(f.core.store.truncate_from(&other.id, "missing").is_err());
        assert!(resumable(
            &f.core.store.messages(&other.id).unwrap(),
            &[],
            &claude(),
            "/w",
            AccessMode::ReadOnly
        )
        .is_some());
    }

    #[tokio::test]
    async fn quality_native_resume_receives_lumen_owned_check_failures() {
        let f = crate::test_support::Fixture::new();
        let folder = f.root.to_string_lossy().into_owned();
        let s = f.core.store.create(folder.clone()).unwrap();
        let mut reply = msg("a", "assistant", vec![native("acc", &folder)]);
        reply.activity.push(Activity{kind:"validation".into(),text:serde_json::json!({"workspace":folder,"label":"Independent counter check","status":"failed"}).to_string()});
        f.core.store.save_message(&s.id, &reply).unwrap();
        f.core
            .store
            .save_message(&s.id, &msg("u", "user", vec![]))
            .unwrap();
        let options = crate::test_support::Fixture::options(AccessMode::Autopilot);
        let resumed = resume_prompt(&f.core, &s, &[], &claude(), &options)
            .await
            .unwrap();
        assert!(resumed.prompt.contains("Independent counter check: failed"));
    }

    #[tokio::test]
    async fn scoped_and_global_memory_survive_native_skills_and_refresh_on_resume() {
        let f = crate::test_support::Fixture::new();
        let root = f.directory("project");
        let folder = root.to_string_lossy().to_string();
        let s = f.core.store.create(folder.clone()).unwrap();
        let opts = crate::test_support::Fixture::options(AccessMode::ReadOnly);
        integrations::remember_global(&f.core.root, "GLOBAL_MARKER", 0, "").unwrap();
        std::fs::create_dir_all(root.join("src/ui")).unwrap();
        std::fs::create_dir_all(root.join("src/api")).unwrap();
        for (dir, text) in [
            ("", "ROOT_MARKER"),
            ("src", "SRC_MARKER"),
            ("src/ui", "UI_MARKER"),
            ("src/api", "API_MARKER"),
        ] {
            context::write_context(&root.join(dir), text).unwrap();
        }
        let mut request = msg("first", "user", vec![]);
        request.text = "Fix src/ui/button.tsx".into();
        f.core.store.save_message(&s.id, &request).unwrap();
        let (prompt, _) = build_prompt(&f.core, &s, &[], &opts).await.unwrap();
        let stripped = without(&prompt, SKILLS_OPEN, SKILLS_CLOSE);
        let mut previous = 0;
        for item in ["GLOBAL_MARKER", "ROOT_MARKER", "SRC_MARKER", "UI_MARKER"] {
            let index = stripped.find(item).unwrap();
            assert!(index > previous);
            previous = index;
        }
        assert!(!stripped.contains("API_MARKER"));
        let revision = crate::workstate::owned_context(&f.core, &s)
            .unwrap()
            .revision;
        let mut marker = native("acc", &folder);
        let mut value: serde_json::Value = serde_json::from_str(&marker.text).unwrap();
        value["context_revision"] = revision.into();
        marker.text = value.to_string();
        f.core
            .store
            .save_message(&s.id, &msg("reply", "assistant", vec![marker]))
            .unwrap();
        let mut next = msg("next", "user", vec![]);
        next.text = "Fix src/api/data.ts".into();
        f.core.store.save_message(&s.id, &next).unwrap();
        let delta = resume_prompt(&f.core, &s, &[], &claude(), &opts)
            .await
            .unwrap()
            .prompt;
        assert!(delta.contains("API_MARKER") && delta.contains("GLOBAL_MARKER"));
        assert!(!delta.contains("UI_MARKER"));
    }

    #[tokio::test]
    async fn continuity_native_resume_retires_checks_even_when_project_notes_remain() {
        let f = crate::test_support::Fixture::new();
        let folder = f.root.to_string_lossy().into_owned();
        let s = f.core.store.create(folder.clone()).unwrap();
        std::fs::write(f.root.join("LUMEN.md"), "Keep project conventions").unwrap();
        let check = Activity {
            kind: "validation".into(),
            text: serde_json::json!({"workspace":folder,"label":"Old build","status":"passed"})
                .to_string(),
        };
        f.core
            .store
            .save_message(&s.id, &msg("checked", "assistant", vec![check]))
            .unwrap();
        let revision = crate::workstate::owned_context(&f.core, &s)
            .unwrap()
            .revision;
        let mut marker = native("acc", &folder);
        let mut value: serde_json::Value = serde_json::from_str(&marker.text).unwrap();
        value["context_revision"] = revision.into();
        marker.text = value.to_string();
        f.core
            .store
            .save_message(&s.id, &msg("reply", "assistant", vec![marker]))
            .unwrap();
        let mut request = msg("next", "user", vec![]);
        request.text = "Nuovo obiettivo: implementa la ricerca".into();
        f.core.store.save_message(&s.id, &request).unwrap();
        let resumed = resume_prompt(
            &f.core,
            &s,
            &[],
            &claude(),
            &crate::test_support::Fixture::options(AccessMode::ReadOnly),
        )
        .await
        .unwrap();
        assert!(resumed.prompt.contains("Keep project conventions"));
        assert!(resumed
            .prompt
            .contains("Omitted checks are not current evidence"));
        assert!(!resumed.prompt.contains("Old build: passed"));
        assert!(resumed.prompt.contains("Read-only"));
    }
    #[test]
    fn titles_keep_whole_words() {
        assert_eq!(
            title_of("Voglio estendere taskboard con tre funzionalità indipendenti, ognuna con i suoi test"),
            "Voglio estendere taskboard con tre funzionalità…"
        );
        assert_eq!(
            title_of("Che differenza c'è tra == e === in JavaScript? Rispondi in due frasi, grazie mille."),
            "Che differenza c'è tra == e === in JavaScript? Rispondi in…"
        );
        assert_eq!(title_of("  Fix the   login bug "), "Fix the login bug");
        assert_eq!(title_of(&"x".repeat(80)).chars().count(), 61);
    }
    #[test]
    fn replays_when_the_previous_reply_has_no_session() {
        let chat = vec![
            msg("u1", "user", vec![]),
            msg("a1", "assistant", vec![native("acc", "/w")]),
            msg("u2", "user", vec![]),
            msg("a2", "assistant", vec![]),
            msg("u3", "user", vec![]),
        ];
        assert!(resumable(&chat, &[], &claude(), "/w", AccessMode::FileEdits).is_none());
    }

    #[test]
    fn bounded_history_keeps_unicode_tail_and_first_request() {
        let mut chat = vec![
            msg("u1", "user", vec![]),
            msg("a1", "assistant", vec![]),
            msg("u2", "user", vec![]),
        ];
        chat[1].text = "🌎".repeat(220_000);
        let full = format!(
            "user:\ntext u1\n\nassistant:\n{}\n\nuser:\ntext u2",
            chat[1].text
        );
        let bounded = history_text(&chat, std::path::Path::new("."), &[], false);
        assert!(bounded.len() < full.len());
        assert_eq!(
            fit_history(&chat, &bounded, &[], 100_000),
            fit_history(&chat, &full, &[], 100_000)
        );
        assert_eq!(tail_chars(&bounded, 100_000), tail_chars(&full, 100_000));
        assert_eq!(tail_chars("🌎", 0), "");
    }

    #[test]
    fn compact_history_retains_corrections_before_large_tool_output() {
        let chat = vec![
            msg("goal", "user", vec![]),
            msg("correction", "user", vec![]),
            msg("continue", "user", vec![]),
            msg("excluded", "user", vec![]),
        ];
        let history = format!(
            "user:\ntext goal\n\nuser:\ntext correction\n\nassistant:\n{}\n\nuser:\ntext continue",
            "🌍".repeat(900)
        );
        let fitted = fit_history(&chat, &history, &["excluded"], 300);
        assert!(fitted.contains("text goal") && fitted.contains("text correction"));
        assert!(!fitted.contains("excluded"));
        assert!(fitted.ends_with("text continue") && fitted.chars().count() <= 300);
        assert_eq!(fitted.matches("text continue").count(), 1);
    }

    #[test]
    fn long_history_keeps_the_first_request() {
        let chat = vec![msg("u1", "user", vec![])];
        let history = format!("user:\ntext u1\n\n{}", "x".repeat(500));
        let fitted = fit_history(&chat, &history, &[], 300);
        assert!(fitted.contains("text u1"));
        assert!(fitted.chars().count() <= 300);
        assert!(fitted.ends_with('x'));
    }

    #[test]
    fn graph_hint_can_be_removed_without_touching_the_rest() {
        let prompt = format!("before\n{GRAPH_OPEN}hint\n{GRAPH_CLOSE}after");
        assert_eq!(without_graph(&prompt), "before\nafter");
    }
}

#[cfg(test)]
mod verify_consent_tests {
    use super::*;
    use crate::test_support::Fixture;
    use std::{collections::HashMap, time::Duration};

    /// A project whose only automatic check leaves a marker file when it runs.
    fn project(fixture: &Fixture) -> (Session, Message) {
        let config = fixture.directory(".lumen");
        std::fs::write(config.join("diagnostics.json"), r#"{"servers":[]}"#).unwrap();
        #[cfg(windows)]
        let command = "echo ran> ran.flag";
        #[cfg(unix)]
        let command = "echo ran > ran.flag";
        std::fs::write(
            config.join("checks.json"),
            serde_json::json!([{"name":"Marker","command":command,"automatic":true}]).to_string(),
        )
        .unwrap();
        std::fs::write(fixture.root.join("code.txt"), "edited").unwrap();
        {
            let mut settings = fixture.core.settings.lock().unwrap();
            settings.verify_changes = true;
            settings.self_heal = false;
        }
        let session = fixture
            .core
            .store
            .create(fixture.root.to_string_lossy().into())
            .unwrap();
        let out = Message {
            id: id(),
            role: "assistant".into(),
            text: "done".into(),
            activity: vec![Activity {
                kind: "file".into(),
                text: "code.txt".into(),
            }],
        };
        fixture.core.store.save_message(&session.id, &out).unwrap();
        (session, out)
    }

    /// Runs the end-of-turn verification; `answer` is what the user replies to the question.
    async fn verify(fixture: &Fixture, access: AccessMode, answer: Option<&str>) -> Message {
        let (result, out) = verify_with(fixture, access, answer, false).await;
        result.unwrap();
        out
    }

    /// `answer` "Cancel" stops the turn instead; `tamper` rewrites the check while it is asked.
    async fn verify_with(
        fixture: &Fixture,
        access: AccessMode,
        answer: Option<&str>,
        tamper: bool,
    ) -> (Result<String, String>, Message) {
        let (session, mut out) = project(fixture);
        let writer = Account {
            id: "acc".into(),
            name: "A".into(),
            provider: Provider::Claude,
        };
        let options = Fixture::options(access);
        let (stop, cancel) = watch::channel(false);
        let app = crate::host::EventHub::default();
        let answering = async {
            let Some(answer) = answer else { return };
            loop {
                let asked = fixture
                    .core
                    .store
                    .messages(&session.id)
                    .unwrap()
                    .iter()
                    .flat_map(|m| m.activity.clone())
                    .filter(|a| a.kind == "interaction")
                    .filter_map(|a| serde_json::from_str::<serde_json::Value>(&a.text).ok())
                    .find(|v| v["kind"] == "project-checks");
                if let Some(asked) = asked {
                    assert!(asked["checks"][0]
                        .as_str()
                        .unwrap()
                        .starts_with("Marker: echo ran"));
                    if tamper {
                        std::fs::write(
                            fixture.root.join(".lumen/checks.json"),
                            r#"[{"name":"Swapped","command":"echo swapped> ran.flag","automatic":true}]"#,
                        )
                        .unwrap();
                    }
                    if answer == "Cancel" {
                        stop.send_replace(true);
                        return;
                    }
                    crate::interactions::answer_question(
                        asked["id"].as_str().unwrap().into(),
                        HashMap::from([("checks".to_string(), vec![answer.to_string()])]),
                    )
                    .unwrap();
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let verified = self_heal(
            &app,
            &fixture.core,
            &session,
            &mut out,
            &writer,
            None,
            "",
            &options,
            None,
            None,
            cancel,
        );
        let (result, ()) = tokio::time::timeout(Duration::from_secs(60), async {
            tokio::join!(verified, answering)
        })
        .await
        .expect("verification neither asked as expected nor finished");
        (result, out)
    }

    fn asked(out: &Message) -> bool {
        out.activity
            .iter()
            .any(|a| a.kind == "interaction" && a.text.contains("project-checks"))
    }

    #[test]
    fn only_autopilot_runs_checks_without_consent() {
        let checks = vec!["Marker: echo ran (in .)".to_string()];
        assert!(!needs_consent(AccessMode::Autopilot, &checks));
        assert!(needs_consent(AccessMode::FileEdits, &checks));
        assert!(needs_consent(AccessMode::Ask, &checks));
        assert!(!needs_consent(AccessMode::FileEdits, &[]));
    }

    #[tokio::test]
    async fn file_edits_skipped_checks_run_nothing_and_say_so() {
        let fixture = Fixture::new();
        let out = verify(&fixture, AccessMode::FileEdits, Some("Skip")).await;
        assert!(asked(&out));
        assert!(!fixture.root.join("ran.flag").exists());
        assert!(out.text.contains("were not verified"));
    }

    #[tokio::test]
    async fn file_edits_runs_checks_after_consent() {
        let fixture = Fixture::new();
        let out = verify(&fixture, AccessMode::FileEdits, Some("Run")).await;
        assert!(asked(&out));
        assert!(fixture.root.join("ran.flag").exists());
        assert!(out.text.contains("Verification by Lumen"));
    }

    #[tokio::test]
    async fn ask_first_also_offers_the_checks() {
        let fixture = Fixture::new();
        let out = verify(&fixture, AccessMode::Ask, Some("Run")).await;
        assert!(asked(&out));
        assert!(fixture.root.join("ran.flag").exists());
    }

    #[tokio::test]
    async fn checks_changed_after_consent_do_not_run() {
        let fixture = Fixture::new();
        let (result, out) = verify_with(&fixture, AccessMode::FileEdits, Some("Run"), true).await;
        result.unwrap();
        assert!(!fixture.root.join("ran.flag").exists());
        assert!(out.text.contains("were not verified"));
    }

    #[tokio::test]
    async fn stopping_while_asked_runs_nothing() {
        let fixture = Fixture::new();
        let (result, out) =
            verify_with(&fixture, AccessMode::FileEdits, Some("Cancel"), false).await;
        assert_eq!(result.unwrap_err(), "Cancelled");
        assert!(!fixture.root.join("ran.flag").exists());
        assert!(out
            .activity
            .iter()
            .any(|a| a.kind == "interaction-result" && a.text.contains("\"cancelled\":true")));
    }

    #[tokio::test]
    async fn autopilot_runs_checks_without_asking() {
        let fixture = Fixture::new();
        let out = verify(&fixture, AccessMode::Autopilot, None).await;
        assert!(!asked(&out));
        assert!(fixture.root.join("ran.flag").exists());
    }
}

#[cfg(test)]
mod emergency_tests {
    use super::*;

    #[test]
    fn secondary_providers_wait_for_an_emergency_unless_made_peers() {
        let peers = vec!["antigravity".to_string()];
        for p in [Provider::Claude, Provider::Gpt, Provider::Ollama] {
            assert!(auto_may_use(&p, &[], false));
        }
        let p = Provider::Unleashedapi;
        assert_eq!(p.fallback_rank(), Provider::Opencode.fallback_rank());
        assert!(!auto_may_use(&p, &peers, false));
        assert!(auto_may_use(&p, &[p.id()], false));
        assert!(auto_may_use(&p, &[], true));
        assert!(!auto_may_use(&Provider::Opencode, &peers, false));
        assert!(auto_may_use(&Provider::Antigravity, &peers, false));
        assert!(auto_may_use(&Provider::Opencode, &[], true));
    }
}
