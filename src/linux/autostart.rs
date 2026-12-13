//! Linux: "Start at login" through the desktop's autostart folder
//! (`~/.config/autostart/dragonslayer.desktop`, the XDG standard GNOME, KDE
//! and the others follow). Same API as the Windows Task Scheduler version.
//!
//! No "open without a prompt" task is needed on Linux: the app runs as you,
//! and only its EC helper needs root (src/ec/helper.rs).

use std::path::{Path, PathBuf};

const FILE: &str = "dragonslayer.desktop";

fn config_dir() -> Option<PathBuf> {
    if let Some(x) = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).filter(|p| p.is_absolute()) {
        return Some(x);
    }
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config"))
}

fn file() -> Option<PathBuf> {
    Some(config_dir()?.join("autostart").join(FILE))
}

/// A path as one argument of a desktop entry's Exec line.
fn exec_arg(p: &Path) -> String {
    let s = p.display().to_string();
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c)) {
        return s;
    }
    let mut q = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            // escaped for the Exec quoting, then the backslash itself for
            // the desktop file's string syntax
            q.push_str("\\\\");
        }
        q.push(c);
    }
    q.push('"');
    q
}

fn entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=DragonSlayer\n\
         Comment=Starts DragonSlayer at login and restores fan, battery and keyboard settings.\n\
         Exec={} --startup\n\
         Icon=dragonslayer\n\
         Terminal=false\n\
         X-GNOME-Autostart-enabled=true\n\
         X-GNOME-Autostart-Delay=5\n",
        exec_arg(exe)
    )
}

pub fn is_enabled() -> bool {
    file().is_some_and(|f| f.is_file())
}

/// Run at start: if Start at login is on, re-write the entry for THIS exe,
/// so a moved exe can't leave it pointing at a file that's gone. Returns
/// whether it's on.
pub fn refresh(exe: &Path) -> bool {
    if is_enabled() { enable(exe).is_ok() } else { false }
}

pub fn enable(exe: &Path) -> Result<(), String> {
    let f = file().ok_or("no home folder")?;
    if let Some(dir) = f.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("creating {}: {e}", dir.display()))?;
    }
    std::fs::write(&f, entry(exe)).map_err(|e| format!("writing {}: {e}", f.display()))
}

pub fn disable() -> Result<(), String> {
    let Some(f) = file() else { return Ok(()) };
    match std::fs::remove_file(&f) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("removing {}: {e}", f.display())),
        _ => Ok(()),
    }
}

/// Nothing to keep in sync on Linux (see the module comment).
pub fn sync_open_task(_exe: &Path) {}

/// There is no admin task to hand over to on Linux.
pub fn run_open_task() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_a_valid_entry() {
        let e = entry(Path::new("/opt/dragonslayer/dragonslayer"));
        assert!(e.starts_with("[Desktop Entry]\n"));
        assert!(e.contains("\nExec=/opt/dragonslayer/dragonslayer --startup\n"));
        assert_eq!(exec_arg(Path::new("/home/me/My Apps/ds")), "\"/home/me/My Apps/ds\"");
        assert_eq!(exec_arg(Path::new("/tmp/a$b")), "\"/tmp/a\\\\$b\"");
    }
}
