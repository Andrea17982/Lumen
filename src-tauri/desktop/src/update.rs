//! Signed updates from the project's GitHub releases. Lumen checks at startup and every few
//! hours, says when a new version exists, and downloads only when the user asks. The package's
//! minisign signature is checked against the public key built into Lumen before anything is
//! installed. Before installing, the service (which would hold its own files open) is stopped and
//! the database is backed up, so "Go back" can reinstall the previous signed version.
use crate::bridge::Bridge;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

const RELEASES: &str = "https://github.com/Andrea17982/Lumen/releases";
const FIRST_CHECK: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// What the last update recorded, in the data directory: the version to go back to.
const RECORD: &str = "update.json";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Available {
    pub version: String,
    pub notes: Option<String>,
    /// This copy can update itself (the installed app). A portable folder or a Linux package
    /// shows the release page instead.
    pub installable: bool,
    pub page: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    previous: String,
    backup: Option<String>,
    schema: Option<u32>,
    /// A Go back whose installer has started: finished by `settle` at the next start.
    #[serde(default)]
    pending: Option<Pending>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pending {
    version: String,
    /// The earlier version cannot open the current schema: put the backup back.
    restore: bool,
}

#[derive(Default)]
pub struct Updates {
    available: Mutex<Option<Available>>,
    busy: tokio::sync::Mutex<()>,
    /// A Go back that could not finish at startup: shown until Lumen starts again.
    problem: Mutex<Option<String>>,
    /// Files a completed Go back moved out of the way: the newer data the user can recover.
    kept: Mutex<Option<Vec<String>>>,
}
impl Updates {
    pub fn report(&self, problem: String) {
        if let Ok(mut slot) = self.problem.lock() {
            *slot = Some(problem);
        }
    }
    pub fn problem(&self) -> Option<String> {
        self.problem.lock().ok()?.clone()
    }
    pub fn remember_kept(&self, files: Vec<String>) {
        if let Ok(mut slot) = self.kept.lock() {
            *slot = Some(files);
        }
    }
    pub fn kept(&self) -> Option<Vec<String>> {
        self.kept.lock().ok()?.clone()
    }
}

/// Installed with the NSIS setup on Windows, or a macOS app bundle: the forms the updater can
/// replace. The portable ZIP and the Debian package update by hand.
pub fn installable() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    if cfg!(windows) {
        exe.parent()
            .is_some_and(|dir| dir.join("uninstall.exe").is_file())
    } else if cfg!(target_os = "macos") {
        exe.ancestors()
            .any(|p| p.extension().is_some_and(|e| e == "app"))
    } else {
        std::env::var_os("APPIMAGE").is_some()
    }
}

fn page(version: &str) -> String {
    format!("{RELEASES}/tag/v{version}")
}

/// Runs for the life of the app: a quiet check after startup, then every six hours. A found
/// version is told to the page; nothing is downloaded.
pub async fn watch(app: AppHandle) {
    tokio::time::sleep(FIRST_CHECK).await;
    loop {
        if let Ok(Some(found)) = check(&app).await {
            let _ = app.emit(
                crate::bridge::CHANNEL,
                json!({"event": "lumen:update", "payload": found}),
            );
        }
        tokio::time::sleep(EVERY).await;
    }
}

pub async fn check(app: &AppHandle) -> Result<Option<Available>, String> {
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?;
    let found = update.map(|u| Available {
        page: page(&u.version),
        version: u.version,
        notes: u.body,
        installable: installable(),
    });
    *app.state::<Updates>()
        .available
        .lock()
        .map_err(|_| "Update state lock failed")? = found.clone();
    Ok(found)
}

pub fn known(app: &AppHandle) -> Option<Available> {
    app.state::<Updates>().available.lock().ok()?.clone()
}

/// The version the last update replaced, when Lumen can go back to it.
pub fn previous(bridge: &Bridge) -> Option<String> {
    read(bridge.root())
        .filter(|r| r.pending.is_none())
        .map(|r| r.previous)
        .filter(|v| older(v, env!("CARGO_PKG_VERSION")))
}

fn read(root: &Path) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(root.join(RECORD)).ok()?).ok()
}

fn write(root: &Path, record: &Record) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?;
    std::fs::write(root.join(RECORD), bytes).map_err(|e| e.to_string())
}

use std::cmp::Ordering;

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Pre {
    Num(u64),
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Semver((u64, u64, u64), Vec<Pre>);

impl Ord for Semver {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .cmp(&other.0)
            .then_with(|| match (self.1.is_empty(), other.1.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.1.cmp(&other.1),
            })
    }
}
impl PartialOrd for Semver {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// Plain `X.Y.Z` or a SemVer pre-release `X.Y.Z-pre` (`1.0.0-beta.1`); build metadata is not used.
fn semver(v: &str) -> Option<Semver> {
    let (core, pre) = match v.split_once('-') {
        Some((core, pre)) if !pre.is_empty() => (core, Some(pre)),
        Some(_) => return None,
        None => (v, None),
    };
    let mut parts = core.split('.').map(|p| p.parse::<u64>().ok());
    let core = (parts.next()??, parts.next()??, parts.next()??);
    if parts.next().is_some() {
        return None;
    }
    let pre = match pre {
        None => Vec::new(),
        Some(pre) => pre
            .split('.')
            .map(|id| {
                if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
                    return None;
                }
                Some(match id.parse::<u64>() {
                    Ok(n) => Pre::Num(n),
                    Err(_) => Pre::Text(id.to_string()),
                })
            })
            .collect::<Option<Vec<_>>>()?,
    };
    Some(Semver(core, pre))
}

/// `a` is an older version than `b` (pre-releases rank below their final release).
fn older(a: &str, b: &str) -> bool {
    matches!((semver(a), semver(b)), (Some(a), Some(b)) if a < b)
}

/// Downloads and installs the newest release. On Windows the installer takes over and Lumen
/// exits; elsewhere Lumen restarts into the new version.
pub async fn install(app: &AppHandle, bridge: &Arc<Bridge>) -> Result<(), String> {
    let updates = app.state::<Updates>();
    let _busy = updates
        .busy
        .try_lock()
        .map_err(|_| "An update is already being installed")?;
    let update = app
        .updater()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("Lumen is up to date")?;
    run(app, bridge, update, None).await
}

/// Reinstalls the version the last update replaced, from its own signed release. The database
/// is not touched now: if that version cannot open the current schema, the backup taken before
/// the update is put back when it first starts (see `settle`).
pub async fn go_back(app: &AppHandle, bridge: &Arc<Bridge>) -> Result<(), String> {
    let updates = app.state::<Updates>();
    let _busy = updates
        .busy
        .try_lock()
        .map_err(|_| "An update is already being installed")?;
    let record = read(bridge.root())
        .filter(|r| r.pending.is_none())
        .ok_or("There is no earlier version to go back to")?;
    if !older(&record.previous, env!("CARGO_PKG_VERSION")) {
        return Err("There is no earlier version to go back to".into());
    }
    let target = record.previous.clone();
    let manifest = tauri::Url::parse(&format!("{RELEASES}/download/v{target}/latest.json"))
        .map_err(|e| e.to_string())?;
    let wanted = target.clone();
    let update = app
        .updater_builder()
        .endpoints(vec![manifest])
        .map_err(|e| e.to_string())?
        .version_comparator(move |_, remote| remote.version.to_string() == wanted)
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("The earlier version is not available for reinstalling")?;
    run(app, bridge, update, Some(record)).await
}

async fn idle(bridge: &Bridge) -> Result<(), String> {
    let status = bridge.call("__status", json!({})).await?;
    if status["idle"] != Value::Bool(true) {
        return Err("Wait for running work to finish, then update.".into());
    }
    Ok(())
}

async fn run(
    app: &AppHandle,
    bridge: &Arc<Bridge>,
    update: tauri_plugin_updater::Update,
    back: Option<Record>,
) -> Result<(), String> {
    if !installable() {
        return Err(
            "This copy of Lumen cannot update itself. Download the new version from the release page."
                .into(),
        );
    }
    idle(bridge).await?;
    // Verified against the built-in public key before it is returned.
    let bytes = update
        .download(|_, _| {}, || {})
        .await
        .map_err(|e| format!("The update could not be downloaded or verified: {e}"))?;
    // The download can take minutes: work started meanwhile is not stopped.
    idle(bridge).await?;
    let root = bridge.root();
    // Put back if anything below fails, so a failed update never loses Go back.
    let before = read(root);
    let saved = bridge
        .call("backup_database", json!({"beforeUpdate": back.is_none()}))
        .await?;
    let schema = saved["schema"].as_u64().map(|s| s as u32);
    let record = match &back {
        None => Record {
            previous: env!("CARGO_PKG_VERSION").into(),
            backup: saved["path"].as_str().map(str::to_string),
            schema,
            pending: None,
        },
        Some(record) => Record {
            pending: Some(Pending {
                version: record.previous.clone(),
                restore: record.schema.is_some() && record.schema != schema,
            }),
            ..record.clone()
        },
    };
    write(root, &record)?;
    bridge.pause(true);
    let result = async {
        bridge.stop_for_update().await?;
        update.install(bytes).map_err(|e| e.to_string())
    }
    .await;
    match result {
        Ok(()) => app.restart(),
        Err(error) => {
            // Nothing was replaced: the supervisor starts the service again.
            let _ = match &before {
                Some(record) => write(root, record),
                None => std::fs::remove_file(root.join(RECORD)).map_err(|e| e.to_string()),
            };
            bridge.pause(false);
            Err(error)
        }
    }
}

/// At startup, before the service: finishes a Go back. In the version it went back to, the
/// pre-update backup replaces a database that version cannot open; in any other version (the
/// installer did not run), the pending step is dropped and nothing changes.
pub fn settle(root: &Path) -> Result<Option<Vec<String>>, String> {
    let record = read(root);
    // Pre-update backups are pruned here, never before an install: a failed update keeps the
    // backup its record still points to.
    prune(root, record.as_ref().and_then(|r| r.backup.as_deref()));
    let Some(record) = record else {
        return Ok(None);
    };
    let Some(pending) = &record.pending else {
        return Ok(None);
    };
    if pending.version != env!("CARGO_PKG_VERSION") {
        write(
            root,
            &Record {
                pending: None,
                ..record.clone()
            },
        )?;
        return Ok(None);
    }
    let kept = if pending.restore {
        restore(root, &record)?
    } else {
        Vec::new()
    };
    // Back on the earlier version: there is nothing further to go back to. A stale pending
    // record would restore again at the next start, so drop the step even if the file remains.
    if let Err(e) = std::fs::remove_file(root.join(RECORD)) {
        let _ = write(
            root,
            &Record {
                pending: None,
                ..record.clone()
            },
        );
        eprintln!("Lumen: could not remove {RECORD} after going back: {e}");
    }
    Ok((!kept.is_empty()).then_some(kept))
}

/// Keeps, in `backups/update`, only the backup the record names, or the newest one when there
/// is no record.
fn prune(root: &Path, keep: Option<&str>) {
    let Ok(entries) = std::fs::read_dir(root.join("backups").join("update")) else {
        return;
    };
    let keep = keep.and_then(|k| canonical(Path::new(k)).ok());
    let mut found: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| n.strip_prefix("lumen-")?.strip_suffix(".db"))
                .is_some_and(|stamp| !stamp.is_empty() && stamp.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    // Same-width millisecond stamps: the name order is the time order.
    found.sort();
    let newest = found.last().cloned();
    for path in found {
        let named = keep
            .as_ref()
            .is_some_and(|k| canonical(&path).ok().as_ref() == Some(k));
        if !named && (keep.is_some() || Some(&path) != newest.as_ref()) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Puts the pre-update backup in place of the database, keeping the newer one (with its
/// write-ahead log) in `backups/kept`. Any failure leaves the current database in place.
fn restore(root: &Path, record: &Record) -> Result<Vec<String>, String> {
    let backups = root.join("backups");
    let backup = PathBuf::from(
        record
            .backup
            .as_deref()
            .ok_or("The update left no backup")?,
    );
    let backup = canonical(&backup)?;
    if !backup.starts_with(canonical(&backups)?) || !backup.is_file() {
        return Err(format!("The backup {} is not usable", backup.display()));
    }
    let db = root.join("lumen.db");
    let staged = root.join("lumen.db.restoring");
    std::fs::copy(&backup, &staged).map_err(|e| e.to_string())?;
    let kept = backups.join("kept");
    std::fs::create_dir_all(&kept).map_err(|e| e.to_string())?;
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let moved: Vec<(PathBuf, PathBuf)> = ["", "-wal", "-shm"]
        .iter()
        .map(|side| {
            (
                root.join(format!("lumen.db{side}")),
                kept.join(format!("lumen-newer-{stamp}.db{side}")),
            )
        })
        .filter(|(from, _)| from.exists())
        .collect();
    let mut done = vec![];
    for (from, to) in &moved {
        if let Err(e) = std::fs::rename(from, to) {
            for (from, to) in done.iter().rev() {
                let _ = std::fs::rename(to, from);
            }
            let _ = std::fs::remove_file(&staged);
            return Err(e.to_string());
        }
        done.push((from.clone(), to.clone()));
    }
    if let Err(e) = std::fs::rename(&staged, &db) {
        for (from, to) in done.iter().rev() {
            let _ = std::fs::rename(to, from);
        }
        return Err(e.to_string());
    }
    Ok(done
        .into_iter()
        .map(|(_, to)| to.to_string_lossy().into_owned())
        .collect())
}

/// Both sides of a containment check are canonicalised the same way (Windows adds `\\?\`).
fn canonical(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_release_versions() {
        assert!(older("0.15.0", "0.15.1"));
        assert!(older("0.9.9", "0.15.0"));
        assert!(!older("0.15.1", "0.15.0"));
        assert!(!older("0.15.0", "0.15.0"));
        assert!(!older("0.15.0/../x", "0.16.0"));
        assert!(!older("0.15", "0.16.0"));
        assert!(older("0.27.0", "1.0.0-beta.1"));
        assert!(older("1.0.0-alpha.1", "1.0.0-beta.1"));
        assert!(older("1.0.0-beta.1", "1.0.0-beta.2"));
        assert!(older("1.0.0-beta.1", "1.0.0"));
        assert!(!older("1.0.0", "1.0.0-beta.1"));
        assert!(!older("1.0.0-beta.1", "1.0.0-beta.1"));
        assert!(!older("1.0.0-beta.1/../x", "1.0.0"));
    }

    fn root() -> PathBuf {
        // Tests run in parallel, and the clock can give two of them the same reading.
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "lumen-settle-{}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(dir.join("backups/update")).unwrap();
        dir
    }

    #[test]
    fn going_back_restores_the_backup_only_in_the_target_version() {
        let dir = root();
        let backup = dir.join("backups/update/lumen-1.db");
        std::fs::write(&backup, "old").unwrap();
        std::fs::write(dir.join("lumen.db"), "new").unwrap();
        std::fs::write(dir.join("lumen.db-wal"), "log").unwrap();
        let record = |version: &str| Record {
            previous: version.into(),
            backup: Some(backup.to_string_lossy().into()),
            schema: Some(8),
            pending: Some(Pending {
                version: version.into(),
                restore: true,
            }),
        };
        // The installer did not run: this version keeps its data and forgets the step.
        write(&dir, &record("0.0.1")).unwrap();
        assert!(settle(&dir).unwrap().is_none());
        assert_eq!(
            std::fs::read_to_string(dir.join("lumen.db")).unwrap(),
            "new"
        );
        assert!(read(&dir).unwrap().pending.is_none());
        // In the version it went back to: the backup is in place, the newer data kept.
        write(&dir, &record(env!("CARGO_PKG_VERSION"))).unwrap();
        let kept_files = settle(&dir).unwrap().unwrap();
        assert_eq!(kept_files.len(), 2, "{kept_files:?}");
        assert_eq!(
            std::fs::read_to_string(dir.join("lumen.db")).unwrap(),
            "old"
        );
        assert!(!dir.join("lumen.db-wal").exists());
        let kept: Vec<_> = std::fs::read_dir(dir.join("backups/kept"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(kept.len(), 2, "{kept:?}");
        assert!(read(&dir).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Pre-update backups are pruned at startup, never the one a record still needs.
    #[test]
    fn startup_keeps_the_backup_the_record_names() {
        let dir = root();
        let update = dir.join("backups/update");
        for stamp in ["1700000000001", "1700000000002", "1700000000003"] {
            std::fs::write(update.join(format!("lumen-{stamp}.db")), stamp).unwrap();
        }
        std::fs::write(update.join("notes.txt"), "not a backup").unwrap();
        let named = update.join("lumen-1700000000001.db");
        write(
            &dir,
            &Record {
                previous: "0.0.1".into(),
                backup: Some(named.to_string_lossy().into()),
                schema: Some(8),
                pending: None,
            },
        )
        .unwrap();
        settle(&dir).unwrap();
        let left = |dir: &Path| {
            let mut names: Vec<_> = std::fs::read_dir(dir.join("backups/update"))
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        };
        assert_eq!(left(&dir), ["lumen-1700000000001.db", "notes.txt"]);
        // With no record, only the newest stays.
        std::fs::remove_file(dir.join(RECORD)).unwrap();
        std::fs::write(update.join("lumen-1700000000009.db"), "9").unwrap();
        settle(&dir).unwrap();
        assert_eq!(left(&dir), ["lumen-1700000000009.db", "notes.txt"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A Go back whose backup is gone fails and leaves the current database where it is.
    #[test]
    fn a_missing_backup_keeps_the_current_database() {
        let dir = root();
        std::fs::write(dir.join("lumen.db"), "new").unwrap();
        write(
            &dir,
            &Record {
                previous: env!("CARGO_PKG_VERSION").into(),
                backup: Some(
                    dir.join("backups/update/lumen-1.db")
                        .to_string_lossy()
                        .into(),
                ),
                schema: Some(8),
                pending: Some(Pending {
                    version: env!("CARGO_PKG_VERSION").into(),
                    restore: true,
                }),
            },
        )
        .unwrap();
        assert!(settle(&dir).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("lumen.db")).unwrap(),
            "new"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_backup_outside_the_backups_folder_is_refused() {
        let dir = root();
        std::fs::write(dir.join("elsewhere.db"), "x").unwrap();
        std::fs::write(dir.join("lumen.db"), "new").unwrap();
        let record = Record {
            previous: "0.0.1".into(),
            backup: Some(dir.join("elsewhere.db").to_string_lossy().into()),
            schema: Some(1),
            pending: None,
        };
        assert!(restore(&dir, &record).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.join("lumen.db")).unwrap(),
            "new"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
}
