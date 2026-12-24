//! Ownership helpers shared by the agent engine and local inference server.
pub fn configure(command: &mut tokio::process::Command) {
    command.kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    #[cfg(target_os = "linux")]
    {
        let parent = nix::unistd::getpid();
        // Only async-signal-safe syscalls run between fork and exec. The parent
        // check closes the race where it exits before PR_SET_PDEATHSIG is set.
        unsafe {
            command.pre_exec(move || {
                nix::sys::prctl::set_pdeathsig(nix::sys::signal::Signal::SIGKILL)?;
                if nix::unistd::getppid() != parent {
                    return Err(std::io::Error::from_raw_os_error(
                        nix::errno::Errno::ECHILD as i32,
                    ));
                }
                Ok(())
            });
        }
    }
}

/// End a program's whole group, also after the program itself has gone.
#[cfg(unix)]
pub fn kill_group(id: u32) {
    let _ = nix::sys::signal::killpg(
        nix::unistd::Pid::from_raw(id as i32),
        nix::sys::signal::Signal::SIGKILL,
    );
}

pub async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let (Ok(mut terminate), Ok(mut hangup)) = (
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        ) {
            tokio::select! {
                _=terminate.recv()=>{},
                _=hangup.recv()=>{},
                _=tokio::signal::ctrl_c()=>{},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}

/// The program file to start again as a child. After an update Linux calls the
/// running one "alt (deleted)"; the new file is at the old place.
pub fn own_program() -> std::io::Result<std::path::PathBuf> {
    std::env::current_exe().map(still_there)
}
fn still_there(running: std::path::PathBuf) -> std::path::PathBuf {
    match running.to_string_lossy().strip_suffix(" (deleted)") {
        Some(path) if !running.exists() && std::path::Path::new(path).exists() => path.into(),
        _ => running,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_replaced_program_is_found_at_its_old_place() {
        let dir = tempfile::tempdir().unwrap();
        let alt = dir.path().join("alt");
        let gone = dir.path().join("alt (deleted)");
        assert_eq!(still_there(gone.clone()), gone);
        std::fs::write(&alt, "").unwrap();
        assert_eq!(still_there(gone.clone()), alt);
        // A program really called that keeps its name.
        std::fs::write(&gone, "").unwrap();
        assert_eq!(still_there(gone.clone()), gone);
    }
}
