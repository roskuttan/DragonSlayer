//! Linux: the app runs as you, but the EC is root-only. So the app starts a
//! tiny root helper, `dragonslayer-ec-helper` (next to the app's exe,
//! through `pkexec`), and talks to it over a pipe. Installed under
//! /opt/dragonslayer, a polkit rule lets an active local session start it
//! without a password, the way the Windows version opens without a UAC
//! prompt; a copy anywhere else asks for the admin password once.
//!
//! One line per message, numbers in hex:
//!
//! ```text
//! helper -> app, once:  READY <0|1 = can write>\t<why read-only, may be empty>\t<module|ecsys|mock>
//!                       FAIL <message>              (then it exits)
//! app -> helper:        R <addr>                    -> OK <value>
//!                       N <start> <len>             -> OK <v> <v> ...
//!                       W <addr> <value>            -> OK
//!                       P <watts, decimal; 0 = max> -> OK   (CPU power limit)
//!                       G <0|1>                     -> OK   (keep the GPU awake)
//!                       C <MHz, decimal; 0 = free>  -> OK   (GPU clock cap)
//! any request:          -> ERR <kind> <details>
//! ```
//!
//! The helper does not trust the app: every write goes through the same
//! `Controller` checks the app uses (verified firmware, allowlist, valid
//! value, read-back) plus the fan floor, so whoever starts it can change
//! only what the app itself could. After opening the EC it drops root.

use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::OnceLock;

use super::backend::{EcBackend, EcError, EcResult};
use super::knobs::Knobs;
use super::map::{self, FanCurve};
use crate::controller::Controller;

pub const HELPER_NAME: &str = "dragonslayer-ec-helper";
/// Fixed path, never PATH.
const PKEXEC: &str = "/usr/bin/pkexec";
/// pkexec's exit codes when the user cancelled or authentication failed.
const NOT_AUTHORIZED: [i32; 2] = [126, 127];

// ------------------------------------------------------------ wire format

fn hex(s: &str) -> Option<u8> {
    u8::from_str_radix(s, 16).ok()
}

fn one_line(s: &str) -> String {
    s.replace(['\n', '\r', '\t'], " ")
}

fn encode_err(e: &EcError) -> String {
    match e {
        EcError::Io(m) => format!("ERR io {}", one_line(m)),
        EcError::NotWritable(a) => format!("ERR nw {a:02x}"),
        EcError::InvalidValue { addr, value } => format!("ERR iv {addr:02x} {value:02x}"),
        EcError::UnsupportedFirmware(fw) => format!("ERR fw {}", one_line(fw)),
        EcError::VerifyFailed { addr, wrote, read } => format!("ERR vf {addr:02x} {wrote:02x} {read:02x}"),
    }
}

fn decode_err(rest: &str) -> EcError {
    let (kind, details) = rest.split_once(' ').unwrap_or((rest, ""));
    let n: Vec<u8> = details.split(' ').filter_map(hex).collect();
    match (kind, n.as_slice()) {
        ("nw", [a]) => EcError::NotWritable(*a),
        ("iv", [a, v]) => EcError::InvalidValue { addr: *a, value: *v },
        ("fw", _) => EcError::UnsupportedFirmware(details.to_string()),
        ("vf", [a, w, r]) => EcError::VerifyFailed { addr: *a, wrote: *w, read: *r },
        _ => EcError::Io(details.to_string()),
    }
}

// ------------------------------------------------------------ helper side

/// Answers one request line.
fn answer<B: EcBackend>(ctl: &mut Controller<B>, knobs: &mut Knobs, line: &str) -> String {
    let parts: Vec<&str> = line.split_ascii_whitespace().collect();
    let result: EcResult<String> = match parts.as_slice() {
        ["R", a] => match hex(a) {
            Some(a) => ctl.read_byte(a).map(|v| format!("OK {v:02x}")),
            None => Err(EcError::Io("bad address".into())),
        },
        ["N", s, l] => match (hex(s), usize::from_str_radix(l, 16).ok()) {
            (Some(s), Some(l)) if l <= 256 => ctl.read_bytes(s, l).map(|b| {
                let mut out = String::from("OK");
                for v in b {
                    out.push_str(&format!(" {v:02x}"));
                }
                out
            }),
            _ => Err(EcError::Io("bad range".into())),
        },
        ["W", a, v] => match (hex(a), hex(v)) {
            (Some(a), Some(v)) => checked_write(ctl, a, v).map(|()| "OK".to_string()),
            _ => Err(EcError::Io("bad write".into())),
        },
        // the two non-EC settings; Knobs checks the values
        ["P", w] => match w.parse::<u32>() {
            Ok(w) => knobs.set_cpu_watts((w > 0).then_some(w)).map(|()| "OK".to_string()).map_err(EcError::Io),
            Err(_) => Err(EcError::Io("bad power limit".into())),
        },
        ["G", on @ ("0" | "1")] => knobs.set_gpu_awake(*on == "1").map(|()| "OK".to_string()).map_err(EcError::Io),
        ["C", mhz] => match mhz.parse::<u32>() {
            Ok(m) => knobs.set_gpu_clock((m > 0).then_some(m)).map(|()| "OK".to_string()).map_err(EcError::Io),
            Err(_) => Err(EcError::Io("bad clock".into())),
        },
        _ => Err(EcError::Io("unknown request".into())),
    };
    result.unwrap_or_else(|e| encode_err(&e))
}

/// The Controller's checks, plus the fan floor: the two hottest curve
/// points never go below MSI's own speeds (the app's `FanCurve` already
/// guarantees that; here a program talking to the helper directly can't
/// get around it either).
fn checked_write<B: EcBackend>(ctl: &mut Controller<B>, addr: u8, value: u8) -> EcResult<()> {
    if map::is_curve_speed(addr) {
        let base = if addr >= map::GPU_CURVE_SPEEDS { map::GPU_CURVE_SPEEDS } else { map::CPU_CURVE_SPEEDS };
        if value < FanCurve::floor(usize::from(addr - base)) {
            return Err(EcError::InvalidValue { addr, value });
        }
    }
    ctl.write_checked(addr, value)
}

/// Serves requests until the app closes the pipe.
/// `route`: which kernel file the helper reaches the EC through
/// (`Route::tag`, or "mock").
pub fn serve<B: EcBackend>(ctl: &mut Controller<B>, knobs: &mut Knobs, read_only_reason: Option<&str>, route: &str, input: impl BufRead, mut output: impl Write) -> std::io::Result<()> {
    let why = if ctl.can_write() {
        String::new()
    } else {
        one_line(&read_only_reason.map_or_else(|| format!("EC firmware '{}' is not a verified model", ctl.firmware()), str::to_string))
    };
    writeln!(output, "READY {}\t{why}\t{route}", u8::from(ctl.can_write()))?;
    output.flush()?;
    for line in input.lines() {
        let line = line?;
        if line.len() > 64 {
            writeln!(output, "ERR io request too long")?;
        } else {
            writeln!(output, "{}", answer(ctl, knobs, &line))?;
        }
        output.flush()?;
    }
    Ok(())
}

/// Gives up root for good: the EC file stays open and usable, nothing
/// else this process does needs root.
fn drop_root() -> Result<(), String> {
    const NOBODY: libc::uid_t = 65534;
    // SAFETY: plain system calls on our own process.
    unsafe {
        if libc::geteuid() != 0 {
            return Ok(());
        }
        if libc::setgroups(0, std::ptr::null()) != 0 || libc::setresgid(NOBODY, NOBODY, NOBODY) != 0 || libc::setresuid(NOBODY, NOBODY, NOBODY) != 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if libc::geteuid() == 0 || libc::setuid(0) == 0 {
            return Err("still root after dropping privileges".into());
        }
    }
    Ok(())
}

/// The helper program's whole job (`src/bin/dragonslayer-ec-helper.rs`).
/// `--mock` serves a fake EC instead (no root needed; for tests and demos).
pub fn helper_main() -> std::process::ExitCode {
    if std::env::args().nth(1).as_deref() == Some(super::knobs::KEEPER_ARG) {
        return super::knobs::gpu_clock_keeper_main();
    }
    let mock = std::env::args().skip(1).any(|a| a == "--mock");
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    let fail = |out: &mut std::io::StdoutLock, msg: &str| {
        let _ = writeln!(out, "FAIL {}", one_line(msg));
        let _ = out.flush();
        std::process::ExitCode::FAILURE
    };
    let stdin = std::io::stdin();
    if mock {
        let mut ctl = match Controller::new(super::backend::MockEc::gf63_idle()) {
            Ok(c) => c,
            Err(e) => return fail(&mut out, &e.to_string()),
        };
        return match serve(&mut ctl, &mut Knobs::default(), None, "mock", stdin.lock(), out) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(_) => std::process::ExitCode::FAILURE,
        };
    }
    let ec = match super::ecsys::EcSysEc::open() {
        Ok(e) => e,
        Err(e) => return fail(&mut out, &e.to_string()),
    };
    let why = ec.read_only_reason();
    let route = ec.route().tag();
    // the CPU power limit and GPU power files: opened now, while root
    let mut knobs = Knobs::open(std::path::Path::new("/"));
    // the GPU clock cap needs root when applied: a root-only keeper does it
    knobs.start_gpu_keeper(std::path::Path::new("/"));
    if let Err(e) = drop_root() {
        return fail(&mut out, &format!("could not drop root rights: {e}"));
    }
    let mut ctl = match Controller::new(ec) {
        Ok(c) => c,
        Err(e) => return fail(&mut out, &e.to_string()),
    };
    match serve(&mut ctl, &mut knobs, why.as_deref(), route, stdin.lock(), out) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

// --------------------------------------------------------------- app side

/// A reason the helper can't be used that retrying won't fix (the password
/// prompt was cancelled, the EC module can't load, ...). Kept so the app's
/// reconnect loop doesn't pop up a password prompt every 2 seconds.
static GAVE_UP: OnceLock<String> = OnceLock::new();

pub struct HelperEc {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    writable: bool,
    why_read_only: Option<String>,
    route: &'static str,
    dead: bool,
}

/// `dragonslayer-ec-helper` next to this exe (symlinks resolved, so an
/// installed copy finds /opt/dragonslayer/dragonslayer-ec-helper).
pub fn helper_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let p = exe.parent()?.join(HELPER_NAME);
    p.is_file().then_some(p)
}

impl HelperEc {
    /// Starts the root helper through pkexec.
    pub fn open() -> EcResult<Self> {
        if let Some(why) = GAVE_UP.get() {
            return Err(EcError::Io(why.clone()));
        }
        let helper = helper_path().ok_or_else(|| EcError::Io(format!("{HELPER_NAME} was not found next to the app")))?;
        if !std::path::Path::new(PKEXEC).is_file() {
            return Err(EcError::Io(format!("{PKEXEC} is missing: install polkit (pkexec), or run the app with sudo")));
        }
        let mut cmd = Command::new(PKEXEC);
        cmd.arg(helper);
        Self::spawn(cmd).inspect_err(|e| {
            if let EcError::Io(m) = e {
                let _ = GAVE_UP.set(format!("{m}. Restart DragonSlayer to try again"));
            }
        })
    }

    /// Starts any helper command (tests run `dragonslayer-ec-helper --mock`
    /// directly) and waits for its first line.
    pub fn spawn(mut cmd: Command) -> EcResult<Self> {
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| EcError::Io(format!("could not start the EC helper: {e}")))?;
        let stdin = child.stdin.take();
        let stdout = BufReader::new(child.stdout.take().ok_or_else(|| EcError::Io("no pipe to the EC helper".into()))?);
        let mut me = Self { child, stdin, stdout, writable: false, why_read_only: None, route: "Kernel EC", dead: false };
        let first = me.read_line()?;
        if let Some(rest) = first.strip_prefix("READY ") {
            let mut f = rest.split('\t');
            let (flag, why, route) = (f.next().unwrap_or(""), f.next().unwrap_or(""), f.next().unwrap_or(""));
            me.writable = flag.trim() == "1";
            me.route = match route {
                "module" => super::ecsys::Route::Module.name(),
                "mock" => "Demo helper",
                _ => super::ecsys::Route::EcSys.name(),
            };
            me.why_read_only = (!me.writable).then(|| if why.is_empty() { "the EC is read-only".to_string() } else { why.to_string() });
            Ok(me)
        } else if let Some(msg) = first.strip_prefix("FAIL ") {
            Err(EcError::Io(msg.to_string()))
        } else {
            Err(EcError::Io(format!("unexpected answer from the EC helper: {first}")))
        }
    }

    /// Which kernel route the helper uses, as shown in the app.
    pub fn route_name(&self) -> &'static str {
        self.route
    }

    pub fn read_only_reason(&self) -> Option<String> {
        self.why_read_only.clone()
    }

    fn read_line(&mut self) -> EcResult<String> {
        let mut line = String::new();
        match self.stdout.read_line(&mut line) {
            Ok(n) if n > 0 => Ok(line.trim_end_matches(['\n', '\r']).to_string()),
            _ => {
                self.dead = true;
                // the helper is gone: find out why
                let code = self.child.wait().ok().and_then(|s| s.code());
                Err(EcError::Io(match code {
                    Some(c) if NOT_AUTHORIZED.contains(&c) => "not authorised to reach the EC (the password prompt was cancelled)".to_string(),
                    Some(c) => format!("the EC helper stopped (exit code {c})"),
                    None => "the EC helper stopped".to_string(),
                }))
            }
        }
    }

    fn request(&mut self, line: &str) -> EcResult<String> {
        if self.dead {
            return Err(EcError::Io("the EC helper stopped".into()));
        }
        let sent = self.stdin.as_mut().map(|s| writeln!(s, "{line}").and_then(|()| s.flush()));
        if !matches!(sent, Some(Ok(()))) {
            self.dead = true;
            return Err(EcError::Io("the EC helper stopped".into()));
        }
        let reply = self.read_line()?;
        if let Some(rest) = reply.strip_prefix("ERR ") {
            return Err(decode_err(rest));
        }
        reply
            .strip_prefix("OK")
            .map(|r| r.trim().to_string())
            .ok_or_else(|| EcError::Io(format!("unexpected answer from the EC helper: {reply}")))
    }
}

impl Drop for HelperEc {
    fn drop(&mut self) {
        // closing its input ends the helper
        self.stdin.take();
        for _ in 0..20 {
            if !matches!(self.child.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
    }
}

impl EcBackend for HelperEc {
    fn read(&mut self, addr: u8) -> EcResult<u8> {
        let r = self.request(&format!("R {addr:02x}"))?;
        hex(&r).ok_or_else(|| EcError::Io(format!("bad reply from the EC helper: {r}")))
    }

    fn write(&mut self, addr: u8, value: u8) -> EcResult<()> {
        self.request(&format!("W {addr:02x} {value:02x}")).map(|_| ())
    }

    fn can_write(&self) -> bool {
        self.writable
    }

    fn set_cpu_power_limit(&mut self, watts: Option<u32>) -> EcResult<()> {
        self.request(&format!("P {}", watts.unwrap_or(0))).map(|_| ())
    }

    fn set_gpu_awake(&mut self, on: bool) -> EcResult<()> {
        self.request(&format!("G {}", u8::from(on))).map(|_| ())
    }

    fn set_gpu_clock_cap(&mut self, mhz: Option<u32>) -> EcResult<()> {
        self.request(&format!("C {}", mhz.unwrap_or(0))).map(|_| ())
    }

    fn read_range(&mut self, start: u8, len: usize) -> EcResult<Vec<u8>> {
        if usize::from(start) + len > 256 {
            return Err(EcError::Io("read past end of EC space".into()));
        }
        let r = self.request(&format!("N {start:02x} {len:x}"))?;
        let bytes: Vec<u8> = r.split_ascii_whitespace().filter_map(hex).collect();
        if bytes.len() == len { Ok(bytes) } else { Err(EcError::Io("short reply from the EC helper".into())) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ec::backend::MockEc;
    use crate::ec::map::KbdBacklight;

    fn ask(ctl: &mut Controller<MockEc>, lines: &str) -> Vec<String> {
        let mut out = Vec::new();
        serve(ctl, &mut Knobs::default(), None, "mock", lines.as_bytes(), &mut out).unwrap();
        String::from_utf8(out).unwrap().lines().map(String::from).collect()
    }

    #[test]
    fn serves_reads_and_checked_writes() {
        let mut ctl = Controller::new(MockEc::gf63_idle()).unwrap();
        let r = ask(&mut ctl, "R 68\nN a0 c\nW f3 83\nW 68 10\nW f4 ff\nbogus\n");
        assert_eq!(r[0], "READY 1\t\tmock");
        assert_eq!(r[1], "OK 34", "CPU temp 52");
        assert_eq!(r[2], "OK 31 36 52 35 45 4d 53 31 2e 31 30 34", "firmware string");
        assert_eq!(r[3], "OK", "keyboard light is writable");
        assert_eq!(r[4], "ERR nw 68", "temperature is not");
        assert_eq!(r[5], "ERR iv f4 ff", "not a fan mode");
        assert!(r[6].starts_with("ERR io"));
        assert_eq!(ctl.status().unwrap().kbd_backlight, Ok(KbdBacklight::new(3).unwrap()));
    }

    #[test]
    fn enforces_the_fan_floor() {
        let mut ctl = Controller::new(MockEc::gf63_idle()).unwrap();
        // hottest CPU point: factory 85 %, a lower value is refused even
        // though 20..100 would pass the plain range check
        let top = map::CPU_CURVE_SPEEDS + 6;
        let gpu_hot = map::GPU_CURVE_SPEEDS + 5;
        let r = ask(&mut ctl, &format!("W {top:02x} 32\nW {gpu_hot:02x} 45\nW {top:02x} 5a\nW {:02x} 14\n", map::CPU_CURVE_SPEEDS));
        assert_eq!(r[1], format!("ERR iv {top:02x} 32"));
        assert_eq!(r[2], format!("ERR iv {gpu_hot:02x} 45"));
        assert_eq!(r[3], "OK", "90 % at the top is fine");
        assert_eq!(r[4], "OK", "20 % at the coolest point is fine");
    }

    #[test]
    fn unverified_firmware_is_read_only() {
        let mut ctl = Controller::new(MockEc::gf63_idle().with_firmware("17F2EMS1.106")).unwrap();
        let mut out = Vec::new();
        serve(&mut ctl, &mut Knobs::default(), Some("not this laptop"), "ecsys", "W f3 80\n".as_bytes(), &mut out).unwrap();
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("READY 0\tnot this laptop\tecsys\n"), "{text}");
        assert!(text.contains("ERR fw 17F2EMS1.106"), "{text}");
    }

    #[test]
    fn sets_power_limit_and_gpu_power_with_checks() {
        let root = crate::ec::knobs::tests::fake_sysfs("helper");
        let mut knobs = Knobs::open(&root);
        let mut ctl = Controller::new(MockEc::gf63_idle()).unwrap();
        let mut out = Vec::new();
        serve(&mut ctl, &mut knobs, None, "mock", "P 25\nP 99\nP 5\nP x\nG 1\nG 2\nP 0\n".as_bytes(), &mut out).unwrap();
        let r: Vec<String> = String::from_utf8(out).unwrap().lines().map(String::from).collect();
        assert_eq!(r[1], "OK", "25 W");
        assert!(r[2].starts_with("ERR io 99 W is outside"), "{}", r[2]);
        assert!(r[3].starts_with("ERR io 5 W is outside"), "{}", r[3]);
        assert!(r[4].starts_with("ERR io bad power limit"));
        assert_eq!(r[5], "OK", "GPU kept awake");
        assert!(r[6].starts_with("ERR io unknown request"), "only 0 or 1");
        assert_eq!(r[7], "OK", "back to the CPU's own maximum");
        assert_eq!(crate::ec::knobs::cpu_power(&root), Some((45, 45)));
        assert_eq!(crate::ec::knobs::gpu_kept_awake(&root), Some(true));
        // no knobs (the mock helper): refused, not faked
        let mut out = Vec::new();
        serve(&mut ctl, &mut Knobs::default(), None, "mock", "P 25\n".as_bytes(), &mut out).unwrap();
        assert!(String::from_utf8(out).unwrap().contains("ERR io this CPU's power limit can't be changed here"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn errors_survive_the_pipe() {
        for e in [
            EcError::Io("EC timeout\nwaiting".into()),
            EcError::NotWritable(0x68),
            EcError::InvalidValue { addr: 0xF4, value: 0xFF },
            EcError::UnsupportedFirmware("17F2EMS1.106".into()),
            EcError::VerifyFailed { addr: 0xF3, wrote: 0x83, read: 0x80 },
        ] {
            let wire = encode_err(&e);
            let back = decode_err(wire.strip_prefix("ERR ").unwrap());
            match (&e, &back) {
                (EcError::Io(a), EcError::Io(b)) => assert_eq!(a.replace('\n', " "), *b),
                _ => assert_eq!(e, back),
            }
        }
    }
}
