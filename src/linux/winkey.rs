//! Linux: Super-key lock. On GNOME a press of the Super (Windows) key opens
//! the Activities overview over whatever is running: the Linux version of
//! the Start menu throwing you out of a game. While locked, GNOME's overview
//! key (`org.gnome.mutter overlay-key`) is switched off; unlocking, and
//! quitting the app, give it back. Other desktops: unavailable.
//! Pure software: nothing is written to the laptop.
//!
//! Same API as the Windows keyboard-hook version, plus `release`.

use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

static LOCKED: AtomicBool = AtomicBool::new(false);
/// Fixed path, never PATH.
const GSETTINGS: &str = "/usr/bin/gsettings";
const SCHEMA: &str = "org.gnome.mutter";
const KEY: &str = "overlay-key";

fn get() -> Option<String> {
    let out = Command::new(GSETTINGS).args(["get", SCHEMA, KEY]).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn set(value: &str) -> bool {
    if !Command::new(GSETTINGS).args(["set", SCHEMA, KEY, value]).output().is_ok_and(|o| o.status.success()) {
        return false;
    }
    // dconf stores the change a moment later: wait until it reads back, so
    // a quick lock right after an unlock can't save a stale value
    for _ in 0..15 {
        if get().as_deref() == Some(value) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    true
}

/// Where the user's own overview key is kept while locked, so it comes back
/// even if the app was killed while locked.
fn saved_path() -> Option<PathBuf> {
    crate::settings::Settings::path().map(|p| p.with_file_name("overlay-key.txt"))
}

/// Gives the user's overview key back (if we took it).
fn restore() {
    let Some(p) = saved_path() else { return };
    if let Ok(v) = std::fs::read_to_string(&p)
        && set(v.trim())
    {
        let _ = std::fs::remove_file(&p);
    }
}

/// Checks the desktop supports it (once). Returns false if not.
pub fn start() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(|| {
        let ok = get().is_some();
        if ok {
            // left locked by a copy that didn't quit normally
            restore();
        }
        ok
    })
}

pub fn set_locked(on: bool) {
    if !start() || LOCKED.load(Ordering::Relaxed) == on {
        return;
    }
    if on {
        let Some(p) = saved_path() else { return };
        let Some(current) = get() else { return };
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&p, &current).is_err() || !set("''") {
            return;
        }
    } else {
        restore();
    }
    LOCKED.store(on, Ordering::Relaxed);
}

pub fn is_locked() -> bool {
    LOCKED.load(Ordering::Relaxed)
}

/// The app is quitting: give the key back without changing the saved
/// choice (the next start locks it again if it was on).
pub fn release() {
    if LOCKED.swap(false, Ordering::Relaxed) {
        restore();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Locks and unlocks GNOME's Super key for real (and checks it comes
    /// back). Run by hand: cargo test locks_the_super_key -- --ignored
    #[test]
    #[ignore]
    fn locks_the_super_key() {
        // (the real settings folder: pointing XDG_CONFIG_HOME elsewhere
        // would also move gsettings' own database)
        let dir = saved_path().unwrap().parent().unwrap().to_path_buf();
        let existed = dir.exists();
        let before = get().expect("GNOME");
        /// Puts the user's key back even if an assertion fails.
        struct Restore(String);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = Command::new(GSETTINGS).args(["set", SCHEMA, KEY, &self.0]).status();
            }
        }
        let _restore = Restore(before.clone());
        assert!(start());
        set_locked(true);
        assert!(is_locked());
        assert_eq!(get().as_deref(), Some("''"));
        release();
        assert!(!is_locked());
        assert_eq!(get(), Some(before.clone()), "given back on quit");
        // quick lock / unlock / lock / unlock: never saves a stale value
        for _ in 0..3 {
            set_locked(true);
            set_locked(false);
        }
        assert_eq!(get(), Some(before));
        assert!(!saved_path().unwrap().exists(), "nothing left behind");
        if !existed {
            let _ = std::fs::remove_dir(dir);
        }
    }
}
