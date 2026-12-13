//! Linux: the screen's refresh rate, read and switched through the
//! desktop. GNOME (Wayland or X11) is asked over D-Bus
//! (`org.gnome.Mutter.DisplayConfig`, as GNOME's own Settings does); other
//! X11 desktops through `xrandr`.
//!
//! Like on Windows, a switch is temporary: it isn't saved as the desktop's
//! default, so after logging in again the desktop's own setting applies.
//! On this laptop GNOME lists 48, 60, 90, 120 and 144 Hz.

use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// Fixed paths, never PATH.
const BUSCTL: &str = "/usr/bin/busctl";
const XRANDR: &str = "/usr/bin/xrandr";
const MUTTER: [&str; 3] = ["org.gnome.Mutter.DisplayConfig", "/org/gnome/Mutter/DisplayConfig", "org.gnome.Mutter.DisplayConfig"];

/// One mode of the built-in screen at its current resolution.
#[derive(Debug, Clone, PartialEq)]
struct Mode {
    id: String,
    hz: f64,
    current: bool,
}

// --------------------------------------------------------------- GNOME

/// A logical monitor: (x, y, scale, transform, primary, [(connector, current mode id)]).
type Logical = (i64, i64, f64, u64, bool, Vec<(String, String)>);

/// Mutter's current state: what's needed to read and change the rate.
#[derive(Debug, Clone)]
struct Mutter {
    serial: u64,
    /// connector of the built-in screen (else the first one), e.g. "eDP-1"
    connector: String,
    /// its modes at the current resolution
    modes: Vec<Mode>,
    /// every logical monitor
    logical: Vec<Logical>,
}

fn mutter_call(method: &str, sig_and_args: &[String]) -> Result<String, String> {
    let mut cmd = Command::new(BUSCTL);
    cmd.args(["--user", "--json=short", "call", MUTTER[0], MUTTER[1], MUTTER[2], method]);
    cmd.args(sig_and_args);
    let out = cmd.output().map_err(|e| format!("running busctl: {e}"))?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// A{sv} property lookup in busctl's JSON: {"is-current":{"type":"b","data":true}}.
fn prop<'a>(props: &'a Value, key: &str) -> Option<&'a Value> {
    props.get(key).map(|p| &p["data"])
}

/// Parses GetCurrentState (busctl JSON). Signature:
/// u a((ssss)a(siiddada{sv})a{sv}) a(iiduba(ssss)a{sv}) a{sv}
fn parse_mutter(json: &str) -> Option<Mutter> {
    let v: Value = serde_json::from_str(json).ok()?;
    let d = v["data"].as_array()?;
    let serial = d.first()?.as_u64()?;
    let monitors = d.get(1)?.as_array()?;
    let builtin = monitors.iter().find(|m| prop(&m[2], "is-builtin").and_then(Value::as_bool) == Some(true)).or_else(|| monitors.first())?;

    // every monitor's current mode id, for re-sending the layout unchanged
    let current_mode = |m: &Value| -> Option<(String, String)> {
        let conn = m[0][0].as_str()?.to_string();
        let mode = m[1].as_array()?.iter().find(|md| prop(&md[6], "is-current").and_then(Value::as_bool) == Some(true))?;
        Some((conn, mode[0].as_str()?.to_string()))
    };
    let currents: Vec<(String, String)> = monitors.iter().filter_map(current_mode).collect();

    let connector = builtin[0][0].as_str()?.to_string();
    let all = builtin[1].as_array()?;
    let cur = all.iter().find(|md| prop(&md[6], "is-current").and_then(Value::as_bool) == Some(true))?;
    let (w, h) = (cur[1].as_i64()?, cur[2].as_i64()?);
    let modes = all
        .iter()
        .filter(|md| md[1].as_i64() == Some(w) && md[2].as_i64() == Some(h))
        .filter_map(|md| {
            Some(Mode {
                id: md[0].as_str()?.to_string(),
                hz: md[3].as_f64()?,
                current: prop(&md[6], "is-current").and_then(Value::as_bool) == Some(true),
            })
        })
        .collect();

    let logical = d
        .get(2)?
        .as_array()?
        .iter()
        .filter_map(|lm| {
            let mons = lm[5].as_array()?.iter().filter_map(|m| {
                let c = m[0].as_str()?;
                currents.iter().find(|(cc, _)| cc == c).cloned()
            });
            Some((lm[0].as_i64()?, lm[1].as_i64()?, lm[2].as_f64()?, lm[3].as_u64()?, lm[4].as_bool()?, mons.collect::<Vec<_>>()))
        })
        .collect();
    Some(Mutter { serial, connector, modes, logical })
}

/// ApplyMonitorsConfig arguments (method 1 = temporary) that keep every
/// screen as it is, except `connector`, which gets `mode`.
fn apply_args(m: &Mutter, connector: &str, mode: &str) -> Vec<String> {
    let mut a = vec!["uua(iiduba(ssa{sv}))a{sv}".to_string(), m.serial.to_string(), "1".into(), m.logical.len().to_string()];
    for (x, y, scale, transform, primary, mons) in &m.logical {
        a.extend([x.to_string(), y.to_string(), scale.to_string(), transform.to_string(), primary.to_string(), mons.len().to_string()]);
        for (c, cur) in mons {
            a.push(c.clone());
            a.push(if c == connector { mode.to_string() } else { cur.clone() });
            a.push("0".into()); // no properties
        }
    }
    a.push("0".into()); // no properties
    a
}

fn mutter() -> Option<Mutter> {
    parse_mutter(&mutter_call("GetCurrentState", &[]).ok()?)
}

// --------------------------------------------------------------- xrandr

/// (output, current Hz, every Hz at the current resolution) from `xrandr --query`.
fn parse_xrandr(text: &str) -> Option<(String, f64, Vec<f64>)> {
    let mut output: Option<String> = None;
    let mut best: Option<(String, f64, Vec<f64>)> = None;
    for line in text.lines() {
        if !line.starts_with(' ') {
            let mut t = line.split_ascii_whitespace();
            let name = t.next().unwrap_or_default();
            output = (t.next() == Some("connected")).then(|| name.to_string());
            continue;
        }
        let Some(out) = &output else { continue };
        if !line.contains('*') {
            continue;
        }
        // "   1920x1080     144.00*+ 120.00    48.00  "
        let mut cur = 0.0;
        let mut rates = Vec::new();
        for tok in line.split_ascii_whitespace().skip(1) {
            let Ok(hz) = tok.trim_end_matches(['*', '+']).parse::<f64>() else { continue };
            if tok.contains('*') {
                cur = hz;
            }
            rates.push(hz);
        }
        let builtin = out.starts_with("eDP") || out.starts_with("LVDS");
        if best.is_none() || builtin {
            best = Some((out.clone(), cur, rates));
        }
    }
    best
}

fn xrandr() -> Option<(String, f64, Vec<f64>)> {
    std::env::var_os("DISPLAY")?;
    let out = Command::new(XRANDR).arg("--query").output().ok()?;
    parse_xrandr(&String::from_utf8_lossy(&out.stdout))
}

// --------------------------------------------------------------- API

/// The rate is asked for every second: keep it for a moment.
static CURRENT: Mutex<Option<(Instant, Option<u32>)>> = Mutex::new(None);
const FRESH: Duration = Duration::from_secs(2);

fn hz(f: f64) -> u32 {
    f.round() as u32
}

fn read_current() -> Option<u32> {
    if let Some(m) = mutter() {
        return m.modes.iter().find(|md| md.current).map(|md| hz(md.hz));
    }
    xrandr().map(|(_, cur, _)| hz(cur)).filter(|&h| h > 1)
}

/// The main screen's refresh rate right now, in Hz.
pub fn current_hz() -> Option<u32> {
    let mut c = CURRENT.lock().ok()?;
    if let Some((at, v)) = *c
        && at.elapsed() < FRESH
    {
        return v;
    }
    let v = read_current();
    *c = Some((Instant::now(), v));
    v
}

fn unique_sorted(rates: impl Iterator<Item = f64>) -> Vec<u32> {
    let mut out: Vec<u32> = rates.map(hz).filter(|&h| h > 1).collect();
    out.sort_unstable();
    out.dedup();
    out
}

/// Every refresh rate offered at the current resolution, slowest first.
pub fn rates() -> Vec<u32> {
    if let Some(m) = mutter() {
        return unique_sorted(m.modes.iter().map(|md| md.hz));
    }
    xrandr().map(|(_, _, r)| unique_sorted(r.into_iter())).unwrap_or_default()
}

/// The mode closest to `want` Hz.
fn closest(modes: &[Mode], want: u32) -> Option<&Mode> {
    modes.iter().filter(|m| hz(m.hz) == want).min_by(|a, b| (a.hz - f64::from(want)).abs().total_cmp(&(b.hz - f64::from(want)).abs()))
}

/// Switches the main screen to `hz` (same resolution), temporarily.
pub fn set_hz(want: u32) -> Result<(), String> {
    if let Ok(mut c) = CURRENT.lock() {
        *c = None;
    }
    if let Some(m) = mutter() {
        let mode = closest(&m.modes, want).ok_or_else(|| format!("the screen has no {want} Hz mode"))?;
        if mode.current {
            return Ok(());
        }
        return mutter_call("ApplyMonitorsConfig", &apply_args(&m, &m.connector, &mode.id))
            .map(|_| ())
            .map_err(|e| format!("GNOME refused {want} Hz ({e})"));
    }
    let (output, cur, rates) = xrandr().ok_or("can't read the display mode")?;
    if hz(cur) == want {
        return Ok(());
    }
    let rate = rates.into_iter().filter(|&r| hz(r) == want).min_by(|a, b| (a - f64::from(want)).abs().total_cmp(&(b - f64::from(want)).abs()));
    let rate = rate.ok_or_else(|| format!("the screen has no {want} Hz mode"))?;
    let out = Command::new(XRANDR)
        .args(["--output", &output, "--rate", &format!("{rate:.2}")])
        .output()
        .map_err(|e| format!("running xrandr: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(format!("switching to {want} Hz failed ({})", String::from_utf8_lossy(&out.stderr).trim()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trimmed from this laptop's GetCurrentState.
    const STATE: &str = r#"{"type":"ua((ssss)a(siiddada{sv})a{sv})a(iiduba(ssss)a{sv})a{sv}","data":[7,[[["eDP-1","BOE","0x0957","0x00000000"],[["1920x1080@144.001",1920,1080,144.001,1.0,[1.0,1.25],{"is-current":{"type":"b","data":true},"is-preferred":{"type":"b","data":true}}],["1920x1080@119.930",1920,1080,119.930,1.0,[1.0],{}],["1920x1080@119.877",1920,1080,119.877,1.0,[1.0],{}],["1920x1080@59.963",1920,1080,59.963,1.0,[1.0],{}],["1920x1080@47.998",1920,1080,47.998,1.0,[1.0],{}],["1680x1050@59.954",1680,1050,59.954,1.0,[1.0],{}]],{"is-builtin":{"type":"b","data":true},"display-name":{"type":"s","data":"Built-in display"}}],[["HDMI-1","DEL","U2419","123"],[["1920x1200@59.950",1920,1200,59.95,1.0,[1.0],{"is-current":{"type":"b","data":true}}]],{"is-builtin":{"type":"b","data":false}}]],[[0,0,1.25,0,true,[["eDP-1","BOE","0x0957","0x00000000"]],{}],[1536,0,1.0,0,false,[["HDMI-1","DEL","U2419","123"]],{}]],{"layout-mode":{"type":"u","data":2}}]}"#;

    #[test]
    fn reads_gnome_state() {
        let m = parse_mutter(STATE).unwrap();
        assert_eq!(m.serial, 7);
        assert_eq!(m.connector, "eDP-1");
        assert_eq!(unique_sorted(m.modes.iter().map(|md| md.hz)), [48, 60, 120, 144], "other resolutions left out");
        assert_eq!(m.modes.iter().find(|md| md.current).map(|md| hz(md.hz)), Some(144));
        assert_eq!(closest(&m.modes, 120).map(|md| md.id.as_str()), Some("1920x1080@119.930"), "nearest of two");
        assert!(closest(&m.modes, 75).is_none());
    }

    #[test]
    fn keeps_the_layout_when_switching() {
        let m = parse_mutter(STATE).unwrap();
        let a = apply_args(&m, "eDP-1", "1920x1080@47.998");
        assert_eq!(
            a.join(" "),
            "uua(iiduba(ssa{sv}))a{sv} 7 1 2 \
             0 0 1.25 0 true 1 eDP-1 1920x1080@47.998 0 \
             1536 0 1 0 false 1 HDMI-1 1920x1200@59.950 0 0"
        );
    }

    #[test]
    fn reads_xrandr() {
        let text = "Screen 0: minimum 8 x 8, current 1920 x 1080\n\
                    HDMI-1 disconnected (normal left inverted right x axis y axis)\n\
                    eDP-1 connected primary 1920x1080+0+0 (normal left inverted right x axis y axis) 344mm x 194mm\n   \
                    1920x1080     144.00*+ 120.00    48.00  \n   \
                    1680x1050     59.95  \n";
        let (out, cur, rates) = parse_xrandr(text).unwrap();
        assert_eq!(out, "eDP-1");
        assert_eq!(cur, 144.0);
        assert_eq!(unique_sorted(rates.into_iter()), [48, 120, 144]);
        assert!(parse_xrandr("Screen 0\nDP-1 disconnected\n").is_none());
    }

    /// Changes the real screen's rate and puts it back (it blanks for a
    /// moment). Run by hand: cargo test switches_the_real_screen -- --ignored
    #[test]
    #[ignore]
    fn switches_the_real_screen() {
        let rates = rates();
        let now = current_hz().expect("a screen");
        let other = *rates.iter().rev().find(|&&r| r != now).expect("a second rate");
        set_hz(other).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(current_hz(), Some(other));
        set_hz(now).unwrap();
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(current_hz(), Some(now));
    }
}
