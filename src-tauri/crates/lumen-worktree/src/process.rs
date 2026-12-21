//! Child processes started by Lumen. On Windows every one runs without a console window, so
//! background work never flashes a terminal.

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
