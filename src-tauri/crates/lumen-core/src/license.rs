//! Lumen Pro licence, checked by the daemon against Polar (owner decisions of 10/12/2026 and
//! 11/12/2026): a key unlocks the Pro features on up to 4 PCs. The client only shows the status.
//!
//! - The key lives in the OS keychain, under this data directory's digest and a random instance
//!   id. The data directory keeps `license.json`: the instance, the Polar activation, the last
//!   result and its dates, never the key.
//! - Only Polar's public customer-portal endpoints are called. They take the key and Lumen's
//!   organization id, which are not secrets; no token ships with Lumen.
//! - Only a clear answer from Polar ends a licence. Anything else (no network, 5xx, a request
//!   Polar rejects, a reply that is not a licence) is no answer: Pro stays on for 14 days after
//!   the last successful check, then the status is "unverifiable", never "expired".
//! - Pro off (expired, revoked, unverifiable, or the 1.0 switch) only hides Pro features. Nothing
//!   here deletes user data.
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The 1.0 beta shows Pro and its activation screen. Sales open when the owner supplies the
/// public Polar identifiers and store address at build time; until then activation refuses
/// keys with "not on sale yet" and the client shows no purchase link.
const SHIPPED: bool = true;
#[cfg_attr(test, allow(dead_code))]
const SERVICE: &str = "io.github.andrea17982.lumen.license";
const FILE: &str = "license.json";
const API: &str = "https://api.polar.sh";
const API_VERSION: &str = "2026-10";

/// Lumen's Polar organization and License Keys benefit: public identifiers, not secrets.
/// Supplied by the release build environment so opening the store needs no code change.
fn store_ids() -> (&'static str, &'static str) {
    (
        option_env!("LUMEN_POLAR_ORGANIZATION_ID")
            .unwrap_or("")
            .trim(),
        option_env!("LUMEN_POLAR_BENEFIT_ID").unwrap_or("").trim(),
    )
}

/// Polar's API address. Production unless a test build names the sandbox API at compile time;
/// only the two official Polar hosts are accepted, so the variable cannot send keys elsewhere.
fn api_base() -> String {
    option_env!("LUMEN_POLAR_API_BASE")
        .and_then(checked_api_base)
        .unwrap_or_else(|| API.to_string())
}

fn checked_api_base(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    let polar = matches!(
        url.host_str(),
        Some("api.polar.sh" | "sandbox-api.polar.sh")
    );
    (url.scheme() == "https"
        && polar
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none())
    .then(|| url.as_str().trim_end_matches('/').to_string())
}

/// The public store page, only when it is an HTTPS address without credentials. A debug build
/// under the test harness may point it at a fixture URL named by `LUMEN_TEST_PURCHASE_URL`.
fn purchase_url() -> Option<String> {
    #[cfg(debug_assertions)]
    {
        // A harness run that names a test URL (even an empty one) never falls back to a
        // production build-time address.
        match std::env::var("LUMEN_TEST_PURCHASE_URL") {
            Ok(value) => return checked_purchase_url(&value),
            Err(_) if test_base().is_some() => return None,
            Err(_) => {}
        }
    }
    option_env!("LUMEN_POLAR_PURCHASE_URL").and_then(checked_purchase_url)
}

fn checked_purchase_url(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw.trim()).ok()?;
    (url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then(|| url.as_str().to_string())
}
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Pro stays on this long after the last successful check while Polar gives no answer.
const GRACE_MS: i64 = 14 * DAY_MS;
/// A successful check is repeated daily; one without an answer, or a local failure, hourly.
const RECHECK_MS: i64 = DAY_MS;
const RETRY_MS: i64 = 60 * 60 * 1000;
const TICK: Duration = Duration::from_secs(10 * 60);
/// Polar's answers are small; anything larger is not Polar.
const MAX_REPLY: usize = 256 * 1024;
const MAX_KEY: usize = 128;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum State {
    #[default]
    Free,
    Pro,
    Expired,
    Revoked,
    Unverifiable,
}

/// Something the user should know beyond the state; the client words it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Problem {
    /// `license.json` exists but cannot be read.
    Record,
    /// The key is missing from the OS keychain, or the keychain cannot be read.
    Keychain,
    /// This PC was removed from the key in Polar's customer portal; the key itself works.
    Detached,
    /// A PC slot may still be taken by this PC: free it in the customer portal.
    Slot,
}

/// What `license.json` keeps. The key itself is only in the keychain.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored {
    instance: String,
    activation: String,
    /// The last four characters of the key, to recognise it in Settings.
    key_hint: String,
    state: State,
    expires_at: Option<i64>,
    /// The last time Polar confirmed the key.
    verified_at: Option<i64>,
    /// The last time Lumen asked, whatever the answer.
    checked_at: Option<i64>,
    /// The last check got no answer from Polar.
    #[serde(default)]
    unreachable: bool,
    /// Polar still grants the key, but not this PC's activation.
    #[serde(default)]
    detached: bool,
}

/// `license_status`, every licence command and the `lumen:license` event.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Status {
    /// The 1.0 switch: false hides everything about Pro.
    available: bool,
    state: State,
    /// Pro features are on: available and state `pro`.
    active: bool,
    key_hint: Option<String>,
    expires_at: Option<i64>,
    verified_at: Option<i64>,
    checked_at: Option<i64>,
    /// While Polar gives no answer: Pro stays on until then.
    offline_until: Option<i64>,
    problem: Option<Problem>,
    purchase_url: Option<String>,
}

/// The one switch every Pro feature asks (none has shipped yet).
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn pro_active(root: &Path) -> bool {
    status(root).active
}

pub(crate) fn available() -> bool {
    SHIPPED || test_preview()
}

/// Under the test harness, a debug build can show Pro, but only against the loopback fixture.
#[cfg(debug_assertions)]
fn test_preview() -> bool {
    std::env::var("LUMEN_TEST_PRO").as_deref() == Ok("1") && test_base().is_some()
}
#[cfg(not(debug_assertions))]
fn test_preview() -> bool {
    false
}

/// Where the licence is checked: Polar, or in a debug build under the test harness a loopback
/// fixture of it.
#[derive(Clone)]
struct Polar {
    base: String,
    organization: String,
    benefit: String,
}
fn endpoint() -> Polar {
    #[cfg(debug_assertions)]
    if let Some(base) = test_base() {
        return Polar {
            base,
            organization: TEST_ORGANIZATION.into(),
            benefit: TEST_BENEFIT.into(),
        };
    }
    let (organization, benefit) = store_ids();
    Polar {
        base: api_base(),
        organization: organization.into(),
        benefit: benefit.into(),
    }
}
#[cfg(debug_assertions)]
const TEST_ORGANIZATION: &str = "00000000-0000-4000-8000-00000000a001";
#[cfg(debug_assertions)]
const TEST_BENEFIT: &str = "00000000-0000-4000-8000-00000000b001";
#[cfg(debug_assertions)]
fn test_base() -> Option<String> {
    std::env::var_os("LUMEN_TEST_DATA_DIR")?;
    fixture_base(&std::env::var("LUMEN_TEST_LICENSE_BASE").ok()?)
}
/// Only `http://127.0.0.1:<port>/`, nothing more.
#[cfg(debug_assertions)]
fn fixture_base(raw: &str) -> Option<String> {
    let url = reqwest::Url::parse(raw).ok()?;
    let local = url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1")
        && url.port().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    local.then(|| url.as_str().trim_end_matches('/').to_string())
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

// ---------- problems not kept in the record ----------

static PROBLEMS: std::sync::LazyLock<Mutex<HashMap<PathBuf, Problem>>> =
    std::sync::LazyLock::new(Default::default);

fn set_problem(root: &Path, problem: Option<Problem>) {
    if let Ok(mut map) = PROBLEMS.lock() {
        match problem {
            Some(p) => map.insert(root.to_path_buf(), p),
            None => map.remove(root),
        };
    }
}
fn problem(root: &Path) -> Option<Problem> {
    PROBLEMS.lock().ok()?.get(root).copied()
}

// ---------- local record ----------

/// `Ok(None)` only when there is no record; a record that cannot be read is an error, never
/// "no licence": that would let a new activation orphan the old key and its PC slot.
fn load(root: &Path) -> Result<Option<Stored>, String> {
    match std::fs::read_to_string(root.join(FILE)) {
        Ok(text) => serde_json::from_str(&text)
            .map(Some)
            .map_err(|e| format!("The Lumen Pro record is damaged: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Cannot read the Lumen Pro record: {e}")),
    }
}

/// The instance and activation of a damaged record, when they can still be read.
fn salvage(root: &Path) -> Option<(String, String)> {
    let text = std::fs::read_to_string(root.join(FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    let instance = value["instance"].as_str()?;
    uuid::Uuid::parse_str(instance).ok()?;
    Some((instance.into(), value["activation"].as_str()?.into()))
}

fn save(root: &Path, stored: &Stored) -> Result<(), String> {
    use std::io::Write;
    let text = serde_json::to_vec_pretty(stored).map_err(|e| e.to_string())?;
    let partial = root.join(format!("{FILE}.partial"));
    let written = std::fs::File::create(&partial)
        .and_then(|mut f| f.write_all(&text).and_then(|()| f.sync_all()))
        .and_then(|()| std::fs::rename(&partial, root.join(FILE)));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&partial);
        format!("Cannot save the Lumen Pro status: {e}")
    })
}

fn remove_record(root: &Path) -> Result<(), String> {
    match std::fs::remove_file(root.join(FILE)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Cannot remove the Lumen Pro status: {e}")),
    }
}

/// The stored result as it stands now. Time alone can end the offline grace, never a licence:
/// past a known end date, or with a clock earlier than the last check, Lumen cannot tell, so
/// the status is "unverifiable" until Polar answers.
fn current(stored: &Stored, at: i64) -> State {
    let unconfirmed = stored
        .verified_at
        .is_none_or(|v| v > at || at.saturating_sub(v) > GRACE_MS);
    let dated = stored.expires_at.is_some_and(|e| e <= at);
    match stored.state {
        State::Pro if unconfirmed || dated => State::Unverifiable,
        state => state,
    }
}

fn status_of(stored: Option<&Stored>, at: i64, problem: Option<Problem>) -> Status {
    let available = available();
    let state = stored.map_or(State::Free, |s| current(s, at));
    let offline_until = stored
        .filter(|s| state == State::Pro && s.unreachable)
        .and_then(|s| s.verified_at)
        .map(|v| v.saturating_add(GRACE_MS));
    let detached = stored
        .is_some_and(|s| s.detached)
        .then_some(Problem::Detached);
    Status {
        available,
        state,
        active: available && state == State::Pro,
        key_hint: stored.map(|s| s.key_hint.clone()),
        expires_at: stored.and_then(|s| s.expires_at),
        verified_at: stored.and_then(|s| s.verified_at),
        checked_at: stored.and_then(|s| s.checked_at),
        offline_until,
        problem: problem.or(detached),
        purchase_url: purchase_url(),
    }
}

pub(crate) fn status(root: &Path) -> Status {
    match load(root) {
        Ok(stored) => status_of(stored.as_ref(), now(), problem(root)),
        // A record that cannot be read: Pro off, and a way out (Deactivate) in the client.
        Err(_) => Status {
            state: State::Unverifiable,
            ..status_of(None, now(), Some(Problem::Record))
        },
    }
}

// ---------- keychain ----------

/// The key, overwritten when it goes out of scope (best effort: copies made by JSON encoding
/// and the HTTP client are not reachable).
struct Secret(String);
impl Drop for Secret {
    fn drop(&mut self) {
        crate::claude_token::wipe(std::mem::take(&mut self.0));
    }
}

/// The keychain account: this data directory's digest and the instance, so a copied record can
/// never reach another data directory's key.
fn account(root: &Path, instance: &str) -> Result<String, String> {
    use sha2::Digest;
    uuid::Uuid::parse_str(instance).map_err(|_| "Invalid Lumen Pro instance")?;
    let canonical = dunce::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let digest = sha2::Sha256::digest(canonical.to_string_lossy().as_bytes());
    let short: String = digest[..8].iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!("{short}-{instance}"))
}

/// Harness daemons keep their keys apart from the installed Lumen's.
#[cfg(not(test))]
fn service() -> String {
    #[cfg(debug_assertions)]
    if std::env::var_os("LUMEN_TEST_DATA_DIR").is_some() {
        return format!("{SERVICE}.test");
    }
    SERVICE.into()
}
#[cfg(not(test))]
fn entry(root: &Path, instance: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(&service(), &account(root, instance)?)
        .map_err(|_| "OS keychain unavailable".into())
}
#[cfg(not(test))]
fn key_set(root: &Path, instance: &str, key: &str) -> Result<(), String> {
    entry(root, instance)?
        .set_password(key)
        .map_err(|_| "Cannot save the Lumen Pro key in the OS keychain".into())
}
#[cfg(not(test))]
fn key_get(root: &Path, instance: &str) -> Result<Option<Secret>, String> {
    match entry(root, instance)?.get_password() {
        Ok(key) => Ok(Some(Secret(key))),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(_) => Err("Cannot read the Lumen Pro key from the OS keychain".into()),
    }
}
#[cfg(not(test))]
fn key_delete(root: &Path, instance: &str) -> Result<(), String> {
    match entry(root, instance)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err("Cannot remove the Lumen Pro key from the OS keychain".into()),
    }
}
// Unit tests never touch the real keychain. A key containing KEYCHAIN-FAILS fails to save; a
// record whose activation is `act-unreadable` fails to read.
#[cfg(test)]
static TEST_KEYCHAIN: std::sync::LazyLock<Mutex<HashMap<String, String>>> =
    std::sync::LazyLock::new(Default::default);
#[cfg(test)]
fn key_set(root: &Path, instance: &str, key: &str) -> Result<(), String> {
    if key.contains("KEYCHAIN-FAILS") {
        return Err("Cannot save the Lumen Pro key in the OS keychain".into());
    }
    let account = account(root, instance)?;
    TEST_KEYCHAIN.lock().unwrap().insert(account, key.into());
    Ok(())
}
#[cfg(test)]
fn key_get(root: &Path, instance: &str) -> Result<Option<Secret>, String> {
    if load(root)
        .ok()
        .flatten()
        .is_some_and(|s| s.activation == "act-unreadable")
    {
        return Err("Cannot read the Lumen Pro key from the OS keychain".into());
    }
    let account = account(root, instance)?;
    Ok(TEST_KEYCHAIN
        .lock()
        .unwrap()
        .get(&account)
        .cloned()
        .map(Secret))
}
#[cfg(test)]
fn key_delete(root: &Path, instance: &str) -> Result<(), String> {
    let account = account(root, instance)?;
    TEST_KEYCHAIN.lock().unwrap().remove(&account);
    Ok(())
}

// ---------- Polar ----------

/// What a call to Polar ended with. Refusals count only with Polar's error shape; anything else
/// (network, timeout, 5xx, 429, a redirect, an HTML page) is `Unreachable`.
#[derive(Debug, PartialEq)]
enum Reply {
    Ok(serde_json::Value),
    /// 2xx with an empty body (deactivate answers 204).
    Done,
    NotFound(String),
    Refused(String),
    /// 400 or 422: Polar rejected the request itself, which says nothing about the key.
    Invalid(String),
    Unreachable(String),
}

/// HTTPS only; a debug build also reaches a loopback fixture over plain HTTP.
fn client(base: &str) -> Result<reqwest::Client, String> {
    let fixture = cfg!(debug_assertions) && base.starts_with("http://127.0.0.1:");
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .https_only(!fixture)
        .build()
        .map_err(|_| "HTTPS client unavailable".into())
}

async fn post(base: &str, path: &str, body: serde_json::Value) -> Reply {
    let http = match client(base) {
        Ok(http) => http,
        Err(e) => return Reply::Unreachable(e),
    };
    let sent = http
        .post(format!("{base}/v1/customer-portal/license-keys/{path}"))
        .header("Polar-Version", API_VERSION)
        .json(&body)
        .send()
        .await;
    let mut response = match sent {
        Ok(response) => response,
        // reqwest errors may name the URL, never the body: the key is not in them.
        Err(e) => return Reply::Unreachable(e.without_url().to_string()),
    };
    let code = response.status().as_u16();
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) if bytes.len() + chunk.len() <= MAX_REPLY => {
                bytes.extend_from_slice(&chunk)
            }
            Ok(Some(_)) => return Reply::Unreachable("Reply too large".into()),
            Ok(None) => break,
            Err(e) => return Reply::Unreachable(e.without_url().to_string()),
        }
    }
    let json = serde_json::from_slice::<serde_json::Value>(&bytes).ok();
    // Polar's errors are `{"error": "...", "detail": "..."}`; a page without it is not Polar.
    let polar_error = json.as_ref().filter(|v| v["error"].is_string()).map(|v| {
        v["detail"]
            .as_str()
            .unwrap_or("")
            .chars()
            .take(300)
            .collect()
    });
    match (code, json, polar_error) {
        (200..=299, _, _) if bytes.iter().all(u8::is_ascii_whitespace) => Reply::Done,
        (200..=299, Some(value), _) => Reply::Ok(value),
        (404, _, Some(detail)) => Reply::NotFound(detail),
        (403, _, Some(detail)) => Reply::Refused(detail),
        (400 | 422, _, detail) => Reply::Invalid(detail.unwrap_or_default()),
        _ => Reply::Unreachable(format!("The license service answered {code}")),
    }
}

/// What a validation says about the key.
#[derive(Debug, PartialEq)]
enum Verdict {
    Granted { expires_at: Option<i64> },
    Ended { expired: bool },
    NoAnswer(String),
}

fn verdict(reply: &Reply, polar: &Polar) -> Verdict {
    match reply {
        Reply::Ok(key) => {
            let benefit = key["benefit_id"].as_str();
            if benefit.is_some_and(|b| b != polar.benefit) {
                return Verdict::NoAnswer("A reply for another product".into());
            }
            match key["status"].as_str() {
                Some("granted") => {
                    let expires_at = match &key["expires_at"] {
                        serde_json::Value::Null => None,
                        value => {
                            match chrono::DateTime::parse_from_rfc3339(value.as_str().unwrap_or(""))
                            {
                                Ok(d) => Some(d.timestamp_millis()),
                                Err(_) => return Verdict::NoAnswer("An unreadable date".into()),
                            }
                        }
                    };
                    Verdict::Granted { expires_at }
                }
                Some("revoked" | "disabled") => Verdict::Ended { expired: false },
                _ => Verdict::NoAnswer("A reply that is not a licence".into()),
            }
        }
        // Polar answers 404 for an unknown, revoked, disabled or expired key, and says which in
        // `detail`: the word is a heuristic, a dated key is recognised by its date too.
        Reply::NotFound(detail) => Verdict::Ended {
            expired: detail.to_ascii_lowercase().contains("expired"),
        },
        Reply::Refused(detail) => Verdict::NoAnswer(format!("Refused: {detail}")),
        Reply::Invalid(detail) => Verdict::NoAnswer(format!("Request rejected: {detail}")),
        Reply::Done => Verdict::NoAnswer("An empty reply".into()),
        Reply::Unreachable(e) => Verdict::NoAnswer(e.clone()),
    }
}

/// A validation's outcome on the stored licence. Pure, so every path is testable.
fn apply(mut stored: Stored, verdict: &Verdict, at: i64) -> Stored {
    stored.checked_at = Some(at);
    match verdict {
        Verdict::Granted { expires_at } => {
            stored.unreachable = false;
            stored.detached = false;
            stored.expires_at = *expires_at;
            stored.verified_at = Some(at);
            let ended = expires_at.is_some_and(|e| e <= at);
            stored.state = if ended { State::Expired } else { State::Pro };
        }
        Verdict::Ended { expired } => {
            stored.unreachable = false;
            let dated = stored.expires_at.is_some_and(|e| e <= at);
            stored.state = if *expired || dated {
                State::Expired
            } else {
                State::Revoked
            };
        }
        // An expired or revoked key stays so until Polar says otherwise.
        Verdict::NoAnswer(_) => {
            stored.unreachable = true;
            if matches!(stored.state, State::Pro | State::Unverifiable) {
                let pro = Stored {
                    state: State::Pro,
                    ..stored.clone()
                };
                stored.state = current(&pro, at);
            }
        }
    }
    stored
}

fn validate_body(key: &str, activation: Option<&str>, polar: &Polar) -> serde_json::Value {
    let mut body = serde_json::json!({
        "key": key,
        "organization_id": polar.organization,
        "benefit_id": polar.benefit,
    });
    if let Some(activation) = activation {
        body["activation_id"] = activation.into();
    }
    body
}

/// The key as typed or pasted: trimmed, short, and only the characters Polar keys use.
fn normalize(key: &str) -> Result<Secret, String> {
    let key = key.trim();
    let valid = !key.is_empty()
        && key.len() <= MAX_KEY
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    valid
        .then(|| Secret(key.to_string()))
        .ok_or_else(|| "This is not a Lumen Pro key".to_string())
}

fn hint(key: &str) -> String {
    let tail: Vec<char> = key.chars().rev().take(4).collect();
    tail.into_iter().rev().collect()
}

fn label(instance: &str) -> String {
    let os = match std::env::consts::OS {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        other => other,
    };
    format!("Lumen on {os} ({})", &instance[..8])
}

const UNREACHABLE: &str =
    "Lumen cannot reach the license service. Check the connection and try again.";
const SLOT: &str =
    "This PC may still count as one of the 4: remove it in the Polar customer portal.";

// One licence operation at a time per process: the daemon owns one data directory.
static BUSY: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn ensure_available() -> Result<(), String> {
    if available() {
        Ok(())
    } else {
        Err("Lumen Pro is not available yet".into())
    }
}

/// Gives a PC slot back after a failed activation. Returns the reason the activation failed,
/// saying so when the slot could not be freed.
async fn release(polar: &Polar, key: &str, activation: &str, reason: String) -> String {
    let body = serde_json::json!({
        "key": key,
        "organization_id": polar.organization,
        "activation_id": activation,
    });
    match post(&polar.base, "deactivate", body).await {
        Reply::Done | Reply::Ok(_) | Reply::NotFound(_) => reason,
        other => {
            eprintln!("Lumen: a Lumen Pro activation was not released: {other:?}");
            format!("{reason}. {SLOT}")
        }
    }
}

async fn activate_in(root: &Path, polar: &Polar, key: &str) -> Result<Status, String> {
    let key = normalize(key)?;
    if polar.organization.trim().is_empty() || polar.benefit.trim().is_empty() {
        return Err("Lumen Pro is not on sale yet".into());
    }
    let _busy = BUSY.lock().await;
    match load(root) {
        Ok(None) => {}
        Ok(Some(_)) => return Err("Deactivate the current key first".into()),
        Err(_) => {
            return Err(
                "The Lumen Pro record on this PC cannot be read. Deactivate it first.".into(),
            )
        }
    }
    let instance = uuid::Uuid::new_v4().to_string();
    let activated = post(
        &polar.base,
        "activate",
        serde_json::json!({"key": key.0, "organization_id": polar.organization, "label": label(&instance)}),
    )
    .await;
    let activation = match activated {
        Reply::Ok(value) => match value["id"].as_str().filter(|id| !id.is_empty()) {
            Some(id) => id.to_string(),
            None => return Err(format!("Unexpected reply from the license service. {SLOT}")),
        },
        Reply::NotFound(_) | Reply::Invalid(_) => return Err("This key is not valid".into()),
        Reply::Refused(_) => {
            return Err("This key cannot be activated: it is already on 4 PCs, or it is no longer active. Deactivate it on another PC first.".into())
        }
        // Polar may have registered the PC before the reply was lost.
        Reply::Done | Reply::Unreachable(_) => return Err(format!("{UNREACHABLE} {SLOT}")),
    };
    match commit(root, polar, &key.0, &instance, &activation).await {
        Ok(stored) => {
            set_problem(root, None);
            Ok(status_of(Some(&stored), now(), None))
        }
        Err(reason) => Err(release(polar, &key.0, &activation, reason).await),
    }
}

/// After Polar registered the PC: check the benefit, then keep the key and the record. Any
/// error here means the caller gives the slot back.
async fn commit(
    root: &Path,
    polar: &Polar,
    key: &str,
    instance: &str,
    activation: &str,
) -> Result<Stored, String> {
    // The benefit check: a Polar key for another product must not unlock Pro.
    let checked = post(
        &polar.base,
        "validate",
        validate_body(key, Some(activation), polar),
    )
    .await;
    let at = now();
    let fresh = Stored {
        instance: instance.into(),
        activation: activation.into(),
        key_hint: hint(key),
        state: State::Pro,
        expires_at: None,
        // Not verified until the benefit check answers: without it the status is
        // "unverifiable" (Pro off) and the periodic check asks again within the hour.
        verified_at: None,
        checked_at: Some(at),
        unreachable: true,
        detached: false,
    };
    let stored = match verdict(&checked, polar) {
        Verdict::Ended { .. } => {
            return Err("This key is not a Lumen Pro key, or it is no longer active".into())
        }
        Verdict::Granted { expires_at } if expires_at.is_some_and(|e| e <= at) => {
            return Err("This key is no longer active".into())
        }
        granted @ Verdict::Granted { .. } => apply(fresh, &granted, at),
        Verdict::NoAnswer(e) => {
            eprintln!("Lumen: the new Lumen Pro key is not checked yet: {e}");
            Stored {
                state: State::Unverifiable,
                ..fresh
            }
        }
    };
    key_set(root, instance, key)?;
    if let Err(e) = save(root, &stored) {
        return Err(match key_delete(root, instance) {
            Ok(()) => e,
            Err(k) => format!("{e}. {k}"),
        });
    }
    Ok(stored)
}

/// Frees this PC's slot and forgets the key. `force` forgets it here even when Polar cannot
/// confirm, and says the slot may still be taken.
async fn deactivate_in(root: &Path, polar: &Polar, force: bool) -> Result<Status, String> {
    let _busy = BUSY.lock().await;
    let (instance, activation) = match load(root) {
        Ok(None) => {
            set_problem(root, None);
            return Ok(status_of(None, now(), None));
        }
        Ok(Some(s)) => (s.instance, s.activation),
        Err(e) => match salvage(root) {
            Some(found) => found,
            // Nothing left to free with: keep the damaged file aside for the record.
            None => {
                eprintln!("Lumen: {e}");
                std::fs::rename(root.join(FILE), root.join(format!("{FILE}.damaged")))
                    .map_err(|e| format!("Cannot move the damaged Lumen Pro record: {e}"))?;
                set_problem(root, Some(Problem::Slot));
                return Ok(status_of(None, now(), Some(Problem::Slot)));
            }
        },
    };
    let key = match key_get(root, &instance) {
        Ok(key) => key,
        Err(e) if !force => {
            return Err(format!("{e}. Use Remove from this PC to forget it anyway."))
        }
        Err(_) => None,
    };
    // Without the key Polar cannot be asked: the customer portal frees the slot.
    let mut freed = false;
    if let Some(key) = &key {
        let body = serde_json::json!({
            "key": key.0,
            "organization_id": polar.organization,
            "activation_id": activation,
        });
        match post(&polar.base, "deactivate", body).await {
            // Already gone (revoked, or removed in the customer portal): nothing to free.
            Reply::Done | Reply::Ok(_) | Reply::NotFound(_) => freed = true,
            _ if force => {}
            Reply::Unreachable(_) => {
                return Err(format!(
                    "{UNREACHABLE} The key stays on this PC until it is deactivated, or use Remove from this PC."
                ))
            }
            Reply::Refused(_) | Reply::Invalid(_) => {
                return Err("The license service did not deactivate this PC. Use Remove from this PC, then free it in the Polar customer portal.".into())
            }
        }
    }
    // The keychain first, so a failure never leaves a key without its record. Remove from
    // this PC must still work with a broken keychain: the record goes regardless.
    match key_delete(root, &instance) {
        Ok(()) => {}
        Err(e) if force => eprintln!("Lumen: the licence key stays in the OS keychain: {e}"),
        Err(e) => return Err(e),
    }
    remove_record(root)?;
    let problem = (!freed).then_some(Problem::Slot);
    set_problem(root, problem);
    Ok(status_of(None, now(), problem))
}

/// Asks Polar about the stored key now. A missing keychain entry is reported, never guessed.
async fn refresh_in(root: &Path, polar: &Polar) -> Result<Status, String> {
    let _busy = BUSY.lock().await;
    let Some(stored) = load(root)? else {
        return Ok(status_of(None, now(), problem(root)));
    };
    let key = match key_get(root, &stored.instance) {
        Ok(Some(key)) => key,
        Ok(None) => {
            set_problem(root, Some(Problem::Keychain));
            return Err("The Lumen Pro key is no longer in the OS keychain. Deactivate it and enter it again.".into());
        }
        Err(e) => {
            set_problem(root, Some(Problem::Keychain));
            return Err(e);
        }
    };
    let reply = post(
        &polar.base,
        "validate",
        validate_body(&key.0, Some(&stored.activation), polar),
    )
    .await;
    let mut found = verdict(&reply, polar);
    let mut detached = false;
    // A 404 for this activation may only mean the PC was removed in the customer portal: ask
    // about the key alone before calling it revoked.
    if found == (Verdict::Ended { expired: false }) && matches!(reply, Reply::NotFound(_)) {
        let alone = post(&polar.base, "validate", validate_body(&key.0, None, polar)).await;
        if let Verdict::Granted { .. } = verdict(&alone, polar) {
            detached = true;
            found = Verdict::Ended { expired: false };
        }
    }
    if let Verdict::NoAnswer(e) = &found {
        eprintln!("Lumen: the Lumen Pro check got no answer: {e}");
    }
    let at = now();
    let mut next = apply(stored, &found, at);
    next.detached = detached;
    save(root, &next)?;
    set_problem(root, None);
    Ok(status_of(Some(&next), at, None))
}

fn due(stored: &Stored, at: i64) -> bool {
    let wait = if stored.unreachable {
        RETRY_MS
    } else {
        RECHECK_MS
    };
    // A check dated in the future (clock moved back) is done again.
    stored
        .checked_at
        .is_none_or(|c| c > at || at.saturating_sub(c) >= wait)
}

fn announce(app: &crate::host::EventHub, status: &Status) {
    if let Err(e) = app.emit("lumen:license", status) {
        eprintln!("Lumen: the Lumen Pro status was not announced: {e}");
    }
}

/// Checks the key soon after start and then daily (hourly without an answer or after a local
/// failure), and announces every change of status, including the end of the offline grace.
pub(crate) fn start(app: crate::host::EventHub, core: &Arc<crate::Core>) {
    if !available() {
        return;
    }
    let core = core.clone();
    tokio::spawn(async move {
        let mut last = status(&core.root);
        let mut wait = Duration::from_secs(30);
        let mut retry_at = i64::MIN;
        loop {
            tokio::time::sleep(wait).await;
            wait = TICK;
            if core.stopping.load(std::sync::atomic::Ordering::SeqCst) {
                return;
            }
            let at = now();
            if at >= retry_at && load(&core.root).ok().flatten().is_some_and(|s| due(&s, at)) {
                if let Err(e) = refresh_in(&core.root, &endpoint()).await {
                    eprintln!("Lumen: the Lumen Pro check failed: {e}");
                    retry_at = at.saturating_add(RETRY_MS);
                }
            }
            let next = status(&core.root);
            if next != last {
                announce(&app, &next);
                last = next;
            }
        }
    });
}

#[crate::command]
fn license_status(core: crate::CoreRef<'_>) -> Result<Status, String> {
    Ok(status(&core.root))
}

/// The verified purchase page the shell may open; no URL ever comes from the page.
#[crate::command]
fn license_purchase_url() -> Result<String, String> {
    ensure_available()?;
    purchase_url().ok_or_else(|| "Lumen Pro is not on sale yet".into())
}

#[crate::command]
async fn license_activate(
    app: crate::host::EventHub,
    core: crate::CoreRef<'_>,
    key: String,
) -> Result<Status, String> {
    let key = Secret(key);
    ensure_available()?;
    let status = activate_in(&core.root, &endpoint(), &key.0).await?;
    announce(&app, &status);
    Ok(status)
}

#[crate::command]
async fn license_deactivate(
    app: crate::host::EventHub,
    core: crate::CoreRef<'_>,
    force: Option<bool>,
) -> Result<Status, String> {
    ensure_available()?;
    let status = deactivate_in(&core.root, &endpoint(), force.unwrap_or(false)).await?;
    announce(&app, &status);
    Ok(status)
}

#[crate::command]
async fn license_refresh(
    app: crate::host::EventHub,
    core: crate::CoreRef<'_>,
) -> Result<Status, String> {
    ensure_available()?;
    let result = refresh_in(&core.root, &endpoint()).await;
    // A failed check can still change what Settings shows (a lost key): announce either way.
    let status = status(&core.root);
    announce(&app, &status);
    result.map(|_| status)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{extract::State as Extract, http::StatusCode, routing::post as route, Json, Router};

    const KEY: &str = "LUMEN-1C285B2D-6CE6-4BC7-B8BE-ADB6A7E304DA";
    const T0: i64 = 1_800_000_000_000;

    fn stored(state: State) -> Stored {
        Stored {
            instance: uuid::Uuid::new_v4().to_string(),
            activation: "act-1".into(),
            key_hint: "04DA".into(),
            state,
            expires_at: None,
            verified_at: Some(T0),
            checked_at: Some(T0),
            unreachable: false,
            detached: false,
        }
    }
    fn test_polar() -> Polar {
        Polar {
            base: "http://127.0.0.1:1".into(),
            organization: "org-1".into(),
            benefit: "benefit-1".into(),
        }
    }
    fn granted_json() -> serde_json::Value {
        serde_json::json!({"status": "granted", "benefit_id": "benefit-1", "expires_at": null})
    }

    // ---------- the decision, without a network ----------

    #[test]
    fn a_granted_key_is_pro_and_its_date_is_kept() {
        let reply = Reply::Ok(
            serde_json::json!({"status": "granted", "expires_at": "2027-12-11T10:00:00Z"}),
        );
        let next = apply(
            stored(State::Unverifiable),
            &verdict(&reply, &test_polar()),
            T0 + DAY_MS,
        );
        assert_eq!(next.state, State::Pro);
        assert_eq!(next.verified_at, Some(T0 + DAY_MS));
        let date = chrono::DateTime::parse_from_rfc3339("2027-12-11T10:00:00Z").unwrap();
        assert_eq!(next.expires_at, Some(date.timestamp_millis()));
        assert!(!next.unreachable);
    }

    #[test]
    fn only_a_clear_licence_reply_counts() {
        let polar = test_polar();
        for body in [
            serde_json::json!({}),
            serde_json::json!(null),
            serde_json::json!([]),
            serde_json::json!({"status": "pending"}),
            serde_json::json!({"status": "granted", "benefit_id": "another"}),
            serde_json::json!({"status": "granted", "expires_at": "2027-12-11"}),
        ] {
            let found = verdict(&Reply::Ok(body.clone()), &polar);
            assert!(matches!(found, Verdict::NoAnswer(_)), "{body}");
            let next = apply(stored(State::Pro), &found, T0 + DAY_MS);
            assert_eq!(
                next.verified_at,
                Some(T0),
                "{body} must not count as a check"
            );
            assert_eq!(next.state, State::Pro);
        }
        assert_eq!(
            verdict(
                &Reply::Ok(serde_json::json!({"status": "disabled"})),
                &polar
            ),
            Verdict::Ended { expired: false }
        );
        assert_eq!(
            verdict(&Reply::Ok(serde_json::json!({"status": "revoked"})), &polar),
            Verdict::Ended { expired: false }
        );
    }

    #[test]
    fn a_rejected_request_or_a_refusal_is_not_a_revocation() {
        let polar = test_polar();
        for reply in [
            Reply::Invalid("body.benefit_id: field required".into()),
            Reply::Refused("Not permitted".into()),
            Reply::Done,
            Reply::Unreachable("timeout".into()),
        ] {
            let next = apply(stored(State::Pro), &verdict(&reply, &polar), T0 + DAY_MS);
            assert_eq!(next.state, State::Pro, "{reply:?}");
            assert!(next.unreachable);
        }
    }

    #[test]
    fn a_granted_key_past_its_date_is_expired() {
        let reply = Reply::Ok(
            serde_json::json!({"status": "granted", "expires_at": "2020-01-01T00:00:00Z"}),
        );
        assert_eq!(
            apply(stored(State::Pro), &verdict(&reply, &test_polar()), T0).state,
            State::Expired
        );
    }

    #[test]
    fn polar_refusing_the_key_revokes_or_expires_it() {
        let polar = test_polar();
        let gone = verdict(&Reply::NotFound("License key not found".into()), &polar);
        assert_eq!(apply(stored(State::Pro), &gone, T0).state, State::Revoked);
        let expired = verdict(&Reply::NotFound("License key has expired".into()), &polar);
        assert_eq!(
            apply(stored(State::Pro), &expired, T0).state,
            State::Expired
        );
        // A known date in the past makes a refusal an expiry.
        let dated = Stored {
            expires_at: Some(T0 - 1),
            ..stored(State::Pro)
        };
        assert_eq!(apply(dated, &gone, T0).state, State::Expired);
    }

    #[test]
    fn offline_keeps_pro_for_fourteen_days_then_unverifiable_never_expired() {
        let down = Verdict::NoAnswer("timeout".into());
        let inside = apply(stored(State::Pro), &down, T0 + GRACE_MS);
        assert_eq!(inside.state, State::Pro);
        assert!(inside.unreachable);
        assert_eq!(
            inside.verified_at,
            Some(T0),
            "a failed check is not a verification"
        );
        let status = status_of(Some(&inside), T0 + GRACE_MS, None);
        assert_eq!(status.state, State::Pro);
        assert_eq!(status.offline_until, Some(T0 + GRACE_MS));
        let after = apply(inside, &down, T0 + GRACE_MS + 1);
        assert_eq!(after.state, State::Unverifiable);
        let back = apply(
            after,
            &Verdict::Granted { expires_at: None },
            T0 + 20 * DAY_MS,
        );
        assert_eq!(back.state, State::Pro);
    }

    #[test]
    fn offline_never_turns_an_ended_key_back_on() {
        let down = Verdict::NoAnswer("dns".into());
        assert_eq!(
            apply(stored(State::Revoked), &down, T0).state,
            State::Revoked
        );
        assert_eq!(
            apply(stored(State::Expired), &down, T0).state,
            State::Expired
        );
    }

    #[test]
    fn time_alone_only_ends_the_grace() {
        let pro = stored(State::Pro);
        assert_eq!(current(&pro, T0 + GRACE_MS), State::Pro);
        assert_eq!(current(&pro, T0 + GRACE_MS + 1), State::Unverifiable);
        // Past a known end date without Polar's word: unverifiable, not expired.
        let dated = Stored {
            expires_at: Some(T0 + DAY_MS),
            ..stored(State::Pro)
        };
        assert_eq!(current(&dated, T0 + DAY_MS), State::Unverifiable);
        // Never checked, or a clock moved back before the last check.
        assert_eq!(
            current(
                &Stored {
                    verified_at: None,
                    ..stored(State::Pro)
                },
                T0
            ),
            State::Unverifiable
        );
        assert_eq!(current(&pro, T0 - 1), State::Unverifiable);
        // Values from a hand-edited file never overflow.
        let odd = Stored {
            verified_at: Some(i64::MIN),
            checked_at: Some(i64::MIN),
            ..stored(State::Pro)
        };
        assert_eq!(current(&odd, T0), State::Unverifiable);
        assert!(due(&odd, T0));
        assert_eq!(
            status_of(
                Some(&Stored {
                    verified_at: Some(i64::MAX),
                    unreachable: true,
                    ..stored(State::Pro)
                }),
                T0,
                None
            )
            .state,
            State::Unverifiable
        );
        assert_eq!(status_of(None, T0, None).state, State::Free);
    }

    #[test]
    fn the_beta_flag_exposes_pro_and_a_verified_key_turns_it_on() {
        // The const flag is on for the 1.0 beta; `available` reflects it at runtime.
        assert!(available());
        let pro = stored(State::Pro);
        let status = status_of(Some(&pro), T0, None);
        assert_eq!(status.state, State::Pro);
        assert!(status.active);
        assert!(ensure_available().is_ok());
        let free = status_of(None, T0, None);
        assert_eq!((free.state, free.active), (State::Free, false));
        let dir = crate::test_support::TempDir::new("lumen-license-switch");
        save(
            &dir,
            &Stored {
                verified_at: Some(now()),
                ..pro
            },
        )
        .unwrap();
        assert_eq!(super::status(&dir).state, State::Pro);
        assert!(pro_active(&dir));
    }

    #[test]
    fn a_renewal_extends_the_key_and_a_refund_revokes_it() {
        let polar = test_polar();
        let first = chrono::DateTime::parse_from_rfc3339("2027-12-16T10:00:00Z")
            .unwrap()
            .timestamp_millis();
        let renewed = first + 365 * DAY_MS;
        let active = apply(
            stored(State::Pro),
            &Verdict::Granted {
                expires_at: Some(first),
            },
            T0,
        );
        assert_eq!(active.state, State::Pro);
        let longer = apply(
            active.clone(),
            &Verdict::Granted {
                expires_at: Some(renewed),
            },
            T0 + 30 * DAY_MS,
        );
        assert_eq!(longer.state, State::Pro);
        assert_eq!(longer.expires_at, Some(renewed));
        // A refund revokes the key in the customer portal; Polar answers 404 for it.
        let refunded = apply(
            longer,
            &verdict(&Reply::NotFound("License key is revoked".into()), &polar),
            T0 + 31 * DAY_MS,
        );
        assert_eq!(refunded.state, State::Revoked);
        assert!(!status_of(Some(&refunded), T0 + 31 * DAY_MS, None).active);
    }

    #[test]
    fn purchase_command_refuses_while_the_beta_has_no_store() {
        assert_eq!(
            license_purchase_url().unwrap_err(),
            "Lumen Pro is not on sale yet"
        );
    }

    #[test]
    fn only_the_two_polar_api_hosts_can_replace_the_api_base() {
        assert_eq!(
            checked_api_base("https://api.polar.sh").as_deref(),
            Some("https://api.polar.sh")
        );
        assert_eq!(
            checked_api_base(" https://sandbox-api.polar.sh/ ").as_deref(),
            Some("https://sandbox-api.polar.sh")
        );
        for bad in [
            "",
            "http://sandbox-api.polar.sh",
            "https://evil.example",
            "https://api.polar.sh/v1",
            "https://u:p@api.polar.sh",
            "https://sandbox-api.polar.sh?x=1",
            "https://sandbox-api.polar.sh#x",
            "not a url",
        ] {
            assert_eq!(checked_api_base(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn only_a_clean_https_purchase_url_is_kept() {
        assert_eq!(
            checked_purchase_url(" https://polar.sh/Andrea17982/lumen ").as_deref(),
            Some("https://polar.sh/Andrea17982/lumen")
        );
        for bad in [
            "",
            "   ",
            "http://polar.sh/lumen",
            "javascript:alert(1)",
            "https://user:pass@polar.sh/lumen",
            "not a url",
        ] {
            assert_eq!(checked_purchase_url(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_status_is_what_the_client_types_declare() {
        let mut detached = stored(State::Revoked);
        detached.detached = true;
        let value = serde_json::to_value(status_of(Some(&detached), T0, None)).unwrap();
        let mut keys: Vec<_> = value.as_object().unwrap().keys().cloned().collect();
        keys.sort();
        assert_eq!(
            keys,
            [
                "active",
                "available",
                "checkedAt",
                "expiresAt",
                "keyHint",
                "offlineUntil",
                "problem",
                "purchaseUrl",
                "state",
                "verifiedAt"
            ]
        );
        assert_eq!(value["state"], "revoked");
        assert_eq!(value["problem"], "detached");
        assert_eq!(serde_json::to_value(Problem::Slot).unwrap(), "slot");
    }

    #[test]
    fn checks_are_daily_and_hourly_without_an_answer() {
        let pro = stored(State::Pro);
        assert!(!due(&pro, T0 + RECHECK_MS - 1));
        assert!(due(&pro, T0 + RECHECK_MS));
        let offline = Stored {
            unreachable: true,
            ..stored(State::Pro)
        };
        assert!(!due(&offline, T0 + RETRY_MS - 1));
        assert!(due(&offline, T0 + RETRY_MS));
        assert!(due(&pro, T0 - 1), "a check from the future is done again");
    }

    #[test]
    fn keys_are_trimmed_and_anything_else_is_refused() {
        assert_eq!(normalize(&format!("  {KEY}\n")).unwrap().0, KEY);
        for bad in [
            "",
            "   ",
            "key with spaces",
            "LUMEN-<script>",
            &"A".repeat(MAX_KEY + 1),
        ] {
            assert!(normalize(bad).is_err(), "{bad:?}");
        }
        assert_eq!(hint(KEY), "04DA");
        assert_eq!(hint("ab"), "ab");
        assert!(label("12345678-aaaa").starts_with("Lumen on "));
    }

    #[test]
    fn only_a_bare_loopback_url_is_a_fixture() {
        assert_eq!(
            fixture_base("http://127.0.0.1:4000/").as_deref(),
            Some("http://127.0.0.1:4000")
        );
        for bad in [
            "https://127.0.0.1:4000/",
            "http://localhost:4000/",
            "http://127.0.0.1:4000/v1",
            "http://u:p@127.0.0.1:4000/",
            "http://127.0.0.1:4000/?x=1",
            "http://api.polar.sh/",
            "http://127.0.0.1/",
        ] {
            assert_eq!(fixture_base(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_copied_record_cannot_reach_another_folders_key() {
        let a = crate::test_support::TempDir::new("lumen-license-a");
        let b = crate::test_support::TempDir::new("lumen-license-b");
        let instance = uuid::Uuid::new_v4().to_string();
        assert_ne!(
            account(&a, &instance).unwrap(),
            account(&b, &instance).unwrap()
        );
        assert!(account(&a, "not-a-uuid").is_err());
    }

    // ---------- the calls, against a Polar fixture ----------

    #[derive(Default)]
    struct Fixture {
        /// Answers by endpoint; validate without an activation id uses `alone`.
        activate: Option<(u16, serde_json::Value)>,
        validate: Option<(u16, serde_json::Value)>,
        alone: Option<(u16, serde_json::Value)>,
        deactivate: Option<(u16, serde_json::Value)>,
        seen: Vec<(String, serde_json::Value)>,
    }
    type Shared = Arc<Mutex<Fixture>>;

    fn answer(fixture: &Shared, name: &str, body: serde_json::Value) -> axum::response::Response {
        use axum::response::IntoResponse;
        let mut f = fixture.lock().unwrap();
        let reply = match name {
            "activate" => f.activate.clone(),
            "validate" if body.get("activation_id").is_none() => f.alone.clone(),
            "validate" => f.validate.clone(),
            _ => f.deactivate.clone(),
        };
        f.seen.push((name.into(), body));
        let (code, body) = reply.unwrap_or((500, serde_json::json!({})));
        let code = StatusCode::from_u16(code).unwrap();
        match body {
            serde_json::Value::Null => code.into_response(),
            serde_json::Value::String(html) => (code, html).into_response(),
            json => (code, Json(json)).into_response(),
        }
    }

    async fn polar(fixture: Fixture) -> (Polar, Shared) {
        let shared: Shared = Arc::new(Mutex::new(fixture));
        let path = |name: &'static str| {
            route(
                move |Extract(f): Extract<Shared>, Json(b): Json<serde_json::Value>| async move {
                    answer(&f, name, b)
                },
            )
        };
        let router = Router::new()
            .route(
                "/v1/customer-portal/license-keys/activate",
                path("activate"),
            )
            .route(
                "/v1/customer-portal/license-keys/validate",
                path("validate"),
            )
            .route(
                "/v1/customer-portal/license-keys/deactivate",
                path("deactivate"),
            )
            .with_state(shared.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
        let endpoint = Polar {
            base,
            ..test_polar()
        };
        (endpoint, shared)
    }

    fn activation() -> Option<(u16, serde_json::Value)> {
        Some((
            200,
            serde_json::json!({"id": "act-9", "license_key_id": "lk-1", "label": "x"}),
        ))
    }
    fn granted() -> Option<(u16, serde_json::Value)> {
        Some((200, granted_json()))
    }
    fn not_found(detail: &str) -> Option<(u16, serde_json::Value)> {
        Some((
            404,
            serde_json::json!({"error": "ResourceNotFound", "detail": detail}),
        ))
    }
    fn gone() -> Option<(u16, serde_json::Value)> {
        Some((204, serde_json::Value::Null))
    }
    fn calls(shared: &Shared) -> Vec<String> {
        shared
            .lock()
            .unwrap()
            .seen
            .iter()
            .map(|(n, _)| n.clone())
            .collect()
    }
    fn keychain_has(key: &str) -> bool {
        TEST_KEYCHAIN.lock().unwrap().values().any(|k| k == key)
    }

    #[tokio::test]
    async fn activation_keeps_the_key_in_the_keychain_and_only_its_hint_on_disk() {
        let dir = crate::test_support::TempDir::new("lumen-license-activate");
        let (polar, shared) = polar(Fixture {
            activate: activation(),
            validate: granted(),
            ..Default::default()
        })
        .await;
        let status = activate_in(&dir, &polar, &format!(" {KEY} "))
            .await
            .unwrap();
        assert_eq!(status.state, State::Pro);
        assert_eq!(status.key_hint.as_deref(), Some("04DA"));
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        assert!(
            !text.contains(KEY) && !text.contains("ADB6A7E3"),
            "the key never reaches the disk: {text}"
        );
        let saved = load(&dir).unwrap().unwrap();
        assert_eq!(saved.activation, "act-9");
        assert_eq!(key_get(&dir, &saved.instance).unwrap().unwrap().0, KEY);
        let seen = shared.lock().unwrap().seen.clone();
        assert_eq!(seen[0].1["organization_id"], "org-1");
        assert!(seen[0].1["label"]
            .as_str()
            .unwrap()
            .starts_with("Lumen on "));
        assert_eq!(seen[1].1["benefit_id"], "benefit-1");
        assert_eq!(seen[1].1["activation_id"], "act-9");
        // A second key on the same PC is refused before Polar is asked.
        let again = activate_in(&dir, &polar, KEY).await.unwrap_err();
        assert!(again.contains("Deactivate"), "{again}");
        assert_eq!(calls(&shared).len(), 2);
        key_delete(&dir, &saved.instance).unwrap();
    }

    #[tokio::test]
    async fn a_full_or_unknown_key_is_refused_with_a_clear_reason() {
        let dir = crate::test_support::TempDir::new("lumen-license-refused");
        let refused = Some((
            403,
            serde_json::json!({"error": "NotPermitted", "detail": "License key activation limit reached"}),
        ));
        let (full, _) = polar(Fixture {
            activate: refused,
            ..Default::default()
        })
        .await;
        assert!(activate_in(&dir, &full, KEY)
            .await
            .unwrap_err()
            .contains("4 PCs"));
        let (unknown, _) = polar(Fixture {
            activate: not_found("x"),
            ..Default::default()
        })
        .await;
        assert_eq!(
            activate_in(&dir, &unknown, KEY).await.unwrap_err(),
            "This key is not valid"
        );
        let (malformed, _) = polar(Fixture {
            activate: Some((422, serde_json::json!({"detail": []}))),
            ..Default::default()
        })
        .await;
        assert_eq!(
            activate_in(&dir, &malformed, KEY).await.unwrap_err(),
            "This key is not valid"
        );
        let (down, down_shared) = polar(Fixture {
            activate: Some((503, serde_json::json!({}))),
            ..Default::default()
        })
        .await;
        let e = activate_in(&dir, &down, KEY).await.unwrap_err();
        assert!(
            e.starts_with(UNREACHABLE) && e.contains("customer portal"),
            "{e}"
        );
        let asked = calls(&down_shared).len();
        let (no_id, _) = polar(Fixture {
            activate: Some((200, serde_json::json!({}))),
            ..Default::default()
        })
        .await;
        assert!(activate_in(&dir, &no_id, KEY)
            .await
            .unwrap_err()
            .contains("customer portal"));
        assert!(!dir.join(FILE).exists());
        assert_eq!(
            activate_in(&dir, &down, "not a key").await.unwrap_err(),
            "This is not a Lumen Pro key"
        );
        for unsold in [
            Polar {
                organization: String::new(),
                ..down.clone()
            },
            Polar {
                benefit: "  ".into(),
                ..down.clone()
            },
        ] {
            assert_eq!(
                activate_in(&dir, &unsold, KEY).await.unwrap_err(),
                "Lumen Pro is not on sale yet"
            );
            assert_eq!(calls(&down_shared).len(), asked, "no request was sent");
        }
    }

    #[tokio::test]
    async fn a_key_that_cannot_be_kept_gives_the_pc_slot_back() {
        let dir = crate::test_support::TempDir::new("lumen-license-release");
        for (validate, key, reason) in [
            (
                not_found("Benefit does not match"),
                KEY,
                "not a Lumen Pro key",
            ),
            (
                Some((200, serde_json::json!({"status": "disabled"}))),
                KEY,
                "not a Lumen Pro key",
            ),
            (
                Some((
                    200,
                    serde_json::json!({"status": "granted", "expires_at": "2020-01-01T00:00:00Z"}),
                )),
                KEY,
                "no longer active",
            ),
            (granted(), "KEYCHAIN-FAILS-1234", "keychain"),
        ] {
            let (fixture, shared) = polar(Fixture {
                activate: activation(),
                validate,
                deactivate: gone(),
                ..Default::default()
            })
            .await;
            let e = activate_in(&dir, &fixture, key).await.unwrap_err();
            assert!(e.contains(reason), "{e}");
            assert!(!e.contains("customer portal"), "the slot was freed: {e}");
            assert_eq!(calls(&shared), ["activate", "validate", "deactivate"]);
            assert_eq!(shared.lock().unwrap().seen[2].1["activation_id"], "act-9");
            assert!(!dir.join(FILE).exists());
        }
        // The slot cannot be freed either: the user is told where to free it.
        let (stuck, _) = polar(Fixture {
            activate: activation(),
            validate: not_found("x"),
            deactivate: Some((503, serde_json::json!({}))),
            ..Default::default()
        })
        .await;
        assert!(activate_in(&dir, &stuck, KEY)
            .await
            .unwrap_err()
            .contains("customer portal"));
    }

    #[tokio::test]
    async fn a_record_that_cannot_be_saved_leaves_no_key_and_no_slot() {
        let root = crate::test_support::TempDir::new("lumen-license-unsaved");
        let missing = root.join("missing");
        let (fixture, shared) = polar(Fixture {
            activate: activation(),
            validate: granted(),
            deactivate: gone(),
            ..Default::default()
        })
        .await;
        let e = activate_in(&missing, &fixture, "LUMEN-UNSAVED-0001")
            .await
            .unwrap_err();
        assert!(e.contains("Cannot save"), "{e}");
        assert_eq!(calls(&shared), ["activate", "validate", "deactivate"]);
        assert!(!keychain_has("LUMEN-UNSAVED-0001"));
    }

    #[tokio::test]
    async fn an_unchecked_activation_is_not_pro_until_polar_answers() {
        let dir = crate::test_support::TempDir::new("lumen-license-unchecked");
        let (fixture, _) = polar(Fixture {
            activate: activation(),
            validate: Some((502, serde_json::json!({}))),
            ..Default::default()
        })
        .await;
        let status = activate_in(&dir, &fixture, KEY).await.unwrap();
        assert_eq!(status.state, State::Unverifiable);
        assert!(!status.active);
        let saved = load(&dir).unwrap().unwrap();
        assert!(due(&saved, saved.checked_at.unwrap() + RETRY_MS));
        let (back, _) = polar(Fixture {
            validate: granted(),
            ..Default::default()
        })
        .await;
        assert_eq!(refresh_in(&dir, &back).await.unwrap().state, State::Pro);
        key_delete(&dir, &saved.instance).unwrap();
    }

    async fn activated(dir: &Path) -> Stored {
        let (fixture, _) = polar(Fixture {
            activate: activation(),
            validate: granted(),
            ..Default::default()
        })
        .await;
        activate_in(dir, &fixture, KEY).await.unwrap();
        load(dir).unwrap().unwrap()
    }

    #[tokio::test]
    async fn refresh_follows_polar_and_an_outage_is_not_a_revocation() {
        let dir = crate::test_support::TempDir::new("lumen-license-refresh");
        let saved = activated(&dir).await;
        std::fs::write(dir.join("lumen.db"), "data").unwrap();
        let (revoked, _) = polar(Fixture {
            validate: not_found("License key is revoked"),
            alone: not_found("License key is revoked"),
            ..Default::default()
        })
        .await;
        let status = refresh_in(&dir, &revoked).await.unwrap();
        assert_eq!((status.state, status.problem), (State::Revoked, None));
        for outage in [
            Some((500, serde_json::json!({}))),
            Some((
                422,
                serde_json::json!({"detail": [{"msg": "field required"}]}),
            )),
            Some((404, serde_json::json!("<html>Not Found</html>"))),
            Some((200, serde_json::json!("<html>maintenance</html>"))),
        ] {
            let (down, _) = polar(Fixture {
                validate: outage,
                ..Default::default()
            })
            .await;
            assert_eq!(refresh_in(&dir, &down).await.unwrap().state, State::Revoked);
        }
        let (back, _) = polar(Fixture {
            validate: granted(),
            ..Default::default()
        })
        .await;
        assert_eq!(refresh_in(&dir, &back).await.unwrap().state, State::Pro);
        let verified = load(&dir).unwrap().unwrap().verified_at.unwrap();
        let (down, _) = polar(Fixture {
            validate: Some((422, serde_json::json!({}))),
            ..Default::default()
        })
        .await;
        let offline = refresh_in(&dir, &down).await.unwrap();
        assert_eq!(
            offline.state,
            State::Pro,
            "a request Polar rejects revokes nobody"
        );
        assert_eq!(offline.offline_until, Some(verified + GRACE_MS));
        // Ended or not, nothing else in the data directory is touched.
        assert_eq!(
            std::fs::read_to_string(dir.join("lumen.db")).unwrap(),
            "data"
        );
        key_delete(&dir, &saved.instance).unwrap();
    }

    #[tokio::test]
    async fn a_pc_removed_in_the_portal_is_told_apart_from_a_revoked_key() {
        let dir = crate::test_support::TempDir::new("lumen-license-detached");
        let saved = activated(&dir).await;
        let (fixture, shared) = polar(Fixture {
            validate: not_found("Activation not found"),
            alone: granted(),
            ..Default::default()
        })
        .await;
        let status = refresh_in(&dir, &fixture).await.unwrap();
        assert_eq!(status.state, State::Revoked);
        assert!(!status.active);
        assert_eq!(status.problem, Some(Problem::Detached));
        assert!(shared.lock().unwrap().seen[1]
            .1
            .get("activation_id")
            .is_none());
        key_delete(&dir, &saved.instance).unwrap();
    }

    #[tokio::test]
    async fn a_lost_or_unreadable_keychain_entry_is_reported_not_guessed() {
        let dir = crate::test_support::TempDir::new("lumen-license-lost");
        let saved = activated(&dir).await;
        key_delete(&dir, &saved.instance).unwrap();
        let (fixture, shared) = polar(Fixture {
            validate: granted(),
            deactivate: gone(),
            ..Default::default()
        })
        .await;
        assert!(refresh_in(&dir, &fixture)
            .await
            .unwrap_err()
            .contains("keychain"));
        assert!(calls(&shared).is_empty());
        assert_eq!(load(&dir).unwrap().unwrap(), saved);
        assert_eq!(super::status(&dir).problem, Some(Problem::Keychain));
        // Deactivating without the key forgets it here and says the slot may still be taken.
        let status = deactivate_in(&dir, &fixture, false).await.unwrap();
        assert_eq!(
            (status.state, status.problem),
            (State::Free, Some(Problem::Slot))
        );
        assert!(calls(&shared).is_empty());

        // A keychain that cannot be read: Deactivate stops, Remove from this PC goes on.
        let dir = crate::test_support::TempDir::new("lumen-license-unreadable");
        save(
            &dir,
            &Stored {
                activation: "act-unreadable".into(),
                ..stored(State::Pro)
            },
        )
        .unwrap();
        assert!(deactivate_in(&dir, &fixture, false)
            .await
            .unwrap_err()
            .contains("Remove from this PC"));
        assert!(dir.join(FILE).exists());
        assert_eq!(
            deactivate_in(&dir, &fixture, true).await.unwrap().problem,
            Some(Problem::Slot)
        );
        assert!(!dir.join(FILE).exists());
    }

    #[tokio::test]
    async fn deactivation_frees_the_slot_or_says_how() {
        let dir = crate::test_support::TempDir::new("lumen-license-deactivate");
        let saved = activated(&dir).await;
        let (down, _) = polar(Fixture {
            deactivate: Some((503, serde_json::json!({}))),
            ..Default::default()
        })
        .await;
        assert!(deactivate_in(&dir, &down, false)
            .await
            .unwrap_err()
            .contains("stays on this PC"));
        let (refusing, _) = polar(Fixture {
            deactivate: Some((
                403,
                serde_json::json!({"error": "NotPermitted", "detail": "x"}),
            )),
            ..Default::default()
        })
        .await;
        let e = deactivate_in(&dir, &refusing, false).await.unwrap_err();
        assert!(
            e.contains("did not deactivate") && !e.contains("cannot reach"),
            "{e}"
        );
        assert!(keychain_has(KEY) && dir.join(FILE).exists());
        let (ok, shared) = polar(Fixture {
            deactivate: gone(),
            ..Default::default()
        })
        .await;
        let status = deactivate_in(&dir, &ok, false).await.unwrap();
        assert_eq!((status.state, status.problem), (State::Free, None));
        assert_eq!(shared.lock().unwrap().seen[0].1["activation_id"], "act-9");
        assert!(key_get(&dir, &saved.instance).unwrap().is_none());
        assert!(!dir.join(FILE).exists());
        assert_eq!(
            deactivate_in(&dir, &ok, false).await.unwrap().state,
            State::Free
        );
        assert_eq!(
            calls(&shared).len(),
            1,
            "nothing to deactivate: Polar not asked"
        );
        // Remove from this PC while Polar refuses: forgotten here, the slot is the user's to free.
        let again = activated(&dir).await;
        let status = deactivate_in(&dir, &refusing, true).await.unwrap();
        assert_eq!(
            (status.state, status.problem),
            (State::Free, Some(Problem::Slot))
        );
        assert!(key_get(&dir, &again.instance).unwrap().is_none());
        // A new key can be entered afterwards.
        activated(&dir).await;
        assert_eq!(super::status(&dir).problem, None);
        let (ok, _) = polar(Fixture {
            deactivate: Some((
                404,
                serde_json::json!({"error": "ResourceNotFound", "detail": "x"}),
            )),
            ..Default::default()
        })
        .await;
        assert_eq!(
            deactivate_in(&dir, &ok, false).await.unwrap().state,
            State::Free
        );
    }

    #[tokio::test]
    async fn a_damaged_record_blocks_activation_and_deactivation_still_frees_the_slot() {
        let dir = crate::test_support::TempDir::new("lumen-license-damaged");
        let saved = activated(&dir).await;
        let text = std::fs::read_to_string(dir.join(FILE)).unwrap();
        std::fs::write(
            dir.join(FILE),
            text.replace("\"state\": \"pro\"", "\"state\": 7"),
        )
        .unwrap();
        let status = super::status(&dir);
        assert_eq!(
            (status.state, status.problem, status.active),
            (State::Unverifiable, Some(Problem::Record), false)
        );
        let (fixture, shared) = polar(Fixture {
            activate: activation(),
            deactivate: gone(),
            ..Default::default()
        })
        .await;
        assert!(activate_in(&dir, &fixture, KEY)
            .await
            .unwrap_err()
            .contains("cannot be read"));
        assert!(calls(&shared).is_empty(), "no second slot is taken");
        let status = deactivate_in(&dir, &fixture, false).await.unwrap();
        assert_eq!((status.state, status.problem), (State::Free, None));
        assert_eq!(calls(&shared), ["deactivate"]);
        assert!(key_get(&dir, &saved.instance).unwrap().is_none());

        // Unreadable beyond repair: set aside, and the slot is the user's to free.
        std::fs::write(dir.join(FILE), "{ not json").unwrap();
        let status = deactivate_in(&dir, &fixture, false).await.unwrap();
        assert_eq!(
            (status.state, status.problem),
            (State::Free, Some(Problem::Slot))
        );
        assert!(dir.join(format!("{FILE}.damaged")).exists() && !dir.join(FILE).exists());
    }

    #[tokio::test]
    async fn a_reply_that_is_not_polar_is_an_outage() {
        let (big, _) = polar(Fixture {
            validate: Some((200, serde_json::json!({"pad": "x".repeat(MAX_REPLY)}))),
            ..Default::default()
        })
        .await;
        assert!(matches!(
            post(&big.base, "validate", serde_json::json!({})).await,
            Reply::Unreachable(_)
        ));
        for code in [401, 429, 302] {
            let (odd, _) = polar(Fixture {
                validate: Some((code, serde_json::json!({"error": "X"}))),
                ..Default::default()
            })
            .await;
            assert!(
                matches!(
                    post(&odd.base, "validate", serde_json::json!({})).await,
                    Reply::Unreachable(_)
                ),
                "{code}"
            );
        }
        let (empty, _) = polar(Fixture {
            deactivate: gone(),
            ..Default::default()
        })
        .await;
        assert_eq!(
            post(&empty.base, "deactivate", serde_json::json!({})).await,
            Reply::Done
        );
        let closed = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        assert!(matches!(
            post(&closed, "validate", serde_json::json!({})).await,
            Reply::Unreachable(_)
        ));
    }
}
