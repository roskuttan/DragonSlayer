//! Linux backend: the kernel's own EC driver, reached through a 256-byte
//! file (one byte per EC register), one of:
//!
//! 1. `/dev/dragonslayer_ec`, from DragonSlayer's own small kernel module
//!    (`kernel/`, installed with DKMS and signed with the machine's
//!    Secure Boot key). Works with Secure Boot on, like a signed driver on
//!    Windows; the module itself refuses any write the app wouldn't make.
//! 2. `/sys/kernel/debug/ec/ec0/io`, from the kernel's `ec_sys` module.
//!    Writes need `write_support=1`, which a locked-down kernel (Secure
//!    Boot on) refuses: then it is read-only, and this says why.
//!
//! Either way every byte goes through the kernel's ACPI EC driver and its
//! lock, so the app never races the kernel's own EC traffic the way raw
//! port I/O on 0x62/0x66 would (Linux has no shared `Access_EC` lock like
//! Windows). Needs root.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use super::backend::{EcBackend, EcError, EcResult};

pub const IO_PATH: &str = "/sys/kernel/debug/ec/ec0/io";
/// DragonSlayer's own signed EC module and its device.
pub const MODULE_DEV: &str = "/dev/dragonslayer_ec";
const MODULE: &str = "dragonslayer_ec";
const LOCKDOWN_PATH: &str = "/sys/kernel/security/lockdown";
const WRITE_SUPPORT_PARAM: &str = "/sys/module/ec_sys/parameters/write_support";
/// Fixed paths, never PATH: this runs as root.
const MODPROBE: [&str; 2] = ["/usr/sbin/modprobe", "/sbin/modprobe"];
const RMMOD: [&str; 2] = ["/usr/sbin/rmmod", "/sbin/rmmod"];
const EC_SIZE: usize = 256;
/// The kernel driver does the EC handshake itself; a failed byte (EC busy,
/// timeout) is simply asked for again.
const ATTEMPTS: u32 = 3;

pub struct EcSysEc {
    file: File,
    path: PathBuf,
    writable: bool,
    why_read_only: Option<String>,
    route: Route,
    /// the CPU power limit and GPU power files (opened when first needed)
    knobs: Option<super::knobs::Knobs>,
}

/// Which kernel file reaches the EC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// DragonSlayer's own signed module (`/dev/dragonslayer_ec`)
    Module,
    /// the kernel's `ec_sys` debug file
    EcSys,
}

impl Route {
    /// As shown in the app's "hardware access" field.
    pub fn name(self) -> &'static str {
        match self {
            Self::Module => "EC module",
            Self::EcSys => "Kernel EC",
        }
    }

    /// Its word in the helper's first line.
    pub fn tag(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::EcSys => "ecsys",
        }
    }
}

/// True if this process runs as root.
pub fn is_root() -> bool {
    // SAFETY: plain query, no arguments.
    unsafe { libc::geteuid() == 0 }
}

/// The kernel's lockdown mode: "none", "integrity" or "confidentiality"
/// (None if the kernel has no lockdown support).
pub fn lockdown() -> Option<String> {
    let text = std::fs::read_to_string(LOCKDOWN_PATH).ok()?;
    let start = text.find('[')? + 1;
    let end = start + text[start..].find(']')?;
    Some(text[start..end].to_string())
}

fn first_existing(paths: &[&'static str]) -> Option<&'static str> {
    paths.iter().copied().find(|p| Path::new(p).is_file())
}

fn run(paths: &[&'static str], args: &[&str]) -> Result<(), String> {
    let exe = first_existing(paths).ok_or_else(|| format!("{} not found", paths[0]))?;
    let out = Command::new(exe).args(args).env_clear().output().map_err(|e| format!("{exe}: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn write_support_on() -> bool {
    std::fs::read_to_string(WRITE_SUPPORT_PARAM).is_ok_and(|v| v.trim() == "Y")
}

/// Loads `ec_sys`: with write support when the kernel allows it, plain
/// (read-only) otherwise. A locked-down kernel refuses write_support=1
/// outright ("unsafe module parameters is restricted"), and a debugfs file
/// that is writable can't even be opened for reading there.
fn load_module() -> Result<(), String> {
    let locked = lockdown().is_some_and(|l| l != "none");
    if !locked && run(&MODPROBE, &["ec_sys", "write_support=1"]).is_ok() {
        return Ok(());
    }
    run(&MODPROBE, &["ec_sys"])
}

fn io(msg: impl Into<String>) -> EcError {
    EcError::Io(msg.into())
}

impl EcSysEc {
    /// Opens the real EC (root only), loading `ec_sys` first if needed.
    pub fn open() -> EcResult<Self> {
        if !is_root() {
            return Err(io("reaching the EC on Linux needs root (run with sudo, or let the app start its helper)"));
        }
        // 1. DragonSlayer's signed module, if it is installed
        let module_problem = match Self::open_module() {
            Ok(ec) => return Ok(ec),
            Err(problem) => problem,
        };
        // 2. the kernel's ec_sys
        let mut ec = Self::open_ec_sys()?;
        if !ec.writable
            && let Some(p) = module_problem
        {
            ec.why_read_only = Some(p);
        }
        Ok(ec)
    }

    /// Opens `/dev/dragonslayer_ec`, loading the module first if needed.
    /// Err(None): the module isn't installed; Err(Some(why)): it is, but
    /// can't be used (most likely its Secure Boot key isn't enrolled yet).
    fn open_module() -> Result<Self, Option<String>> {
        let dev = Path::new(MODULE_DEV);
        if !dev.exists() {
            match run(&MODPROBE, &[MODULE]) {
                Ok(()) => {
                    for _ in 0..20 {
                        if dev.exists() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
                Err(e) if e.contains("not found") => return Err(None),
                Err(e) if e.contains("Key was rejected") || e.contains("Required key not available") => {
                    return Err(Some("Secure Boot hasn't accepted the DragonSlayer EC module yet: enroll its key (see README)".into()));
                }
                Err(e) => return Err(Some(format!("the DragonSlayer EC module didn't load ({e})"))),
            }
        }
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(dev)
            .map_err(|e| Some(format!("opening {MODULE_DEV}: {e}")))?;
        Ok(Self { file, path: dev.to_path_buf(), writable: true, why_read_only: None, route: Route::Module, knobs: None })
    }

    fn open_ec_sys() -> EcResult<Self> {
        let path = Path::new(IO_PATH);
        if !path.exists() {
            load_module().map_err(|e| io(format!("could not load the kernel's ec_sys module: {e}")))?;
            // the module creates its file a moment later
            for _ in 0..20 {
                if path.exists() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        } else if lockdown().as_deref() == Some("none") && !write_support_on() {
            // loaded earlier without write support though the kernel would
            // allow it: reload once with it (nothing else holds the file open
            // for long; if the reload fails we stay read-only)
            if run(&RMMOD, &["ec_sys"]).is_ok() && load_module().is_err() {
                let _ = run(&MODPROBE, &["ec_sys"]);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if !path.exists() {
            return Err(io(format!("{IO_PATH} is missing (is debugfs mounted?)")));
        }
        Self::open_file(path)
    }

    /// Opens `path` as the EC: read-write if it can, else read-only. Used
    /// with any 256-byte file in tests.
    pub fn open_file(path: &Path) -> EcResult<Self> {
        // a locked-down kernel refuses (and logs) any write-open of a debugfs
        // file: don't even ask for one there
        let locked = path.starts_with("/sys/kernel/debug") && lockdown().is_some_and(|l| l != "none");
        let rw = if locked {
            Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
        } else {
            OpenOptions::new().read(true).write(true).open(path)
        };
        let (file, writable) = match rw {
            Ok(f) => (f, true),
            Err(_) => (File::open(path).map_err(|e| io(format!("opening {}: {e}", path.display())))?, false),
        };
        let why_read_only = (!writable).then(|| match lockdown().as_deref() {
            Some(l) if l != "none" => format!("Secure Boot is on: the Linux kernel blocks EC writes (lockdown={l})"),
            _ => "the kernel's ec_sys module was loaded without write support".to_string(),
        });
        Ok(Self { file, path: path.to_path_buf(), writable, why_read_only, route: Route::EcSys, knobs: None })
    }

    pub fn route(&self) -> Route {
        self.route
    }

    /// Why writes are off, if they are.
    pub fn read_only_reason(&self) -> Option<String> {
        self.why_read_only.clone()
    }

    fn retry<T>(&self, what: &str, mut f: impl FnMut() -> std::io::Result<T>) -> EcResult<T> {
        let mut last = None;
        for attempt in 0..ATTEMPTS {
            match f() {
                Ok(v) => return Ok(v),
                Err(e) => {
                    last = Some(e);
                    std::thread::sleep(Duration::from_millis(2 << attempt));
                }
            }
        }
        let e = last.map_or_else(|| "failed".to_string(), |e| e.to_string());
        Err(io(format!("{what} via {}: {e}", self.path.display())))
    }
}

impl EcBackend for EcSysEc {
    fn read(&mut self, addr: u8) -> EcResult<u8> {
        let file = &self.file;
        self.retry(&format!("reading EC 0x{addr:02X}"), || {
            let mut b = [0u8; 1];
            file.read_exact_at(&mut b, u64::from(addr))?;
            Ok(b[0])
        })
    }

    fn write(&mut self, addr: u8, value: u8) -> EcResult<()> {
        if !self.writable {
            return Err(io(self.why_read_only.clone().unwrap_or_else(|| "EC is read-only".into())));
        }
        let file = &self.file;
        self.retry(&format!("writing EC 0x{addr:02X}"), || file.write_all_at(&[value], u64::from(addr)))
    }

    fn can_write(&self) -> bool {
        self.writable
    }

    fn set_cpu_power_limit(&mut self, watts: Option<u32>) -> EcResult<()> {
        let k = self.knobs.get_or_insert_with(|| super::knobs::Knobs::open(Path::new("/")));
        k.set_cpu_watts(watts).map_err(EcError::Io)
    }

    fn set_gpu_awake(&mut self, on: bool) -> EcResult<()> {
        let k = self.knobs.get_or_insert_with(|| super::knobs::Knobs::open(Path::new("/")));
        k.set_gpu_awake(on).map_err(EcError::Io)
    }

    /// (Already root here: no keeper needed.)
    fn set_gpu_clock_cap(&mut self, mhz: Option<u32>) -> EcResult<()> {
        super::knobs::apply_gpu_clock(mhz).map_err(EcError::Io)
    }

    /// One read for the whole range (the kernel still talks to the EC byte
    /// by byte, but this saves a system call per byte).
    fn read_range(&mut self, start: u8, len: usize) -> EcResult<Vec<u8>> {
        if usize::from(start) + len > EC_SIZE {
            return Err(io("read past end of EC space"));
        }
        let file = &self.file;
        self.retry(&format!("reading EC 0x{start:02X}..+{len}"), || {
            let mut buf = vec![0u8; len];
            file.read_exact_at(&mut buf, u64::from(start))?;
            Ok(buf)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::Controller;
    use crate::ec::backend::MockEc;
    use crate::ec::map::{self, FanCurve, FanMode};

    /// A 256-byte file standing in for the kernel's io file.
    fn fake_ec(name: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("ds-ecsys-{name}-{}", std::process::id()));
        std::fs::write(&p, MockEc::gf63_idle().regs).unwrap();
        p
    }

    #[test]
    fn reads_and_writes_bytes_at_their_offsets() {
        let p = fake_ec("rw");
        let mut ec = EcSysEc::open_file(&p).unwrap();
        assert!(ec.can_write());
        assert_eq!(ec.read(map::CPU_TEMP).unwrap(), 52);
        assert_eq!(ec.read_range(map::FW_VERSION_ADDR, 12).unwrap(), b"16R5EMS1.104");
        ec.write(map::KBD_BACKLIGHT, 0x83).unwrap();
        assert_eq!(std::fs::read(&p).unwrap()[map::KBD_BACKLIGHT as usize], 0x83);
        assert!(ec.read_range(250, 10).is_err(), "past the end");
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn works_under_the_controller() {
        let p = fake_ec("ctl");
        let mut ctl = Controller::new(EcSysEc::open_file(&p).unwrap()).unwrap();
        assert!(ctl.can_write());
        ctl.set_fan_profile(FanMode::Advanced, Some(FanCurve::QUIET)).unwrap();
        let st = ctl.status().unwrap();
        assert_eq!(st.fan_mode, Ok(FanMode::Advanced));
        assert_eq!(st.cpu_curve, FanCurve::QUIET.speeds());
        assert_eq!(st.gpu_curve, FanCurve::QUIET.speeds());
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn read_only_file_means_read_only_backend() {
        use std::os::unix::fs::PermissionsExt;
        let p = fake_ec("ro");
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o444)).unwrap();
        let mut ec = EcSysEc::open_file(&p).unwrap();
        // (root can open anything: then the file is writable after all)
        if !is_root() {
            assert!(!ec.can_write());
            assert!(ec.read_only_reason().is_some());
            assert!(ec.write(map::KBD_BACKLIGHT, 0x80).is_err());
            assert!(!Controller::new(ec).unwrap().can_write());
        }
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn lockdown_is_parsed() {
        // only checks the call works on whatever kernel runs the test
        if let Some(l) = lockdown() {
            assert!(["none", "integrity", "confidentiality"].contains(&l.as_str()), "{l}");
        }
    }
}
