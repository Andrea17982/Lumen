//! Whether an official CLI is signed in, asked the same way by Settings, Repair, onboarding and
//! Auto. Three answers: signed in, signed out (the CLI said so in its own words) and unknown
//! (timeout, network, a CLI that ended without saying why). Unknown is never shown as signed out.
//!
//! A status call is abandoned on timeout, never killed: it may be rotating the account's OAuth
//! token. Each change of answer goes to `logins.log` in the data folder, with the time the CLI
//! last wrote its credential file. Lumen never reads that file, only its modification time.
use crate::models::{Account, Provider};
use std::io::Write;
use std::path::Path;
use std::time::Duration;

const LOG: &str = "logins.log";

fn name(provider: &Provider) -> &'static str {
    crate::adapter_contract::contract(provider).label
}
/// The log keeps its newest half when it grows past this size.
const LOG_LIMIT: u64 = 256 * 1024;

/// The CLI's answer when it is unambiguous, otherwise why it could not be read.
pub(crate) fn verdict(
    provider: &Provider,
    success: bool,
    stdout: &[u8],
    stderr: &[u8],
) -> Result<bool, String> {
    if *provider == Provider::Opencode {
        return opencode(success, stdout);
    }
    if success {
        return Ok(true);
    }
    let said = |test: &dyn Fn(&str) -> bool| {
        [stdout, stderr]
            .iter()
            .filter_map(|s| std::str::from_utf8(s).ok())
            .any(|s| s.lines().any(|line| test(line.trim())))
    };
    let out = match provider {
        Provider::Claude => serde_json::from_slice::<serde_json::Value>(stdout)
            .ok()
            .is_some_and(|v| v["loggedIn"] == false && v["authMethod"] == "none"),
        Provider::Gpt => said(&|line| line == "Not logged in"),
        // The whole line, optionally after "Error:": the same words inside a longer error (a
        // keychain load, a failed refresh) are not a sign-out.
        Provider::Antigravity => said(&|line| {
            let line = line.to_ascii_lowercase();
            let line = line.strip_prefix("error:").map_or(line.as_str(), str::trim);
            line.trim_end_matches('.') == "you are not logged into antigravity"
        }),
        _ => false,
    };
    if out {
        Ok(false)
    } else {
        Err(format!(
            "{} did not confirm the sign-in. Lumen will check again.",
            name(provider)
        ))
    }
}

/// `opencode auth list --format json` names the saved credentials, never their values, and needs
/// no network. The model catalogue is not a sign-in check: it comes back empty when opencode.ai
/// is unreachable, with the subscription key still saved. Any connected provider counts, since
/// an OpenCode profile may run on another provider than OpenCode Go.
fn opencode(success: bool, stdout: &[u8]) -> Result<bool, String> {
    let unknown = || {
        Err("OpenCode did not list its saved sign-ins (it needs `opencode auth list --format json`). Lumen will check again.".into())
    };
    if !success {
        return unknown();
    }
    let Ok(serde_json::Value::Array(entries)) = serde_json::from_slice(stdout) else {
        return unknown();
    };
    // A schema without `connections` is not the CLI saying "no sign-in".
    let Some(lists) = entries
        .iter()
        .map(|entry| entry["connections"].as_array())
        .collect::<Option<Vec<_>>>()
    else {
        return unknown();
    };
    Ok(lists.iter().any(|c| !c.is_empty()))
}

/// Accounts with an official-CLI call that has not ended yet, answered or abandoned.
static IN_FLIGHT: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// Marks an account busy until dropped. Only one short CLI call per account runs at a time:
/// two CLIs renewing the same rotating refresh token at once can revoke it.
pub(crate) struct Flight(String);
impl Drop for Flight {
    fn drop(&mut self) {
        IN_FLIGHT
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&self.0);
    }
}
/// None while another call for the account is still running (possibly abandoned and lingering).
pub(crate) fn begin(account: &str) -> Option<Flight> {
    let mut busy = IN_FLIGHT.lock().unwrap_or_else(|p| p.into_inner());
    busy.insert(account.to_owned())
        .then(|| Flight(account.to_owned()))
}

/// Whether a short CLI call for the account is still running.
pub(crate) fn busy(account: &str) -> bool {
    IN_FLIGHT
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .contains(account)
}

/// Waits (up to the linger limit) until no short CLI call for the account runs, so a check that
/// must answer now (right after a sign-in) is not turned away by an older, abandoned one.
pub(crate) async fn settle(account: &str) {
    let deadline = std::time::Instant::now() + crate::proc::LINGER;
    while busy(account) && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// Runs the CLI's own status command for a Claude Code, Codex, Antigravity or OpenCode account.
pub(crate) async fn cli_status(root: &Path, a: &Account, wait: Duration) -> Result<bool, String> {
    // Two screens often ask at once (Welcome and the account card): the later one waits its turn
    // within its own time, then asks the CLI itself.
    let deadline = std::time::Instant::now() + wait;
    let flight = loop {
        if let Some(flight) = begin(&a.id) {
            break flight;
        }
        if std::time::Instant::now() >= deadline {
            // Not logged: the running call records its own answer when it ends.
            return Err(format!(
                "{} is still answering an earlier check. Lumen will check again.",
                name(&a.provider)
            ));
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    };
    let wait = deadline.saturating_duration_since(std::time::Instant::now());
    let child = match spawn(root, a) {
        Ok(child) => child,
        Err(e) => {
            let result = Err(e);
            record(root, a, &result);
            return result;
        }
    };
    // Whoever learns the outcome first writes it, under one lock: the real answer when the CLI
    // ends (even after the caller stopped waiting), or "did not answer" when the wait ran out.
    let settled = std::sync::Arc::new(std::sync::Mutex::new(false));
    let (root_late, account_late, settled_late) = (root.to_path_buf(), a.clone(), settled.clone());
    let out = crate::proc::output_unkilled(child, wait, crate::proc::LINGER, move |out| {
        let _flight = flight;
        let result = match out {
            Some(out) => verdict(
                &account_late.provider,
                out.status.success(),
                &out.stdout,
                &out.stderr,
            ),
            None => Err(format!(
                "{} status check failed or was stopped after {} s.",
                name(&account_late.provider),
                crate::proc::LINGER.as_secs()
            )),
        };
        let mut settled = settled_late.lock().unwrap_or_else(|p| p.into_inner());
        *settled = true;
        record(&root_late, &account_late, &result);
    })
    .await;
    match out {
        Some(out) => verdict(&a.provider, out.status.success(), &out.stdout, &out.stderr),
        None => {
            let result = Err(format!(
                "{} did not answer the status check in time. Lumen will check again.",
                name(&a.provider)
            ));
            let settled = settled.lock().unwrap_or_else(|p| p.into_inner());
            if !*settled {
                record(root, a, &result);
            }
            result
        }
    }
}

fn spawn(root: &Path, a: &Account) -> Result<tokio::process::Child, String> {
    let mut c = crate::providers::command(&a.provider)?;
    crate::providers::isolate(&mut c, &a.provider, &crate::config_dir_at(root, a));
    match a.provider {
        Provider::Claude => c.args(["auth", "status"]),
        Provider::Gpt => c.args(["login", "status"]),
        // A background check must never open a browser sign-in.
        Provider::Antigravity => c.env("NO_BROWSER", "true").args(["models"]),
        Provider::Opencode => c.args(["auth", "list", "--format", "json"]),
        _ => return Err("This account has no CLI status command".into()),
    };
    c.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    c.spawn()
        .map_err(|e| format!("Cannot start {}: {e}", name(&a.provider)))
}

fn state(result: &Result<bool, String>) -> &'static str {
    match result {
        Ok(true) => "signedIn",
        Ok(false) => "signedOut",
        Err(_) => "unknown",
    }
}

/// The file the CLI rewrites when it renews its token, when it keeps one in the account folder.
fn credential(dir: &Path, provider: &Provider) -> Option<std::path::PathBuf> {
    match provider {
        Provider::Claude => Some(dir.join(".credentials.json")),
        Provider::Gpt => Some(dir.join("auth.json")),
        // Antigravity keeps its token in the OS keychain, shared by every account folder.
        _ => None,
    }
}

/// One writer at a time: read, trim and append are one step.
static LOG_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Appends a line when the account's answer differs from the last one in the log.
fn record(root: &Path, a: &Account, result: &Result<bool, String>) {
    let _guard = LOG_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let path = root.join(LOG);
    let now = state(result);
    if last_state(&path, &a.id).as_deref() == Some(now) {
        return;
    }
    let modified = credential(&crate::config_dir_at(root, a), &a.provider)
        .and_then(|file| std::fs::metadata(file).ok())
        .and_then(|m| m.modified().ok())
        .map(|t| chrono::DateTime::<chrono::Utc>::from(t).to_rfc3339());
    let line = serde_json::json!({
        "at": chrono::Utc::now().to_rfc3339(),
        "account": a.id,
        "provider": a.provider,
        "state": now,
        // Never CLI output (it can carry the account email): Lumen's wording, or an OS spawn error.
        "detail": result.as_ref().err(),
        "credentialModified": modified,
    });
    trim(&path);
    let written = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .and_then(|mut file| {
            file.write_all(
                format!(
                    "{line}
"
                )
                .as_bytes(),
            )
        });
    if let Err(e) = written {
        eprintln!("lumen: cannot write {}: {e}", path.display());
    }
}

fn last_state(path: &Path, account: &str) -> Option<String> {
    let text = String::from_utf8_lossy(&std::fs::read(path).ok()?).into_owned();
    text.lines().rev().find_map(|line| {
        let v: serde_json::Value = serde_json::from_str(line).ok()?;
        (v["account"] == account).then(|| v["state"].as_str().map(str::to_owned))?
    })
}

fn trim(path: &Path) {
    let Ok(meta) = std::fs::metadata(path) else {
        return;
    };
    if meta.len() <= LOG_LIMIT {
        return;
    }
    if let Ok(bytes) = std::fs::read(path) {
        let text = String::from_utf8_lossy(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        let kept = lines[lines.len() / 2..].join("\n");
        if let Err(e) = std::fs::write(path, format!("{kept}\n")) {
            eprintln!("lumen: cannot trim {}: {e}", path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signed_out_requires_the_cli_own_words() {
        let claude = Provider::Claude;
        assert_eq!(
            verdict(
                &claude,
                false,
                br#"{"loggedIn":false,"authMethod":"none"}"#,
                b""
            ),
            Ok(false)
        );
        assert!(verdict(&claude, false, b"network error", b"").is_err());
        assert!(verdict(&claude, false, br#"{"loggedIn":false}"#, b"").is_err());
        assert_eq!(verdict(&claude, true, b"", b""), Ok(true));
        // Claude Code 2.1.327 with the one-year sign-in in CLAUDE_CODE_OAUTH_TOKEN (checked live).
        assert_eq!(
            verdict(
                &claude,
                true,
                br#"{"loggedIn":true,"authMethod":"oauth_token","apiProvider":"firstParty"}"#,
                b""
            ),
            Ok(true)
        );

        let codex = Provider::Gpt;
        assert_eq!(verdict(&codex, false, b"", b"Not logged in\n"), Ok(false));
        assert!(verdict(&codex, false, b"", b"Not logged in: network error").is_err());
        assert_eq!(verdict(&codex, true, b"Not logged in", b""), Ok(true));

        let agy = Provider::Antigravity;
        assert_eq!(
            verdict(&agy, false, b"", b"You are not logged into Antigravity.\n"),
            Ok(false)
        );
        // The CLI logs this while it is still loading the keychain token: not a sign-out.
        assert!(verdict(
            &agy,
            false,
            b"",
            b"error getting token source: You are not logged into Antigravity."
        )
        .is_err());
        assert!(verdict(&agy, false, b"quota exceeded", b"").is_err());
        assert!(verdict(
            &agy,
            false,
            b"",
            b"refresh failed (network): not logged into antigravity"
        )
        .is_err());
        assert_eq!(
            verdict(
                &agy,
                false,
                b"Error: You are not logged into Antigravity",
                b""
            ),
            Ok(false)
        );

        let go = Provider::Opencode;
        let listed = br#"[{"id":"opencode-go","name":"OpenCode Go","connections":[{"type":"credential","label":"OpenCode Go","method":"key"}]},{"id":"openrouter","connections":[]}]"#;
        assert_eq!(verdict(&go, true, listed, b""), Ok(true));
        assert_eq!(
            verdict(
                &go,
                true,
                br#"[{"id":"openrouter","connections":[{"type":"credential"}]}]"#,
                b""
            ),
            Ok(true),
            "a profile on another provider is signed in too"
        );
        assert_eq!(
            verdict(
                &go,
                true,
                br#"[{"id":"opencode-go","connections":[]}]"#,
                b""
            ),
            Ok(false)
        );
        assert!(verdict(&go, false, listed, b"").is_err());
        assert!(
            verdict(&go, true, br#"[{"id":"opencode-go"}]"#, b"").is_err(),
            "a changed schema is unknown, not a sign-out"
        );
        assert!(verdict(&go, true, b"Service unavailable", b"").is_err());
    }

    fn account(id: &str) -> Account {
        Account {
            id: id.into(),
            name: "Test".into(),
            provider: Provider::Gpt,
        }
    }

    #[test]
    fn the_log_records_changes_only_and_no_cli_output() {
        let root = crate::test_support::TempDir::new("lumen-logins");
        let a = account("a");
        std::fs::create_dir_all(root.join("accounts").join("a")).unwrap();
        std::fs::write(root.join("accounts").join("a").join("auth.json"), "{}").unwrap();
        record(&root, &a, &Ok(true));
        record(&root, &a, &Ok(true));
        record(&root, &account("b"), &Ok(true));
        record(&root, &a, &Err("Codex did not answer".into()));
        record(&root, &a, &Ok(false));
        let text = std::fs::read_to_string(root.join(LOG)).unwrap();
        let rows: Vec<serde_json::Value> = text
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        let states: Vec<_> = rows
            .iter()
            .filter(|r| r["account"] == "a")
            .map(|r| r["state"].as_str().unwrap())
            .collect();
        assert_eq!(states, ["signedIn", "unknown", "signedOut"]);
        assert!(rows[0]["credentialModified"].is_string());
        assert_eq!(rows[2]["detail"], "Codex did not answer");
    }

    #[test]
    fn one_call_per_account_at_a_time() {
        let first = begin("flight-a").expect("free");
        assert!(
            begin("flight-a").is_none(),
            "busy while the first call runs"
        );
        assert!(
            begin("flight-b").is_some(),
            "other accounts are independent"
        );
        assert!(busy("flight-a"));
        drop(first);
        assert!(!busy("flight-a"));
        assert!(begin("flight-a").is_some(), "free again once it ended");
    }

    #[tokio::test]
    async fn a_second_check_waits_its_turn_within_its_own_time() {
        let root = crate::test_support::TempDir::new("lumen-logins-turn");
        let a = Account {
            id: "turn-a".into(),
            name: "Test".into(),
            provider: Provider::Claude,
        };
        let held = begin(&a.id).unwrap();
        let started = std::time::Instant::now();
        let result = cli_status(&root, &a, Duration::from_millis(300)).await;
        let waited = started.elapsed();
        assert!(result.unwrap_err().contains("still answering"));
        assert!(
            waited >= Duration::from_millis(300),
            "it waited for the running call"
        );
        assert!(
            waited < Duration::from_secs(2),
            "but no longer than its own time"
        );
        drop(held);
    }

    #[test]
    fn the_log_keeps_its_newest_half() {
        let root = crate::test_support::TempDir::new("lumen-logins-trim");
        let path = root.join(LOG);
        let line = format!("{}\n", "x".repeat(1023));
        std::fs::write(&path, line.repeat(300)).unwrap();
        trim(&path);
        let size = std::fs::metadata(&path).unwrap().len();
        assert!(size <= LOG_LIMIT && size > 100 * 1024, "{size}");
    }
}
