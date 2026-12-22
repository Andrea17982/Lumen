pub mod host;
pub use lumen_commands::command;
#[cfg(unix)]
pub use proc::{own_processes, run_group_guard, run_owned_child};
/// A borrowed command context, independent of any desktop runtime.
#[derive(Clone, Copy)]
pub struct CoreRef<'a>(&'a std::sync::Arc<Core>);
impl<'a> CoreRef<'a> {
    pub fn inner(&self) -> &'a std::sync::Arc<Core> {
        self.0
    }
}
impl std::ops::Deref for CoreRef<'_> {
    type Target = std::sync::Arc<Core>;
    fn deref(&self) -> &Self::Target {
        self.0
    }
}
use lumen_models::activity;
mod adapter_contract;
mod api;
mod api_tools;
use lumen_providers as api_wire;
mod approvals;
mod approvals_codex;
mod assets;
mod browser;
mod capability_catalog;
mod catalog;
mod command_receipts;
mod compact_shell;
mod intelligence;
pub use command_receipts::dispatch as dispatch_receipted;
mod cursor;
mod droid;
mod opencode;
mod opencode_acp;
mod quota_resume;
pub mod routines;
pub fn serve_plugin_mcp(data: PathBuf, id: &str, server: &str) -> Result<(), String> {
    plugins::serve_mcp(&data, id, server)
}
pub async fn serve_shared_stdio(data: PathBuf, workspace: PathBuf, id: &str) -> Result<(), String> {
    capability_catalog::serve_stdio(data, workspace, id).await
}
mod autonomy;
mod classify;
mod claude_token;
mod code_mcp;
mod code_mode;
#[cfg(test)]
mod code_mode_bench;
mod codegraph;
mod connectors;
mod context;
mod diagnostics;
mod execution;
use lumen_worktree as gitops;
mod graph_mcp;
mod impact;
mod integrations;
mod interactions;
mod issues;
#[cfg(test)]
mod latency_probe;
mod layers;
mod license;
mod limits;
mod login_check;
mod mcp_projection;
mod media;
mod memory;
#[cfg(windows)]
mod metadata_windows;
use lumen_models as models;
use lumen_storage::migrations;
mod native_mcp;
pub mod remote;
pub async fn serve_native_account(
    profile: PathBuf,
    workspace: PathBuf,
    read_only: bool,
) -> Result<(), String> {
    native_mcp::serve(profile, workspace, read_only).await
}
mod chat_search;
#[cfg(test)]
mod compete_corpus;
#[cfg(test)]
mod handoff_corpus;
mod message_queue;
mod native_claude;
mod ollama;
mod ollama_agent;
mod orchestra;
mod personal;
mod plugins;
mod pr_watch;
mod proc;
mod projecttools;
mod providers;
mod pty;
mod repair;
mod repomap;
mod review;
mod rlm;
mod router;
use lumen_orchestra as scheduling;
mod screens;
mod settings;
mod shared_http;
mod shared_tools;
mod shellfilter;
mod signin;
mod store;
mod task_worktree;
#[cfg(test)]
mod test_support;
mod turns;
mod usage;
mod usage_history;
mod validation;
use lumen_models::wire;
mod workspace;
mod workstate;
use models::*;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::{watch, Semaphore};

mod export;
mod markdown_export;
mod onboarding;

type ModelCatalog = (std::time::Instant, Arc<[ModelInfo]>);

pub struct Core {
    stopping: std::sync::atomic::AtomicBool,
    store: Arc<store::Store>,
    root: PathBuf,
    jobs: Mutex<HashMap<String, watch::Sender<bool>>>,
    slots: Arc<Semaphore>,
    /// At most eight CLI inference processes at once, Orchestra subtasks included.
    inference: Arc<Semaphore>,
    workspace_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    command_locks: Mutex<HashMap<String, std::sync::Weak<tokio::sync::Mutex<()>>>>,
    catalogs: Mutex<HashMap<String, ModelCatalog>>,
    intelligence: Mutex<Option<lumen_intelligence::rank::Registry>>,
    usage_lock: Mutex<()>,
    limits: limits::Limits,
    settings: Mutex<settings::AppSettings>,
    /// Approval journal for Ask-first turns; None when it could not be opened.
    approvals: Option<lumen_gatekeeper::Gatekeeper>,
    /// Extra subtasks the user admitted beyond the total cap, per running Orchestra message.
    orchestra_raises: Mutex<HashMap<String, usize>>,
    logins: Logins,
    sign_ins: signin::SignIns,
}

/// Recent sign-in checks per account, so Auto does not ask each CLI on every message. `true`
/// means the CLI confirmed the account is signed out. A sign-in from Lumen forgets the entry.
#[derive(Default)]
pub(crate) struct Logins(Mutex<HashMap<String, (std::time::Instant, bool)>>);
impl Logins {
    const FRESH: std::time::Duration = std::time::Duration::from_secs(10 * 60);
    /// A sign-out is asked again sooner: the user may be signing in outside Lumen right now.
    const FRESH_OUT: std::time::Duration = std::time::Duration::from_secs(60);
    pub(crate) fn recent(&self, id: &str) -> Option<bool> {
        let map = self.0.lock().ok()?;
        map.get(id)
            .filter(|(at, out)| at.elapsed() < if *out { Self::FRESH_OUT } else { Self::FRESH })
            .map(|(_, out)| *out)
    }
    pub(crate) fn remember(&self, id: &str, signed_out: bool) {
        if let Ok(mut map) = self.0.lock() {
            map.insert(id.into(), (std::time::Instant::now(), signed_out));
        }
    }
    pub(crate) fn forget(&self, id: &str) {
        if let Ok(mut map) = self.0.lock() {
            map.remove(id);
        }
    }
}
#[cfg(test)]
mod logins_tests {
    use super::Logins;
    use std::time::{Duration, Instant};

    #[test]
    fn a_sign_out_is_asked_again_sooner_than_a_sign_in() {
        let logins = Logins::default();
        logins.remember("a", false);
        logins.remember("b", true);
        assert_eq!(logins.recent("a"), Some(false));
        assert_eq!(logins.recent("b"), Some(true));
        logins.forget("a");
        assert_eq!(logins.recent("a"), None);
        let Some(earlier) = Instant::now().checked_sub(Duration::from_secs(120)) else {
            return;
        };
        {
            let mut map = logins.0.lock().unwrap();
            map.insert("in".into(), (earlier, false));
            map.insert("out".into(), (earlier, true));
        }
        assert_eq!(
            logins.recent("in"),
            Some(false),
            "a sign-in lasts 10 minutes"
        );
        assert_eq!(logins.recent("out"), None, "a sign-out lasts one minute");
    }
}

impl Core {
    fn new(
        store: store::Store,
        root: PathBuf,
        prefs: settings::AppSettings,
        approvals: Option<lumen_gatekeeper::Gatekeeper>,
    ) -> Self {
        Self {
            stopping: std::sync::atomic::AtomicBool::new(false),
            store: Arc::new(store),
            root,
            approvals,
            jobs: Mutex::new(HashMap::new()),
            slots: Arc::new(Semaphore::new(4)),
            inference: Arc::new(Semaphore::new(8)),
            workspace_locks: Mutex::new(HashMap::new()),
            command_locks: Mutex::new(HashMap::new()),
            catalogs: Mutex::new(HashMap::new()),
            intelligence: Mutex::new(None),
            usage_lock: Mutex::new(()),
            orchestra_raises: Mutex::new(HashMap::new()),
            logins: Default::default(),
            sign_ins: Default::default(),
            limits: Default::default(),
            settings: Mutex::new(prefs),
        }
    }
    /// Signal every running job to stop; true when some were running.
    pub(crate) fn cancel_all(&self) -> bool {
        self.jobs
            .lock()
            .map(|jobs| {
                for tx in jobs.values() {
                    let _ = tx.send(true);
                }
                !jobs.is_empty()
            })
            .unwrap_or(false)
    }
    pub(crate) fn jobs_idle(&self) -> bool {
        self.jobs.lock().map(|jobs| jobs.is_empty()).unwrap_or(true)
    }
}
async fn models_for(
    core: &Core,
    a: &Account,
    refresh: bool,
    cancel: Option<watch::Receiver<bool>>,
) -> Result<Vec<ModelInfo>, String> {
    let access = if a.provider == Provider::Claude {
        Some(core.store.claude_models(&a.id)?.unwrap_or_default())
    } else {
        None
    };
    let allowed = |m: &ModelInfo| {
        (!a.provider.is_api() || m.is_default)
            && access.is_none_or(|access| access.allows(m))
            && core
                .limits
                .eligible_model(&a.id, m.resolved_model(), crate::models::now())
    };
    if !refresh {
        let cached = core
            .catalogs
            .lock()
            .map_err(|_| "Catalog lock failed")?
            .get(&a.id)
            .cloned();
        if let Some((at, models)) = cached {
            if at.elapsed().as_secs() < 300 {
                return Ok(models.iter().filter(|m| allowed(m)).cloned().collect());
            }
        }
    }
    let models = if a.provider == Provider::Ollama {
        let pinned = core
            .settings
            .lock()
            .map(|s| s.ollama_model.clone())
            .unwrap_or_default();
        ollama::catalog(&pinned).await?
    } else {
        catalog::discover(a, &config_dir(core, a), cancel).await?
    };
    let models: Arc<[ModelInfo]> = models.into();
    core.catalogs
        .lock()
        .map_err(|_| "Catalog lock failed")?
        .insert(a.id.clone(), (std::time::Instant::now(), models.clone()));
    let models: Vec<_> = models.iter().filter(|m| allowed(m)).cloned().collect();
    intelligence::discover(core, a, &models);
    Ok(models)
}
/// Keep extra official IDs invisible to Direct, pinned routes and emergency
/// fallbacks. Only the evidence-based comparison may nominate one.
fn extend_api(core: &Core, a: &Account, models: &mut Vec<ModelInfo>) {
    if !a.provider.is_api() {
        return;
    }
    let Ok(cfg) = api::config(&core.root, &a.id) else {
        return;
    };
    let Ok(settings) = core.settings.lock().map(|s| s.clone()) else {
        return;
    };
    if !models.iter().any(|m| m.id == cfg.model) {
        return;
    }
    let cached = core
        .catalogs
        .lock()
        .ok()
        .and_then(|cache| cache.get(&a.id).cloned());
    if let Some((_, all)) = cached {
        models.extend(
            all.iter()
                .filter(|m| {
                    !m.is_default
                        && core.limits.eligible_model(&a.id, &m.id, models::now())
                        && api::alternatives(&core.root, a, &settings, &cfg, m)
                })
                .cloned(),
        );
    }
}

async fn models_in(
    core: &Core,
    a: &Account,
    refresh: bool,
    cancel: Option<watch::Receiver<bool>>,
    workspace: &str,
) -> Result<Vec<ModelInfo>, String> {
    // OpenCode project configuration can add or disable models independently of the native profile.
    if a.provider == Provider::Opencode && !workspace.is_empty() {
        return opencode::models(Some(std::path::Path::new(workspace)), cancel).await;
    }
    models_for(core, a, refresh, cancel).await
}
#[crate::command]
async fn list_models(
    core: crate::CoreRef<'_>,
    id: String,
    refresh: Option<bool>,
    workspace: Option<String>,
) -> Result<Vec<ModelInfo>, String> {
    let a = account(&core, &id)?;
    models_in(
        &core,
        &a,
        refresh.unwrap_or(false),
        None,
        workspace.as_deref().unwrap_or(""),
    )
    .await
}

#[crate::command]
fn get_claude_models(
    core: crate::CoreRef<'_>,
    id: String,
) -> Result<Option<models::ClaudeModels>, String> {
    if account(&core, &id)?.provider != Provider::Claude {
        return Err("Choose a Claude Code account".into());
    }
    core.store.claude_models(&id)
}

#[crate::command]
fn set_claude_models(
    core: crate::CoreRef<'_>,
    id: String,
    value: models::ClaudeModels,
) -> Result<(), String> {
    if account(&core, &id)?.provider != Provider::Claude {
        return Err("Choose a Claude Code account".into());
    }
    core.store.save_claude_models(&id, value)
}
#[crate::command]
fn list_workspaces(core: crate::CoreRef<'_>) -> Result<Vec<Workspace>, String> {
    core.store.workspaces()
}
#[crate::command]
fn add_workspace(
    core: crate::CoreRef<'_>,
    name: String,
    folder: String,
) -> Result<Workspace, String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err("Choose a workspace name of 1–100 characters".into());
    }
    // The same form as a session's folder (see `create_session`), so the two always compare equal.
    let path = dunce::canonicalize(&folder).map_err(|_| "Choose an existing folder")?;
    if !path.is_dir() {
        return Err("Choose a folder, not a file".into());
    }
    core.store
        .add_workspace(name.into(), path.to_string_lossy().into_owned())
}
#[crate::command]
fn rename_workspace(core: crate::CoreRef<'_>, id: String, name: String) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.chars().count() > 100 {
        return Err("Choose a project name of 1–100 characters".into());
    }
    core.store.rename_workspace(&id, name)
}
#[crate::command]
fn delete_workspace(core: crate::CoreRef<'_>, id: String) -> Result<(), String> {
    let jobs = core.jobs.lock().map_err(|_| "Jobs lock failed")?;
    let sessions = core.store.workspace_sessions(&id)?;
    if sessions.iter().any(|id| jobs.contains_key(id)) {
        return Err("Stop the running conversations in this project before deleting it".into());
    }
    for session in &sessions {
        workstate::remove_snapshot(&core, session)?;
    }
    core.store.delete_workspace(&id)
}
#[crate::command]
fn set_session_workspace(
    core: crate::CoreRef<'_>,
    id: String,
    workspace_id: Option<String>,
    folder: String,
) -> Result<Session, String> {
    let jobs = core.jobs.lock().map_err(|_| "Jobs lock failed")?;
    if jobs.contains_key(&id) && core.store.session(&id)?.workspace != folder {
        return Err("Stop this conversation before changing its folder".into());
    }
    let path = dunce::canonicalize(folder).map_err(|_| "Choose an existing folder")?;
    if !path.is_dir() {
        return Err("Choose a folder".into());
    }
    if let Some(wid) = &workspace_id {
        if !core.store.workspaces()?.iter().any(|w| w.id == *wid) {
            return Err("Workspace not found".into());
        }
    }
    core.store
        .bind_workspace(&id, workspace_id.as_deref(), &path.to_string_lossy())
}
#[crate::command]
fn rename_account(core: crate::CoreRef<'_>, id: String, name: String) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || name.len() > 80 {
        return Err("Use an account name of 1–80 characters".into());
    }
    account(&core, &id)?;
    core.store.rename_account(&id, name)
}
fn account(core: &Core, id: &str) -> Result<Account, String> {
    core.store
        .accounts()?
        .into_iter()
        .find(|a| a.id == id)
        .ok_or("Account not found".into())
}
fn config_dir(core: &Core, a: &Account) -> PathBuf {
    config_dir_at(&core.root, a)
}
pub(crate) fn config_dir_at(root: &std::path::Path, a: &Account) -> PathBuf {
    root.join("accounts").join(&a.id)
}
fn event(app: &crate::host::EventHub, s: &str, m: &str, kind: &str, text: &str) {
    let _ = app.emit(
        "lumen:run",
        RunEvent {
            session_id: s.into(),
            message_id: m.into(),
            kind: kind.into(),
            text: text.into(),
        },
    );
}

#[crate::command]
fn list_sessions(
    core: crate::CoreRef<'_>,
    search: String,
    offset: u32,
) -> Result<Vec<Session>, String> {
    let mut sessions = core.store.sessions(&search, offset)?;
    let Ok(worktrees) = dunce::canonicalize(core.root.join("worktrees")) else {
        return Ok(sessions);
    };
    for session in sessions.iter_mut().filter(|session| {
        session.workspace_id.is_none() && Path::new(&session.workspace).starts_with(&worktrees)
    }) {
        if let Some(task) = task_worktree::active(&core, session) {
            session.workspace_id = task_worktree::origin_project(&core, &task.origin)?;
        }
    }
    Ok(sessions)
}
#[crate::command]
fn get_session(core: crate::CoreRef<'_>, id: String) -> Result<Session, String> {
    core.store.session(&id)
}

#[crate::command]
fn create_session(core: crate::CoreRef<'_>, workspace: Option<String>) -> Result<Session, String> {
    // Without a project the conversation is a chat of its own: agents still need a working
    // folder, so it gets a private, empty one in Lumen's data directory, in no project.
    let Some(workspace) = workspace else {
        let folder = core
            .root
            .join("chats")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&folder).map_err(|_| "Could not create the chat's folder")?;
        let path =
            dunce::canonicalize(&folder).map_err(|_| "Could not create the chat's folder")?;
        return core.store.create(path.to_string_lossy().into_owned());
    };
    let path = dunce::canonicalize(workspace).map_err(|_| "Choose an existing workspace folder")?;
    if !path.is_dir() {
        return Err("Workspace must be a folder".into());
    }
    core.store.create(path.to_string_lossy().into_owned())
}
#[crate::command]
fn update_session(
    core: crate::CoreRef<'_>,
    id: String,
    title: String,
    pinned: bool,
) -> Result<(), String> {
    let mut s = core.store.session(&id)?;
    s.title = title.trim().chars().take(100).collect();
    if s.title.is_empty() {
        return Err("A title is required".into());
    }
    s.pinned = pinned;
    core.store.update(&s)
}
#[crate::command]
fn set_session_access_mode(
    core: crate::CoreRef<'_>,
    id: String,
    mode: AccessMode,
) -> Result<Session, String> {
    core.store.set_access_mode(&id, mode)
}
#[crate::command]
fn reorder_session(
    core: crate::CoreRef<'_>,
    id: String,
    before_id: Option<String>,
) -> Result<(), String> {
    core.store.reorder(&id, before_id.as_deref())
}
#[crate::command]
fn delete_session(core: crate::CoreRef<'_>, id: String) -> Result<(), String> {
    // Held until the session is gone, so no turn can start between the check and the delete.
    let jobs = core.jobs.lock().map_err(|_| "Jobs lock failed")?;
    if jobs.contains_key(&id) {
        return Err("Stop this conversation before deleting it".into());
    }
    workstate::remove_snapshot(&core, &id)?;
    let deleted = core.store.delete(&id);
    drop(jobs);
    deleted
}
/// All messages, or with `limit` the last `limit` before message `before`: long sessions load
/// newest first in replies far below the IPC frame limit.
#[crate::command]
fn get_messages(
    core: crate::CoreRef<'_>,
    id: String,
    before: Option<String>,
    limit: Option<usize>,
) -> Result<Vec<serde_json::Value>, String> {
    let mut messages = core.store.message_page(&id, before.as_deref(), limit)?;
    wire::project_messages(&mut messages);
    Ok(messages)
}
/// Full text of a tool output or diff that `get_messages` or a live event sent bounded.
#[crate::command]
fn activity_detail(
    core: crate::CoreRef<'_>,
    id: String,
    message: String,
    digest: String,
) -> Result<String, String> {
    wire::detail(&core.store.message_snapshots(&id)?, &message, &digest)
        .ok_or("This output is no longer available; reopen the conversation".into())
}
#[crate::command]
fn list_accounts(core: crate::CoreRef<'_>) -> Result<Vec<Account>, String> {
    core.store.accounts()
}
#[crate::command]
fn add_account(
    core: crate::CoreRef<'_>,
    name: String,
    provider: Provider,
) -> Result<Account, String> {
    if name.trim().is_empty() || name.len() > 80 {
        return Err("Use an account name of 1–80 characters".into());
    }
    if matches!(
        provider,
        Provider::Opencode | Provider::Cursor | Provider::Droid
    ) && core
        .store
        .accounts()?
        .iter()
        .any(|a| a.provider == provider)
    {
        return Err(
            "This adapter uses one existing native profile; it cannot create isolated identities yet."
                .into(),
        );
    }
    let a = core.store.add_account(name.trim().into(), provider)?;
    let dir = config_dir(&core, &a);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    // A file-backed auth store makes CODEX_HOME identity isolation explicit. Lumen never reads it.
    if a.provider == Provider::Gpt {
        std::fs::write(
            dir.join("config.toml"),
            "cli_auth_credentials_store = \"file\"\n",
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(a)
}
#[crate::command]
async fn remove_account(core: crate::CoreRef<'_>, id: String) -> Result<(), String> {
    if !core.jobs.lock().map_err(|_| "Jobs lock failed")?.is_empty() {
        return Err("Stop active conversations before removing accounts".into());
    }
    let a = account(&core, &id)?;
    crate::signin::end_before_removal(&core, &id).await?;
    let dir = config_dir(&core, &a);
    if a.provider.is_api() {
        crate::api::forget_key(&a.id)?;
    }
    if a.provider == Provider::Claude {
        crate::claude_token::forget(&dir)?;
    }
    // Only UUID-owned directories under the application data root can be removed.
    uuid::Uuid::parse_str(&a.id).map_err(|_| "Invalid account ID")?;
    if dir.exists() {
        std::fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
    }
    core.store.remove_account(&id)
}
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct Diagnostics {
    claude: bool,
    gpt: bool,
    antigravity: bool,
    ollama: bool,
    data_dir: String,
}
#[crate::command]
fn diagnostics(core: crate::CoreRef<'_>) -> Diagnostics {
    Diagnostics {
        claude: providers::executable(&Provider::Claude).is_ok(),
        gpt: providers::executable(&Provider::Gpt).is_ok(),
        antigravity: providers::executable(&Provider::Antigravity).is_ok(),
        ollama: providers::executable(&Provider::Ollama).is_ok(),
        data_dir: core.root.to_string_lossy().into(),
    }
}

#[crate::command]
async fn account_status(core: crate::CoreRef<'_>, id: String) -> Result<bool, String> {
    let a = account(&core, &id)?;
    core.logins.forget(&id);
    signed_in(&core, &a).await
}

/// Whether the account's official app reports a usable sign-in (or, for an API, a saved key).
pub(crate) async fn signed_in(core: &Core, a: &Account) -> Result<bool, String> {
    if a.provider.is_api() {
        return crate::api::has_key(&a.id);
    }
    if a.provider == Provider::Ollama {
        return Ok(ollama::list().await.map(|m| !m.is_empty()).unwrap_or(false));
    }
    if a.provider == Provider::Cursor {
        return Ok(!crate::cursor::models().await?.is_empty());
    }
    if a.provider == Provider::Droid {
        return Ok(crate::droid::signed_in());
    }
    // Err means "could not tell", never "signed out": see `login_check`.
    login_check::cli_status(&core.root, a, std::time::Duration::from_secs(15)).await
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CliInfo {
    pub installed: bool,
    pub version: Option<String>,
    /// Lumen can sign in without a terminal.
    pub in_app_sign_in: bool,
    /// Claude Code: when the account's one-year sign-in ends (ms), if Lumen made one.
    pub signed_in_until: Option<i64>,
}

/// The official app behind an account: whether it is installed and which version answers.
#[crate::command]
async fn account_cli(core: crate::CoreRef<'_>, id: String) -> Result<CliInfo, String> {
    let a = account(&core, &id)?;
    let mut info = cli_info(&a).await;
    if a.provider == Provider::Claude {
        info.signed_in_until = crate::claude_token::active_until(&config_dir(&core, &a));
    }
    Ok(info)
}

pub(crate) async fn cli_info(a: &Account) -> CliInfo {
    provider_cli(&a.provider).await
}

async fn provider_cli(provider: &Provider) -> CliInfo {
    let in_app_sign_in = signin::supported(provider);
    if provider.is_api() {
        return CliInfo {
            installed: true,
            version: None,
            in_app_sign_in,
            signed_in_until: None,
        };
    }
    let Ok(mut c) = providers::command(provider) else {
        return CliInfo {
            installed: false,
            version: None,
            in_app_sign_in,
            signed_in_until: None,
        };
    };
    c.arg("--version").kill_on_drop(true);
    let version = tokio::time::timeout(std::time::Duration::from_secs(10), c.output())
        .await
        .ok()
        .and_then(Result::ok)
        .filter(|o| o.status.success())
        .and_then(|o| version_number(&String::from_utf8_lossy(&o.stdout)));
    CliInfo {
        installed: true,
        version,
        in_app_sign_in,
        signed_in_until: None,
    }
}
/// The version number in a CLI's `--version` line ("codex-cli 0.167.0", "opencode v2.3.0").
pub(crate) fn version_number(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|w| w.trim_start_matches('v'))
        .find(|w| {
            w.split('.').count() >= 2
                && w.split('.')
                    .next()
                    .is_some_and(|major| major.parse::<u32>().is_ok())
        })
        .map(|w| w.chars().take(40).collect())
}

#[crate::command]
fn login_account(core: crate::CoreRef<'_>, id: String) -> Result<PathBuf, String> {
    let a = account(&core, &id)?;
    if a.provider == Provider::Ollama {
        return Err("Ollama runs locally and has no sign-in. Install it from ollama.com.".into());
    }
    core.catalogs
        .lock()
        .map_err(|_| "Catalog lock failed")?
        .remove(&id);
    core.logins.forget(&id);
    if a.provider.is_api() {
        return Err("Use API settings to save a key in the OS keychain".into());
    }
    let exe = providers::executable(&a.provider)?;
    let dir = config_dir(&core, &a);
    #[cfg(windows)]
    {
        fn quote(s: &str) -> String {
            format!("'{}'", s.replace('\'', "''"))
        }
        let action = match a.provider {
            Provider::Claude => "auth login",
            Provider::Gpt => "login",
            Provider::Antigravity | Provider::Ollama => "",
            Provider::Opencode => "auth login",
            Provider::Cursor => "login",
            Provider::Droid => "",
            Provider::Openaiapi | Provider::Anthropicapi | Provider::Googleapi => {
                return Err("Use API settings to save a key in the OS keychain".into())
            }
        };
        let user_profile = if a.provider == Provider::Antigravity {
            format!("$env:USERPROFILE = {}\n", quote(&dir.to_string_lossy()))
        } else {
            String::new()
        };
        let script = format!(
            "$env:{} = {}\n{}{}\n& {} {}\nWrite-Host 'Return to Lumen and check connection.'\n",
            if matches!(
                a.provider,
                Provider::Opencode | Provider::Cursor | Provider::Droid
            ) {
                "LUMEN_NATIVE_PROFILE"
            } else {
                a.provider.env()
            },
            quote(&dir.to_string_lossy()),
            user_profile,
            providers::SIGN_IN_SECRETS
                .iter()
                .map(|k| format!("Remove-Item Env:{k} -ErrorAction SilentlyContinue"))
                .collect::<Vec<_>>()
                .join("\n"),
            quote(&exe.to_string_lossy()),
            action
        );
        let path = dir.join("login.ps1");
        std::fs::write(&path, script).map_err(|e| e.to_string())?;
        Ok(path)
    }
    #[cfg(not(windows))]
    {
        fn quote(s: &str) -> String {
            format!("'{}'", s.replace('\'', "'\\''"))
        }
        let action = match a.provider {
            Provider::Claude => "auth login",
            Provider::Gpt => "login",
            Provider::Opencode => "auth login",
            Provider::Cursor => "login",
            Provider::Droid => "",
            Provider::Openaiapi | Provider::Anthropicapi | Provider::Googleapi => {
                return Err("Use API settings to save a key in the OS keychain".into())
            }
            _ => "",
        };
        let home = if a.provider == Provider::Antigravity {
            format!("export HOME={}\n", quote(&dir.to_string_lossy()))
        } else {
            String::new()
        };
        let script = format!(
            "#!/bin/sh\nexport {}={}\n{home}unset ANTHROPIC_API_KEY ANTHROPIC_AUTH_TOKEN CLAUDE_CODE_OAUTH_TOKEN OPENAI_API_KEY CODEX_API_KEY CODEX_ACCESS_TOKEN GOOGLE_API_KEY GEMINI_API_KEY CURSOR_API_KEY FACTORY_API_KEY\n{} {action}\necho 'Return to Lumen and check connection.'\n",
            if matches!(a.provider, Provider::Opencode | Provider::Cursor | Provider::Droid) { "LUMEN_NATIVE_PROFILE" } else { a.provider.env() },
            quote(&dir.to_string_lossy()),
            quote(&exe.to_string_lossy()),
        );
        let path = dir.join("login.command");
        std::fs::write(&path, script).map_err(|e| e.to_string())?;
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        Ok(path)
    }
}

#[crate::command]
fn cancel_run(
    app: crate::host::EventHub,
    core: crate::CoreRef<'_>,
    id: String,
) -> Result<(), String> {
    // Held until the end so a turn cannot register between the check and the status write.
    let jobs = core.jobs.lock().map_err(|_| "Jobs lock failed")?;
    if let Some(tx) = jobs.get(&id) {
        let _ = tx.send(true);
        return Ok(());
    }
    // No job owns this conversation, yet it still reads as active (a lost final status write or a
    // task that ended abnormally): Stop must still end it rather than do nothing.
    let session = core.store.session(&id)?;
    if matches!(session.status.as_str(), "running" | "waiting" | "queued") {
        core.store.status(&id, "interrupted")?;
        event(&app, &id, "", "done", "interrupted");
    }
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectContext {
    notes: String,
    files: Vec<context::FileEntry>,
    verify: Option<String>,
    git: bool,
}
#[crate::command]
async fn project_context(folder: String) -> Result<ProjectContext, String> {
    let dir = dunce::canonicalize(&folder).map_err(|_| "Choose an existing folder")?;
    let git = gitops::toplevel(&dir).await.is_some();
    tokio::task::spawn_blocking(move || ProjectContext {
        notes: context::read_context(&dir),
        files: context::list_files(&dir, 5000),
        verify: context::verify_command(&dir),
        git,
    })
    .await
    .map_err(|e| e.to_string())
}
#[crate::command]
fn save_project_context(
    folder: String,
    notes: String,
    scope: Option<String>,
) -> Result<(), String> {
    let dir = memory::directory(&folder, scope.as_deref().unwrap_or_default())?;
    context::write_context(&dir, &notes)
}
#[crate::command]
fn load_project_notes(folder: String, scope: String) -> Result<String, String> {
    memory::load(&memory::directory(&folder, &scope)?)
}
#[crate::command]
fn get_settings(core: crate::CoreRef<'_>) -> Result<settings::AppSettings, String> {
    Ok(core
        .settings
        .lock()
        .map_err(|_| "Settings lock failed")?
        .clone())
}
#[crate::command]
fn acknowledge_tray_hint(core: crate::CoreRef<'_>) -> Result<(), String> {
    let mut prefs = core.settings.lock().map_err(|_| "Settings lock failed")?;
    prefs.tray_hint_shown = true;
    prefs.save(&core.root)
}
#[crate::command]
async fn save_settings(
    core: crate::CoreRef<'_>,
    mut value: settings::AppSettings,
) -> Result<settings::AppSettings, String> {
    value.validate()?;
    value.tray_hint_shown |= core
        .settings
        .lock()
        .map(|s| s.tray_hint_shown)
        .unwrap_or(false);
    host::autostart(&core.root, value.open_at_login)?;
    value.save(&core.root)?;
    *core.settings.lock().map_err(|_| "Settings lock failed")? = value.clone();
    Ok(value)
}

#[crate::command]
async fn reset_settings(core: crate::CoreRef<'_>) -> Result<settings::AppSettings, String> {
    let value = settings::AppSettings::default();
    host::autostart(&core.root, false)?;
    value.save(&core.root)?;
    *core.settings.lock().map_err(|_| "Settings lock failed")? = value.clone();
    Ok(value)
}
#[crate::command]
fn provider_health(core: crate::CoreRef<'_>) -> Result<Vec<limits::Health>, String> {
    let usage = read_usage(&core)?;
    Ok(core
        .store
        .accounts()?
        .iter()
        .map(|a| {
            let pressure = usage
                .iter()
                .find(|u| u.account_id == a.id)
                .and_then(|u| router::usage_pressure(u, now()));
            core.limits.health(&a.id, pressure, now())
        })
        .collect())
}
#[crate::command]
fn mcp_health(core: crate::CoreRef<'_>) -> Result<serde_json::Value, String> {
    integrations::health(&core.root)
}
#[crate::command]
fn mcp_toggle(core: crate::CoreRef<'_>, name: String, on: bool) -> Result<(), String> {
    integrations::toggle(&core.root, &name, on)
}
#[crate::command]
fn mcp_add(core: crate::CoreRef<'_>, name: String, target: String) -> Result<(), String> {
    integrations::add_server(&core.root, name.trim(), &target)
}
#[crate::command]
fn mcp_remove(core: crate::CoreRef<'_>, name: String) -> Result<(), String> {
    integrations::remove_server(&core.root, &name)
}

/// GUI apps on macOS/Linux don't inherit the login shell PATH (node, claude, codex).
#[cfg(unix)]
fn fix_path() {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    // Shorter than the app's own wait before it starts the service again (`SPAWN_GRACE`).
    match login_path(&shell, std::time::Duration::from_secs(8)) {
        Some(path) => std::env::set_var("PATH", path),
        None => {
            eprintln!("Lumen: the login shell did not report its PATH; using the inherited one")
        }
    }
}

/// The profile is the user's: it may hang, or leave a background process that keeps the output
/// open. So the answer ends at its own marker, not at end of file, and the wait is bounded.
#[cfg(unix)]
fn login_path(shell: &str, limit: std::time::Duration) -> Option<String> {
    use std::io::Read;
    const START: &str = "__LUMEN_PATH__";
    const END: &str = "__LUMEN_PATH_END__";
    let mut child = std::process::Command::new(shell)
        .args(["-ilc", &format!("printf '{START}%s{END}' \"$PATH\"")])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let output = child.stdout.take();
    let (send, receive) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Some(mut output) = output else { return };
        let (mut seen, mut chunk) = (Vec::new(), [0; 4096]);
        while let Ok(n @ 1..) = output.read(&mut chunk) {
            seen.extend_from_slice(&chunk[..n]);
            let text = String::from_utf8_lossy(&seen);
            if let Some((_, rest)) = text.rsplit_once(START) {
                if let Some((path, _)) = rest.split_once(END) {
                    let _ = send.send(path.trim().to_string());
                    return;
                }
            }
        }
    });
    let path = receive.recv_timeout(limit).ok();
    if path.is_none() {
        let _ = child.kill();
    }
    std::thread::spawn(move || child.wait());
    path.filter(|p| !p.is_empty())
}

#[cfg(all(test, unix))]
mod login_path_tests {
    use super::login_path;
    use crate::test_support::Fixture;
    use std::{
        os::unix::fs::PermissionsExt,
        time::{Duration, Instant},
    };

    fn shell(fixture: &Fixture, body: &str) -> String {
        let path = fixture.root.join("shell");
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn a_background_process_in_the_profile_does_not_block_startup() {
        let f = Fixture::new();
        let shell = shell(
            &f,
            "sleep 20 &\necho profile noise\nPATH=/from/profile:$PATH\nexec /bin/sh -c \"$2\"",
        );
        let started = Instant::now();
        let path = login_path(&shell, Duration::from_secs(15)).unwrap();
        assert!(path.starts_with("/from/profile:"), "{path}");
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_profile_that_hangs_or_fails_keeps_the_inherited_path() {
        let f = Fixture::new();
        let hung = shell(&f, "exec sleep 20");
        let started = Instant::now();
        assert_eq!(login_path(&hung, Duration::from_millis(300)), None);
        assert!(started.elapsed() < Duration::from_secs(10));
        let failed = shell(&f, "exit 1");
        assert_eq!(login_path(&failed, Duration::from_secs(10)), None);
    }
}

/// Forwards Gatekeeper changes to the window. A lagged listener asks the UI to reload its snapshot.
fn relay_approvals(app: crate::host::EventHub, keeper: lumen_gatekeeper::Gatekeeper) {
    let mut rx = keeper.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) => {
                    let _ = app.emit("lumen:gatekeeper", event);
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    let _ = app.emit("lumen:gatekeeper", serde_json::json!({"resync": true}));
                }
                Err(_) => break,
            }
        }
    });
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ApprovalSnapshot {
    requests: Vec<lumen_gatekeeper::ApprovalRequest>,
    sessions: Vec<lumen_gatekeeper::SessionView>,
}

/// Approvals and live provider sessions belonging to one chat.
#[crate::command]
fn gatekeeper_snapshot(core: crate::CoreRef<'_>, chat: String) -> Result<ApprovalSnapshot, String> {
    let keeper = core
        .approvals
        .as_ref()
        .ok_or("unavailable: The approval journal could not be opened.")?;
    Ok(ApprovalSnapshot {
        requests: keeper
            .snapshot()?
            .into_iter()
            .filter(|r| r.scope.session_id == chat)
            .collect(),
        sessions: keeper
            .sessions()?
            .into_iter()
            .filter(|s| s.scope.session_id == chat)
            .collect(),
    })
}

/// The renderer sends only the request ID, scope and action. The broker keeps the immutable request.
#[crate::command]
fn gatekeeper_decide(
    core: crate::CoreRef<'_>,
    decision: lumen_gatekeeper::Decision,
) -> Result<(), String> {
    let keeper = core
        .approvals
        .as_ref()
        .ok_or("unavailable: The approval journal could not be opened.")?;
    core.store.session(&decision.scope.session_id)?;
    keeper.decide(decision)
}

/// Entry for `lumen --lumen-graph-mcp <data> <root>`: the code graph as a stdio MCP server.
pub async fn serve_browser() -> Result<(), String> {
    browser::proxy_stdio().await
}

pub async fn serve_code() -> Result<(), String> {
    browser::proxy_code_stdio().await
}
pub fn serve_graph(data: std::path::PathBuf, root: std::path::PathBuf) -> std::io::Result<()> {
    graph_mcp::serve(data, root)
}

const EFFORT_LEVELS: &[&str] = &[
    "none",
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
    "max",
    "ultra",
    "ultrahigh",
];

fn resolve_effort(model: &ModelInfo, requested: &str) -> String {
    if requested.is_empty() {
        return model.default_effort.clone();
    }
    if model.efforts.iter().any(|effort| effort == requested) {
        return requested.into();
    }
    let levels = EFFORT_LEVELS;
    let target = levels.iter().position(|e| *e == requested).unwrap_or(3) as i32;
    model
        .efforts
        .iter()
        .filter_map(|e| {
            levels
                .iter()
                .position(|l| *l == e)
                .map(|i| (e, (i as i32 - target).abs()))
        })
        .min_by_key(|(_, distance)| *distance)
        .map(|(e, _)| e.clone())
        .unwrap_or(model.default_effort.clone())
}
fn read_usage(core: &Core) -> Result<Vec<AccountUsage>, String> {
    let _lock = core.usage_lock.lock().map_err(|_| "Usage lock failed")?;
    read_usage_file(core)
}
fn read_usage_file(core: &Core) -> Result<Vec<AccountUsage>, String> {
    let path = core.root.join("usage.json");
    if !path.exists() {
        return Ok(vec![]);
    }
    // Usage is an observation that the next refresh rewrites: an unreadable file must not
    // block every Auto send, nor the write that would repair it.
    match serde_json::from_slice(&std::fs::read(path).map_err(|e| e.to_string())?) {
        Ok(usage) => Ok(usage),
        Err(e) => {
            eprintln!("Lumen: usage.json is unreadable, starting again from empty: {e}");
            Ok(vec![])
        }
    }
}

/// An antivirus or indexer can hold the target open for a moment on Windows: the replace is
/// retried for about a second before the error is returned.
fn rename_retrying(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    let mut attempt = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e)
                if attempt < 20
                    && (e.kind() == std::io::ErrorKind::PermissionDenied
                        || e.raw_os_error() == Some(32)) =>
            {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
            result => return result,
        }
    }
}
/// Replaces a file in one step: a crash during the write leaves the previous copy, never a
/// truncated file, and a reader never sees half of it.
pub(crate) fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.partial", crate::models::id()));
    let partial = path.with_file_name(name);
    let written = std::fs::File::create(&partial)
        .and_then(|mut f| f.write_all(bytes).and_then(|()| f.sync_all()))
        .and_then(|()| rename_retrying(&partial, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    written
}
#[crate::command]
fn get_usage(core: crate::CoreRef<'_>) -> Result<Vec<AccountUsage>, String> {
    read_usage(&core)
}
fn write_usage(core: &Core, mut usage: AccountUsage) -> Result<AccountUsage, String> {
    let _lock = core.usage_lock.lock().map_err(|_| "Usage lock failed")?;
    let mut data = read_usage_file(core)?;
    if usage.source == "claude-cli" {
        if let Some(previous) = data
            .iter()
            .find(|u| u.account_id == usage.account_id && u.source == usage.source)
        {
            usage::merge_claude_windows(&mut usage, previous);
        }
    }
    data.retain(|u| u.account_id != usage.account_id);
    data.push(usage.clone());
    write_atomic(
        &core.root.join("usage.json"),
        &serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    if let Err(error) = usage_history::quota(core, &usage) {
        eprintln!("Could not record local quota history: {error}");
    }
    Ok(usage)
}
#[crate::command]
async fn refresh_usage(core: crate::CoreRef<'_>, id: String) -> Result<AccountUsage, String> {
    let a = account(&core, &id)?;
    let snapshot = usage::read(&a, &config_dir(&core, &a)).await?;
    write_usage(&core, snapshot)
}
fn record_claude_usage(core: &Core, app: &crate::host::EventHub, account_id: &str, raw: &str) {
    if let Ok(value) = serde_json::from_str(raw) {
        if let Some(snapshot) = usage::claude_event(account_id, &value) {
            if let Ok(snapshot) = write_usage(core, snapshot) {
                let _ = app.emit("lumen:usage", snapshot);
            }
        }
    }
}
#[crate::command]
fn integration_status(core: crate::CoreRef<'_>) -> Result<serde_json::Value, String> {
    let mut state = integrations::status(&core.root)?;
    let mut catalog = capability_catalog::discover(&core.root, None);
    for account in core.store.accounts()? {
        for entry in &mut catalog.entries {
            entry.source = entry
                .source
                .replace(&format!("Lumen account {}", account.id), &account.name);
        }
    }
    state["discovered"] = serde_json::to_value(catalog.entries)
        .map_err(|_| "Could not read integration inventory")?;
    state["warnings"] = serde_json::json!(catalog.warnings);
    Ok(state)
}
#[crate::command]
fn toggle_discovered_integration(
    core: crate::CoreRef<'_>,
    id: String,
    on: bool,
) -> Result<(), String> {
    capability_catalog::toggle(&core.root, &id, on)
}
#[crate::command]
async fn ollama_status(core: crate::CoreRef<'_>) -> Result<ollama::OllamaStatus, String> {
    let pinned = core
        .settings
        .lock()
        .map(|s| s.ollama_model.clone())
        .unwrap_or_default();
    Ok(ollama::status(&pinned).await)
}
#[crate::command]
fn save_recipe(core: crate::CoreRef<'_>, id: String, message: String) -> Result<String, String> {
    let history = core.store.messages(&id)?;
    let at = history
        .iter()
        .position(|m| m.id == message && m.role == "assistant")
        .ok_or("Reply not found")?;
    let request = history[..at]
        .iter()
        .rev()
        .find(|m| m.role == "user")
        .ok_or("This reply has no request to save")?;
    let name = integrations::save_recipe(&core.root, &request.text, &history[at].text)?;
    let mut reply = history[at].clone();
    reply.activity.push(crate::models::Activity {
        kind: "recipe-saved".into(),
        text: name.clone(),
    });
    core.store.save_message(&id, &reply)?;
    Ok(name)
}
#[crate::command]
fn remember_global(
    core: crate::CoreRef<'_>,
    id: String,
    message: String,
    fact: String,
) -> Result<(), String> {
    let mut reply = core
        .store
        .messages(&id)?
        .into_iter()
        .find(|m| m.id == message)
        .ok_or("Reply not found")?;
    let proposed = reply
        .activity
        .iter()
        .any(|a| a.kind == "memory-proposed" && a.text.lines().any(|l| l == fact));
    if !proposed {
        return Err("Only a fact an assistant proposed can be saved".into());
    }
    let title = core.store.session(&id)?.title;
    integrations::remember_global(&core.root, &fact, crate::models::now() / 1000, &title)?;
    reply.activity.push(crate::models::Activity {
        kind: "memory-global".into(),
        text: fact,
    });
    core.store.save_message(&id, &reply)
}
/// Saves to LUMEN.md a project fact that was held because its reply read untrusted content.
#[crate::command]
fn remember_project(
    core: crate::CoreRef<'_>,
    id: String,
    message: String,
    fact: String,
) -> Result<(), String> {
    let mut reply = core
        .store
        .messages(&id)?
        .into_iter()
        .find(|m| m.id == message)
        .ok_or("Reply not found")?;
    let held = reply
        .activity
        .iter()
        .any(|a| a.kind == "memory-held" && a.text.lines().any(|l| l == fact));
    if !held {
        return Err("Only a fact an assistant proposed can be saved".into());
    }
    let s = core.store.session(&id)?;
    let workspace = std::path::Path::new(&s.workspace);
    memory::load(workspace)?;
    context::save_memory(
        workspace,
        vec![fact.clone()],
        crate::models::now() / 1000,
        &s.title,
    );
    // Also true for a fact that was already there; false when the write failed or was refused.
    if !memory::load(workspace)?.contains(&fact) {
        return Err("The fact could not be saved to LUMEN.md".into());
    }
    reply.activity.push(crate::models::Activity {
        kind: "memory-saved".into(),
        text: fact,
    });
    core.store.save_message(&id, &reply)
}
/// The conversation's audit log: classified actions and Lumen's decisions, rollbacks included.
#[crate::command]
fn audit_log(core: crate::CoreRef<'_>, id: String) -> Result<Vec<autonomy::Entry>, String> {
    let mut log = autonomy::audit(&core.store.messages(&id)?);
    log.extend(autonomy::logged(&core.root, &id));
    Ok(log)
}
#[crate::command]
fn install_skill(core: crate::CoreRef<'_>, path: String) -> Result<(), String> {
    integrations::install_skill(&core.root, &PathBuf::from(path))
}
#[crate::command]
fn plugins_list(core: crate::CoreRef<'_>) -> Vec<serde_json::Value> {
    plugins::list(&core.root)
}
#[crate::command]
async fn plugin_inspect(
    core: crate::CoreRef<'_>,
    source: String,
) -> Result<serde_json::Value, String> {
    plugins::inspect(&core.root, &source).await
}
#[crate::command]
fn plugin_install(core: crate::CoreRef<'_>, token: String) -> Result<serde_json::Value, String> {
    plugins::install(&core.root, &token)
}
#[crate::command]
fn plugin_set_enabled(core: crate::CoreRef<'_>, id: String, on: bool) -> Result<(), String> {
    plugins::set_enabled(&core.root, &id, on)
}
#[crate::command]
fn plugin_remove(core: crate::CoreRef<'_>, id: String) -> Result<(), String> {
    plugins::remove(&core.root, &id)
}
#[crate::command]
async fn plugin_reload(core: crate::CoreRef<'_>, id: String) -> Result<serde_json::Value, String> {
    plugins::reload(&core.root, &id).await
}
#[crate::command]
fn plugin_contributions(core: crate::CoreRef<'_>) -> serde_json::Value {
    plugins::contributions(&core.root)
}
#[crate::command]
fn plugin_panel(core: crate::CoreRef<'_>, id: String, panel: String) -> Result<String, String> {
    plugins::panel_html(&core.root, &id, &panel)
}
#[crate::command]
async fn plugin_panel_fetch(
    core: crate::CoreRef<'_>,
    id: String,
    url: String,
) -> Result<serde_json::Value, String> {
    plugins::panel_fetch(&core.root, &id, &url).await
}
#[crate::command]
fn plugin_set_secret(
    core: crate::CoreRef<'_>,
    id: String,
    name: String,
    value: String,
) -> Result<(), String> {
    plugins::set_secret(&core.root, &id, &name, &value)
}
#[crate::command]
fn save_mcp(core: crate::CoreRef<'_>, json: String) -> Result<(), String> {
    integrations::save_mcp(&core.root, &json)
}

/// Refresh native quota before Auto compares accounts: Codex every time it can matter, and
/// OpenCode Go when the primary accounts are out of quota or Budget may trade with it.
async fn refresh_routing_usage(
    core: &Core,
    accounts: &[Account],
    usage: &mut Vec<AccountUsage>,
    opencode: bool,
) -> Result<(), String> {
    let providers: &[Provider] = if opencode {
        &[Provider::Gpt, Provider::Opencode]
    } else {
        &[Provider::Gpt]
    };
    for account in accounts.iter().filter(|a| providers.contains(&a.provider)) {
        if usage
            .iter()
            .find(|u| u.account_id == account.id)
            .and_then(|u| router::usage_pressure(u, now()))
            .is_some()
        {
            continue;
        }
        if let Ok(snapshot) = usage::read(account, &config_dir(core, account)).await {
            write_usage(core, snapshot.clone())?;
            usage.retain(|u| u.account_id != account.id);
            usage.push(snapshot);
        }
    }
    Ok(())
}

pub async fn dispatch(
    app: host::EventHub,
    core: &Arc<Core>,
    command: &str,
    args: serde_json::Value,
) -> Result<serde_json::Value, String> {
    match command {
        "acknowledge_tray_hint" => __ipc_acknowledge_tray_hint(app, core, args).await,
        "file_change_diff" => review::__ipc_file_change_diff(app, core, args).await,
        "count_tokens" => context::__ipc_count_tokens(app, core, args).await,
        "pending_questions" => interactions::__ipc_pending_questions(app, core, args).await,
        "answer_question" => interactions::__ipc_answer_question(app, core, args).await,
        "open_connector_url" => interactions::__ipc_open_connector_url(app, core, args).await,
        "intelligence_status" => intelligence::__ipc_intelligence_status(app, core, args).await,
        "intelligence_refresh" => intelligence::__ipc_intelligence_refresh(app, core, args).await,
        "intelligence_reset" => intelligence::__ipc_intelligence_reset(app, core, args).await,
        "intelligence_rollback" => intelligence::__ipc_intelligence_rollback(app, core, args).await,
        "auto_choices_count" => personal::__ipc_auto_choices_count(app, core, args).await,
        "reset_auto_choices" => personal::__ipc_reset_auto_choices(app, core, args).await,
        "account_cli" => __ipc_account_cli(app, core, args).await,
        "usage_history" => usage_history::__ipc_usage_history(app, core, args).await,
        "search_chats" => chat_search::__ipc_search_chats(app, core, args).await,
        "export_markdown" => markdown_export::__ipc_export_markdown(app, core, args).await,
        "export_session" => export::__ipc_export_session(app, core, args).await,
        "onboarding_state" => onboarding::__ipc_onboarding_state(app, core, args).await,
        "onboarding_agents" => onboarding::__ipc_onboarding_agents(app, core, args).await,
        "repair" => repair::__ipc_repair(app, core, args).await,
        "backup_database" => repair::__ipc_backup_database(app, core, args).await,
        "repair_remove_task" => repair::__ipc_repair_remove_task(app, core, args).await,
        "license_status" => license::__ipc_license_status(app, core, args).await,
        "license_purchase_url" => license::__ipc_license_purchase_url(app, core, args).await,
        "license_activate" => license::__ipc_license_activate(app, core, args).await,
        "license_deactivate" => license::__ipc_license_deactivate(app, core, args).await,
        "license_refresh" => license::__ipc_license_refresh(app, core, args).await,
        "login_start" => signin::__ipc_login_start(app, core, args).await,
        "login_state" => signin::__ipc_login_state(app, core, args).await,
        "login_code" => signin::__ipc_login_code(app, core, args).await,
        "login_cancel" => signin::__ipc_login_cancel(app, core, args).await,
        "open_login_url" => signin::__ipc_open_login_url(app, core, args).await,
        "toggle_discovered_integration" => {
            __ipc_toggle_discovered_integration(app, core, args).await
        }
        "list_sessions" => __ipc_list_sessions(app, core, args).await,
        "get_session" => __ipc_get_session(app, core, args).await,
        "create_session" => __ipc_create_session(app, core, args).await,
        "update_session" => __ipc_update_session(app, core, args).await,
        "set_session_access_mode" => __ipc_set_session_access_mode(app, core, args).await,
        "reorder_session" => __ipc_reorder_session(app, core, args).await,
        "delete_session" => __ipc_delete_session(app, core, args).await,
        "get_messages" => __ipc_get_messages(app, core, args).await,
        "activity_detail" => __ipc_activity_detail(app, core, args).await,
        "list_accounts" => __ipc_list_accounts(app, core, args).await,
        "adapter_capabilities" => {
            adapter_contract::__ipc_adapter_capabilities(app, core, args).await
        }
        "get_api_settings" => api::__ipc_get_api_settings(app, core, args).await,
        "save_api_settings" => api::__ipc_save_api_settings(app, core, args).await,
        "save_api_key" => api::__ipc_save_api_key(app, core, args).await,
        "create_routine" => routines::__ipc_create_routine(app, core, args).await,
        "list_routines" => routines::__ipc_list_routines(app, core, args).await,
        "delete_routine" => routines::__ipc_delete_routine(app, core, args).await,
        "resume_at_reset" => quota_resume::__ipc_resume_at_reset(app, core, args).await,
        "continue_elsewhere" => quota_resume::__ipc_continue_elsewhere(app, core, args).await,
        "add_account" => __ipc_add_account(app, core, args).await,
        "remove_account" => __ipc_remove_account(app, core, args).await,
        "diagnostics" => __ipc_diagnostics(app, core, args).await,
        "account_status" => __ipc_account_status(app, core, args).await,
        "login_account" => __ipc_login_account(app, core, args).await,
        "send_message" => turns::__ipc_send_message(app, core, args).await,
        "queue_message" => message_queue::__ipc_queue_message(app, core, args).await,
        "queued_messages" => message_queue::__ipc_queued_messages(app, core, args).await,
        "take_queued_message" => message_queue::__ipc_take_queued_message(app, core, args).await,
        "rewind_preview" => turns::__ipc_rewind_preview(app, core, args).await,
        "rewind" => turns::__ipc_rewind(app, core, args).await,
        "compact_session" => turns::__ipc_compact_session(app, core, args).await,
        "prompt_estimate" => turns::__ipc_prompt_estimate(app, core, args).await,
        "session_work_state" => workstate::__ipc_session_work_state(app, core, args).await,
        "gatekeeper_snapshot" => __ipc_gatekeeper_snapshot(app, core, args).await,
        "gatekeeper_decide" => __ipc_gatekeeper_decide(app, core, args).await,
        "cancel_run" => __ipc_cancel_run(app, core, args).await,
        "project_context" => __ipc_project_context(app, core, args).await,
        "load_project_notes" => __ipc_load_project_notes(app, core, args).await,
        "project_tools" => projecttools::__ipc_project_tools(app, core, args).await,
        "project_checks" => projecttools::__ipc_project_checks(app, core, args).await,
        "change_layers" => layers::__ipc_change_layers(app, core, args).await,
        "repo_map_search" => repomap::__ipc_repo_map_search(app, core, args).await,
        "repo_map_references" => repomap::__ipc_repo_map_references(app, core, args).await,
        "capture_targets" => screens::__ipc_capture_targets(app, core, args).await,
        "capture_screenshot" => screens::__ipc_capture_screenshot(app, core, args).await,
        "save_pasted_image" => screens::__ipc_save_pasted_image(app, core, args).await,
        "save_attachment" => screens::__ipc_save_attachment(app, core, args).await,
        "import_issue" => issues::__ipc_import_issue(app, core, args).await,
        "attachment_image_data" => screens::__ipc_attachment_image_data(app, core, args).await,
        "response_image_data" => media::__ipc_response_image_data(app, core, args).await,
        "open_response_link" => media::__ipc_open_response_link(app, core, args).await,
        "list_screenshots" => screens::__ipc_list_screenshots(app, core, args).await,
        "run_project_check" => projecttools::__ipc_run_project_check(app, core, args).await,
        "open_source_location" => projecttools::__ipc_open_source_location(app, core, args).await,
        "save_project_context" => __ipc_save_project_context(app, core, args).await,
        "get_settings" => __ipc_get_settings(app, core, args).await,
        "save_settings" => __ipc_save_settings(app, core, args).await,
        "reset_settings" => __ipc_reset_settings(app, core, args).await,
        "ollama_status" => __ipc_ollama_status(app, core, args).await,
        "orchestra_answer" => orchestra::__ipc_orchestra_answer(app, core, args).await,
        "orchestra_approve" => orchestra::__ipc_orchestra_approve(app, core, args).await,
        "orchestra_cancel" => orchestra::__ipc_orchestra_cancel(app, core, args).await,
        "orchestra_lanes" => orchestra::__ipc_orchestra_lanes(app, core, args).await,
        "orchestra_raise" => orchestra::__ipc_orchestra_raise(app, core, args).await,
        "orchestra_resume" => orchestra::__ipc_orchestra_resume(app, core, args).await,
        "orchestra_init_git" => orchestra::__ipc_orchestra_init_git(app, core, args).await,
        "provider_health" => __ipc_provider_health(app, core, args).await,
        "mcp_health" => __ipc_mcp_health(app, core, args).await,
        "mcp_toggle" => __ipc_mcp_toggle(app, core, args).await,
        "mcp_add" => __ipc_mcp_add(app, core, args).await,
        "mcp_remove" => __ipc_mcp_remove(app, core, args).await,
        "list_models" => __ipc_list_models(app, core, args).await,
        "get_claude_models" => __ipc_get_claude_models(app, core, args).await,
        "set_claude_models" => __ipc_set_claude_models(app, core, args).await,
        "rename_account" => __ipc_rename_account(app, core, args).await,
        "list_workspaces" => __ipc_list_workspaces(app, core, args).await,
        "add_workspace" => __ipc_add_workspace(app, core, args).await,
        "rename_workspace" => __ipc_rename_workspace(app, core, args).await,
        "delete_workspace" => __ipc_delete_workspace(app, core, args).await,
        "set_session_workspace" => __ipc_set_session_workspace(app, core, args).await,
        "task_worktree_status" => task_worktree::__ipc_task_worktree_status(app, core, args).await,
        "publish_task" => task_worktree::__ipc_publish_task(app, core, args).await,
        "discard_task" => task_worktree::__ipc_discard_task(app, core, args).await,
        "stop_watching_task" => task_worktree::__ipc_stop_watching_task(app, core, args).await,
        "merge_task_pr" => task_worktree::__ipc_merge_task_pr(app, core, args).await,
        "get_usage" => __ipc_get_usage(app, core, args).await,
        "refresh_usage" => __ipc_refresh_usage(app, core, args).await,
        "integration_status" => __ipc_integration_status(app, core, args).await,
        "save_recipe" => __ipc_save_recipe(app, core, args).await,
        "remember_global" => __ipc_remember_global(app, core, args).await,
        "remember_project" => __ipc_remember_project(app, core, args).await,
        "audit_log" => __ipc_audit_log(app, core, args).await,
        "install_skill" => __ipc_install_skill(app, core, args).await,
        "plugins_list" => __ipc_plugins_list(app, core, args).await,
        "plugin_inspect" => __ipc_plugin_inspect(app, core, args).await,
        "plugin_install" => __ipc_plugin_install(app, core, args).await,
        "plugin_set_enabled" => __ipc_plugin_set_enabled(app, core, args).await,
        "plugin_remove" => __ipc_plugin_remove(app, core, args).await,
        "plugin_reload" => __ipc_plugin_reload(app, core, args).await,
        "plugin_contributions" => __ipc_plugin_contributions(app, core, args).await,
        "plugin_panel" => __ipc_plugin_panel(app, core, args).await,
        "plugin_panel_fetch" => __ipc_plugin_panel_fetch(app, core, args).await,
        "plugin_set_secret" => __ipc_plugin_set_secret(app, core, args).await,
        "save_mcp" => __ipc_save_mcp(app, core, args).await,
        _ => Err("Unknown core command".into()),
    }
}

/// Opens the existing data directory exactly once, in the service process.
pub fn open(root: PathBuf, resources: PathBuf, app: host::EventHub) -> Result<Arc<Core>, String> {
    #[cfg(unix)]
    fix_path();
    std::fs::create_dir_all(root.join("accounts")).map_err(|e| e.to_string())?;
    let db = store::Store::open(&root.join("lumen.db"))?;
    let prefs = settings::AppSettings::load(&root);
    let journal = lumen_gatekeeper::Gatekeeper::open(
        root.join("gatekeeper.sqlite"),
        std::time::Duration::from_secs(300),
    )
    .ok();
    let core = Arc::new(Core::new(db, root, prefs, journal));
    app.attach(core.store.clone());
    host::resources(resources.clone());
    browser::resources(resources);
    // A login item blocked by policy or antivirus must not keep the service from starting.
    let open_at_login = core
        .settings
        .lock()
        .map_err(|_| "Settings lock failed")?
        .open_at_login;
    if let Err(error) = host::autostart(&core.root, open_at_login) {
        eprintln!("Lumen: {error}");
    }
    if let Some(keeper) = core.approvals.clone() {
        relay_approvals(app.clone(), keeper);
    }
    orchestra::recover(&core);
    intelligence::start(&core);
    routines::start(app.clone(), &core);
    pr_watch::start(app.clone(), &core);
    license::start(app.clone(), &core);
    quota_resume::restore(app, &core);
    Ok(core)
}
pub fn begin_shutdown(core: &Core) {
    core.stopping
        .store(true, std::sync::atomic::Ordering::SeqCst);
    core.cancel_all();
}
pub async fn shutdown(core: &Core) -> Result<(), String> {
    core.stopping
        .store(true, std::sync::atomic::Ordering::SeqCst);
    core.cancel_all();
    for _ in 0..300 {
        if core.jobs_idle() {
            browser::shutdown();
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    core.stopping
        .store(false, std::sync::atomic::Ordering::SeqCst);
    Err("Some work has not stopped yet".into())
}
pub fn idle(core: &Core) -> bool {
    core.jobs_idle()
}
/// For an update: refuses new work only if none runs, under the lock every new job takes, so
/// no job can start between the check and the refusal. Nothing running is ever cancelled.
pub fn stop_if_idle(core: &Core) -> bool {
    let Ok(jobs) = core.jobs.lock() else {
        return false;
    };
    if !jobs.is_empty() {
        return false;
    }
    core.stopping
        .store(true, std::sync::atomic::Ordering::SeqCst);
    true
}

#[cfg(test)]
mod update_stop_tests {
    use super::*;
    use crate::test_support::Fixture;

    #[test]
    fn update_stop_refuses_while_work_runs_and_then_blocks_new_work() {
        let fixture = Fixture::new();
        let busy = turns::PreparingJob::reserve(&fixture.core, "running").unwrap();
        assert!(!stop_if_idle(&fixture.core));
        assert!(!fixture
            .core
            .stopping
            .load(std::sync::atomic::Ordering::SeqCst));
        drop(busy);
        assert!(stop_if_idle(&fixture.core));
        assert!(turns::PreparingJob::reserve(&fixture.core, "next").is_err());
    }
}

#[cfg(all(test, windows))]
mod write_atomic_tests {
    use std::os::windows::fs::OpenOptionsExt;

    #[test]
    fn a_target_held_open_for_a_moment_is_still_replaced() {
        let dir = crate::test_support::TempDir::new("lumen-atomic");
        let path = dir.join("state.json");
        std::fs::write(&path, "old").unwrap();
        // Like an antivirus scan: open without delete sharing, so a replace fails meanwhile.
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&path)
            .unwrap();
        let release = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(200));
            drop(held);
        });
        super::write_atomic(&path, b"new").unwrap();
        release.join().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "new");
    }
}
