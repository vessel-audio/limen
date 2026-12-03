//! Detached daemon spawning with bounded readiness and useful log failures.

use std::fs::OpenOptions;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use futures_util::TryStreamExt;
use tokio::process::Command;

use crate::config::Paths;
use crate::ipc::{SocketIdentity, subscribe, v1, wire::Push};
use crate::shortcut::program::Program;

const READY_TIMEOUT: Duration = Duration::from_secs(3);
const RETRY_INTERVAL: Duration = Duration::from_millis(50);
const LOG_TAIL_LINES: usize = 20;

/// Start the stable limen executable as a detached daemon.
pub async fn spawn_daemon(paths: &Paths) -> Result<()> {
    let program = Program::find()?;
    spawn_with_program(paths, program.path(), &[])
        .await
        .map(drop)
}

async fn spawn_with_program(
    paths: &Paths,
    program: &Path,
    environment: &[(std::ffi::OsString, std::ffi::OsString)],
) -> Result<u32> {
    let parent = paths
        .log_file
        .parent()
        .context("daemon log path has no parent")?;
    std::fs::create_dir_all(parent)
        .with_context(|| format!("failed to create {}", parent.display()))?;
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(&paths.log_file)
        .with_context(|| format!("failed to open {}", paths.log_file.display()))?;
    std::fs::set_permissions(&paths.log_file, std::fs::Permissions::from_mode(0o600))
        .with_context(|| format!("failed to restrict {}", paths.log_file.display()))?;
    let stdout = log.try_clone()?;
    let mut command = Command::new(program);
    command
        .arg("daemon")
        .envs(environment.iter().cloned())
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout))
        .stderr(Stdio::from(log));
    // SAFETY: setsid has no pointers or borrowed data. The child calls it
    // before exec, with this single-threaded command setup as its only work.
    unsafe {
        command.pre_exec(|| match libc::setsid() {
            -1 => Err(std::io::Error::last_os_error()),
            _ => Ok(()),
        });
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("failed to start {}", program.display()))?;
    let pid = child.id().context("daemon process has no ID")?;
    let result = wait_for_hello(paths, || {
        match child.try_wait().context("failed to wait for daemon")? {
            Some(status) => bail!("daemon exited with {status}"),
            None => Ok(()),
        }
    })
    .await;
    match result {
        Ok(()) => Ok(pid),
        Err(error) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(error.context(format!(
                "daemon startup failed; last {LOG_TAIL_LINES} log lines:\n{}",
                log_tail(paths)
            )))
        }
    }
}

/// Wait until the daemon greets a subscriber; `still_running` fails once
/// the daemon being started is known to have exited.
pub(super) async fn wait_for_hello(
    paths: &Paths,
    mut still_running: impl FnMut() -> Result<()>,
) -> Result<()> {
    tokio::time::timeout(READY_TIMEOUT, async {
        loop {
            still_running()?;
            let error = match subscribe(paths, v1::Analysis::Off).await {
                Ok(mut stream) => match stream.try_next().await {
                    Ok(Some(Push::Hello { .. })) => return Ok(()),
                    Ok(Some(other)) => anyhow!("expected hello, received {other:?}"),
                    Ok(None) => anyhow!("daemon closed the subscription"),
                    Err(error) => error,
                },
                Err(error) => error,
            };
            tracing::debug!(error = %format!("{error:#}"), "daemon is not ready");
            tokio::time::sleep(RETRY_INTERVAL).await;
        }
    })
    .await
    .map_err(|_| {
        anyhow!(
            "daemon did not answer hello within {}s",
            READY_TIMEOUT.as_secs()
        )
    })?
}

fn log_tail(paths: &Paths) -> String {
    match std::fs::read_to_string(&paths.log_file) {
        Ok(contents) => {
            let lines = contents
                .lines()
                .rev()
                .take(LOG_TAIL_LINES)
                .collect::<Vec<_>>();
            match lines.is_empty() {
                true => "(log is empty)".to_string(),
                false => lines.into_iter().rev().collect::<Vec<_>>().join("\n"),
            }
        }
        Err(error) => format!("(cannot read {}: {error})", paths.log_file.display()),
    }
}

#[cfg(test)]
mod tests;

/// Read and validate the daemon PID from a Unix peer's credentials.
pub async fn daemon_peer_pid(paths: &Paths) -> Result<u32> {
    daemon_peer(paths).await.map(|(pid, _)| pid)
}

async fn daemon_peer(paths: &Paths) -> Result<(u32, SocketIdentity)> {
    let socket = SocketIdentity::for_path(paths)?;
    let stream = tokio::net::UnixStream::connect(&paths.socket)
        .await
        .with_context(|| format!("cannot connect to {}", paths.socket.display()))?;
    let (pid, uid) = peer_credentials(&stream).context("cannot read peer credentials")?;
    let pid = peer_pid(pid, uid)?;
    match SocketIdentity::for_path(paths)? == socket {
        true => Ok((pid, socket)),
        false => bail!("daemon socket changed while checking its owner; retry"),
    }
}

/// Peer PID and UID of a connected Unix stream.
#[cfg(target_os = "linux")]
fn peer_credentials(stream: &tokio::net::UnixStream) -> Result<(i32, u32)> {
    let credentials = stream.peer_cred()?;
    Ok((
        credentials.pid().context("peer has no PID")?,
        credentials.uid(),
    ))
}

/// macOS: tokio's `peer_cred` is cfg-gated away, so read the credentials
/// straight off the socket fd.
#[cfg(target_os = "macos")]
fn peer_credentials(stream: &tokio::net::UnixStream) -> Result<(i32, u32)> {
    use std::os::unix::io::AsRawFd;

    let fd = stream.as_raw_fd();
    let mut uid: libc::uid_t = 0;
    let mut gid: libc::gid_t = 0;
    // SAFETY: getpeereid only writes to the two out-pointers, which are valid
    // for the duration of the call.
    let result = unsafe { libc::getpeereid(fd, &mut uid, &mut gid) };
    if result == -1 {
        return Err(std::io::Error::last_os_error()).context("getpeereid failed");
    }
    let mut pid: libc::pid_t = 0;
    let mut length = std::mem::size_of::<libc::pid_t>() as libc::socklen_t;
    // SAFETY: getsockopt writes at most `length` bytes into `pid`, which is
    // exactly the space it points at.
    let result = unsafe {
        libc::getsockopt(
            fd,
            libc::SOL_LOCAL,
            libc::LOCAL_PEERPID,
            &mut pid as *mut libc::pid_t as *mut libc::c_void,
            &mut length,
        )
    };
    if result == -1 {
        return Err(std::io::Error::last_os_error()).context("getsockopt LOCAL_PEERPID failed");
    }
    Ok((pid, uid))
}

/// Validated process and socket identities captured before daemon termination.
#[derive(Debug)]
pub struct DaemonTermination {
    /// Same-UID daemon process that received SIGTERM.
    pub pid: u32,
    /// Socket path identity captured before signaling that process.
    pub socket: SocketIdentity,
}

/// SIGTERM an outdated daemon after the caller has obtained user confirmation.
/// Return identities needed to wait and clean up without touching a replacement.
pub async fn terminate_daemon(paths: &Paths) -> Result<DaemonTermination> {
    let (pid, socket) = daemon_peer(paths).await?;
    // SAFETY: kill is called with a validated positive PID and SIGTERM, with no
    // pointers or borrowed memory. UID was checked before this call.
    let result = unsafe { libc::kill(pid as i32, libc::SIGTERM) };
    if result == -1 {
        return Err(std::io::Error::last_os_error()).context("failed to terminate daemon");
    }
    Ok(DaemonTermination { pid, socket })
}

fn peer_pid(pid: i32, uid: u32) -> Result<u32> {
    // SAFETY: geteuid has no arguments, pointers, or memory-safety preconditions.
    let effective = unsafe { libc::geteuid() };
    if uid != effective {
        bail!("refusing to signal a daemon owned by another UID");
    }
    if pid <= 0 {
        bail!("peer has an invalid PID");
    }
    Ok(pid as u32)
}
