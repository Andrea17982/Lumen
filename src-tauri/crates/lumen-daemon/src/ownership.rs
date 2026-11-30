/// The kernel closes this job on a crash too; never recover children by a bare, reusable PID.
#[cfg(windows)]
pub fn install() -> Result<(), String> {
    use windows::Win32::System::{JobObjects::*, Threading::GetCurrentProcess};
    unsafe {
        let job = CreateJobObjectW(None, None).map_err(|e| e.to_string())?;
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if let Err(error) = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&info) as u32,
        )
        .and_then(|_| AssignProcessToJobObject(job, GetCurrentProcess()))
        {
            let _ = windows::Win32::Foundation::CloseHandle(job);
            return Err(error.to_string());
        }
        // Intentionally held until process termination, including all nested inference jobs.
        JOB.store(job.0 as usize, std::sync::atomic::Ordering::SeqCst);
    }
    Ok(())
}
#[cfg(windows)]
static JOB: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Whether a connected client is a process this service started, at any depth. Such a client
/// (an agent CLI, a command it ran, a check) must not drive the service: it could approve its
/// own requests. Errors count as started by Lumen, so an unidentifiable client is refused.
#[cfg(windows)]
pub fn started_by_service(raw: *mut std::ffi::c_void) -> bool {
    let job = JOB.load(std::sync::atomic::Ordering::SeqCst);
    if job == 0 {
        return true;
    }
    lumen_ipc::peer::client_in_job(raw, windows::Win32::Foundation::HANDLE(job as _))
        .unwrap_or(true)
}
#[cfg(unix)]
pub fn started_by_service(io: &tokio::net::UnixStream) -> bool {
    lumen_ipc::started_by(io, std::process::id()).unwrap_or(true)
}
#[cfg(unix)]
pub fn install() -> Result<(), String> {
    lumen_core::own_processes()
}
