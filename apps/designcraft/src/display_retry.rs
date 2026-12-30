//! Bound only the automatic Wayland connection. winit permits one event loop per
//! process, so both a timeout and an OS error need a fresh process image.

use crate::nightly_session;
use std::os::unix::process::CommandExt as _;
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::time::Duration;

const CONNECTION_TIMEOUT: Duration = Duration::from_secs(10);

pub fn restart(session: &nightly_session::Shared) -> ! {
    log::logger().flush();
    if let Err(error) = nightly_session::reserve_retry(session) {
        log::warn!("Could not reserve the Nightly session for X11: {error}");
        nightly_session::finish_once(session, false);
    }
    let failure = std::env::current_exe().map_or_else(
        |e| e,
        |exe| {
            // The clipboard connects independently of winit. Do not send it back
            // to a stalled compositor or pass a socket number consumed before exec.
            std::process::Command::new(exe)
                .args(std::env::args_os().skip(1))
                .env("DESIGNCRAFT_X11", "1")
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("WAYLAND_SOCKET")
                .exec()
        },
    );
    nightly_session::finish_once(session, false);
    eprintln!("DesignCraft could not restart with X11: {failure}");
    std::process::exit(1)
}

// A rendezvous makes cancellation synchronous. If the deadline already won,
// window creation cannot race ahead and publish a GPU record during exec.
pub fn watch(session: nightly_session::Shared) -> std::io::Result<SyncSender<()>> {
    deadline(CONNECTION_TIMEOUT, move || {
        log::warn!("Wayland initialization timed out, retrying with X11");
        restart(&session);
    })
}

fn deadline(timeout: Duration, retry: impl FnOnce() + Send + 'static) -> std::io::Result<SyncSender<()>> {
    let (connected, wait) = mpsc::sync_channel(0);
    std::thread::Builder::new().name("display-startup".into()).spawn(move || {
        if wait.recv_timeout(timeout) == Err(RecvTimeoutError::Timeout) {
            retry();
        }
    })?;
    Ok(connected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_stalled_connection_retries() {
        let (tx, rx) = mpsc::channel();
        let connected = deadline(CONNECTION_TIMEOUT, move || tx.send(()).unwrap()).unwrap();
        connected.send(()).unwrap();
        assert!(rx.recv().is_err());

        let (tx, rx) = mpsc::channel();
        let _pending = deadline(Duration::ZERO, move || tx.send(()).unwrap()).unwrap();
        rx.recv().unwrap();
    }
}
