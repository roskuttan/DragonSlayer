//! Linux: power profiles (Power Saver / Balanced / Performance) from
//! power-profiles-daemon, the Linux counterpart of Windows power plans.
//! Same API as the Windows `src/power.rs`.
//!
//! Talks to the daemon over D-Bus with `busctl` (a small C program; the
//! `powerprofilesctl` script is far slower to start, and the app asks for
//! the active profile every second). Switching is allowed for the active
//! desktop user by the daemon's own polkit rules: no root needed.

use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Fixed path, never PATH.
const BUSCTL: &str = "/usr/bin/busctl";
/// The daemon's name since 0.20, then its original one.
const BUSES: [(&str, &str, &str); 2] = [
    ("org.freedesktop.UPower.PowerProfiles", "/org/freedesktop/UPower/PowerProfiles", "org.freedesktop.UPower.PowerProfiles"),
    ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles", "net.hadess.PowerProfiles"),
];

/// A power profile. (Called Guid like the Windows plan id it stands for.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Guid(u8);

const SAVER: Guid = Guid(1);
const BALANCED: Guid = Guid(2);
const PERFORMANCE: Guid = Guid(3);
const PROFILES: [(Guid, &str, &str); 3] = [(SAVER, "power-saver", "Power Saver"), (BALANCED, "balanced", "Balanced"), (PERFORMANCE, "performance", "Performance")];

impl Guid {
    fn id(self) -> Option<&'static str> {
        PROFILES.iter().find(|p| p.0 == self).map(|p| p.1)
    }

    fn from_id(id: &str) -> Option<Self> {
        PROFILES.iter().find(|p| p.1 == id).map(|p| p.0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub guid: Guid,
    pub name: String,
}

impl Plan {
    /// Short label for buttons: "Power Saver" -> "Saver".
    pub fn short(&self) -> String {
        let n = self.name.as_str();
        let l = n.to_lowercase();
        if l.contains("saver") {
            "Saver".into()
        } else if n.chars().count() > 12 {
            n.chars().take(11).collect::<String>() + "…"
        } else {
            n.into()
        }
    }
}

fn busctl(args: &[&str]) -> Option<String> {
    let out = Command::new(BUSCTL).arg("--system").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// `busctl get-property` on whichever bus name the daemon answers on.
fn get(property: &str, json: bool) -> Option<String> {
    BUSES.iter().find_map(|(name, path, iface)| {
        let mut args = vec![];
        if json {
            args.push("--json=short");
        }
        args.extend(["get-property", name, path, iface, property]);
        busctl(&args)
    })
}

/// The profile ids in a `Profiles` reply, in the daemon's order.
fn profile_ids(json: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    v["data"]
        .as_array()
        .map(|a| a.iter().filter_map(|p| p["Profile"]["data"].as_str().map(String::from)).collect())
        .unwrap_or_default()
}

/// `s "balanced"` -> "balanced".
fn string_reply(text: &str) -> Option<String> {
    let t = text.trim().strip_prefix("s ")?;
    Some(t.trim_matches('"').to_string())
}

/// Every power profile on this PC, saver first.
pub fn plans() -> Vec<Plan> {
    let Some(json) = get("Profiles", true) else { return Vec::new() };
    let ids = profile_ids(&json);
    PROFILES.iter().filter(|p| ids.iter().any(|i| i == p.1)).map(|p| Plan { guid: p.0, name: p.2.to_string() }).collect()
}

/// The active profile is asked for every second: keep it for a moment.
static ACTIVE: Mutex<Option<(Instant, Option<Guid>)>> = Mutex::new(None);
const ACTIVE_FRESH: Duration = Duration::from_secs(3);

pub fn active() -> Option<Guid> {
    let mut cache = ACTIVE.lock().ok()?;
    if let Some((at, g)) = *cache
        && at.elapsed() < ACTIVE_FRESH
    {
        return g;
    }
    let g = get("ActiveProfile", false).and_then(|t| string_reply(&t)).and_then(|id| Guid::from_id(&id));
    *cache = Some((Instant::now(), g));
    g
}

pub fn activate(g: &Guid) -> Result<(), String> {
    let id = g.id().ok_or("unknown power profile")?;
    let mut last = String::from("power-profiles-daemon is not running");
    for (name, path, iface) in BUSES {
        let out = Command::new(BUSCTL)
            .args(["--system", "set-property", name, path, iface, "ActiveProfile", "s", id])
            .output()
            .map_err(|e| format!("running busctl: {e}"))?;
        if out.status.success() {
            if let Ok(mut c) = ACTIVE.lock() {
                *c = None;
            }
            return Ok(());
        }
        last = String::from_utf8_lossy(&out.stderr).trim().to_string();
    }
    Err(format!("Linux refused to switch power profile ({last})"))
}

/// Which plan to use for each scenario level.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Saver,
    Balanced,
    Performance,
}

/// Picks the plan for `level` from `plans` (None if there's no fitting one).
pub fn pick(plans: &[Plan], level: Level) -> Option<&Plan> {
    let want = match level {
        Level::Saver => SAVER,
        Level::Balanced => BALANCED,
        Level::Performance => PERFORMANCE,
    };
    plans.iter().find(|p| p.guid == want)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_busctl_replies() {
        let json = r#"{"type":"aa{sv}","data":[{"Profile":{"type":"s","data":"power-saver"},"Driver":{"type":"s","data":"multiple"}},{"Profile":{"type":"s","data":"balanced"}},{"Profile":{"type":"s","data":"performance"}}]}"#;
        assert_eq!(profile_ids(json), ["power-saver", "balanced", "performance"]);
        assert!(profile_ids("not json").is_empty());
        assert_eq!(string_reply("s \"balanced\"\n").as_deref(), Some("balanced"));
        assert_eq!(string_reply("u 3"), None);
    }

    #[test]
    fn picks_profiles_by_level() {
        let all: Vec<Plan> = PROFILES.iter().map(|p| Plan { guid: p.0, name: p.2.into() }).collect();
        assert_eq!(pick(&all, Level::Performance).map(|p| p.name.as_str()), Some("Performance"));
        assert_eq!(pick(&all, Level::Saver).map(|p| p.short()), Some("Saver".to_string()));
        // no performance profile (some CPUs): the scenario falls back to Balanced
        let two = &all[..2];
        assert_eq!(pick(two, Level::Performance), None);
        assert_eq!(pick(two, Level::Balanced).map(|p| p.guid), Some(BALANCED));
        assert_eq!(Guid::from_id("balanced").and_then(Guid::id), Some("balanced"));
    }

    #[test]
    fn reads_real_profiles() {
        // only on a machine with power-profiles-daemon
        let ps = plans();
        if !ps.is_empty() {
            assert!(ps.iter().any(|p| Some(p.guid) == active()), "{ps:?}");
        }
    }

    /// Switches the real power profile and back. Run by hand:
    /// cargo test switches_real_profiles -- --ignored
    #[test]
    #[ignore]
    fn switches_real_profiles() {
        let ps = plans();
        let was = active().expect("power-profiles-daemon");
        let other = ps.iter().find(|p| p.guid != was).expect("a second profile").guid;
        activate(&other).unwrap();
        assert_eq!(active(), Some(other));
        activate(&was).unwrap();
        assert_eq!(active(), Some(was));
    }
}
