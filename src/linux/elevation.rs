//! Linux: one copy of the app at a time. (The Windows module of the same
//! name also handles admin rights; on Linux the app never runs as root, its
//! EC helper does: see src/ec/helper.rs.)
//!
//! The running copy listens on a Unix socket in your private runtime folder
//! (`$XDG_RUNTIME_DIR`, only you can open it). A second launch connects,
//! asks it to show its window, and exits.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

const SOCKET: &str = "dragonslayer.sock";

fn socket_path() -> PathBuf {
    match std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).filter(|p| p.is_absolute()) {
        Some(dir) => dir.join(SOCKET),
        // SAFETY: plain query.
        None => std::env::temp_dir().join(format!("dragonslayer-{}.sock", unsafe { libc::getuid() })),
    }
}

/// Is this process running as root?
pub fn is_elevated() -> bool {
    // SAFETY: plain query.
    unsafe { libc::geteuid() == 0 }
}

/// If a copy is already running, ask it to show its window. True if one was.
pub fn signal_existing() -> bool {
    let Ok(mut s) = UnixStream::connect(socket_path()) else { return false };
    let _ = s.set_write_timeout(Some(Duration::from_secs(1)));
    s.write_all(b"show\n").is_ok()
}

/// In the running copy: calls `on_show` whenever another launch asks for
/// the window. False if the socket couldn't be set up.
pub fn listen_for_show(on_show: impl Fn() + Send + 'static) -> bool {
    let path = socket_path();
    // a socket file left by a copy that crashed: nobody answers on it
    if path.exists() && UnixStream::connect(&path).is_err() {
        let _ = std::fs::remove_file(&path);
    }
    let Ok(listener) = UnixListener::bind(&path) else { return false };
    std::thread::spawn(move || {
        for conn in listener.incoming() {
            let Ok(mut c) = conn else { continue };
            let _ = c.set_read_timeout(Some(Duration::from_secs(1)));
            let mut buf = [0u8; 8];
            if c.read(&mut buf).is_ok_and(|n| buf[..n].starts_with(b"show")) {
                on_show();
            }
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    #[test]
    fn a_second_launch_wakes_the_first() {
        // a private runtime folder for this test only
        let dir = std::env::temp_dir().join(format!("ds-elev-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // SAFETY: single-threaded at this point of the test; no other test
        // in this module reads the variable.
        unsafe { std::env::set_var("XDG_RUNTIME_DIR", &dir) };
        assert!(!signal_existing(), "nobody running yet");
        let shown = Arc::new(AtomicU32::new(0));
        let s2 = shown.clone();
        assert!(listen_for_show(move || {
            s2.fetch_add(1, Ordering::Relaxed);
        }));
        assert!(signal_existing());
        for _ in 0..100 {
            if shown.load(Ordering::Relaxed) == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(shown.load(Ordering::Relaxed), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
