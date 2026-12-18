use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
pub const PROTOCOL: u32 = 2;
pub const MAX_FRAME: usize = 40 * 1024 * 1024;

/// Only small command replies are persisted; credentials and read-only output are excluded.
pub fn receipted(command: &str) -> bool {
    matches!(
        command,
        "create_session"
            | "send_message"
            | "queue_message"
            | "cancel_run"
            | "answer_question"
            | "gatekeeper_decide"
            | "resume_at_reset"
            | "continue_elsewhere"
            | "orchestra_answer"
            | "orchestra_approve"
            | "orchestra_cancel"
            | "orchestra_resume"
            | "orchestra_raise"
            | "merge_task_pr"
            | "rewind"
            | "compact_session"
            | "repair_remove_task"
    )
}

/// How long a client waits for one reply. Commands that run a check, a publish, an
/// install, a sign-in or an Orchestra step can legitimately take minutes; everything else
/// answers from the store and a silent service must not leave the interface waiting forever.
pub fn deadline(command: &str) -> std::time::Duration {
    let long = matches!(
        command,
        "run_project_check"
            | "publish_task"
            | "merge_task_pr"
            | "discard_task"
            | "compact_session"
            | "plugin_install"
            | "install_skill"
            | "capture_screenshot"
            | "refresh_usage"
            | "provider_health"
            | "account_status"
            | "list_models"
            | "mcp_health"
            | "login_account"
            | "repair"
            | "__shutdown"
    ) || command.starts_with("orchestra_")
        || command.starts_with("login_");
    std::time::Duration::from_secs(if long { 15 * 60 } else { 3 * 60 })
}

pub fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
pub fn binary_digest(path: &Path) -> Result<String, String> {
    std::fs::read(path)
        .map(|b| digest(&b))
        .map_err(|e| e.to_string())
}
pub fn endpoint(root: &Path) -> Result<PathBuf, String> {
    let root = dunce::canonicalize(root).map_err(|e| e.to_string())?;
    let key = digest(root.to_string_lossy().as_bytes());
    #[cfg(windows)]
    {
        Ok(PathBuf::from(format!(r"\\.\pipe\lumen-{}", &key[..32])))
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let dir = std::env::temp_dir().join(format!("lumen-{}", unsafe { libc::geteuid() }));
        match std::fs::create_dir(&dir) {
            Ok(()) => std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
                .map_err(|e| e.to_string())?,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.to_string()),
        }
        let meta = std::fs::symlink_metadata(&dir).map_err(|e| e.to_string())?;
        if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } || meta.mode() & 0o077 != 0 {
            return Err("Local IPC directory is not private".into());
        }
        Ok(dir.join(format!("{}.sock", &key[..32])))
    }
}
pub async fn write<T: Serialize>(
    io: &mut (impl AsyncWrite + Unpin),
    value: &T,
) -> Result<(), String> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_FRAME {
        return Err("Local IPC frame is too large".into());
    }
    io.write_u32(bytes.len() as u32)
        .await
        .map_err(|e| e.to_string())?;
    io.write_all(&bytes).await.map_err(|e| e.to_string())?;
    io.flush().await.map_err(|e| e.to_string())
}
pub async fn read<T: DeserializeOwned>(io: &mut (impl AsyncRead + Unpin)) -> Result<T, String> {
    let bytes = read_packet(io).await?;
    serde_json::from_slice(&bytes).map_err(|_| "Invalid local IPC JSON".into())
}
pub async fn read_packet(io: &mut (impl AsyncRead + Unpin)) -> Result<Vec<u8>, String> {
    let len = io.read_u32().await.map_err(|e| e.to_string())? as usize;
    if len == 0 || len > MAX_FRAME {
        return Err("Invalid local IPC frame length".into());
    }
    // Grows with what the peer actually sends, not with the length it announces.
    let mut bytes = Vec::with_capacity(len.min(64 * 1024));
    io.take(len as u64)
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    if bytes.len() != len {
        return Err("Truncated local IPC frame".into());
    }
    Ok(bytes)
}
#[derive(Serialize, Deserialize)]
pub struct Request {
    pub protocol: u32,
    pub build: String,
    pub command: String,
    pub args: Value,
    #[serde(default)]
    pub command_id: Option<String>,
}
#[derive(Serialize, Deserialize)]
pub struct Reply {
    pub result: Result<Value, String>,
}

#[cfg(windows)]
pub type Stream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
pub type Stream = tokio::net::UnixStream;
/// The process that serves `endpoint`, after the same-user check `connect` makes. Used only by
/// the desktop shell's Repair to stop a service that no longer answers.
pub async fn server_pid(endpoint: &Path) -> Option<u32> {
    let io = connect(endpoint).await.ok()?;
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, System::Pipes::GetNamedPipeServerProcessId};
        let mut pid = 0;
        // SAFETY: the handle belongs to `io`, a connected pipe that outlives this call, and
        // `pid` is a valid out-pointer.
        unsafe { GetNamedPipeServerProcessId(HANDLE(io.as_raw_handle()), &mut pid) }.ok()?;
        Some(pid)
    }
    #[cfg(unix)]
    {
        io.peer_cred()
            .ok()?
            .pid()
            .and_then(|p| u32::try_from(p).ok())
    }
}

/// Whether nothing listens on the endpoint at all. A busy or unverified endpoint is not absent:
/// a hung service whose pipe instances are all taken must not pass for a stopped one.
pub async fn absent(endpoint: &Path) -> bool {
    #[cfg(windows)]
    {
        // ERROR_FILE_NOT_FOUND: no pipe instance exists under this name.
        matches!(
            tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint),
            Err(e) if e.raw_os_error() == Some(2)
        )
    }
    #[cfg(unix)]
    {
        matches!(
            tokio::net::UnixStream::connect(endpoint).await,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused)
        )
    }
}

pub async fn connect(endpoint: &Path) -> Result<Stream, String> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        let mut attempts = 0;
        let io = loop {
            match tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint) {
                Ok(io) => break io,
                Err(e) if e.raw_os_error() == Some(231) && attempts < 250 => {
                    attempts += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                Err(e) => return Err(e.to_string()),
            }
        };
        peer::verify_server(io.as_raw_handle())?;
        Ok(io)
    }
    #[cfg(unix)]
    {
        let io = tokio::net::UnixStream::connect(endpoint)
            .await
            .map_err(|e| e.to_string())?;
        verify_unix(&io)?;
        Ok(io)
    }
}
#[cfg(unix)]
pub fn verify_unix(io: &tokio::net::UnixStream) -> Result<(), String> {
    if io.peer_cred().map_err(|e| e.to_string())?.uid() != unsafe { libc::geteuid() } {
        return Err("IPC peer belongs to another user".into());
    }
    Ok(())
}

/// The reply to a client the service started itself: an agent's command must never approve,
/// send or stop anything through the channel that the user's window uses.
pub const STARTED_BY_LUMEN: &str = "Lumen does not accept commands from processes it started, such as an agent's tools or checks. Use the Lumen window.";

/// Whether the connected client descends from `service` (the daemon's PID): directly, or through
/// the private process group of a child Lumen started, which outlives a reparented descendant.
/// A process that leaves its group and session on purpose is not recognised; see docs/permissions.md.
#[cfg(unix)]
pub fn started_by(io: &tokio::net::UnixStream, service: u32) -> Result<bool, String> {
    let pid = io
        .peer_cred()
        .map_err(|e| e.to_string())?
        .pid()
        .and_then(|p| u32::try_from(p).ok())
        .ok_or("Cannot identify the IPC client process")?;
    if unix_tree::descends(pid, service) {
        return Ok(true);
    }
    // SAFETY: getpgid only reads the process table; an unknown pid returns -1.
    let group = unsafe { libc::getpgid(pid as libc::pid_t) };
    // SAFETY: as above, for this process.
    let own = unsafe { libc::getpgid(0) };
    if group < 0 {
        // The client exited after connecting: nothing can vouch for it.
        return Err("Cannot identify the IPC client process".into());
    }
    Ok(group != own && unix_tree::descends(group as u32, service))
}

#[cfg(unix)]
mod unix_tree {
    /// True when an ancestor of `pid` (not `pid` itself) is `ancestor`.
    pub fn descends(mut pid: u32, ancestor: u32) -> bool {
        // A cycle is impossible in a live tree, but the depth bound keeps a racing
        // reparent from looping.
        for _ in 0..128 {
            match parent(pid) {
                Some(next) if next == ancestor => return true,
                Some(next) if next > 1 && next != pid => pid = next,
                _ => return false,
            }
        }
        false
    }
    #[cfg(target_os = "linux")]
    fn parent(pid: u32) -> Option<u32> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // The command name may hold spaces and parentheses; fields resume after the last ')'.
        let rest = &stat[stat.rfind(')')? + 1..];
        rest.split_whitespace().nth(1)?.parse().ok()
    }
    #[cfg(target_os = "macos")]
    fn parent(pid: u32) -> Option<u32> {
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::proc_bsdinfo>() as libc::c_int;
        // SAFETY: `info` is a writable buffer of exactly `size` bytes for PROC_PIDTBSDINFO.
        let read = unsafe {
            libc::proc_pidinfo(
                pid as libc::c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                (&mut info as *mut libc::proc_bsdinfo).cast(),
                size,
            )
        };
        (read == size).then_some(info.pbi_ppid)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    fn parent(_pid: u32) -> Option<u32> {
        None
    }
}

#[derive(Clone)]
pub struct Client {
    pub endpoint: PathBuf,
    pub build: String,
}
impl Client {
    pub async fn start(&self, command: &str, args: Value) -> Result<Stream, String> {
        self.start_request(command, args, None).await
    }
    async fn start_request(
        &self,
        command: &str,
        args: Value,
        command_id: Option<String>,
    ) -> Result<Stream, String> {
        let mut io = connect(&self.endpoint).await?;
        write(
            &mut io,
            &Request {
                protocol: PROTOCOL,
                build: self.build.clone(),
                command: command.into(),
                args,
                command_id,
            },
        )
        .await?;
        Ok(io)
    }
    pub async fn call(&self, command: &str, args: Value) -> Result<Value, String> {
        self.call_within(command, args, deadline(command)).await
    }
    async fn call_within(
        &self,
        command: &str,
        args: Value,
        limit: std::time::Duration,
    ) -> Result<Value, String> {
        let id = receipted(command).then(|| uuid::Uuid::new_v4().to_string());
        let mut retried = false;
        loop {
            let reply = tokio::time::timeout(limit, async {
                let mut io = self
                    .start_request(command, args.clone(), id.clone())
                    .await?;
                read::<Reply>(&mut io).await
            })
            .await;
            match reply {
                Ok(Ok(reply)) => return reply.result,
                // A lost connection is retried once under the same receipt; a timeout is not,
                // because the service may still be running the command.
                Ok(Err(_)) if id.is_some() && !retried => retried = true,
                Ok(Err(error)) => return Err(match id {
                    Some(id) => format!("Cannot confirm command {id}: {error}. Review its result before submitting new work."),
                    None => error,
                }),
                Err(_) => return Err(match id {
                    Some(id) => format!("Cannot confirm command {id}: the service did not answer in time. Review its result before submitting new work."),
                    None => "The Lumen service did not answer in time. Open Repair Lumen if this keeps happening.".into(),
                }),
            }
        }
    }
}
#[cfg(windows)]
pub mod peer {
    use windows::Win32::Security::RevertToSelf;
    use windows::Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::{EqualSid, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER},
        System::{
            Pipes::{GetNamedPipeServerProcessId, ImpersonateNamedPipeClient},
            Threading::{
                GetCurrentProcess, GetCurrentThread, OpenProcess, OpenProcessToken,
                OpenThreadToken, PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
    };
    struct Token(HANDLE);
    impl Drop for Token {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
    fn user(token: HANDLE) -> Result<Vec<usize>, String> {
        unsafe {
            let mut n = 0;
            let _ = GetTokenInformation(token, TokenUser, None, 0, &mut n);
            if n == 0 {
                return Err("Cannot read IPC identity".into());
            }
            let mut data = vec![0usize; (n as usize).div_ceil(std::mem::size_of::<usize>())];
            GetTokenInformation(token, TokenUser, Some(data.as_mut_ptr().cast()), n, &mut n)
                .map_err(|e| e.to_string())?;
            Ok(data)
        }
    }
    fn same(token: HANDLE) -> Result<(), String> {
        unsafe {
            let mut own = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut own)
                .map_err(|e| e.to_string())?;
            let own = Token(own);
            let a = user(own.0)?;
            let b = user(token)?;
            let a = &*(a.as_ptr().cast::<TOKEN_USER>());
            let b = &*(b.as_ptr().cast::<TOKEN_USER>());
            if EqualSid(a.User.Sid, b.User.Sid).is_err() {
                return Err("IPC peer belongs to another user".into());
            }
            Ok(())
        }
    }
    pub fn verify_server(raw: *mut std::ffi::c_void) -> Result<(), String> {
        unsafe {
            let mut pid = 0;
            GetNamedPipeServerProcessId(HANDLE(raw), &mut pid).map_err(|e| e.to_string())?;
            let process = Token(
                OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                    .map_err(|e| e.to_string())?,
            );
            let mut token = HANDLE::default();
            OpenProcessToken(process.0, TOKEN_QUERY, &mut token).map_err(|e| e.to_string())?;
            let token = Token(token);
            same(token.0)
        }
    }
    /// Whether the pipe client runs inside `job`. The service places itself in a kill-on-close
    /// job without breakaway, so every process it starts (an agent CLI, its tools, a check)
    /// inherits that job and cannot leave it. Call this before reading the request. The
    /// process id is reported by the pipe for the client that connected; it could only name
    /// another process if that client exited and its id was reused before `OpenProcess`.
    pub fn client_in_job(raw: *mut std::ffi::c_void, job: HANDLE) -> Result<bool, String> {
        use windows::Win32::System::{
            JobObjects::IsProcessInJob, Pipes::GetNamedPipeClientProcessId,
        };
        unsafe {
            let mut pid = 0;
            GetNamedPipeClientProcessId(HANDLE(raw), &mut pid).map_err(|e| e.to_string())?;
            let process = Token(
                OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
                    .map_err(|_| "Cannot identify the IPC client process".to_string())?,
            );
            let mut inside = windows::core::BOOL(0);
            IsProcessInJob(process.0, Some(job), &mut inside).map_err(|e| e.to_string())?;
            Ok(inside.as_bool())
        }
    }
    pub fn verify_client(raw: *mut std::ffi::c_void) -> Result<(), String> {
        unsafe {
            ImpersonateNamedPipeClient(HANDLE(raw)).map_err(|e| e.to_string())?;
            let mut token = HANDLE::default();
            let opened = OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut token);
            // No await or return is allowed while the worker impersonates the client.
            if RevertToSelf().is_err() {
                std::process::abort();
            }
            opened.map_err(|e| e.to_string())?;
            let token = Token(token);
            same(token.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_frame_shorter_than_announced_is_refused() {
        let (mut peer, mut io) = tokio::io::duplex(64);
        tokio::io::AsyncWriteExt::write_u32(&mut peer, MAX_FRAME as u32)
            .await
            .unwrap();
        tokio::io::AsyncWriteExt::write_all(&mut peer, b"abc")
            .await
            .unwrap();
        drop(peer);
        assert_eq!(
            read_packet(&mut io).await.unwrap_err(),
            "Truncated local IPC frame"
        );
    }
    #[tokio::test]
    async fn lost_reply_retries_the_same_id_but_domain_errors_and_reads_do_not_retry() {
        for (command, attempts) in [("create_session", 2), ("list_sessions", 1)] {
            #[cfg(windows)]
            let endpoint = PathBuf::from(format!(
                r"\\.\pipe\lumen-receipt-test-{}",
                uuid::Uuid::new_v4()
            ));
            #[cfg(unix)]
            // Darwin's temporary directory already consumes much of the Unix socket path limit.
            let endpoint = std::env::temp_dir().join(uuid::Uuid::new_v4().simple().to_string());
            #[cfg(windows)]
            let mut listener = tokio::net::windows::named_pipe::ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&endpoint)
                .unwrap();
            #[cfg(unix)]
            let listener = tokio::net::UnixListener::bind(&endpoint).unwrap();
            let client = Client {
                endpoint: endpoint.clone(),
                build: "fixture".into(),
            };
            let server_endpoint = endpoint.clone();
            let server = tokio::spawn(async move {
                let mut previous = None;
                for attempt in 0..attempts {
                    #[cfg(windows)]
                    let mut io = {
                        listener.connect().await.unwrap();
                        let connected = listener;
                        listener = tokio::net::windows::named_pipe::ServerOptions::new()
                            .reject_remote_clients(true)
                            .create(&server_endpoint)
                            .unwrap();
                        connected
                    };
                    #[cfg(unix)]
                    let (mut io, _) = listener.accept().await.unwrap();
                    let request: Request = read(&mut io).await.unwrap();
                    assert_eq!(request.command, command);
                    assert_eq!(request.args, serde_json::json!({"workspace":"fixture"}));
                    if attempt == 0 {
                        assert_eq!(request.command_id.is_some(), receipted(command));
                        previous = request.command_id;
                        // Commit succeeded, but the transport closes before delivering its reply.
                    } else {
                        assert_eq!(request.command_id, previous);
                        write(
                            &mut io,
                            &Reply {
                                result: Err("saved domain error".into()),
                            },
                        )
                        .await
                        .unwrap();
                    }
                }
                #[cfg(unix)]
                std::fs::remove_file(server_endpoint).unwrap();
            });
            let error = tokio::time::timeout(
                std::time::Duration::from_secs(5),
                client.call(command, serde_json::json!({"workspace":"fixture"})),
            )
            .await
            .unwrap()
            .unwrap_err();
            if receipted(command) {
                assert_eq!(error, "saved domain error");
            }
            server.await.unwrap();
        }
    }
    #[test]
    fn recovery_commands_have_a_receipt() {
        for command in ["rewind", "compact_session", "repair_remove_task"] {
            assert!(receipted(command), "{command}");
        }
    }

    #[test]
    fn long_commands_get_the_long_deadline() {
        let long = std::time::Duration::from_secs(15 * 60);
        for command in [
            "login_start",
            "login_account",
            "orchestra_start",
            "repair",
            "__shutdown",
        ] {
            assert_eq!(deadline(command), long, "{command}");
        }
        for command in ["list_sessions", "create_session", "send_message"] {
            assert_eq!(deadline(command), std::time::Duration::from_secs(180));
        }
    }
    #[tokio::test]
    async fn a_command_that_never_answers_times_out_without_a_retry() {
        for command in ["create_session", "list_sessions"] {
            #[cfg(windows)]
            let endpoint = PathBuf::from(format!(
                r"\\.\pipe\lumen-timeout-test-{}",
                uuid::Uuid::new_v4()
            ));
            #[cfg(unix)]
            let endpoint = std::env::temp_dir().join(uuid::Uuid::new_v4().simple().to_string());
            #[cfg(windows)]
            let listener = tokio::net::windows::named_pipe::ServerOptions::new()
                .first_pipe_instance(true)
                .reject_remote_clients(true)
                .create(&endpoint)
                .unwrap();
            #[cfg(unix)]
            let listener = tokio::net::UnixListener::bind(&endpoint).unwrap();
            let client = Client {
                endpoint: endpoint.clone(),
                build: "fixture".into(),
            };
            let server_endpoint = endpoint.clone();
            let (done, finished) = tokio::sync::oneshot::channel::<()>();
            let server = tokio::spawn(async move {
                #[cfg(windows)]
                let (mut io, next) = {
                    listener.connect().await.unwrap();
                    let next = tokio::net::windows::named_pipe::ServerOptions::new()
                        .reject_remote_clients(true)
                        .create(&server_endpoint)
                        .unwrap();
                    (listener, next)
                };
                #[cfg(unix)]
                let (mut io, _) = listener.accept().await.unwrap();
                let request: Request = read(&mut io).await.unwrap();
                assert_eq!(request.command, command);
                // Hold the connection without replying, then check that no second attempt arrives.
                finished.await.unwrap();
                #[cfg(windows)]
                let again =
                    tokio::time::timeout(std::time::Duration::from_millis(300), next.connect())
                        .await;
                #[cfg(unix)]
                let again =
                    tokio::time::timeout(std::time::Duration::from_millis(300), listener.accept())
                        .await;
                assert!(again.is_err(), "{command} was sent twice");
                drop(io);
                #[cfg(unix)]
                std::fs::remove_file(server_endpoint).unwrap();
            });
            let error = client
                .call_within(
                    command,
                    serde_json::json!({}),
                    std::time::Duration::from_millis(300),
                )
                .await
                .unwrap_err();
            done.send(()).unwrap();
            server.await.unwrap();
            if receipted(command) {
                assert!(error.starts_with("Cannot confirm command"), "{error}");
                assert!(error.contains("did not answer in time"), "{error}");
            } else {
                assert!(error.contains("did not answer in time"), "{error}");
            }
        }
    }
    #[tokio::test]
    async fn framing_rejects_oversize_before_allocation_and_invalid_json() {
        let (mut a, mut b) = tokio::io::duplex(128);
        a.write_u32((MAX_FRAME + 1) as u32).await.unwrap();
        assert!(read::<Value>(&mut b).await.unwrap_err().contains("length"));
        a.write_u32(1).await.unwrap();
        a.write_all(b"{").await.unwrap();
        assert!(read::<Value>(&mut b).await.is_err());
        write(&mut a, &serde_json::json!({"ok":true}))
            .await
            .unwrap();
        assert_eq!(read::<Value>(&mut b).await.unwrap()["ok"], true);
    }
}
