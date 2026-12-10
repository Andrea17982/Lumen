//! A pseudo-terminal for official CLI commands that only work in a terminal.
//!
//! `claude setup-token` draws an interactive screen: with redirected output it prints nothing and
//! reads no input. Lumen runs it in a pseudo-terminal (ConPTY on Windows) with no window, reads
//! the screen as plain text and types the user's code into it.
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// Wide enough that a sign-in link (about 330 characters) never wraps.
const COLUMNS: u16 = 600;
const ROWS: u16 = 50;
/// A Windows pseudo-console asks for the cursor position before the command starts and waits
/// for the answer a terminal would give.
const CURSOR_QUERY: &[u8] = b"\x1b[6n";
const CURSOR_ANSWER: &[u8] = b"\x1b[1;1R";

pub(crate) type Input = Arc<Mutex<Box<dyn Write + Send>>>;

/// What to run: the program and the environment changes made on its pipe-based `Command`.
pub(crate) struct Spec {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub envs: Vec<(OsString, Option<OsString>)>,
    pub cwd: Option<PathBuf>,
}

impl Spec {
    /// `program` with `args`, and the environment changes and folder of `c`. The arguments are
    /// not taken from `c`: on Unix it runs the daemon's own launcher with the CLI as an argument.
    pub fn from(program: PathBuf, args: &[&str], c: &tokio::process::Command) -> Self {
        let c = c.as_std();
        // The daemon's own PATH first: a Windows pseudo-terminal starts from the registry's.
        let mut envs: Vec<_> = std::env::var_os("PATH")
            .map(|path| (OsString::from("PATH"), Some(path)))
            .into_iter()
            .collect();
        envs.extend(
            c.get_envs()
                .map(|(k, v)| (k.to_os_string(), v.map(|v| v.to_os_string()))),
        );
        Self {
            program,
            args: args.iter().map(OsString::from).collect(),
            envs,
            cwd: c.get_current_dir().map(|d| d.to_path_buf()),
        }
    }
}

pub(crate) struct Session {
    /// Everything the command draws, in chunks as read.
    pub output: tokio::sync::mpsc::Receiver<Vec<u8>>,
    /// Keystrokes for the command.
    pub input: Input,
    /// Whether the command succeeded, once it has ended (`None` if its status could not be read).
    pub exited: tokio::sync::oneshot::Receiver<Option<bool>>,
    /// Ends the command; dropping it ends the command too.
    pub stopper: Stopper,
}

pub(crate) fn spawn(spec: Spec) -> Result<Session, String> {
    let pair = portable_pty::native_pty_system()
        .openpty(portable_pty::PtySize {
            rows: ROWS,
            cols: COLUMNS,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|e| format!("Lumen could not open a terminal for the sign-in: {e}"))?;
    let mut cmd = portable_pty::CommandBuilder::new(&spec.program);
    cmd.args(&spec.args);
    for (key, value) in spec.envs {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        }
    }
    if let Some(cwd) = spec.cwd {
        cmd.cwd(cwd);
    }
    let mut child = pair
        .slave
        .spawn_command(cmd)
        .map_err(|e| format!("Lumen could not start the sign-in: {e}"))?;
    // Only the command holds the terminal's other end, so reads end when it closes.
    drop(pair.slave);
    let master = pair.master;
    let mut stopper = Stopper {
        pid: child.process_id(),
        killer: Some(child.clone_killer()),
    };
    let opened = master
        .try_clone_reader()
        .and_then(|r| Ok((r, master.take_writer()?)));
    let (mut reader, writer) = match opened {
        Ok(io) => io,
        Err(e) => {
            stopper.kill_now();
            return Err(format!(
                "Lumen could not open a terminal for the sign-in: {e}"
            ));
        }
    };
    let input: Input = Arc::new(Mutex::new(writer));
    let (tx, output) = tokio::sync::mpsc::channel(64);
    let answer = input.clone();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        // The end of the previous read, so a query split across two reads is still answered.
        let mut tail: Vec<u8> = Vec::new();
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 {
                break;
            }
            let chunk = &buf[..n];
            tail.extend_from_slice(chunk);
            if tail.windows(CURSOR_QUERY.len()).any(|w| w == CURSOR_QUERY) {
                tail.clear();
                // Unanswered, the command never starts and the sign-in's own limit ends it.
                if let Ok(mut w) = answer.lock() {
                    let _ = w.write_all(CURSOR_ANSWER).and_then(|_| w.flush());
                }
            } else {
                let keep = tail.len().saturating_sub(CURSOR_QUERY.len() - 1);
                tail.drain(..keep);
            }
            if tx.blocking_send(chunk.to_vec()).is_err() {
                break;
            }
        }
        // The screen showed the token: leave no copy in this buffer.
        buf.fill(0);
        std::hint::black_box(&buf);
    });
    let (done, exited) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        let status = child.wait().ok().map(|s| s.success());
        // The console may still be painting the last screen: let the reader take it first.
        std::thread::sleep(std::time::Duration::from_millis(300));
        // Closing the terminal ends the reader once it has read what is left.
        drop(master);
        let _ = done.send(status);
    });
    Ok(Session {
        output,
        input,
        exited,
        stopper,
    })
}

/// Stops the command and what it started. Dropped without `stop`, it still ends them.
pub(crate) struct Stopper {
    pid: Option<u32>,
    killer: Option<Box<dyn portable_pty::ChildKiller + Send + Sync>>,
}

impl Stopper {
    pub async fn stop(mut self) {
        // A launcher such as `claude.cmd` runs the CLI as its child: stop the whole tree.
        #[cfg(windows)]
        if let Some(pid) = self.pid {
            crate::proc::taskkill(pid).await;
        }
        // The command leads its own session and process group: ask the group, then insist.
        #[cfg(unix)]
        if let Some(pid) = self.pid.and_then(|p| i32::try_from(p).ok()) {
            unsafe {
                libc::kill(-pid, libc::SIGTERM);
            }
            tokio::time::sleep(std::time::Duration::from_millis(1500)).await;
            unsafe {
                libc::kill(-pid, libc::SIGKILL);
            }
        }
        self.kill_now();
    }

    fn kill_now(&mut self) {
        if let Some(mut killer) = self.killer.take() {
            // portable-pty's Windows kill reports success as an error: the result says nothing.
            let _ = killer.kill();
        }
    }
}

impl Drop for Stopper {
    fn drop(&mut self) {
        #[cfg(windows)]
        if self.killer.is_some() {
            if let Some(pid) = self.pid {
                let _ = crate::proc::std_command("taskkill.exe")
                    .args(["/PID", &pid.to_string(), "/T", "/F"])
                    .output();
            }
        }
        #[cfg(unix)]
        if self.killer.is_some() {
            if let Some(pid) = self.pid.and_then(|p| i32::try_from(p).ok()) {
                unsafe {
                    libc::kill(-pid, libc::SIGKILL);
                }
            }
        }
        self.kill_now();
    }
}

/// Types `text` and presses Enter, as a user pasting a code would.
pub(crate) async fn type_line(input: Input, text: String) -> std::io::Result<()> {
    tokio::task::spawn_blocking(move || {
        let mut w = input
            .lock()
            .map_err(|_| std::io::Error::other("terminal input lock failed"))?;
        w.write_all(text.as_bytes())?;
        w.flush()?;
        drop(w);
        // A separate Enter, so the screen reads the code as a paste and not as one keystroke.
        std::thread::sleep(std::time::Duration::from_millis(150));
        let mut w = input
            .lock()
            .map_err(|_| std::io::Error::other("terminal input lock failed"))?;
        w.write_all(b"\r")?;
        w.flush()
    })
    .await
    .map_err(std::io::Error::other)?
}

/// The text a terminal screen shows, one screen row per line: cursor moves to a new row become
/// line breaks, moves to the right become spaces, and colours, links and other control
/// sequences are dropped.
pub(crate) fn text(screen: &str) -> String {
    let mut out = String::with_capacity(screen.len());
    let mut chars = screen.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                // CSI: parameters, then one final byte.
                Some('[') => {
                    let mut params = String::new();
                    let mut last = None;
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            last = Some(c);
                            break;
                        }
                        params.push(c);
                    }
                    match last {
                        // Moves along the row keep words apart.
                        Some('C') => {
                            let n = params.parse::<usize>().unwrap_or(1).clamp(1, 8);
                            out.extend(std::iter::repeat_n(' ', n));
                        }
                        // Jumps along the row (back, or to a column): one space.
                        Some('D' | 'G') => out.push(' '),
                        // Moves to another row start a new line.
                        Some('H' | 'f' | 'E' | 'F' | 'A' | 'B' | 'd') => out.push('\n'),
                        _ => {}
                    }
                }
                // OSC (titles, hyperlinks), DCS, SOS, PM and APC strings: up to BEL or ESC \.
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' {
                            break;
                        }
                        if c == '\x1b' {
                            chars.next_if_eq(&'\\');
                            break;
                        }
                    }
                }
                // Character sets and the like: intermediates, then one final character.
                Some(' '..='/') => {
                    for c in chars.by_ref() {
                        if !(' '..='/').contains(&c) {
                            break;
                        }
                    }
                }
                // Any other escape is two characters long.
                _ => {}
            },
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    out.push('\n');
                }
            }
            c if c.is_control() && c != '\n' && c != '\t' => {}
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_screen_reads_as_lines_of_words() {
        // As `claude setup-token` draws it in a Windows pseudo-console.
        let screen = "\x1b[?25l\x1b[38;2;78;186;101m\n\u{2713}\x1b[1CLong-lived\x1b[1Ctoken\x1b[m\x1b[23;2HYour\x1b[1COAuth\x1b[1Ctoken:\x1b[38;2;255;193;7m\x1b[25;2Hsk-ant-oat01-abc\x1b[38;2;153;153;153m\x1b[27;2HStore\x1b[1Cthis";
        let t = text(screen);
        assert!(t.contains("Your OAuth token:"));
        let lines: Vec<&str> = t.lines().map(str::trim).collect();
        assert!(lines.contains(&"sk-ant-oat01-abc"));
        assert!(lines.contains(&"Store this"));
    }

    #[test]
    fn a_hyperlink_keeps_only_its_visible_text() {
        let screen = "(c to copy)\x1b]8;id=u-1;https://claude.com/a?x=1\x1b\\\x1b[22;1Hhttps://claude.com/a?x=1\x1b[m\x1b]8;;\x1b\\\x1b[24;2HPaste\x1b[1Ccode\x1b[1Chere\x1b]0;title\x07";
        assert_eq!(
            text(screen),
            "(c to copy)\nhttps://claude.com/a?x=1\nPaste code here"
        );
    }

    /// A real pseudo-console: the command draws a prompt, Lumen types a line, the command sees it.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_command_in_the_terminal_reads_a_typed_line() {
        let dir = std::env::temp_dir().join(format!("lumen-pty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("ask.cmd");
        std::fs::write(
            &script,
            "@echo off\r\necho Paste code here if prompted\r\nset /p CODE=\r\necho got %CODE%\r\n",
        )
        .unwrap();
        let mut session = spawn(Spec {
            program: script,
            args: vec![],
            envs: vec![],
            cwd: Some(dir.clone()),
        })
        .unwrap();
        let mut raw = String::new();
        let read = async {
            let mut typed = false;
            while let Some(chunk) = session.output.recv().await {
                raw.push_str(&String::from_utf8_lossy(&chunk));
                let screen = text(&raw);
                if !typed && screen.contains("Paste code") {
                    typed = true;
                    type_line(session.input.clone(), "abc-123".into())
                        .await
                        .unwrap();
                }
                if screen.contains("got abc-123") {
                    return true;
                }
            }
            false
        };
        let seen = tokio::time::timeout(std::time::Duration::from_secs(20), read)
            .await
            .unwrap_or(false);
        let exited = tokio::time::timeout(std::time::Duration::from_secs(10), session.exited).await;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(seen, "screen: {:?}", text(&raw));
        assert_eq!(exited.ok().and_then(|r| r.ok()).flatten(), Some(true));
    }

    /// Stopping ends the command even while it waits for input.
    #[cfg(windows)]
    #[tokio::test]
    async fn a_waiting_command_stops() {
        let dir = std::env::temp_dir().join(format!("lumen-pty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("wait.cmd");
        std::fs::write(&script, "@echo off\r\nset /p CODE=\r\n").unwrap();
        let session = spawn(Spec {
            program: script,
            args: vec![],
            envs: vec![],
            cwd: Some(dir.clone()),
        })
        .unwrap();
        let Session {
            exited, stopper, ..
        } = session;
        stopper.stop().await;
        let exited = tokio::time::timeout(std::time::Duration::from_secs(10), exited).await;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(exited.is_ok(), "the command kept running");
    }

    /// A shell script in a fresh folder, ready to run in the terminal.
    #[cfg(unix)]
    fn sh_script(name: &str, body: &str) -> (PathBuf, PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("lumen-pty-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join(name);
        std::fs::write(&script, format!("#!/bin/sh\n{body}")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, script)
    }

    /// Whether a process is still running (a zombie has ended).
    #[cfg(unix)]
    fn running(pid: i32) -> bool {
        if unsafe { libc::kill(pid, 0) } != 0 {
            return false;
        }
        std::process::Command::new("ps")
            .args(["-o", "stat=", "-p", &pid.to_string()])
            .output()
            .map(|o| {
                let stat = String::from_utf8_lossy(&o.stdout);
                !stat.trim().is_empty() && !stat.trim().starts_with('Z')
            })
            .unwrap_or(false)
    }

    /// The same round trip in a Unix pseudo-terminal, as `claude setup-token` runs on macOS and
    /// Linux: the command sees a terminal, draws a prompt and reads the typed line.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_sh_command_in_the_terminal_reads_a_typed_line() {
        let (dir, script) = sh_script(
            "ask.sh",
            "[ -t 0 ] && [ -t 1 ] || { echo no terminal; exit 2; }\n\
             printf 'Paste code here if prompted\\n'\n\
             read CODE\n\
             printf 'got %s\\n' \"$CODE\"\n",
        );
        let mut session = spawn(Spec {
            program: script,
            args: vec![],
            envs: vec![],
            cwd: Some(dir.clone()),
        })
        .unwrap();
        let mut raw = String::new();
        let read = async {
            let mut typed = false;
            while let Some(chunk) = session.output.recv().await {
                raw.push_str(&String::from_utf8_lossy(&chunk));
                let screen = text(&raw);
                if !typed && screen.contains("Paste code") {
                    typed = true;
                    type_line(session.input.clone(), "abc-123".into())
                        .await
                        .unwrap();
                }
                if screen.contains("got abc-123") {
                    return true;
                }
            }
            false
        };
        let seen = tokio::time::timeout(std::time::Duration::from_secs(20), read)
            .await
            .unwrap_or(false);
        let exited = tokio::time::timeout(std::time::Duration::from_secs(10), session.exited).await;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(seen, "screen: {:?}", text(&raw));
        assert_eq!(exited.ok().and_then(|r| r.ok()).flatten(), Some(true));
    }

    /// A command that fails reports it, so the sign-in does not read its exit as a success.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_failing_sh_command_reports_its_failure() {
        let (dir, script) = sh_script("fail.sh", "echo OAuth error\nexit 1\n");
        let session = spawn(Spec {
            program: script,
            args: vec![],
            envs: vec![],
            cwd: Some(dir.clone()),
        })
        .unwrap();
        let exited = tokio::time::timeout(std::time::Duration::from_secs(10), session.exited).await;
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(exited.ok().and_then(|r| r.ok()).flatten(), Some(false));
    }

    /// The environment of the spec reaches the command, and a removed variable is gone.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_sh_command_gets_the_spec_environment() {
        std::env::set_var("LUMEN_PTY_REMOVED", "leaked");
        let (dir, script) = sh_script(
            "env.sh",
            "printf 'set=%s removed=%s\\n' \"$LUMEN_PTY_SET\" \"${LUMEN_PTY_REMOVED:-none}\"\n",
        );
        let mut session = spawn(Spec {
            program: script,
            args: vec![],
            envs: vec![
                ("LUMEN_PTY_SET".into(), Some("yes".into())),
                ("LUMEN_PTY_REMOVED".into(), None),
            ],
            cwd: Some(dir.clone()),
        })
        .unwrap();
        let mut raw = String::new();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while let Some(chunk) = session.output.recv().await {
                raw.push_str(&String::from_utf8_lossy(&chunk));
            }
        })
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        assert!(text(&raw).contains("set=yes removed=none"), "{raw:?}");
    }

    /// Stopping ends the command and what it started, even while it waits for input.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_waiting_sh_command_stops_with_its_children() {
        let (dir, script) = sh_script("wait.sh", "sleep 300 &\necho $! > child.pid\nread CODE\n");
        let pid_file = dir.join("child.pid");
        let session = spawn(Spec {
            program: script,
            args: vec![],
            envs: vec![],
            cwd: Some(dir.clone()),
        })
        .unwrap();
        let mut child = None;
        for _ in 0..100 {
            child = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok());
            if child.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let child = child.expect("the script started its child");
        assert!(running(child));
        let Session {
            exited, stopper, ..
        } = session;
        stopper.stop().await;
        let exited = tokio::time::timeout(std::time::Duration::from_secs(10), exited).await;
        for _ in 0..100 {
            if !running(child) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(exited.is_ok(), "the command kept running");
        assert!(!running(child), "the command's child kept running");
    }

    /// A sign-in dropped without Stop (the daemon closing it) still ends the command's group.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_dropped_sh_session_ends_its_children() {
        let (dir, script) = sh_script("drop.sh", "sleep 300 &\necho $! > child.pid\nread CODE\n");
        let pid_file = dir.join("child.pid");
        let session = spawn(Spec {
            program: script,
            args: vec![],
            envs: vec![],
            cwd: Some(dir.clone()),
        })
        .unwrap();
        let mut child = None;
        for _ in 0..100 {
            child = std::fs::read_to_string(&pid_file)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok());
            if child.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let child = child.expect("the script started its child");
        drop(session);
        for _ in 0..100 {
            if !running(child) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        let _ = std::fs::remove_dir_all(&dir);
        assert!(!running(child), "the command's child kept running");
    }

    #[test]
    fn other_escapes_leave_no_text() {
        let screen = "\x1b(Bsk-ant-oat01-abc\x1bP1$r0m\x1b\\\x1b_hidden\x1b\\ Store\x1b[5Gthis";
        assert_eq!(text(screen), "sk-ant-oat01-abc Store this");
    }

    #[test]
    fn the_cli_gets_only_its_own_arguments() {
        let mut c = crate::proc::command("launcher");
        c.args(["--lumen-owned-child", "5", "/usr/bin/claude"])
            .env("A", "1")
            .env_remove("SECRET");
        let spec = Spec::from(PathBuf::from("claude"), &["setup-token"], &c);
        assert_eq!(spec.args, vec![OsString::from("setup-token")]);
        assert!(spec.envs.contains(&(OsString::from("SECRET"), None)));
        assert!(spec
            .envs
            .contains(&(OsString::from("A"), Some(OsString::from("1")))));
    }

    #[test]
    fn a_cut_sequence_never_panics() {
        for cut in [
            "\x1b",
            "\x1b[",
            "\x1b[12",
            "\x1b]8;;",
            "\x1b]8;;\x1b",
            "a\r",
            "\x1b(",
            "\x1bP",
        ] {
            let _ = text(cut);
        }
    }
}
