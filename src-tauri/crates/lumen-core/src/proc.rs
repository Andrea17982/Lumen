//! Child processes started by Lumen. On Windows every one runs without a console window, so
//! background work never flashes a terminal.
use std::path::Path;
use tokio::io::AsyncBufReadExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// An async command with no console window.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    tokio::process::Command::from(std_command(program))
}

/// A blocking command with no console window.
pub fn std_command(program: impl AsRef<std::ffi::OsStr>) -> std::process::Command {
    #[cfg(unix)]
    if let Some(command) = owned::command(program.as_ref()) {
        let mut command = command;
        command.env_remove("ARTIFICIAL_ANALYSIS_API_KEY");
        return command;
    }
    let mut c = std::process::Command::new(program);
    c.env_remove("ARTIFICIAL_ANALYSIS_API_KEY");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// A pipe lifetime, rather than a recorded PID, identifies the daemon to its Unix children.
#[cfg(unix)]
mod owned {
    use std::{
        os::unix::process::CommandExt,
        sync::atomic::{AtomicI32, Ordering},
    };
    static READER: AtomicI32 = AtomicI32::new(-1);
    pub fn enable() -> Result<(), String> {
        unsafe {
            let mut fds = [-1; 2];
            if libc::pipe(fds.as_mut_ptr()) != 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            for fd in fds {
                if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
                    libc::close(fds[0]);
                    libc::close(fds[1]);
                    return Err(std::io::Error::last_os_error().to_string());
                }
            }
            READER.store(fds[0], Ordering::SeqCst);
            // The write end stays open only in the daemon and closes in the kernel on any exit.
            Ok(())
        }
    }
    pub fn command(program: &std::ffi::OsStr) -> Option<std::process::Command> {
        let fd = READER.load(Ordering::SeqCst);
        if fd < 0 {
            return None;
        }
        let mut command =
            std::process::Command::new(std::env::current_exe().expect("Daemon executable"));
        command
            .arg("--lumen-owned-child")
            .arg(fd.to_string())
            .arg(program)
            .process_group(0);
        unsafe {
            command.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Some(command)
    }
    pub fn run() -> Result<i32, String> {
        let args: Vec<_> = std::env::args_os().collect();
        let fd = args
            .get(2)
            .and_then(|s| s.to_str())
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|fd| *fd >= 3)
            .ok_or("Missing owner pipe")?;
        let program = args.get(3).ok_or("Missing child executable")?;
        unsafe {
            if libc::getpgrp() != libc::getpid() {
                return Err("Owned child must lead its private process group".into());
            }
            if libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) < 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
        }
        let mut guard =
            std::process::Command::new(std::env::current_exe().map_err(|e| e.to_string())?);
        guard
            .arg("--lumen-group-guard")
            .arg(fd.to_string())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        unsafe {
            guard.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        // The guard anchors this group until the wrapper exits or the owner pipe closes.
        let mut guard = guard.spawn().map_err(|e| e.to_string())?;
        use std::io::Read;
        let mut ready = [0; 6];
        guard
            .stdout
            .take()
            .ok_or("Missing guard handshake")?
            .read_exact(&mut ready)
            .map_err(|e| e.to_string())?;
        if &ready != b"READY\n" {
            return Err("Process guard did not start".into());
        }
        let status = std::process::Command::new(program)
            .args(&args[4..])
            .status()
            .map_err(|e| e.to_string())?;
        use std::os::unix::process::ExitStatusExt;
        Ok(status
            .code()
            .unwrap_or_else(|| 128 + status.signal().unwrap_or(1)))
    }
    pub fn guard() -> Result<i32, String> {
        let fd = std::env::args()
            .nth(2)
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|fd| *fd >= 3)
            .ok_or("Missing owner pipe")?;
        unsafe {
            let parent = libc::getppid();
            let group = libc::getpgrp();
            if parent != group || group == libc::getpid() {
                return Err("Guard must belong to its supervising parent's group".into());
            }
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
            libc::signal(libc::SIGHUP, libc::SIG_IGN);
            use std::io::Write;
            std::io::stdout()
                .write_all(b"READY\n")
                .map_err(|e| e.to_string())?;
            let mut poll = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            loop {
                let result = libc::poll(&mut poll, 1, 10);
                if libc::getppid() != parent || result > 0 {
                    libc::kill(0, libc::SIGKILL);
                    return Ok(1);
                }
                if result < 0
                    && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted
                {
                    return Err(std::io::Error::last_os_error().to_string());
                }
            }
        }
    }
}
#[cfg(unix)]
pub fn own_processes() -> Result<(), String> {
    owned::enable()
}
#[cfg(unix)]
pub fn run_owned_child() -> Result<i32, String> {
    owned::run()
}
#[cfg(unix)]
pub fn run_group_guard() -> Result<i32, String> {
    owned::guard()
}

/// A line from a child protocol stream, with a hard cap before allocation. NDJSON adapters must
/// not grow a buffer until a newline that may never arrive. The newline is not returned.
///
/// The function is not cancellation safe: partial bytes live in a local buffer, so a caller that
/// drops the future mid-line must not reuse the reader (every current caller ends its turn).
/// On an over-long line the rest of it is consumed, so a caller that chooses to continue stays
/// line-aligned.
pub async fn line<R: tokio::io::AsyncBufRead + Unpin>(
    reader: &mut R,
    limit: usize,
) -> std::io::Result<Option<String>> {
    let mut bytes = Vec::new();
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return if bytes.is_empty() {
                Ok(None)
            } else {
                Ok(Some(finish_line(bytes)))
            };
        }
        if let Some(end) = available.iter().position(|b| *b == b'\n') {
            if bytes.len() + end > limit {
                skip_line(reader).await?;
                return Err(too_long(limit));
            }
            bytes.extend_from_slice(&available[..=end]);
            reader.consume(end + 1);
            return Ok(Some(finish_line(bytes)));
        }
        if bytes.len() + available.len() > limit {
            skip_line(reader).await?;
            return Err(too_long(limit));
        }
        bytes.extend_from_slice(available);
        let taken = available.len();
        reader.consume(taken);
    }
}

/// Consumes the rest of an over-long line, keeping the next read aligned. The caller reports the
/// length error; this only drains through the newline.
async fn skip_line<R: tokio::io::AsyncBufRead + Unpin>(reader: &mut R) -> std::io::Result<()> {
    loop {
        let available = reader.fill_buf().await?;
        if available.is_empty() {
            return Ok(());
        }
        if let Some(end) = available.iter().position(|b| *b == b'\n') {
            reader.consume(end + 1);
            return Ok(());
        }
        let taken = available.len();
        reader.consume(taken);
    }
}

fn finish_line(mut bytes: Vec<u8>) -> String {
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
        if bytes.last() == Some(&b'\r') {
            bytes.pop();
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn too_long(limit: usize) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        format!("A protocol line exceeded {limit} bytes"),
    )
}

/// An integration owns its whole subprocess tree, including descendants of an exited root.
pub struct ServiceChild {
    pub stdin: Option<tokio::process::ChildStdin>,
    pub stdout: Option<tokio::process::ChildStdout>,
    pub stderr: Option<tokio::process::ChildStderr>,
    #[cfg(windows)]
    inner: crate::metadata_windows::MetadataChild,
    #[cfg(not(windows))]
    inner: tokio::process::Child,
    #[cfg(unix)]
    group: Option<u32>,
    finished: bool,
}
impl ServiceChild {
    pub fn spawn(mut command: tokio::process::Command) -> std::io::Result<Self> {
        #[cfg(unix)]
        command.process_group(0);
        command.kill_on_drop(true);
        #[cfg(windows)]
        let mut inner = crate::metadata_windows::MetadataChild::spawn(command)?;
        #[cfg(not(windows))]
        let mut inner = command.spawn()?;
        #[cfg(unix)]
        let group = inner.id();
        Ok(Self {
            stdin: inner.stdin.take(),
            stdout: inner.stdout.take(),
            stderr: inner.stderr.take(),
            inner,
            #[cfg(unix)]
            group,
            finished: false,
        })
    }
    pub fn id(&mut self) -> Option<u32> {
        self.inner.id()
    }
    pub async fn wait(&mut self) -> Result<std::process::ExitStatus, String> {
        #[cfg(windows)]
        {
            self.inner.wait().await
        }
        #[cfg(not(windows))]
        {
            self.inner.wait().await.map_err(|e| e.to_string())
        }
    }
    pub async fn finish(&mut self, success: bool) -> Result<(), String> {
        #[cfg(windows)]
        {
            self.inner.finish(success, None).await?;
        }
        #[cfg(not(windows))]
        {
            if success {
                // An MCP helper receives EOF before finish. Let it close its own
                // native runtime (which can own a separate process group).
                let _ = tokio::time::timeout(std::time::Duration::from_secs(2), self.inner.wait())
                    .await;
            }
            crate::providers::terminate(&mut self.inner).await;
            #[cfg(unix)]
            if let Some(group) = self.group {
                // child.id() is already None after an exited/reaped root. Its
                // saved group still owns any surviving or stubborn descendants.
                unsafe {
                    libc::kill(-(group as i32), libc::SIGKILL);
                }
            }
        }
        self.finished = true;
        Ok(())
    }
}
impl Drop for ServiceChild {
    fn drop(&mut self) {
        #[cfg(unix)]
        if !self.finished {
            if let Some(group) = self.group {
                unsafe {
                    libc::kill(-(group as i32), libc::SIGKILL);
                }
            }
        }
        // Windows KillOnDrop closes the owned Job Object even when cleanup is aborted.
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, BufReader};

    #[tokio::test]
    async fn finishing_an_exited_service_stops_its_remaining_process_group() {
        let mut command = command("sh");
        command
            .args(["-c", "trap '' TERM; sleep 60 & echo $!"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        let mut service = ServiceChild::spawn(command).unwrap();
        let mut lines = BufReader::new(service.stdout.take().unwrap()).lines();
        let descendant = lines
            .next_line()
            .await
            .unwrap()
            .unwrap()
            .trim()
            .parse::<i32>()
            .unwrap();
        service.inner.wait().await.unwrap();
        assert!(
            service.inner.id().is_none(),
            "Root must be reaped before exercising cleanup"
        );
        service.finish(true).await.unwrap();
        let mut stopped = false;
        for _ in 0..50 {
            let status = super::command("ps")
                .args(["-o", "stat=", "-p", &descendant.to_string()])
                .output()
                .await
                .unwrap();
            let state = String::from_utf8_lossy(&status.stdout);
            // An orphan may remain as an OS-owned zombie until reaped; it can
            // no longer execute or hold the service's files and connections.
            if state.trim().is_empty() || state.trim().starts_with('Z') {
                stopped = true;
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        if !stopped {
            unsafe {
                libc::kill(descendant, libc::SIGKILL);
            }
        }
        assert!(stopped, "Exited service left a running descendant");
    }
}

/// `cmd` through the platform shell (`cmd.exe /C` or `sh -c`), in `cwd`, with no stdin.
pub fn shell(cmd: &str, cwd: &Path) -> tokio::process::Command {
    #[cfg(windows)]
    let mut c = {
        let mut c = command("cmd.exe");
        c.args(["/D", "/S", "/C", cmd]);
        c
    };
    #[cfg(not(windows))]
    let mut c = {
        let mut c = command("sh");
        c.args(["-c", cmd]);
        c
    };
    c.current_dir(cwd).stdin(std::process::Stdio::null());
    c
}

/// How long a short official-CLI call may keep running after its caller stopped waiting.
pub const LINGER: std::time::Duration = std::time::Duration::from_secs(120);

/// The output of a short official-CLI call (status, classifier, quota), or None after `wait`.
///
/// On timeout the call is abandoned, not killed: the CLI may be rotating the account's OAuth
/// token, and killing it between the provider's answer and the write of the new token leaves
/// only a revoked one, so the user is signed out. The process is killed only after `linger`.
/// The last resort stops the whole tree (an npm `.cmd` shim has the real CLI as a grandchild);
/// `child` must also be spawned with `kill_on_drop(true)`.
///
/// `finished` runs when the call really ends, whether or not the caller still waits: with the
/// output, or None when it failed or was killed after `linger`. Whatever it owns (an in-flight
/// marker, for example) lives until then.
pub async fn output_unkilled(
    child: tokio::process::Child,
    wait: std::time::Duration,
    linger: std::time::Duration,
    finished: impl FnOnce(Option<&std::process::Output>) + Send + 'static,
) -> Option<std::process::Output> {
    #[cfg(windows)]
    let pid = child.id();
    let running = tokio::spawn(async move {
        // Boxed so it can be dropped (killing the direct child) before `finished` runs.
        let mut output = Box::pin(child.wait_with_output());
        let out = tokio::select! {
            out = &mut output => out.ok(),
            _ = tokio::time::sleep(linger) => {
                // The tree first, while the direct child (often a `.cmd` shim) still exists:
                // dropping `output` kills only that child.
                #[cfg(windows)]
                if let Some(pid) = pid {
                    taskkill(pid).await;
                }
                None
            }
        };
        drop(output);
        finished(out.as_ref());
        out
    });
    // Dropping the handle detaches the task: the child keeps running until it ends or `linger`.
    tokio::time::timeout(wait, running).await.ok()?.ok()?
}

/// Force-stops a process and its children (Windows `taskkill /T /F`).
#[cfg(windows)]
pub async fn taskkill(pid: u32) {
    let _ = command("taskkill.exe")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .output()
        .await;
}

#[cfg(test)]
mod unkilled_tests {
    use super::{output_unkilled, shell};
    use std::time::Duration;

    /// Writes `marker` after about `seconds`.
    fn slow_writer(dir: &std::path::Path, seconds: u32) -> tokio::process::Command {
        #[cfg(windows)]
        let script = format!(
            "ping -n {} 127.0.0.1 > NUL && echo done> marker",
            seconds + 1
        );
        #[cfg(not(windows))]
        let script = format!("sleep {seconds} && echo done > marker");
        let mut c = shell(&script, dir);
        c.stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        c
    }

    #[tokio::test]
    async fn an_abandoned_call_still_finishes_its_write() {
        let dir = crate::test_support::TempDir::new("lumen-unkilled");
        let child = slow_writer(&dir, 2).spawn().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let out = output_unkilled(
            child,
            Duration::from_millis(200),
            Duration::from_secs(30),
            move |out| {
                let _ = tx.send(out.is_some_and(|o| o.status.success()));
            },
        )
        .await;
        assert!(out.is_none(), "the caller stops waiting");
        assert!(
            rx.await.unwrap(),
            "the late result still reaches `finished`"
        );
        let marker = dir.join("marker");
        for _ in 0..100 {
            if marker.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(marker.exists(), "the process was not killed");
    }

    #[tokio::test]
    async fn a_call_past_its_linger_is_killed() {
        let dir = crate::test_support::TempDir::new("lumen-unkilled");
        let child = slow_writer(&dir, 6).spawn().unwrap();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let out = output_unkilled(
            child,
            Duration::from_millis(100),
            Duration::from_millis(300),
            move |out| {
                let _ = tx.send(out.is_none());
            },
        )
        .await;
        assert!(out.is_none());
        assert!(rx.await.unwrap(), "a killed call reports no output");
        // Six seconds leave the tree kill ample time on a loaded machine.
        tokio::time::sleep(Duration::from_secs(9)).await;
        assert!(!dir.join("marker").exists(), "the last resort kill applies");
    }

    /// An npm `.cmd` shim runs the real CLI as a grandchild: the last resort must stop it too.
    #[cfg(windows)]
    async fn grandchild_writes_marker(linger: Duration) -> bool {
        let dir = crate::test_support::TempDir::new("lumen-unkilled-tree");
        let mut c = super::command("cmd.exe");
        c.args([
            "/D",
            "/C",
            "powershell",
            "-NoProfile",
            "-Command",
            "Start-Sleep -Seconds 3; Set-Content -Path marker -Value done",
        ])
        .current_dir(&*dir)
        .stdout(std::process::Stdio::piped())
        .kill_on_drop(true);
        let out = output_unkilled(
            c.spawn().unwrap(),
            Duration::from_millis(100),
            linger,
            |_| {},
        )
        .await;
        assert!(out.is_none());
        tokio::time::sleep(Duration::from_secs(8)).await;
        dir.join("marker").exists()
    }

    #[cfg(windows)]
    #[tokio::test]
    async fn the_last_resort_stops_the_grandchild() {
        assert!(
            grandchild_writes_marker(Duration::from_secs(30)).await,
            "the fixture's grandchild writes the marker when left alone"
        );
        assert!(
            !grandchild_writes_marker(Duration::from_millis(500)).await,
            "the grandchild survived the kill"
        );
    }

    #[tokio::test]
    async fn a_quick_call_returns_its_output() {
        let dir = crate::test_support::TempDir::new("lumen-unkilled");
        let mut c = shell("echo ready", &dir);
        c.stdout(std::process::Stdio::piped()).kill_on_drop(true);
        let out = output_unkilled(
            c.spawn().unwrap(),
            Duration::from_secs(10),
            Duration::from_secs(20),
            |_| {},
        )
        .await
        .unwrap();
        assert!(String::from_utf8_lossy(&out.stdout).contains("ready"));
    }
}

#[cfg(test)]
mod line_tests {
    use super::line;
    use tokio::io::BufReader;

    #[tokio::test]
    async fn a_line_is_bounded_before_it_grows() {
        let mut reader = BufReader::new(&b"one\r\ntwo\n"[..]);
        assert_eq!(line(&mut reader, 16).await.unwrap().as_deref(), Some("one"));
        assert_eq!(line(&mut reader, 16).await.unwrap().as_deref(), Some("two"));
        assert_eq!(line(&mut reader, 16).await.unwrap(), None);
    }

    #[tokio::test]
    async fn an_endless_line_stops_at_the_limit() {
        let mut source = vec![b'x'; 4096];
        source.extend_from_slice(b"\nnext\n");
        let mut reader = BufReader::with_capacity(64, &source[..]);
        let error = line(&mut reader, 128).await.unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert!(error.to_string().contains("128"));
        // The rest of the long line is consumed: the next line is not its tail.
        assert_eq!(
            line(&mut reader, 16).await.unwrap().as_deref(),
            Some("next")
        );
    }

    #[tokio::test]
    async fn the_last_line_needs_no_newline() {
        let mut reader = BufReader::new(&b"last"[..]);
        assert_eq!(
            line(&mut reader, 16).await.unwrap().as_deref(),
            Some("last")
        );
        assert_eq!(line(&mut reader, 16).await.unwrap(), None);
    }
}
