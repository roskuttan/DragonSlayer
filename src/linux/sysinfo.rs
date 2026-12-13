//! Linux: system information Dragon Center doesn't show: CPU / RAM usage,
//! NVIDIA GPU stats, power state and battery health. Read from /proc and
//! /sys (no root), except the GPU, which asks `nvidia-smi` (ships with the
//! NVIDIA driver) and only while the GPU is awake anyway.
//!
//! Same API as the Windows `src/sysinfo.rs`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

fn read(p: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

fn read_num(p: impl AsRef<Path>) -> Option<i64> {
    read(p)?.parse().ok()
}

// ---------------------------------------------------------------- CPU / RAM

/// CPU usage from the difference between two /proc/stat samples.
#[derive(Default)]
pub struct CpuMeter {
    last: Option<(u64, u64)>, // (idle, total)
}

/// (idle, total) jiffies from the "cpu" line of /proc/stat.
fn cpu_times(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().find(|l| l.starts_with("cpu "))?;
    let v: Vec<u64> = line.split_ascii_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
    if v.len() < 5 {
        return None;
    }
    // user nice system idle iowait irq softirq steal (guest time is
    // already counted in user)
    let total: u64 = v.iter().take(8).sum();
    Some((v[3] + v[4], total))
}

impl CpuMeter {
    /// Percent busy since the previous call (None on the first call).
    pub fn sample(&mut self) -> Option<f32> {
        let (idle, total) = cpu_times(&std::fs::read_to_string("/proc/stat").ok()?)?;
        let r = self.last.and_then(|(pi, pt)| {
            let dt = total.saturating_sub(pt);
            (dt > 0).then(|| 100.0 * (1.0 - idle.saturating_sub(pi) as f32 / dt as f32))
        });
        self.last = Some((idle, total));
        r.map(|v| v.clamp(0.0, 100.0))
    }
}

fn meminfo_kib(text: &str, key: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with(key))?;
    line[key.len()..].trim_start_matches(':').split_ascii_whitespace().next()?.parse().ok()
}

/// (used GiB, total GiB).
pub fn memory() -> Option<(f32, f32)> {
    let t = std::fs::read_to_string("/proc/meminfo").ok()?;
    let total = meminfo_kib(&t, "MemTotal")?;
    let avail = meminfo_kib(&t, "MemAvailable")?;
    let gib = 1024.0 * 1024.0;
    Some((total.saturating_sub(avail) as f32 / gib, total as f32 / gib))
}

// ---------------------------------------------------------------- power

const POWER_SUPPLY: &str = "/sys/class/power_supply";

/// Power supplies of one type ("Mains" or "Battery"), system ones only.
fn supplies(kind: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(POWER_SUPPLY)
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    v.retain(|p| read(p.join("type")).as_deref() == Some(kind) && read(p.join("scope")).as_deref() != Some("Device"));
    v.sort();
    v
}

/// (plugged in, battery percent).
pub fn power() -> Option<(bool, u8)> {
    let bat = supplies("Battery").into_iter().next()?;
    let pct = read_num(bat.join("capacity"))?.clamp(0, 100) as u8;
    let mains = supplies("Mains");
    let plugged = if mains.is_empty() {
        read(bat.join("status")).as_deref() != Some("Discharging")
    } else {
        mains.iter().any(|m| read(m.join("online")).as_deref() == Some("1"))
    };
    Some((plugged, pct))
}

/// True if Linux currently has at least one camera (a video4linux node).
pub fn camera_present() -> bool {
    std::fs::read_dir("/sys/class/video4linux").is_ok_and(|mut d| d.any(|e| e.is_ok_and(|e| e.file_name().to_string_lossy().starts_with("video"))))
}

// ---------------------------------------------------------------- GPU

#[derive(Debug, Clone, Default)]
pub struct Gpu {
    pub name: String,
    pub util_pct: f32,
    pub clock_mhz: f32,
    pub power_w: Option<f32>,
    pub mem_used_mb: f32,
    pub mem_total_mb: f32,
}

/// Fixed path: never a look-alike found through PATH.
const NVIDIA_SMI: &str = "/usr/bin/nvidia-smi";
/// After an idle reading, leave the GPU alone this long so it can go back
/// to sleep (every nvidia-smi call keeps it awake a few seconds more).
const IDLE_BACKOFF: Duration = Duration::from_secs(20);

#[derive(Default)]
struct NvState {
    /// the last real reading (name and memory size stay valid while asleep)
    last: Option<Gpu>,
    quiet_until: Option<Instant>,
}

static NV: Mutex<NvState> = Mutex::new(NvState { last: None, quiet_until: None });

/// The NVIDIA GPU's PCI device folder, if there is one.
fn nvidia_pci() -> Option<PathBuf> {
    std::fs::read_dir("/sys/bus/pci/devices").ok()?.flatten().map(|e| e.path()).find(|p| {
        read(p.join("vendor")).as_deref() == Some("0x10de") && read(p.join("class")).is_some_and(|c| c.starts_with("0x03"))
    })
}

/// The GPU's name from the NVIDIA driver's own info (reading it doesn't
/// wake the GPU), e.g. "NVIDIA GeForce RTX 3050 Laptop GPU".
fn nvidia_model() -> Option<String> {
    let dir = std::fs::read_dir("/proc/driver/nvidia/gpus").ok()?.flatten().next()?.path();
    let info = std::fs::read_to_string(dir.join("information")).ok()?;
    let line = info.lines().find(|l| l.starts_with("Model:"))?;
    Some(line["Model:".len()..].trim().to_string())
}

/// A sleeping GPU: no load, no clock, last known name and memory size.
fn asleep(last: Option<&Gpu>) -> Gpu {
    let mut g = last.cloned().unwrap_or_else(|| Gpu { name: nvidia_model().unwrap_or_else(|| "NVIDIA GPU".into()), ..Gpu::default() });
    g.util_pct = 0.0;
    g.clock_mhz = 0.0;
    g.power_w = Some(0.0);
    g.mem_used_mb = 0.0;
    g
}

fn parse_smi(text: &str) -> Option<Gpu> {
    let f: Vec<&str> = text.lines().next()?.split(',').map(str::trim).collect();
    if f.len() < 6 {
        return None;
    }
    let num = |s: &str| s.parse::<f32>().ok();
    Some(Gpu {
        name: f[0].to_string(),
        util_pct: num(f[1]).unwrap_or(0.0),
        clock_mhz: num(f[2]).unwrap_or(0.0),
        power_w: num(f[3]),
        mem_used_mb: num(f[4]).unwrap_or(0.0),
        mem_total_mb: num(f[5]).unwrap_or(0.0),
    })
}

/// The NVIDIA GPU via nvidia-smi (~50 ms). None if unavailable.
///
/// On a hybrid laptop the NVIDIA GPU sleeps (runtime D3) while nothing uses
/// it, and asking nvidia-smi would wake it up and keep it awake, draining
/// the battery. So: while it sleeps it is reported idle without asking, and
/// after an idle reading it is left alone for a while.
pub fn gpu() -> Option<Gpu> {
    let pci = nvidia_pci();
    let mut nv = NV.lock().ok()?;
    if let Some(dev) = &pci {
        if read(dev.join("power/runtime_status")).as_deref() == Some("suspended") {
            return Some(asleep(nv.last.as_ref()));
        }
        if nv.quiet_until.is_some_and(|t| Instant::now() < t) {
            // awake but idle: its last real reading stands
            return Some(nv.last.clone().unwrap_or_else(|| asleep(None)));
        }
    }
    if !Path::new(NVIDIA_SMI).is_file() {
        return None;
    }
    let out = std::process::Command::new(NVIDIA_SMI)
        .args([
            "--query-gpu=name,utilization.gpu,clocks.gr,power.draw,memory.used,memory.total",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let g = parse_smi(&String::from_utf8_lossy(&out.stdout))?;
    // idle and able to sleep: give it the chance (not when it is kept
    // awake on purpose: asking then wakes nothing)
    let kept_awake = pci.as_ref().is_some_and(|d| read(d.join("power/control")).as_deref() == Some("on"));
    nv.quiet_until = (pci.is_some() && !kept_awake && g.util_pct < 1.0).then(|| Instant::now() + IDLE_BACKOFF);
    nv.last = Some(g.clone());
    Some(g)
}

// ---------------------------------------------------------------- battery

#[derive(Debug, Clone, Default)]
pub struct Battery {
    pub chemistry: String,
    pub design_mwh: u32,
    pub full_mwh: u32,
    pub now_mwh: u32,
    pub cycles: u32,
    /// mW, positive = charging, negative = discharging
    pub rate_mw: i32,
    pub voltage_mv: u32,
}

impl Battery {
    /// Full-charge capacity as % of the original design capacity.
    pub fn health_pct(&self) -> Option<f32> {
        (self.design_mwh > 0).then(|| 100.0 * self.full_mwh as f32 / self.design_mwh as f32)
    }
}

/// Reads one battery folder. The kernel reports either energy (µWh) or
/// charge (µAh); charge is turned into energy with the design voltage, as
/// UPower does.
fn battery_in(dir: &Path) -> Option<Battery> {
    let n = |f: &str| read_num(dir.join(f));
    let volt_now = n("voltage_now").unwrap_or(0).max(0);
    let volt_design = n("voltage_min_design").filter(|v| *v > 0).unwrap_or(volt_now);
    let mwh = |energy: &str, charge: &str| -> u32 {
        if let Some(e) = n(energy) {
            (e.max(0) / 1000) as u32
        } else if let Some(c) = n(charge) {
            (c.max(0) as i128 * volt_design as i128 / 1_000_000_000) as u32
        } else {
            0
        }
    };
    let design_mwh = mwh("energy_full_design", "charge_full_design");
    let full_mwh = mwh("energy_full", "charge_full");
    if design_mwh == 0 && full_mwh == 0 {
        return None;
    }
    let power_mw = match n("power_now") {
        Some(p) => p.abs() / 1000,
        None => (n("current_now").unwrap_or(0).abs() as i128 * volt_now as i128 / 1_000_000_000) as i64,
    };
    let rate_mw = match read(dir.join("status")).as_deref() {
        Some("Charging") => power_mw as i32,
        Some("Discharging") => -(power_mw as i32),
        _ => 0,
    };
    Some(Battery {
        chemistry: read(dir.join("technology")).unwrap_or_default(),
        design_mwh,
        full_mwh,
        now_mwh: mwh("energy_now", "charge_now"),
        cycles: n("cycle_count").unwrap_or(0).max(0) as u32,
        rate_mw,
        voltage_mv: (volt_now / 1000) as u32,
    })
}

/// The first battery.
pub fn battery() -> Option<Battery> {
    supplies("Battery").iter().find_map(|d| battery_in(d))
}

// ------------------------------------------------------- program in front

/// Clock ticks per second for /proc/<pid>/stat times.
fn ticks_per_sec() -> f64 {
    // SAFETY: plain query.
    let t = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    if t > 0 { t as f64 } else { 100.0 }
}

/// (name in lower case, CPU ticks used so far, owner uid) from /proc/<pid>.
fn proc_info(pid: u32) -> Option<(String, u64)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // "pid (comm) state ppid ...": the name may hold spaces and brackets
    let open = stat.find('(')?;
    let close = stat.rfind(')')?;
    let name = stat.get(open + 1..close)?.to_lowercase();
    let rest: Vec<&str> = stat.get(close + 2..)?.split_ascii_whitespace().collect();
    // fields after the name start at field 3 (state); utime and stime are 14 and 15
    let utime: u64 = rest.get(11)?.parse().ok()?;
    let stime: u64 = rest.get(12)?.parse().ok()?;
    Some((name, utime + stime))
}

fn my_uid() -> u32 {
    // SAFETY: plain query.
    unsafe { libc::getuid() }
}

fn owned_by_me(pid: u32) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(format!("/proc/{pid}")).is_ok_and(|m| m.uid() == my_uid())
}

/// The X11 window in front (also XWayland windows, i.e. most games, on a
/// Wayland desktop): its process id.
struct X11Front {
    conn: x11rb::rust_connection::RustConnection,
    root: u32,
    active: u32,
    pid: u32,
}

impl X11Front {
    fn connect() -> Option<Self> {
        use x11rb::connection::Connection;
        use x11rb::protocol::xproto::ConnectionExt;
        std::env::var_os("DISPLAY")?;
        let (conn, screen) = x11rb::connect(None).ok()?;
        let root = conn.setup().roots.get(screen)?.root;
        let atom = |name: &[u8]| conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom);
        let active = atom(b"_NET_ACTIVE_WINDOW")?;
        let pid = atom(b"_NET_WM_PID")?;
        Some(Self { conn, root, active, pid })
    }

    /// Process id of the active window; None if none (or a native Wayland
    /// window has the focus).
    fn front_pid(&self) -> Option<u32> {
        use x11rb::protocol::xproto::{AtomEnum, ConnectionExt};
        let w = self.conn.get_property(false, self.root, self.active, AtomEnum::WINDOW, 0, 1).ok()?.reply().ok()?;
        let win = w.value32()?.next().filter(|&w| w != 0)?;
        let p = self.conn.get_property(false, win, self.pid, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()?;
        p.value32()?.next().filter(|&p| p != 0)
    }
}

/// Follows the program in front and how much CPU it uses itself, so load
/// from something running behind it isn't blamed on it.
///
/// Linux has no common "window in front" for every desktop: the X11 one
/// (X11 sessions, and XWayland windows such as most games on Wayland) is
/// used when there is one; otherwise the busiest of your own programs
/// stands in for it, if it is busy at all.
#[derive(Default)]
pub struct FrontApp {
    last: Option<(u32, u64, Instant)>,
    x11: Option<X11Front>,
    x11_tried: bool,
    /// busiest-program fallback: CPU ticks per process at the last scan
    seen: HashMap<u32, u64>,
    seen_at: Option<Instant>,
}

/// A program counts as "in front" in the fallback only if it uses at least
/// this share of the whole machine.
const BUSY_PCT: f32 = 3.0;

impl FrontApp {
    fn x11_pid(&mut self) -> Option<u32> {
        if !self.x11_tried {
            self.x11_tried = true;
            self.x11 = X11Front::connect();
        }
        self.x11.as_ref()?.front_pid()
    }

    /// The busiest of this user's processes since the last scan, if busy.
    fn busiest(&mut self, now: Instant) -> Option<(String, f32)> {
        let wall = self.seen_at.map(|t| now.duration_since(t).as_secs_f64());
        let mut fresh = HashMap::with_capacity(self.seen.len());
        let mut best: Option<(u32, String, u64)> = None;
        for e in std::fs::read_dir("/proc").ok()?.flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else { continue };
            if pid == std::process::id() || !owned_by_me(pid) {
                continue;
            }
            let Some((name, ticks)) = proc_info(pid) else { continue };
            if let Some(&before) = self.seen.get(&pid) {
                let used = ticks.saturating_sub(before);
                if best.as_ref().is_none_or(|b| used > b.2) {
                    best = Some((pid, name, used));
                }
            }
            fresh.insert(pid, ticks);
        }
        self.seen = fresh;
        self.seen_at = Some(now);
        let (_, name, used) = best?;
        let cores = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
        let pct = (used as f64 / ticks_per_sec() / (wall? * cores) * 100.0).clamp(0.0, 100.0) as f32;
        (pct >= BUSY_PCT).then_some((name, pct))
    }

    /// (program name, its own CPU use since the previous call as a percent
    /// of the whole machine). None for the desktop, for this app's own
    /// window, or if it can't be read. A program's first reading reports 0 %.
    pub fn sample(&mut self) -> Option<(String, f32)> {
        let now = Instant::now();
        let Some(pid) = self.x11_pid() else {
            self.last = None;
            return self.busiest(now);
        };
        let (name, cpu) = proc_info(pid)?;
        let pct = match self.last {
            Some((p, before, at)) if p == pid && cpu >= before => {
                let wall = now.duration_since(at).as_secs_f64();
                let cores = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
                if wall > 0.0 { ((cpu - before) as f64 / ticks_per_sec() / (wall * cores) * 100.0).clamp(0.0, 100.0) as f32 } else { 0.0 }
            }
            _ => 0.0,
        };
        self.last = Some((pid, cpu, now));
        (pid != std::process::id()).then_some((name, pct))
    }
}

/// Runs the calling thread at a higher priority, for the fan-control loop
/// (see the Windows version). Linux only allows that with the right to
/// raise priority (root or a raised RLIMIT_NICE); otherwise it stays normal,
/// which Linux's scheduler handles well for a thread that mostly sleeps.
pub fn raise_thread_priority() -> bool {
    // SAFETY: changes only this thread's nice value.
    unsafe {
        let tid = libc::syscall(libc::SYS_gettid) as libc::id_t;
        libc::setpriority(libc::PRIO_PROCESS, tid, -5) == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_proc_stat_and_meminfo() {
        let stat = "cpu  100 5 50 800 20 3 2 0 0 0\ncpu0 1 2 3 4 5 6 7 8\n";
        assert_eq!(cpu_times(stat), Some((820, 980)));
        let mem = "MemTotal:       16212345 kB\nMemFree:  1000 kB\nMemAvailable:    8106172 kB\n";
        assert_eq!(meminfo_kib(mem, "MemTotal"), Some(16_212_345));
        assert_eq!(meminfo_kib(mem, "MemAvailable"), Some(8_106_172));
        assert_eq!(meminfo_kib(mem, "Swap"), None);
    }

    #[test]
    fn parses_nvidia_smi() {
        let g = parse_smi("NVIDIA GeForce RTX 3050 Laptop GPU, 37, 1500, 21.50, 512, 4096\n").unwrap();
        assert_eq!(g.name, "NVIDIA GeForce RTX 3050 Laptop GPU");
        assert_eq!((g.util_pct, g.clock_mhz, g.power_w), (37.0, 1500.0, Some(21.5)));
        assert_eq!((g.mem_used_mb, g.mem_total_mb), (512.0, 4096.0));
        let na = parse_smi("NVIDIA GeForce GTX 1650, 0, 300, [N/A], 5, 4096").unwrap();
        assert_eq!(na.power_w, None);
        assert!(parse_smi("garbage").is_none());
        let sleeping = asleep(Some(&g));
        assert_eq!((sleeping.util_pct, sleeping.mem_total_mb), (0.0, 4096.0));
    }

    #[test]
    fn reads_a_charge_based_battery() {
        // the GF63 Thin reports charge (µAh), like this
        let dir = std::env::temp_dir().join(format!("ds-bat-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (f, v) in [
            ("charge_full_design", "4500000"),
            ("charge_full", "3825000"),
            ("charge_now", "1912500"),
            ("voltage_min_design", "11400000"),
            ("voltage_now", "11800000"),
            ("current_now", "1000000"),
            ("status", "Discharging"),
            ("technology", "Li-ion"),
            ("cycle_count", "142"),
        ] {
            std::fs::write(dir.join(f), format!("{v}\n")).unwrap();
        }
        let b = battery_in(&dir).unwrap();
        assert_eq!(b.design_mwh, 51_300);
        assert_eq!(b.full_mwh, 43_605);
        assert_eq!(b.now_mwh, 21_802);
        assert_eq!(b.rate_mw, -11_800);
        assert_eq!(b.voltage_mv, 11_800);
        assert_eq!(b.cycles, 142);
        assert_eq!(b.chemistry, "Li-ion");
        assert_eq!(b.health_pct().map(|h| h.round()), Some(85.0));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_this_machine() {
        // only checks the calls work on whatever machine runs the test
        let mut cpu = CpuMeter::default();
        assert_eq!(cpu.sample(), None, "first call has nothing to compare with");
        let (used, total) = memory().expect("/proc/meminfo");
        assert!(total > 0.5 && used <= total);
        assert!(proc_info(std::process::id()).is_some());
        let _ = (power(), battery(), camera_present());
    }
}
