//! One-click import of the sessions other AI apps keep on this computer: Claude Code (desktop
//! app, every signed-in account, and the CLI) and the ChatGPT/Codex desktop app. Their files
//! are only read. Each imported conversation keeps its title, folder, project and pin, and,
//! when Lumen has an account of the same provider, a native resume marker so the next turn
//! continues the original CLI session instead of replaying the history.
use crate::models::*;
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

static RUNNING: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, PartialEq)]
enum App {
    Claude,
    Codex,
}
enum Source {
    Claude(PathBuf),
    Codex {
        db: Option<PathBuf>,
        id: String,
        rollout: Option<PathBuf>,
    },
}
struct Found {
    key: String,
    app: App,
    account: String,
    title: String,
    cwd: String,
    project: Option<(String, String)>,
    pinned: bool,
    archived: bool,
    updated_at: i64,
    /// Original CLI session id, and the file a Lumen account home needs to resume it.
    native: Option<(String, PathBuf)>,
    source: Source,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanGroup {
    app: String,
    account: String,
    sessions: usize,
    archived: usize,
    imported: usize,
    projects: usize,
}
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ImportReport {
    imported: usize,
    updated: usize,
    skipped: usize,
    failed: Vec<String>,
}
#[derive(Serialize, Deserialize, Clone)]
struct Record {
    session: String,
    fingerprint: String,
    messages: usize,
}

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_default()
}
fn env_dir(var: &str, fallback: &str) -> PathBuf {
    std::env::var_os(var)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| home().join(fallback))
}
fn children(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    out.sort();
    out
}
fn clean_path(p: &str) -> String {
    let p = p.strip_prefix(r"\\?\").unwrap_or(p);
    p.strip_prefix("file:///")
        .map(|s| s.replace('/', "\\"))
        .unwrap_or_else(|| p.to_string())
}
fn same_folder(a: &str, b: &str) -> bool {
    let n = |s: &str| {
        let s = clean_path(s)
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\");
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s
        }
    };
    !a.is_empty() && n(a) == n(b)
}
fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}
fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let t: String = line.chars().take(100).collect();
    if t.is_empty() {
        "Imported conversation".into()
    } else {
        t
    }
}
/// Claude Code's per-folder transcript directory name.
fn claude_slug(folder: &str) -> String {
    folder
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}
/// A worktree created by Claude Code belongs to the repository it came from.
fn group_folder(cwd: &str) -> String {
    for marker in [r"\.claude\worktrees\", "/.claude/worktrees/"] {
        if let Some(i) = cwd.find(marker) {
            return cwd[..i].to_string();
        }
    }
    cwd.to_string()
}

// ---------- Claude Code ----------

fn claude_desktop_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    if let Some(local) = dirs::data_local_dir() {
        roots.extend(children(&local.join("Claude-Data")));
        for p in children(&local.join("Packages")) {
            if p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("Claude_"))
            {
                roots.push(p.join("LocalCache").join("Roaming").join("Claude"));
            }
        }
    }
    if let Some(config) = dirs::config_dir() {
        roots.push(config.join("Claude"));
    }
    roots
        .into_iter()
        .map(|r| r.join("claude-code-sessions"))
        .filter(|r| r.is_dir())
        .collect()
}

fn claude(found: &mut Vec<Found>) {
    let projects = env_dir("CLAUDE_CONFIG_DIR", ".claude").join("projects");
    let mut transcripts: HashMap<String, PathBuf> = HashMap::new();
    for dir in children(&projects) {
        for f in children(&dir) {
            if f.extension().is_some_and(|e| e == "jsonl") {
                if let Some(stem) = f.file_stem() {
                    transcripts.insert(stem.to_string_lossy().into_owned(), f);
                }
            }
        }
    }
    let mut claimed = HashSet::new();
    for root in claude_desktop_roots() {
        for account in children(&root) {
            let label = format!(
                "Claude · {}",
                short(&account.file_name().unwrap_or_default().to_string_lossy())
            );
            for org in children(&account) {
                for meta in children(&org) {
                    let name = meta
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    if !name.starts_with("local_") || !name.ends_with(".json") {
                        continue;
                    }
                    let Some(v) = fs::read_to_string(&meta)
                        .ok()
                        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                    else {
                        continue;
                    };
                    let ids = [
                        v["lastAssistantCliSessionId"].as_str(),
                        v["cliSessionId"].as_str(),
                    ];
                    let Some((id, path)) = ids
                        .into_iter()
                        .flatten()
                        .find_map(|id| transcripts.get(id).map(|p| (id.to_string(), p.clone())))
                    else {
                        continue;
                    };
                    if !claimed.insert(id.clone()) {
                        continue;
                    }
                    let cwd = clean_path(v["cwd"].as_str().unwrap_or(""));
                    found.push(Found {
                        key: format!("claude:{id}"),
                        app: App::Claude,
                        account: label.clone(),
                        title: v["title"].as_str().map(title_of).unwrap_or_default(),
                        cwd,
                        project: None,
                        pinned: false,
                        archived: v["isArchived"].as_bool().unwrap_or(false),
                        updated_at: v["lastActivityAt"]
                            .as_i64()
                            .or(v["createdAt"].as_i64())
                            .unwrap_or(0),
                        native: Some((id, path.clone())),
                        source: Source::Claude(path),
                    });
                }
            }
        }
    }
    // Terminal sessions the desktop app does not list.
    for (id, path) in transcripts {
        if claimed.contains(&id) {
            continue;
        }
        let updated = fs::metadata(&path)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_millis() as i64);
        found.push(Found {
            key: format!("claude:{id}"),
            app: App::Claude,
            account: "Claude Code CLI".into(),
            title: String::new(),
            cwd: String::new(),
            project: None,
            pinned: false,
            archived: false,
            updated_at: updated,
            native: Some((id, path.clone())),
            source: Source::Claude(path),
        });
    }
}

/// A user turn without injected reminders, or None for slash commands and notices.
fn user_text(text: &str) -> Option<String> {
    static REMINDER: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = REMINDER
        .get_or_init(|| regex::Regex::new(r"(?s)<system-reminder>.*?</system-reminder>").unwrap());
    let text = re.replace_all(text, "").trim().to_string();
    let notice = (text.starts_with('<') && text.ends_with('>'))
        || text.starts_with("Caveat: The messages below were generated")
        || text.starts_with("[Request interrupted");
    (!text.is_empty() && !notice).then_some(text)
}

/// User and assistant text of a Claude Code transcript, plus its folder and saved title.
fn claude_messages(path: &Path) -> (Vec<(String, String)>, String, String) {
    let (mut out, mut cwd, mut title) = (Vec::new(), String::new(), String::new());
    for line in fs::read_to_string(path).unwrap_or_default().lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        match v["type"].as_str() {
            Some("custom-title") => title = v["customTitle"].as_str().unwrap_or("").into(),
            Some("summary") if title.is_empty() => {
                title = v["summary"].as_str().unwrap_or("").into()
            }
            _ => {}
        }
        let role = match v["type"].as_str() {
            Some(r @ ("user" | "assistant")) => r,
            _ => continue,
        };
        if cwd.is_empty() {
            cwd = v["cwd"].as_str().unwrap_or("").into();
        }
        if v["isSidechain"] == true || v["isMeta"] == true || v["isCompactSummary"] == true {
            continue;
        }
        let content = &v["message"]["content"];
        let text = match content {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n\n"),
            _ => continue,
        };
        let text = if role == "user" {
            match user_text(&text) {
                Some(t) => t,
                None => continue,
            }
        } else {
            text.trim().to_string()
        };
        if text.is_empty() {
            continue;
        }
        out.push((role.to_string(), text));
    }
    (out, clean_path(&cwd), title)
}

// ---------- ChatGPT / Codex desktop ----------

fn newest(dir: &Path, prefix: &str) -> Option<PathBuf> {
    children(dir)
        .into_iter()
        .filter(|p| {
            let n = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            n.starts_with(prefix)
                && n.ends_with(".sqlite")
                && n[prefix.len()..n.len() - 7].parse::<u32>().is_ok()
        })
        .max_by_key(|p| {
            let n = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            n[prefix.len()..n.len() - 7].parse::<u32>().unwrap_or(0)
        })
}
fn read_only(path: &Path) -> rusqlite::Result<Connection> {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
}

/// The ChatGPT app's projects, in its sidebar order: id → (name, first folder).
fn codex_projects(c: &Connection) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    if let Ok(mut q) = c.prepare("SELECT p.id,p.name,coalesce((SELECT path FROM project_roots r WHERE r.project_id=p.id ORDER BY position LIMIT 1),'') FROM projects p ORDER BY p.position") {
        if let Ok(rows) = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))) {
            out.extend(rows.flatten().map(|(id, name, root)| (id, name, clean_path(&root))));
        }
    }
    out
}
fn codex_state() -> Option<Connection> {
    read_only(&newest(&env_dir("CODEX_HOME", ".codex"), "state_")?).ok()
}

fn codex(found: &mut Vec<Found>) {
    let codex = env_dir("CODEX_HOME", ".codex");
    let Some(state) = newest(&codex, "state_") else {
        return;
    };
    let history = newest(&codex, "thread_history_");
    let Ok(c) = read_only(&state) else { return };
    let copied: HashSet<String> =
        fs::read_to_string(codex.join("external_agent_session_imports.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v["records"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r["imported_thread_id"].as_str().map(String::from))
            .collect();
    let projects: HashMap<String, (String, String)> = codex_projects(&c)
        .into_iter()
        .map(|(id, name, root)| (id, (name, root)))
        .collect();
    let Ok(mut q) = c.prepare("SELECT * FROM threads") else {
        return;
    };
    let cols: Vec<String> = q.column_names().into_iter().map(String::from).collect();
    let Ok(mut rows) = q.query([]) else { return };
    while let Ok(Some(r)) = rows.next() {
        let get = |name: &str| -> Value {
            let Some(i) = cols.iter().position(|c| c == name) else {
                return Value::Null;
            };
            match r.get_ref(i) {
                Ok(rusqlite::types::ValueRef::Text(t)) => json!(String::from_utf8_lossy(t)),
                Ok(rusqlite::types::ValueRef::Integer(n)) => json!(n),
                _ => Value::Null,
            }
        };
        let id = get("id").as_str().unwrap_or("").to_string();
        let thread_source = get("thread_source");
        let source = get("source");
        // The app's sidebar hides helper threads and headless runs.
        if id.is_empty()
            || copied.contains(&id)
            || matches!(thread_source.as_str(), Some("subagent" | "guardian_review"))
            || source
                .as_str()
                .is_some_and(|s| s == "exec" || s.starts_with('{'))
        {
            continue;
        }
        let rollout = get("rollout_path")
            .as_str()
            .map(|p| PathBuf::from(clean_path(p)))
            .filter(|p| p.is_file());
        let title = get("name")
            .as_str()
            .filter(|s| !s.trim().is_empty())
            .or(get("title").as_str())
            .map(title_of)
            .unwrap_or_default();
        let account = get("creator_account_id")
            .as_str()
            .map(|a| format!("ChatGPT · {}", short(a)))
            .unwrap_or_else(|| "ChatGPT".into());
        found.push(Found {
            key: format!("codex:{id}"),
            app: App::Codex,
            account,
            title,
            cwd: clean_path(get("cwd").as_str().unwrap_or("")),
            project: get("project_id")
                .as_str()
                .and_then(|p| projects.get(p).cloned()),
            pinned: get("is_pinned").as_i64() == Some(1),
            archived: get("archived").as_i64() == Some(1),
            updated_at: get("updated_at_ms")
                .as_i64()
                .or(get("updated_at").as_i64().map(|s| s * 1000))
                .unwrap_or(0),
            native: rollout.clone().map(|p| (id.clone(), p)),
            source: Source::Codex {
                db: history.clone(),
                id,
                rollout,
            },
        });
    }
}

fn item_text(item: &Value) -> String {
    if let Some(t) = item["text"].as_str() {
        return t.trim().to_string();
    }
    item["content"]
        .as_array()
        .map(|c| {
            c.iter()
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .unwrap_or_default()
        .trim()
        .to_string()
}
/// A conversation turn from a Codex item (`userMessage` in the history database,
/// `UserMessage` in rollout files).
fn codex_turn(kind: &str, item: &Value) -> Option<(String, String)> {
    let text = item_text(item);
    match kind.to_ascii_lowercase().as_str() {
        "usermessage" => user_text(&text).map(|t| ("user".into(), t)),
        "agentmessage" if !text.is_empty() => Some(("assistant".into(), text)),
        _ => None,
    }
}
fn codex_messages(db: Option<&Path>, id: &str, rollout: Option<&Path>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    if let Some(c) = db.and_then(|db| read_only(db).ok()) {
        if let Ok(mut q) = c.prepare("SELECT item_type,item_json FROM thread_items WHERE thread_id=?1 AND lower(item_type) IN ('usermessage','agentmessage') ORDER BY rollout_ordinal") {
            if let Ok(rows) = q.query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))) {
                for (kind, raw) in rows.flatten() {
                    if let Some(turn) = serde_json::from_str::<Value>(&raw).ok().and_then(|v| codex_turn(&kind, &v)) {
                        out.push(turn);
                    }
                }
            }
        }
    }
    if !out.is_empty() {
        return out;
    }
    // Older threads keep their history only in the rollout file.
    let lines = rollout
        .and_then(|p| fs::read_to_string(p).ok())
        .unwrap_or_default();
    let mut legacy = Vec::new();
    for line in lines.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let p = &v["payload"];
        if p["type"] == "item_completed" {
            if let Some(turn) = codex_turn(p["item"]["type"].as_str().unwrap_or(""), &p["item"]) {
                out.push(turn);
            }
        } else if v["type"] == "response_item" && p["type"] == "message" {
            let text = item_text(p);
            let injected = [
                "# AGENTS.md",
                "<environment_context>",
                "<user_instructions>",
                "<INSTRUCTIONS>",
            ]
            .iter()
            .any(|s| text.starts_with(s));
            match p["role"].as_str() {
                Some("user") if !injected => {
                    legacy.extend(user_text(&text).map(|t| ("user".into(), t)))
                }
                Some("assistant") if !text.is_empty() => legacy.push(("assistant".into(), text)),
                _ => {}
            }
        }
    }
    if out.is_empty() {
        legacy
    } else {
        out
    }
}

// ---------- Import ----------

fn discover() -> Vec<Found> {
    let mut found = Vec::new();
    claude(&mut found);
    codex(&mut found);
    found
}
fn index_path(core: &crate::Core) -> PathBuf {
    core.root.join("session-imports.json")
}
fn load_index(core: &crate::Core) -> BTreeMap<String, Record> {
    fs::read_to_string(index_path(core))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn scan(core: &crate::Core) -> Vec<ScanGroup> {
    let index = load_index(core);
    let mut groups: BTreeMap<(String, String), (ScanGroup, HashSet<String>)> = BTreeMap::new();
    for f in discover() {
        let app = if f.app == App::Claude {
            "Claude Code"
        } else {
            "ChatGPT"
        };
        let (g, projects) = groups
            .entry((app.into(), f.account.clone()))
            .or_insert_with(|| {
                (
                    ScanGroup {
                        app: app.into(),
                        account: f.account.clone(),
                        sessions: 0,
                        archived: 0,
                        imported: 0,
                        projects: 0,
                    },
                    HashSet::new(),
                )
            });
        g.sessions += 1;
        g.archived += f.archived as usize;
        g.imported += index
            .get(&f.key)
            .is_some_and(|r| core.store.session(&r.session).is_ok()) as usize;
        let folder = f
            .project
            .as_ref()
            .map(|p| p.1.clone())
            .unwrap_or_else(|| group_folder(&f.cwd));
        if !folder.is_empty() {
            projects.insert(folder.to_lowercase());
        }
        g.projects = projects.len();
    }
    groups.into_values().map(|(g, _)| g).collect()
}

/// Copies the original transcript into the Lumen account's own CLI home so it can resume it.
fn stage_native(
    core: &crate::Core,
    app: App,
    account: &Account,
    session: &str,
    file: &Path,
    workspace: &str,
) -> bool {
    let config = crate::config_dir(core, account);
    let target = match app {
        App::Claude => config
            .join("projects")
            .join(claude_slug(workspace))
            .join(format!("{session}.jsonl")),
        App::Codex => {
            let parts: Vec<String> = file
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect();
            let rel = parts
                .iter()
                .rposition(|p| p == "sessions")
                .map(|i| parts[i + 1..].join(std::path::MAIN_SEPARATOR_STR));
            config.join("sessions").join(rel.unwrap_or_else(|| {
                file.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned()
            }))
        }
    };
    let newer = match (
        fs::metadata(file).and_then(|m| m.modified()),
        fs::metadata(&target).and_then(|m| m.modified()),
    ) {
        (Ok(a), Ok(b)) => a > b,
        _ => true,
    };
    if !newer {
        return true;
    }
    target
        .parent()
        .is_some_and(|p| fs::create_dir_all(p).is_ok())
        && fs::copy(file, &target).is_ok()
}

/// The Lumen project for a folder, created when missing. `named` gives an app-defined project
/// name precedence over a name Lumen derived from the folder.
fn ensure_workspace(
    core: &crate::Core,
    workspaces: &mut Vec<Workspace>,
    name: &str,
    folder: &str,
    named: bool,
) -> Result<Option<String>, String> {
    let name: String = name.trim().chars().take(100).collect();
    if folder.is_empty() || name.is_empty() || !Path::new(folder).is_dir() {
        return Ok(None);
    }
    if let Some(w) = workspaces
        .iter_mut()
        .find(|w| same_folder(&w.folder, folder))
    {
        let derived = Path::new(&clean_path(&w.folder))
            .file_name()
            .is_some_and(|n| n.to_string_lossy() == w.name);
        if named && derived && w.name != name {
            core.store.rename_workspace(&w.id, &name)?;
            w.name = name;
        }
        return Ok(Some(w.id.clone()));
    }
    let w = core.store.add_workspace(name, folder.to_string())?;
    let id = w.id.clone();
    workspaces.push(w);
    Ok(Some(id))
}

fn import(core: &crate::Core, include_archived: bool) -> Result<ImportReport, String> {
    let _guard = RUNNING
        .try_lock()
        .map_err(|_| "An import is already running")?;
    let mut index = load_index(core);
    let mut report = ImportReport::default();
    let mut workspaces = core.store.workspaces()?;
    let accounts = core.store.accounts()?;
    let account_for = |app: App| {
        accounts.iter().find(|a| {
            a.provider
                == if app == App::Claude {
                    Provider::Claude
                } else {
                    Provider::Gpt
                }
        })
    };
    let fallback = home().to_string_lossy().into_owned();
    // Every ChatGPT project becomes a Lumen project under its own name, even an empty one.
    for (_, name, root) in codex_state()
        .map(|c| codex_projects(&c))
        .unwrap_or_default()
    {
        ensure_workspace(core, &mut workspaces, &name, &root, true)?;
    }
    for f in discover() {
        if f.archived && !include_archived {
            continue;
        }
        let (mut messages, cwd, saved_title) = match &f.source {
            Source::Claude(p) => claude_messages(p),
            Source::Codex { db, id, rollout } => (
                codex_messages(db.as_deref(), id, rollout.as_deref()),
                String::new(),
                String::new(),
            ),
        };
        // One Lumen message per turn: an agent's interim updates join its final answer.
        messages.dedup_by(|b, a| {
            if a.0 == b.0 {
                a.1 = format!("{}\n\n{}", a.1, b.1);
                true
            } else {
                false
            }
        });
        if messages.is_empty() {
            report.skipped += 1;
            continue;
        }
        let fingerprint = format!("{}:{}", f.updated_at, messages.len());
        let previous = index
            .get(&f.key)
            .cloned()
            .filter(|r| core.store.session(&r.session).is_ok());
        if let Some(r) = &previous {
            // Unchanged at the source, or already continued in Lumen: keep the Lumen copy.
            let lumen = core
                .store
                .messages(&r.session)
                .map(|m| m.len())
                .unwrap_or(0);
            if r.fingerprint == fingerprint || lumen != r.messages {
                report.skipped += 1;
                continue;
            }
        }
        let cwd = if f.cwd.is_empty() { cwd } else { f.cwd.clone() };
        let workspace = [
            cwd.as_str(),
            f.project.as_ref().map_or("", |p| p.1.as_str()),
        ]
        .into_iter()
        .find_map(|p| {
            (!p.is_empty())
                .then(|| dunce::canonicalize(p).ok())
                .flatten()
                .filter(|p| p.is_dir())
        })
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| fallback.clone());
        let (group_name, group) = match &f.project {
            Some((name, folder)) if !folder.is_empty() => (name.clone(), folder.clone()),
            _ => {
                let g = group_folder(&cwd);
                let name = Path::new(&g)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (name, g)
            }
        };
        let workspace_id = ensure_workspace(core, &mut workspaces, &group_name, &group, false)?;
        let title = [f.title.as_str(), saved_title.as_str()]
            .into_iter()
            .find(|t| !t.trim().is_empty())
            .map(title_of)
            .unwrap_or_else(|| title_of(&messages[0].1));
        let mut rows: Vec<Message> = messages
            .iter()
            .map(|(role, text)| Message {
                id: id(),
                role: role.clone(),
                text: text.clone(),
                activity: Vec::new(),
            })
            .collect();
        if let (Some((session, file)), Some(account)) = (&f.native, account_for(f.app)) {
            let last = rows.iter_mut().rev().find(|m| m.role == "assistant");
            if let Some(last) =
                last.filter(|_| stage_native(core, f.app, account, session, file, &workspace))
            {
                last.activity.push(Activity {
                    kind: "native".into(),
                    text:
                        json!({"account": account.id, "session": session, "workspace": workspace})
                            .to_string(),
                });
            }
        }
        let updated_at = if f.updated_at > 0 {
            f.updated_at
        } else {
            now()
        };
        match core.store.import_session(
            previous.as_ref().map(|r| r.session.as_str()),
            &title,
            f.pinned,
            &workspace,
            workspace_id.as_deref(),
            updated_at,
            &rows,
        ) {
            Ok(session) => {
                if previous.is_some() {
                    report.updated += 1
                } else {
                    report.imported += 1
                }
                index.insert(
                    f.key.clone(),
                    Record {
                        session,
                        fingerprint,
                        messages: rows.len(),
                    },
                );
            }
            Err(e) => report.failed.push(format!("{title}: {e}")),
        }
    }
    let text = serde_json::to_string_pretty(&index).map_err(|e| e.to_string())?;
    fs::write(index_path(core), text).map_err(|e| e.to_string())?;
    Ok(report)
}

#[crate::command]
async fn scan_external_sessions(core: crate::CoreRef<'_>) -> Result<Vec<ScanGroup>, String> {
    let core = core.inner().clone();
    tokio::task::spawn_blocking(move || scan(&core))
        .await
        .map_err(|e| e.to_string())
}
#[crate::command]
async fn import_external_sessions(
    core: crate::CoreRef<'_>,
    include_archived: bool,
) -> Result<ImportReport, String> {
    let core = core.inner().clone();
    tokio::task::spawn_blocking(move || import(&core, include_archived))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_folders() {
        assert_eq!(clean_path(r"\\?\M:\Rodent Heroes"), r"M:\Rodent Heroes");
        assert_eq!(clean_path("file:///M:/Work/App"), r"M:\Work\App");
        assert_eq!(
            claude_slug(r"M:\Personal Projects\Lumen"),
            "M--Personal-Projects-Lumen"
        );
        assert_eq!(
            group_folder(r"M:\Repo\.claude\worktrees\fix-1a2b"),
            r"M:\Repo"
        );
        assert!(same_folder(r"\\?\M:\Repo\", r"M:\Repo"));
    }

    #[test]
    fn claude_transcript_keeps_only_conversation_text() {
        let dir = std::env::temp_dir().join(format!("lumen-import-{}", id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.jsonl");
        let lines = [
            json!({"type":"user","cwd":"M:\\Repo","message":{"role":"user","content":"<system-reminder>x</system-reminder>Fix the bug"}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"thinking","thinking":"..."},{"type":"text","text":"Looking."}]}}),
            json!({"type":"user","message":{"role":"user","content":[{"type":"tool_result","content":"ok"}]}}),
            json!({"type":"user","isMeta":true,"message":{"role":"user","content":"meta"}}),
            json!({"type":"user","message":{"role":"user","content":"<command-name>/clear</command-name>"}}),
            json!({"type":"assistant","isSidechain":true,"message":{"role":"assistant","content":"side"}}),
            json!({"type":"assistant","message":{"role":"assistant","content":[{"type":"text","text":"Fixed."}]}}),
            json!({"type":"custom-title","customTitle":"Bug fix"}),
        ];
        fs::write(
            &file,
            lines
                .iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        let (messages, cwd, title) = claude_messages(&file);
        assert_eq!(cwd, r"M:\Repo");
        assert_eq!(title, "Bug fix");
        let texts: Vec<_> = messages.iter().map(|(r, t)| format!("{r}:{t}")).collect();
        assert_eq!(
            texts,
            ["user:Fix the bug", "assistant:Looking.", "assistant:Fixed."]
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn codex_rollout_fallback_skips_injected_context() {
        let dir = std::env::temp_dir().join(format!("lumen-import-{}", id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("rollout.jsonl");
        let lines = [
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"# AGENTS.md instructions"}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"developer","content":[{"type":"input_text","text":"system"}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Ciao"}]}}),
            json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"Ciao!"}]}}),
        ];
        fs::write(
            &file,
            lines
                .iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        let messages = codex_messages(None, "t", Some(&file));
        assert_eq!(
            messages,
            vec![
                ("user".into(), "Ciao".into()),
                ("assistant".into(), "Ciao!".into())
            ]
        );
        let _ = fs::remove_dir_all(dir);
    }

    /// Reads this computer's real Claude Code and ChatGPT data into a throwaway Lumen store.
    /// Run with: cargo test -p lumen-core --lib session_import -- --ignored --nocapture
    #[test]
    #[ignore]
    fn imports_this_computers_sessions() {
        let f = crate::test_support::Fixture::new();
        let claude = f
            .core
            .store
            .add_account("Claude".into(), Provider::Claude)
            .unwrap();
        f.core
            .store
            .add_account("GPT".into(), Provider::Gpt)
            .unwrap();
        for g in scan(&f.core) {
            println!(
                "{} | {} | {} sessions ({} archived), {} projects",
                g.app, g.account, g.sessions, g.archived, g.projects
            );
        }
        let first = import(&f.core, true).unwrap();
        println!(
            "first: {} imported, {} skipped, failed {:?}",
            first.imported, first.skipped, first.failed
        );
        assert!(first.failed.is_empty());
        let second = import(&f.core, true).unwrap();
        // Sessions still running in their app (this one, for example) may have grown meanwhile.
        assert_eq!(second.imported, 0);
        assert!(second.updated <= 3, "{}", second.updated);
        let sessions = f.core.store.sessions("", 0).unwrap();
        let workspaces = f.core.store.workspaces().unwrap();
        println!(
            "{} sessions, projects: {:?}",
            sessions.len(),
            workspaces.iter().map(|w| &w.name).collect::<Vec<_>>()
        );
        let mut native = 0;
        for s in sessions.iter().take(100) {
            let m = f.core.store.messages(&s.id).unwrap();
            if let Some(a) = m
                .iter()
                .flat_map(|m| &m.activity)
                .find(|a| a.kind == "native")
            {
                native += 1;
                let v: Value = serde_json::from_str(&a.text).unwrap();
                if v["account"] == claude.id {
                    let p = f
                        .root
                        .join("accounts")
                        .join(&claude.id)
                        .join("projects")
                        .join(claude_slug(&s.workspace))
                        .join(format!("{}.jsonl", v["session"].as_str().unwrap()));
                    assert!(p.is_file(), "{p:?}");
                }
            }
        }
        println!("{native} of the first 100 resume natively");
        for s in sessions.iter().take(5) {
            let m = f.core.store.messages(&s.id).unwrap();
            println!(
                "- {} [{}] {} msgs, first: {:?}",
                s.title,
                s.workspace,
                m.len(),
                m.first()
                    .map(|m| m.text.chars().take(60).collect::<String>())
            );
        }
    }
}
