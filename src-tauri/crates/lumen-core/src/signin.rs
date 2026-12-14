//! Sign-in without a terminal. Lumen runs the official CLI's own login command with no console
//! window, shows the sign-in link it prints, and passes on the one-time code the user copies from
//! the provider's page. The CLI does the OAuth. The code is written once to the CLI's input and
//! dropped. Codex keeps its own credentials. For Claude Code Lumen runs `claude setup-token`,
//! the official long-lived sign-in, in a hidden terminal (`pty`), the only place it draws: the one-year token it prints goes straight to the OS
//! keychain (`claude_token`), is overwritten in the buffers Lumen keeps (best effort), and is
//! never logged or shown.
//!
//! OpenCode Go reads the key directly on a hidden PTY. Droid owns its interactive /login.
//! Never forward either screen or CLI error text to the renderer.
use crate::*;
use std::time::Duration;
use tokio::io::AsyncReadExt;

/// The whole sign-in, browser included, must finish within this time.
const LIMIT: Duration = Duration::from_secs(10 * 60);
/// What a CLI prints is kept only up to this size, to find the link and the code prompt.
const OUTPUT_CAP: usize = 16 * 1024;
/// A terminal screen redraws as it animates, so more of it is kept, most recent first.
const SCREEN_CAP: usize = 1024 * 1024;
/// A CLI still running this long after the user's code did not take it.
const CODE_WAIT: Duration = Duration::from_secs(90);

#[derive(Clone, Debug, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SignIn {
    /// starting, browser (waiting for the provider's page), code (waiting for the user's code),
    /// checking, done, failed, cancelled.
    pub phase: String,
    /// Whether the provider page gives a code to paste back (Claude Code); Codex completes alone.
    pub needs_code: bool,
    pub has_link: bool,
    pub message: Option<String>,
}

struct Flow {
    state: SignIn,
    url: Option<String>,
    input: Option<crate::pty::Input>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    /// When the user's code went to the CLI.
    code_at: Option<std::time::Instant>,
}

/// Stops the CLI and whatever it started.
enum Stop {
    /// The task that owns the child terminates it when told to, and says when it has.
    Pipe {
        stop: tokio::sync::oneshot::Sender<()>,
        stopped: tokio::sync::oneshot::Receiver<()>,
    },
    Terminal(crate::pty::Stopper),
}

impl Stop {
    /// Returns once the CLI has ended, so a new sign-in never meets the old one.
    async fn stop(self) {
        match self {
            Stop::Pipe { stop, stopped } => {
                let _ = stop.send(());
                let _ = tokio::time::timeout(Duration::from_secs(10), stopped).await;
            }
            Stop::Terminal(s) => s.stop().await,
        }
    }
}

/// How the CLI's run ended.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Ended {
    Exited(bool),
    /// It ended, but its exit status could not be read.
    Unknown,
    TimedOut,
    /// It kept running long after the user's code: it did not take it.
    CodeIgnored,
    LoginInputFailed,
}

/// The running sign-in command, however it was started.
struct Running {
    output: tokio::sync::mpsc::Receiver<Vec<u8>>,
    exited: tokio::sync::oneshot::Receiver<Option<bool>>,
    stop: Stop,
    /// Whether the output is a terminal screen to read as text first.
    screen: bool,
}

/// Runs `c` with pipes, as most sign-ins need.
fn piped(mut c: tokio::process::Command) -> Result<Running, String> {
    c.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let (tx, output) = tokio::sync::mpsc::channel::<Vec<u8>>(16);
    fn pump(
        mut r: impl tokio::io::AsyncRead + Unpin + Send + 'static,
        tx: tokio::sync::mpsc::Sender<Vec<u8>>,
    ) {
        tokio::spawn(async move {
            let mut buf = [0u8; 2048];
            while let Ok(n) = r.read(&mut buf).await {
                if n == 0 || tx.send(buf[..n].to_vec()).await.is_err() {
                    break;
                }
            }
        });
    }
    if let Some(out) = child.stdout.take() {
        pump(out, tx.clone());
    }
    if let Some(err) = child.stderr.take() {
        pump(err, tx);
    }
    let (done, exited) = tokio::sync::oneshot::channel();
    let (stop, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let (stopped_tx, stopped) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        tokio::select! {
            status = child.wait() => {
                let _ = done.send(status.ok().map(|s| s.success()));
            }
            _ = stop_rx => {
                providers::terminate(&mut child).await;
                let _ = stopped_tx.send(());
            }
        }
    });
    Ok(Running {
        output,
        exited,
        stop: Stop::Pipe { stop, stopped },
        screen: false,
    })
}

#[derive(Default)]
pub(crate) struct SignIns(Mutex<HashMap<String, Flow>>);

impl SignIns {
    fn update(&self, id: &str, f: impl FnOnce(&mut Flow)) {
        if let Ok(mut map) = self.0.lock() {
            if let Some(flow) = map.get_mut(id) {
                f(flow);
            }
        }
    }
}

/// Whether Lumen can run this provider's sign-in without a terminal.
pub(crate) fn supported(provider: &Provider) -> bool {
    login_args(provider).is_some()
}

fn login_args(provider: &Provider) -> Option<&'static [&'static str]> {
    match provider {
        Provider::Claude => Some(&["setup-token"]),
        Provider::Gpt | Provider::Antigravity | Provider::Cursor => Some(&["login"]),
        Provider::Opencode => Some(&["auth", "login", "opencode-go", "--method", "key"]),
        Provider::Droid => Some(&[]),
        _ => None,
    }
}

fn offers_droid_login(text: &str) -> bool {
    text.lines().any(|line| {
        let lower = line.to_ascii_lowercase();
        [
            "type /login",
            "run /login",
            "use /login",
            "/login to sign in",
        ]
        .iter()
        .any(|s| lower.contains(s))
    })
}

fn asks_for_secret(provider: &Provider, screen: &str) -> bool {
    match provider {
        Provider::Claude => screen.contains("Paste code"),
        Provider::Opencode => {
            let lower = screen.to_ascii_lowercase();
            ["enter api key", "enter your api key", "paste api key"]
                .iter()
                .any(|prompt| lower.contains(prompt))
        }
        _ => false,
    }
}

/// The first sign-in link in the CLI output, only on the provider's own sign-in hosts.
///
/// While the CLI is still printing, a link at the very end may be cut in the middle of a read,
/// so only links followed by whitespace count until `complete`.
fn provider_link(provider: &Provider, output: &str, complete: bool) -> Option<String> {
    let hosts: &[&str] = match provider {
        Provider::Claude => &["claude.com", "claude.ai", "anthropic.com"],
        Provider::Gpt => &["auth.openai.com"],
        Provider::Antigravity => &["accounts.google.com", "antigravity.google"],
        Provider::Cursor => &["cursor.com", "cursor.sh"],
        Provider::Droid => &["app.factory.ai", "auth.factory.ai"],
        _ => return None,
    };
    let finished = if complete {
        output
    } else {
        &output[..output.rfind(char::is_whitespace).unwrap_or(0)]
    };
    finished
        .split(|c: char| c.is_whitespace())
        .filter(|word| word.starts_with("https://"))
        .find_map(|word| {
            let url = word.trim_end_matches(['.', ',', ')', '"', '\'']);
            let host = url
                .strip_prefix("https://")?
                .split(['/', '?', '#'])
                .next()?;
            // Plain DNS names only: no user info, port, backslash, escapes or look-alike characters.
            (host
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '-')
                && hosts
                    .iter()
                    .any(|h| host == *h || host.ends_with(&format!(".{h}"))))
            .then(|| url.to_string())
        })
}

/// A code copied from the provider's page: one line of visible characters.
fn valid_code(code: &str) -> Result<&str, String> {
    let code = code.trim();
    if code.is_empty() || code.len() > 2048 || !code.chars().all(|c| c.is_ascii_graphic()) {
        return Err("Paste the code exactly as the sign-in page shows it".into());
    }
    Ok(code)
}

/// The last meaningful line a failed sign-in printed, without any link (they carry one-time state),
/// the code prompt (it echoes the user's code) or screen borders and spinners.
fn reason(output: &str) -> Option<String> {
    output
        .lines()
        .map(str::trim)
        .rev()
        .find(|l| {
            l.chars().any(char::is_alphanumeric)
                && !l.ends_with('>')
                && !["http", "code=", "state=", "token", "sk-ant-", "paste code"]
                    .iter()
                    .any(|secret| l.to_ascii_lowercase().contains(secret))
        })
        .map(|l| l.chars().take(300).collect())
}

#[crate::command]
pub async fn login_start(core: crate::CoreRef<'_>, id: String) -> Result<SignIn, String> {
    let a = account(&core, &id)?;
    let args = login_args(&a.provider).ok_or("This provider has no CLI sign-in")?;
    let mut c = providers::command(&a.provider)?;
    providers::isolate(&mut c, &a.provider, &config_dir(&core, &a));
    for key in providers::SIGN_IN_SECRETS {
        c.env_remove(key);
    }
    c.args(args);
    if !matches!(a.provider, Provider::Claude | Provider::Gpt) {
        c.current_dir(config_dir(&core, &a));
    }
    let state = SignIn {
        // Both logins open the system browser themselves, sometimes without printing a URL.
        phase: if matches!(a.provider, Provider::Cursor | Provider::Antigravity) {
            "browser"
        } else {
            "starting"
        }
        .into(),
        needs_code: matches!(a.provider, Provider::Claude | Provider::Opencode),
        has_link: false,
        message: None,
    };
    let (cancel, cancelled) = tokio::sync::oneshot::channel();
    {
        let mut map = core.sign_ins.0.lock().map_err(|_| "Sign-in lock failed")?;
        // Signing in again while one is open shows that one instead of starting a second CLI.
        if let Some(open) = map.get(&id).filter(|f| {
            matches!(
                f.state.phase.as_str(),
                "starting" | "browser" | "code" | "checking"
            )
        }) {
            return Ok(open.state.clone());
        }
        // `claude setup-token` draws an interactive screen and prints nothing without a terminal.
        let (running, input) = if matches!(
            a.provider,
            Provider::Claude | Provider::Opencode | Provider::Droid
        ) {
            let spec = crate::pty::Spec::from(providers::executable(&a.provider)?, args, &c);
            let session = crate::pty::spawn(spec)?;
            (
                Running {
                    output: session.output,
                    exited: session.exited,
                    stop: Stop::Terminal(session.stopper),
                    screen: true,
                },
                Some(session.input),
            )
        } else {
            (piped(c)?, None)
        };
        map.insert(
            id.clone(),
            Flow {
                state: state.clone(),
                url: None,
                input,
                cancel: Some(cancel),
                code_at: None,
            },
        );
        tokio::spawn(watch(core.inner().clone(), a, running, cancelled));
    }
    core.catalogs
        .lock()
        .map_err(|_| "Catalog lock failed")?
        .remove(&id);
    core.logins.forget(&id);
    Ok(state)
}

/// What the CLI printed so far, as bytes (a character may be split across reads). A terminal
/// screen is kept as drawn and read as text.
#[derive(Default)]
struct Printed {
    raw: Vec<u8>,
    screen: bool,
}

impl Printed {
    fn push(&mut self, bytes: &[u8]) {
        if !self.screen {
            if self.raw.len() < OUTPUT_CAP {
                self.raw.extend_from_slice(bytes);
            }
            return;
        }
        // A screen redraws (spinners, borders): keep the most recent part, where the token is.
        if self.raw.len() + bytes.len() > SCREEN_CAP {
            let keep = SCREEN_CAP / 2;
            let mut recent = Vec::with_capacity(SCREEN_CAP);
            recent.extend_from_slice(&self.raw[self.raw.len().saturating_sub(keep)..]);
            crate::claude_token::wipe_bytes(std::mem::replace(&mut self.raw, recent));
        }
        if self.raw.capacity() - self.raw.len() < bytes.len() {
            // Grow by hand, so the old buffer is wiped and not just freed.
            let mut bigger = Vec::with_capacity((self.raw.len() + bytes.len()) * 2);
            bigger.extend_from_slice(&self.raw);
            crate::claude_token::wipe_bytes(std::mem::replace(&mut self.raw, bigger));
        }
        self.raw.extend_from_slice(bytes);
    }

    fn text(&self) -> String {
        let plain = String::from_utf8_lossy(&self.raw);
        if self.screen {
            crate::pty::text(&plain)
        } else {
            plain.into_owned()
        }
    }

    fn holds_token(&self) -> bool {
        self.raw.windows(7).any(|w| w == b"sk-ant-")
    }

    fn wipe(&mut self) {
        crate::claude_token::wipe_bytes(std::mem::take(&mut self.raw));
    }
}

async fn watch(
    core: Arc<Core>,
    a: Account,
    running: Running,
    cancelled: tokio::sync::oneshot::Receiver<()>,
) {
    let id = a.id.clone();
    let Running {
        output: mut rx,
        exited,
        stop,
        screen,
    } = running;
    let mut printed = Printed {
        screen,
        ..Default::default()
    };
    let deadline = tokio::time::sleep(LIMIT);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tokio::pin!(deadline, cancelled, exited);
    // Reads the screen for the link and the code prompt; false once both are known, so a long
    // animated screen is not read again on every frame.
    let seen = |output: &str, complete: bool| {
        let url = provider_link(&a.provider, output, complete);
        let prompt = asks_for_secret(&a.provider, output);
        let mut looking = true;
        core.sign_ins.update(&id, |f| {
            if f.url.is_none() && url.is_some() {
                f.url = url;
                f.state.has_link = true;
            }
            if f.state.phase == "starting" && (f.url.is_some() || prompt) {
                f.state.phase = if prompt { "code" } else { "browser" }.into();
            } else if prompt && f.state.phase == "browser" {
                f.state.phase = "code".into();
            }
            looking = !prompt && (f.url.is_none() || a.provider == Provider::Claude);
        });
        looking
    };
    let mut looking = true;
    let mut streams = true;
    let started = std::time::Instant::now();
    let mut droid_login = false;
    let mut droid_confirmed = false;
    let ended = loop {
        tokio::select! {
            chunk = rx.recv(), if streams => match chunk {
                Some(bytes) => {
                    printed.push(&bytes);
                    if a.provider == Provider::Droid && !droid_confirmed {
                        let text = printed.text();
                        droid_confirmed = ["Logged in successfully", "Successfully logged in", "Signed in successfully", "Login successful"].iter().any(|s| text.contains(s));
                        crate::claude_token::wipe(text);
                    }
                    if looking {
                        let text = printed.text();
                        looking = seen(&text, false);
                        if a.provider == Provider::Droid && looking && !droid_login && offers_droid_login(&text) {
                            // Only the fixed official slash command, never free text, goes to Droid.
                            let mut terminal = None;
                            core.sign_ins.update(&id, |f| terminal = f.input.take());
                            if let Some(input) = terminal {
                                droid_login = true;
                                if crate::pty::type_line(input, "/login".into()).await.is_err() {
                                    crate::claude_token::wipe(text);
                                    stop.stop().await;
                                    break Ended::LoginInputFailed;
                                }
                            }
                        }
                        crate::claude_token::wipe(text);
                    }
                }
                // Both streams closed; the process may still run, so Stop and the limit still apply.
                None => streams = false,
            },
            status = &mut exited => {
                // What the CLI printed last (often the reason it failed) is read before deciding.
                while let Ok(Some(bytes)) =
                    tokio::time::timeout(Duration::from_millis(200), rx.recv()).await
                {
                    printed.push(&bytes);
                }
                let text = printed.text();
                seen(&text, true);
                crate::claude_token::wipe(text);
                break match status {
                    Ok(Some(ok)) => Ended::Exited(ok),
                    _ => Ended::Unknown,
                };
            }
            _ = &mut cancelled => {
                stop.stop().await;
                core.sign_ins.update(&id, |f| {
                    f.state.phase = "cancelled".into();
                    f.state.has_link = false;
                    f.url = None;
                    f.input = None;
                });
                printed.wipe();
                return;
            }
            _ = &mut deadline => {
                stop.stop().await;
                break Ended::TimedOut;
            }
            _ = tick.tick() => {
                if droid_confirmed && crate::droid::signed_in() {
                    stop.stop().await;
                    break Ended::Exited(true);
                }
                if matches!(a.provider, Provider::Droid | Provider::Opencode) && started.elapsed() > Duration::from_secs(60) {
                    let mut stalled = false;
                    core.sign_ins.update(&id, |f| stalled = f.state.phase == "starting");
                    if stalled {
                        stop.stop().await;
                        break Ended::TimedOut;
                    }
                }
                let mut ignored = false;
                core.sign_ins.update(&id, |f| {
                    ignored = f.code_at.is_some_and(|t| t.elapsed() > CODE_WAIT);
                });
                if ignored {
                    stop.stop().await;
                    break Ended::CodeIgnored;
                }
            }
        }
    };
    core.sign_ins.update(&id, |f| {
        f.state.phase = "checking".into();
        f.input = None;
        f.cancel = None;
    });
    let mut output = printed.text();
    let private = !matches!(a.provider, Provider::Claude | Provider::Gpt);
    if private {
        crate::claude_token::wipe(std::mem::take(&mut output));
    }
    if private || printed.holds_token() {
        printed.wipe();
    }
    // Claude Code printed its one-year token: into the keychain, out of everything Lumen keeps.
    // Whatever the outcome: the token is issued once printed, so it is saved even if the CLI's
    // exit could not be read, and it never reaches the failure reason the UI shows.
    let mut saved = None;
    if a.provider == Provider::Claude {
        let token = crate::claude_token::extract(&output);
        if output.contains("sk-ant-") {
            crate::claude_token::wipe(std::mem::take(&mut output));
        }
        let dir = config_dir(&core, &a);
        saved = match token {
            Some(token) => {
                let result = crate::claude_token::save(&dir, &token).map(|_| ());
                crate::claude_token::wipe(token);
                Some(result)
            }
            None if ended == Ended::Exited(true) => Some(Err(
                "Claude Code did not print its long-lived sign-in. Try again.".into(),
            )),
            None => None,
        };
    }
    if let Some(Err(e)) = saved {
        core.sign_ins.update(&id, |f| {
            f.url = None;
            f.state.has_link = false;
            f.state.phase = "failed".into();
            f.state.message = Some(e);
        });
        return;
    }
    // The CLI's own status is the only proof of a sign-in; its exit code alone is not. A check
    // abandoned earlier may still hold the account: wait for it instead of reporting a failure.
    crate::login_check::settle(&a.id).await;
    let checked = crate::signed_in(&core, &a).await;
    let signed_in =
        checked.as_ref().is_ok_and(|&ok| ok) && (!private || ended == Ended::Exited(true));
    core.catalogs.lock().map(|mut c| c.remove(&id)).ok();
    core.logins.forget(&id);
    core.sign_ins.update(&id, |f| {
        f.url = None;
        f.state.has_link = false;
        if signed_in {
            f.state.phase = "done".into();
            f.state.message = None;
        } else {
            f.state.phase = "failed".into();
            f.state.message = match ended {
                Ended::LoginInputFailed => Some("droid-input".into()),
                Ended::TimedOut => Some("The sign-in did not finish in time.".into()),
                Ended::CodeIgnored => Some(reason(&output).unwrap_or_else(|| {
                    "The sign-in did not accept the code. Try again with a new one.".into()
                })),
                // The CLI ended but Lumen could not read how: say so instead of no cause.
                Ended::Unknown | Ended::Exited(_) if checked.is_err() => Some(
                    "Lumen could not check the sign-in. Press Check on the account to try again."
                        .into(),
                ),
                Ended::Unknown => Some(
                    "Lumen could not read how the sign-in ended. Press Check on the account."
                        .into(),
                ),
                Ended::Exited(false) if a.provider == Provider::Opencode => Some("go-login".into()),
                Ended::Exited(_) if a.provider == Provider::Droid => Some("droid-login".into()),
                Ended::Exited(_) if private => Some("cli-login".into()),
                Ended::Exited(_) => reason(&output),
            };
        }
    });
}

#[crate::command]
pub fn login_state(core: crate::CoreRef<'_>, id: String) -> Result<Option<SignIn>, String> {
    let map = core.sign_ins.0.lock().map_err(|_| "Sign-in lock failed")?;
    Ok(map.get(&id).map(|f| f.state.clone()))
}

/// Opens the provider's sign-in page again if the CLI could not open the browser itself.
/// The shell opens the link this returns; the page only names the account.
#[crate::command]
pub fn open_login_url(core: crate::CoreRef<'_>, id: String) -> Result<String, String> {
    let map = core.sign_ins.0.lock().map_err(|_| "Sign-in lock failed")?;
    map.get(&id)
        .and_then(|f| f.url.clone())
        .ok_or_else(|| "The sign-in link is no longer available. Start the sign-in again.".into())
}

#[crate::command]
pub async fn login_code(core: crate::CoreRef<'_>, id: String, code: String) -> Result<(), String> {
    let trimmed = valid_code(&code).map(str::to_owned);
    crate::claude_token::wipe(code);
    let code = trimmed?;
    let input = {
        let mut map = core.sign_ins.0.lock().map_err(|_| "Sign-in lock failed")?;
        // A terminal screen takes keys as commands until its prompt is shown: only then.
        let flow = map
            .get_mut(&id)
            .filter(|f| f.state.needs_code && f.state.phase == "code")
            .ok_or("This sign-in is no longer waiting for a code")?;
        let input = flow
            .input
            .take()
            .ok_or("This sign-in is no longer waiting for a code")?;
        flow.state.phase = "checking".into();
        flow.code_at = Some(std::time::Instant::now());
        input
    };
    crate::pty::type_line(input, code).await.map_err(|_| {
        // Nothing more can reach the CLI: end this sign-in, so Try again starts a new one.
        if let Ok(mut map) = core.sign_ins.0.lock() {
            if let Some(cancel) = map.get_mut(&id).and_then(|f| f.cancel.take()) {
                let _ = cancel.send(());
            }
        }
        "The sign-in ended before the code was received. Start it again.".to_string()
    })
}

#[crate::command]
pub fn login_cancel(core: crate::CoreRef<'_>, id: String) -> Result<(), String> {
    let mut map = core.sign_ins.0.lock().map_err(|_| "Sign-in lock failed")?;
    if let Some(cancel) = map.get_mut(&id).and_then(|f| f.cancel.take()) {
        let _ = cancel.send(());
    } else {
        map.remove(&id);
    }
    Ok(())
}

/// Ends this account's sign-in and waits until its CLI has stopped. Some sign-ins run inside the
/// account folder, and Windows cannot delete a folder a running process works in.
pub(crate) async fn end_before_removal(core: &Core, id: &str) -> Result<(), String> {
    let cancel = {
        let mut map = core.sign_ins.0.lock().map_err(|_| "Sign-in lock failed")?;
        match map.get_mut(id) {
            Some(flow) => flow.cancel.take(),
            None => return Ok(()),
        }
    };
    if let Some(cancel) = cancel {
        // A closed receiver means the watcher already left its loop, and the CLI with it.
        if cancel.send(()).is_ok() {
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            loop {
                let mut stopped = true;
                core.sign_ins
                    .update(id, |f| stopped = f.state.phase == "cancelled");
                if stopped {
                    break;
                }
                if std::time::Instant::now() > deadline {
                    return Err("The sign-in is still stopping. Try again in a moment.".into());
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        }
    }
    core.sign_ins
        .0
        .lock()
        .map_err(|_| "Sign-in lock failed")?
        .remove(id);
    Ok(())
}

#[cfg(test)]
mod tests {

    #[test]
    fn a_failure_reason_never_carries_a_claude_token() {
        let out = "Your OAuth token (valid for 1 year):

sk-ant-oat01-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789AbCdEfGhIjKl

Store this token securely.
";
        assert!(reason(out).is_none_or(|r| !r.contains("sk-ant-")));
    }

    use super::*;

    #[test]
    fn a_failure_reason_skips_the_code_prompt_and_screen_borders() {
        let screen =
            "OAuth error: invalid code\nPaste code here if prompted > abc#def\n╰──────╯\n✢ *\n";
        assert_eq!(reason(screen).as_deref(), Some("OAuth error: invalid code"));
    }

    #[test]
    fn a_long_screen_keeps_its_most_recent_part() {
        let mut printed = Printed {
            screen: true,
            ..Default::default()
        };
        let frame = vec![b'x'; 64 * 1024];
        for _ in 0..40 {
            printed.push(&frame);
        }
        printed.push(b"\x1b[25;2Hsk-ant-oat01-recent");
        assert!(printed.raw.len() <= SCREEN_CAP);
        assert!(printed.text().ends_with("sk-ant-oat01-recent"));
        assert!(printed.holds_token());
        printed.wipe();
        assert!(printed.raw.is_empty());
    }

    #[test]
    fn finds_only_the_providers_sign_in_link() {
        let link = |text: &str, complete| provider_link(&Provider::Claude, text, complete);
        assert!(provider_link(&Provider::Cursor, "https://cursor.com/login ", true).is_some());
        assert!(provider_link(
            &Provider::Cursor,
            "https://cursor.com.evil.example/login ",
            true
        )
        .is_none());
        assert!(provider_link(&Provider::Droid, "https://app.factory.ai/login ", true).is_some());
        assert!(provider_link(
            &Provider::Antigravity,
            "https://accounts.google.com/login ",
            true
        )
        .is_some());
        assert!(provider_link(
            &Provider::Opencode,
            "https://accounts.google.com/login ",
            true
        )
        .is_none());
        assert!(asks_for_secret(&Provider::Opencode, "Enter API key"));
        assert!(!asks_for_secret(&Provider::Droid, "Paste code"));
        assert!(!supported(&Provider::Ollama));
        assert!(offers_droid_login("Run /login to sign in"));
        assert!(!offers_droid_login("https://example.invalid/login"));
        assert!(!asks_for_secret(&Provider::Opencode, "Press Enter key"));
        let claude = "Opening browser to sign in…\nIf the browser didn't open, visit: https://claude.com/cai/oauth/authorize?code=true&state=x\nPaste code here if prompted > ";
        assert_eq!(
            link(claude, false).as_deref(),
            Some("https://claude.com/cai/oauth/authorize?code=true&state=x")
        );
        let codex = "Starting local login server on http://localhost:1455.\n\nhttps://auth.openai.com/oauth/authorize?response_type=code&state=y\n";
        assert!(provider_link(&Provider::Gpt, codex, false)
            .unwrap()
            .starts_with("https://auth.openai.com/"));
        // A read that ends inside the link waits for the rest of it.
        let cut = "visit: https://claude.com/cai/oauth/authorize?code=tr";
        assert_eq!(link(cut, false), None);
        assert!(link(cut, true).is_some());
        for hostile in [
            "visit https://evil.example/claude.com",
            "visit https://claude.com.evil.example/x",
            "visit https://user@claude.com/x",
            "visit https://claude.com:8443/x",
            "visit http://claude.com/x",
            "visit https://evil.com\\.claude.com/x",
            "visit https://evil%2ecom.claude.com/x",
            "visit https://CLAUDE.com.evil.example/x",
        ] {
            assert_eq!(link(&format!("{hostile} "), true), None, "{hostile}");
        }
    }

    #[test]
    fn accepts_one_line_codes_only() {
        assert_eq!(valid_code("  abc#DEF-123_x  ").unwrap(), "abc#DEF-123_x");
        assert!(valid_code("").is_err());
        assert!(valid_code("two\nlines").is_err());
        assert!(valid_code("with space").is_err());
        assert!(valid_code(&"x".repeat(3000)).is_err());
    }

    /// An offline `claude setup-token` for macOS and Linux, drawn as Ink draws on a Unix
    /// terminal: plain spaces and line feeds, spinner frames erased and redrawn, a link ending in
    /// BEL, the pasted code shown after the prompt. `LUMEN_FIXTURE_MODE` picks the ending:
    /// `token` (default), `no-token` (success without a token) or `stubborn` (a child that
    /// survives the hangup, to check Cancel ends the whole group). A wrong code fails as the real
    /// CLI does. It refuses a sign-in key it must not inherit.
    #[cfg(unix)]
    const SETUP_TOKEN_SH: &str = r#"[ "$1" = "setup-token" ] || exit 64
[ -t 0 ] && [ -t 1 ] || exit 65
[ -z "${ANTHROPIC_API_KEY+x}" ] || exit 66
[ -n "$CLAUDE_CONFIG_DIR" ] || exit 67
if [ "$LUMEN_FIXTURE_MODE" = "stubborn" ]; then
  (trap '' HUP TERM; exec sleep 300) &
  echo $! > child.pid
fi
printf '\033[?25l\033[32mWelcome to Claude Code\033[39m\n\n'
printf '\033[2K\033[G\342\240\213 Opening browser\n'
printf '\033[2K\033[1A\033[2K\033[G\342\240\231 Opening browser\n'
printf "Browser didn't open? Use the url below to sign in (c to copy)\n\n"
printf '\033]8;;https://claude.com/cai/oauth/authorize?code=true&client_id=offline\007https://claude.com/cai/oauth/authorize?code=true&client_id=offline\033]8;;\007\n\n'
printf 'Paste code here if prompted > '
read CODE
if [ "$CODE" != "good#code" ]; then
  printf '\n\033[31mOAuth error: Invalid code\033[39m\n'
  exit 1
fi
[ "$LUMEN_FIXTURE_MODE" = "no-token" ] && exit 0
printf '\n\033[32m\342\234\223 Long-lived authentication token created successfully!\033[39m\n\n'
printf 'Your OAuth token (valid for 1 year):\n\n'
printf '\033[33msk-ant-oat01-unixFixtureToken0123456789abcdefghijklmnopqrstuvwxyz_-ABCDEFGHIJKLMN\033[39m\n\n'
printf 'Store this token securely. You will not be able to see it again.\n\033[?25h'
"#;

    #[cfg(unix)]
    const FIXTURE_TOKEN: &str =
        "sk-ant-oat01-unixFixtureToken0123456789abcdefghijklmnopqrstuvwxyz_-ABCDEFGHIJKLMN";

    /// The command `login_start` builds for the fixture: the account's config folder, a sign-in
    /// key to withhold, then the terminal spec. The script runs as `/bin/sh <script>`, since
    /// executing a file just written can fail with "Text file busy" while other tests fork.
    #[cfg(unix)]
    fn setup_token_spec(dir: &std::path::Path, mode: &str) -> crate::pty::Spec {
        let script = dir.join("claude.sh");
        std::fs::write(&script, SETUP_TOKEN_SH).unwrap();
        let mut c = crate::proc::command("/bin/sh");
        c.current_dir(dir)
            .env("CLAUDE_CONFIG_DIR", dir)
            .env("LUMEN_FIXTURE_MODE", mode)
            .env("ANTHROPIC_API_KEY", "must-not-reach-the-cli");
        for key in providers::SIGN_IN_SECRETS {
            c.env_remove(key);
        }
        crate::pty::Spec::from(
            std::path::PathBuf::from("/bin/sh"),
            &[script.to_str().unwrap(), "setup-token"],
            &c,
        )
    }

    /// Runs the fixture in Lumen's terminal and reads it as `watch` does, typing `code` once the
    /// link and the prompt show. Returns the final screen, the link and the exit.
    #[cfg(unix)]
    async fn run_setup_token(code: &str) -> (String, Option<String>, Option<bool>) {
        let dir = crate::test_support::TempDir::new("lumen-signin");
        let mut session = crate::pty::spawn(setup_token_spec(&dir, "token")).unwrap();
        let mut printed = Printed {
            screen: true,
            ..Default::default()
        };
        let mut url = None;
        let read = async {
            let mut typed = false;
            while let Some(chunk) = session.output.recv().await {
                printed.push(&chunk);
                let screen = printed.text();
                url = url
                    .take()
                    .or_else(|| provider_link(&Provider::Claude, &screen, false));
                if !typed && url.is_some() && screen.contains("Paste code") {
                    typed = true;
                    crate::pty::type_line(session.input.clone(), code.into())
                        .await
                        .unwrap();
                }
            }
        };
        let _ = tokio::time::timeout(Duration::from_secs(20), read).await;
        let exited = tokio::time::timeout(Duration::from_secs(10), session.exited)
            .await
            .ok()
            .and_then(|r| r.ok())
            .flatten();
        (printed.text(), url, exited)
    }

    /// The screen, link, token and failure reason read through a real Unix terminal.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_unix_terminal_screen_gives_the_link_and_the_token() {
        let (screen, url, exited) = run_setup_token("good#code").await;
        assert_eq!(
            url.as_deref(),
            Some("https://claude.com/cai/oauth/authorize?code=true&client_id=offline")
        );
        assert_eq!(exited, Some(true), "screen: {screen:?}");
        assert_eq!(
            crate::claude_token::extract(&screen).as_deref(),
            Some(FIXTURE_TOKEN)
        );
        assert!(reason(&screen).is_none_or(|r| !r.contains("sk-ant-") && !r.contains("good#")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_wrong_code_in_a_unix_terminal_fails_with_the_cli_reason_only() {
        let (screen, url, exited) = run_setup_token("bad#code").await;
        assert!(url.is_some());
        assert_eq!(exited, Some(false), "screen: {screen:?}");
        // The terminal shows the pasted code after the prompt, as the real CLI does.
        assert!(screen.contains("bad#code"));
        assert_eq!(crate::claude_token::extract(&screen), None);
        assert_eq!(
            reason(&screen).as_deref(),
            Some("OAuth error: Invalid code")
        );
    }

    /// The real `watch`, `login_code` and `login_cancel` on a Unix terminal. The account id is
    /// not a UUID, so saving the token fails before any keychain is touched, and every path
    /// tested here ends before Lumen asks the real CLI for its status.
    #[cfg(unix)]
    async fn start_sign_in(fx: &crate::test_support::Fixture, mode: &str) -> Account {
        let a = Account {
            id: format!("unix-fixture-{mode}"),
            name: "Fixture".into(),
            provider: Provider::Claude,
        };
        let dir = config_dir(&fx.core, &a);
        std::fs::create_dir_all(&dir).unwrap();
        let session = crate::pty::spawn(setup_token_spec(&dir, mode)).unwrap();
        let (cancel, cancelled) = tokio::sync::oneshot::channel();
        fx.core.sign_ins.0.lock().unwrap().insert(
            a.id.clone(),
            Flow {
                state: SignIn {
                    phase: "starting".into(),
                    needs_code: true,
                    has_link: false,
                    message: None,
                },
                url: None,
                input: Some(session.input),
                cancel: Some(cancel),
                code_at: None,
            },
        );
        let running = Running {
            output: session.output,
            exited: session.exited,
            stop: Stop::Terminal(session.stopper),
            screen: true,
        };
        tokio::spawn(watch(fx.core.clone(), a.clone(), running, cancelled));
        a
    }

    #[cfg(unix)]
    async fn phase(fx: &crate::test_support::Fixture, id: &str, wanted: &[&str]) -> SignIn {
        for _ in 0..400 {
            let state = login_state(crate::CoreRef(&fx.core), id.into())
                .unwrap()
                .unwrap();
            if wanted.contains(&state.phase.as_str()) {
                return state;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("the sign-in never reached {wanted:?}");
    }

    /// A token that cannot be saved is a failure, never "done", and its text is not shown.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_token_that_cannot_be_saved_fails_the_unix_sign_in() {
        let fx = crate::test_support::Fixture::new();
        let a = start_sign_in(&fx, "token").await;
        let waiting = phase(&fx, &a.id, &["code"]).await;
        assert!(waiting.has_link);
        assert!(open_login_url(crate::CoreRef(&fx.core), a.id.clone())
            .unwrap()
            .starts_with("https://claude.com/"));
        login_code(crate::CoreRef(&fx.core), a.id.clone(), "good#code".into())
            .await
            .unwrap();
        let end = phase(&fx, &a.id, &["done", "failed"]).await;
        assert_eq!(end.phase, "failed");
        let message = end.message.unwrap();
        assert!(message.contains("Invalid Claude account"), "{message}");
        assert!(!message.contains("sk-ant-"));
        assert!(!config_dir(&fx.core, &a).join("long-sign-in.json").exists());
    }

    /// A CLI that ends well without printing a token has not signed in.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_unix_sign_in_without_a_token_fails() {
        let fx = crate::test_support::Fixture::new();
        let a = start_sign_in(&fx, "no-token").await;
        phase(&fx, &a.id, &["code"]).await;
        login_code(crate::CoreRef(&fx.core), a.id.clone(), "good#code".into())
            .await
            .unwrap();
        let end = phase(&fx, &a.id, &["done", "failed"]).await;
        assert_eq!(end.phase, "failed");
        assert!(end
            .message
            .unwrap()
            .contains("did not print its long-lived sign-in"));
    }

    /// Cancel while the CLI waits for the code ends it and what it started, and forgets the link.
    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_ends_a_waiting_unix_sign_in_and_its_children() {
        let fx = crate::test_support::Fixture::new();
        let a = start_sign_in(&fx, "stubborn").await;
        phase(&fx, &a.id, &["code"]).await;
        let pid_file = config_dir(&fx.core, &a).join("child.pid");
        let child: i32 = std::fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        // SAFETY: signal 0 only checks that the process exists; nothing is delivered.
        assert_eq!(unsafe { libc::kill(child, 0) }, 0);
        login_cancel(crate::CoreRef(&fx.core), a.id.clone()).unwrap();
        let end = phase(&fx, &a.id, &["cancelled"]).await;
        assert!(!end.has_link);
        assert!(open_login_url(crate::CoreRef(&fx.core), a.id.clone()).is_err());
        assert!(
            login_code(crate::CoreRef(&fx.core), a.id.clone(), "good#code".into())
                .await
                .is_err()
        );
        let mut ended = false;
        for _ in 0..100 {
            // SAFETY: signal 0 only checks that the process exists; nothing is delivered.
            let exists = unsafe { libc::kill(child, 0) } == 0;
            let stat = std::process::Command::new("ps")
                .args(["-o", "stat=", "-p", &child.to_string()])
                .output()
                .expect("ps runs")
                .stdout;
            let stat = String::from_utf8_lossy(&stat);
            // An ended child not yet reaped is a zombie: it no longer runs.
            let alive = exists && !stat.trim().is_empty() && !stat.trim().starts_with('Z');
            if !alive {
                ended = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(ended, "the sign-in's child kept running");
    }

    #[test]
    fn a_failure_reason_never_carries_the_link() {
        let out = "Opening browser\nvisit: https://claude.com/x?state=s\nPaste code here if prompted > \nOAuth error: invalid code\n";
        assert_eq!(reason(out).as_deref(), Some("OAuth error: invalid code"));
        assert_eq!(reason("https://claude.com/x\n"), None);
        assert_eq!(
            reason("callback http://localhost:1455/auth/callback?code=abc\n"),
            None
        );
    }
}
