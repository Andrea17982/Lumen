//! Sign-in without a terminal. Lumen runs the official CLI's own login command with no console
//! window, shows the sign-in link it prints, and passes on the one-time code the user copies from
//! the provider's page. The CLI does the OAuth. The code is written once to the CLI's input and
//! dropped. Codex keeps its own credentials. For Claude Code Lumen runs `claude setup-token`,
//! the official long-lived sign-in, in a hidden terminal (`pty`), the only place it draws: the one-year token it prints goes straight to the OS
//! keychain (`claude_token`), is overwritten in the buffers Lumen keeps (best effort), and is
//! never logged or shown.
//!
//! Claude Code and Codex support this. OpenCode reads its key only from an interactive terminal,
//! and Antigravity signs in through its own app, so they keep the terminal sign-in.
use crate::*;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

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
    input: Option<Input>,
    cancel: Option<tokio::sync::oneshot::Sender<()>>,
    /// When the user's code went to the CLI.
    code_at: Option<std::time::Instant>,
}

/// Where the user's code goes: the CLI's input pipe, or the terminal `claude setup-token` draws in.
enum Input {
    Pipe(tokio::process::ChildStdin),
    Terminal(crate::pty::Input),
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
fn piped(mut c: tokio::process::Command) -> Result<(Running, Input), String> {
    c.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = c.spawn().map_err(|e| e.to_string())?;
    let stdin = child.stdin.take().ok_or("Missing stdin")?;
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
    Ok((
        Running {
            output,
            exited,
            stop: Stop::Pipe { stop, stopped },
            screen: false,
        },
        Input::Pipe(stdin),
    ))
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
    matches!(provider, Provider::Claude | Provider::Gpt)
}

/// The first sign-in link in the CLI output, only on the provider's own sign-in hosts.
///
/// While the CLI is still printing, a link at the very end may be cut in the middle of a read,
/// so only links followed by whitespace count until `complete`.
fn link(output: &str, complete: bool) -> Option<String> {
    const HOSTS: [&str; 4] = [
        "claude.com",
        "claude.ai",
        "anthropic.com",
        "auth.openai.com",
    ];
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
                && HOSTS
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
    if !supported(&a.provider) {
        return Err("This agent signs in from its own terminal sign-in".into());
    }
    let mut c = providers::command(&a.provider)?;
    providers::isolate(&mut c, &a.provider, &config_dir(&core, &a));
    for key in providers::SIGN_IN_SECRETS {
        c.env_remove(key);
    }
    match a.provider {
        Provider::Claude => c.arg("setup-token"),
        _ => c.arg("login"),
    };
    let state = SignIn {
        phase: "starting".into(),
        needs_code: a.provider == Provider::Claude,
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
        let (running, input) = if a.provider == Provider::Claude {
            let spec =
                crate::pty::Spec::from(providers::executable(&a.provider)?, &["setup-token"], &c);
            let session = crate::pty::spawn(spec)?;
            (
                Running {
                    output: session.output,
                    exited: session.exited,
                    stop: Stop::Terminal(session.stopper),
                    screen: true,
                },
                Input::Terminal(session.input),
            )
        } else {
            piped(c)?
        };
        map.insert(
            id.clone(),
            Flow {
                state: state.clone(),
                url: None,
                input: Some(input),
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
        let url = link(output, complete);
        let prompt = output.contains("Paste code");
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
            looking = f.url.is_none() || !prompt;
        });
        looking
    };
    let mut looking = true;
    let mut streams = true;
    let ended = loop {
        tokio::select! {
            chunk = rx.recv(), if streams => match chunk {
                Some(bytes) => {
                    printed.push(&bytes);
                    if looking {
                        let text = printed.text();
                        looking = seen(&text, false);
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
    if printed.holds_token() {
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
    let signed_in = checked.as_ref().is_ok_and(|&ok| ok);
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
    let code = valid_code(&code)?.to_string();
    let input = {
        let mut map = core.sign_ins.0.lock().map_err(|_| "Sign-in lock failed")?;
        // A terminal screen takes keys as commands until its prompt is shown: only then.
        let flow = map
            .get_mut(&id)
            .filter(|f| {
                f.state.phase == "code"
                    || (f.state.phase == "browser" && matches!(f.input, Some(Input::Pipe(_))))
            })
            .ok_or("This sign-in is no longer waiting for a code")?;
        flow.state.phase = "checking".into();
        flow.code_at = Some(std::time::Instant::now());
        flow.input.take()
    };
    let written = match input.ok_or("This sign-in is no longer waiting for a code")? {
        Input::Pipe(mut stdin) => {
            async {
                stdin.write_all(code.as_bytes()).await?;
                stdin.write_all(b"\n").await?;
                stdin.flush().await
            }
            .await
        }
        Input::Terminal(input) => crate::pty::type_line(input, code).await,
    };
    written.map_err(|_| {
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
        let claude = "Opening browser to sign in…\nIf the browser didn't open, visit: https://claude.com/cai/oauth/authorize?code=true&state=x\nPaste code here if prompted > ";
        assert_eq!(
            link(claude, false).as_deref(),
            Some("https://claude.com/cai/oauth/authorize?code=true&state=x")
        );
        let codex = "Starting local login server on http://localhost:1455.\n\nhttps://auth.openai.com/oauth/authorize?response_type=code&state=y\n";
        assert!(link(codex, false)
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

    /// An offline `claude setup-token` for macOS and Linux: it needs a terminal, draws its screen
    /// with the escapes the real one uses, takes the code with echo off and prints the token, or
    /// an OAuth error for a wrong code.
    #[cfg(unix)]
    const SETUP_TOKEN_SH: &str = r#"#!/bin/sh
[ "$1" = "setup-token" ] || exit 64
[ -t 0 ] && [ -t 1 ] || exit 65
printf '\033[?25l\033[38;2;78;186;101mWelcome\033[1Cto\033[1CClaude\033[1CCode\033[m\r\n'
printf "Browser\033[1Cdidn't\033[1Copen?\033[1CUse\033[1Cthe\033[1Curl\033[1Cbelow\033[1Cto\033[1Csign\033[1Cin\r\n"
printf '\033]8;id=1;https://claude.com/cai/oauth/authorize?code=true&client_id=offline\033\\https://claude.com/cai/oauth/authorize?code=true&client_id=offline\033]8;;\033\\\r\n'
stty -echo 2>/dev/null
printf '\033[12;2HPaste\033[1Ccode\033[1Chere\033[1Cif\033[1Cprompted\033[1C>\033[1C'
read CODE
stty echo 2>/dev/null
if [ "$CODE" != "good#code" ]; then
  printf '\033[14;2H\033[31mOAuth\033[1Cerror:\033[1CInvalid\033[1Ccode\033[m\r\n'
  exit 1
fi
printf '\033[2J\033[H\033[38;2;78;186;101m\342\234\223\033[1CLong-lived\033[1Cauthentication\033[1Ctoken\033[1Ccreated\033[1Csuccessfully!\033[m'
printf '\033[23;2HYour\033[1COAuth\033[1Ctoken\033[1C(valid\033[1Cfor\033[1C1\033[1Cyear):'
printf '\033[38;2;255;193;7m\033[25;2Hsk-ant-oat01-unixFixtureToken0123456789abcdefghijklmnopqrstuvwxyz_-ABCDEFGHIJKLMN\033[m'
printf '\033[27;2HStore\033[1Cthis\033[1Ctoken\033[1Csecurely.\033[?25h\r\n'
"#;

    /// Runs the offline CLI in Lumen's terminal as `watch` does: reads the screen until the
    /// link and the code prompt show, types `code`, and returns the final screen, the link and
    /// whether the CLI succeeded.
    #[cfg(unix)]
    async fn run_setup_token(code: &str) -> (String, Option<String>, Option<bool>) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lumen-signin-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let claude = dir.join("claude");
        std::fs::write(&claude, SETUP_TOKEN_SH).unwrap();
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755)).unwrap();
        // The same command Lumen builds for a sign-in, with a key it must not pass on.
        let mut c = crate::proc::command(&claude);
        c.current_dir(&dir).env("CLAUDE_CONFIG_DIR", &dir);
        for key in providers::SIGN_IN_SECRETS {
            c.env_remove(key);
        }
        let spec = crate::pty::Spec::from(claude.clone(), &["setup-token"], &c);
        let mut session = crate::pty::spawn(spec).unwrap();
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
                url = url.take().or_else(|| link(&screen, false));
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
        let _ = std::fs::remove_dir_all(&dir);
        (printed.text(), url, exited)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn setup_token_signs_in_through_a_unix_terminal() {
        let (screen, url, exited) = run_setup_token("good#code").await;
        assert_eq!(
            url.as_deref(),
            Some("https://claude.com/cai/oauth/authorize?code=true&client_id=offline")
        );
        assert_eq!(exited, Some(true), "screen: {screen:?}");
        assert_eq!(
            crate::claude_token::extract(&screen).as_deref(),
            Some(
                "sk-ant-oat01-unixFixtureToken0123456789abcdefghijklmnopqrstuvwxyz_-ABCDEFGHIJKLMN"
            )
        );
        // The code was typed with echo off and never reaches the screen Lumen keeps.
        assert!(!screen.contains("good#code"));
        assert!(reason(&screen).is_none_or(|r| !r.contains("sk-ant-")));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_wrong_code_in_a_unix_terminal_fails_with_the_cli_reason() {
        let (screen, url, exited) = run_setup_token("bad#code").await;
        assert!(url.is_some());
        assert_eq!(exited, Some(false), "screen: {screen:?}");
        assert_eq!(crate::claude_token::extract(&screen), None);
        assert_eq!(
            reason(&screen).as_deref(),
            Some("OAuth error: Invalid code")
        );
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
