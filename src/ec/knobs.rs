//! Linux: the settings besides the EC that need root, and that the root
//! helper may change:
//!
//! - **CPU power limit**: the CPU's sustained (long-term, PL1) power limit
//!   through RAPL (`/sys/class/powercap/intel-rapl:0`, and the MMIO copy
//!   where a laptop has one; the lower of the two applies). Linux runs this
//!   laptop's i5 at its full 45 W under load, about 90 °C; Windows held it
//!   lower. Only values from 10 W up to the CPU's own maximum are accepted.
//! - **Keep the GPU awake**: the NVIDIA GPU's runtime power control
//!   (`power/control`: `auto` lets the driver switch it off when idle, `on`
//!   keeps it powered, as Windows does). Only those two values.
//! - **GPU clock cap**: this laptop's NVIDIA driver refuses a GPU power
//!   limit (`nvidia-smi -pl`: "not supported in current scope") and a target
//!   temperature (`-gtt`), but allows locking the core clock (`-lgc`). Under
//!   load (ML training, RTX 3050 Laptop) that measured: no cap 34 W, 900 MHz
//!   32 W, 600 MHz 29 W, 450 MHz 26.5 W. Applying it needs root at that
//!   moment, so the helper keeps a tiny root-only "keeper" process for it
//!   (`gpu_clock_keeper_main`), started before the helper drops root.
//!
//! Reading the sysfs values needs no root. Every sysfs path is under a
//! `root` folder so tests can use a fake sysfs tree.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

const RAPL: [&str; 2] = ["sys/class/powercap/intel-rapl:0", "sys/class/powercap/intel-rapl-mmio:0"];
const PCI: &str = "sys/bus/pci/devices";
/// Lowest sustained limit accepted: below this the laptop would crawl.
pub const MIN_WATTS: u32 = 10;

fn read(p: &Path) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}

/// The RAPL folders that exist and limit the CPU package.
fn rapl_dirs(root: &Path) -> Vec<PathBuf> {
    RAPL.iter()
        .map(|d| root.join(d))
        .filter(|d| read(&d.join("name")).is_some_and(|n| n.starts_with("package")) && read(&d.join("constraint_0_name")).as_deref() == Some("long_term"))
        .collect()
}

/// (current sustained limit, the CPU's own maximum) in watts.
pub fn cpu_power(root: &Path) -> Option<(u32, u32)> {
    let d = rapl_dirs(root).into_iter().next()?;
    let now: u64 = read(&d.join("constraint_0_power_limit_uw"))?.parse().ok()?;
    let max: u64 = read(&d.join("constraint_0_max_power_uw")).and_then(|m| m.parse().ok()).filter(|&m| m > 0)?;
    Some(((now / 1_000_000) as u32, (max / 1_000_000) as u32))
}

/// The NVIDIA GPU's PCI device folder, if there is one.
pub fn nvidia_device(root: &Path) -> Option<PathBuf> {
    let mut devs: Vec<PathBuf> = std::fs::read_dir(root.join(PCI)).ok()?.flatten().map(|e| e.path()).collect();
    devs.sort();
    devs.into_iter().find(|p| read(&p.join("vendor")).as_deref() == Some("0x10de") && read(&p.join("class")).is_some_and(|c| c.starts_with("0x03")))
}

/// Whether the NVIDIA GPU is powered right now (None: no NVIDIA GPU).
pub fn gpu_active(root: &Path) -> Option<bool> {
    read(&nvidia_device(root)?.join("power/runtime_status")).map(|s| s == "active")
}

/// Whether the NVIDIA GPU is kept powered (None: no NVIDIA GPU).
pub fn gpu_kept_awake(root: &Path) -> Option<bool> {
    read(&nvidia_device(root)?.join("power/control")).map(|c| c == "on")
}

/// The files the helper opens (as root, before it drops root) and may
/// write later.
#[derive(Default)]
pub struct Knobs {
    /// every PL1 file, and the CPU's own maximum in µW
    pl1: Vec<File>,
    pl1_max_uw: u64,
    gpu_control: Option<File>,
    /// the root-only GPU clock keeper (helper only)
    gpu_keeper: Option<Keeper>,
}

/// The helper's end of the GPU clock keeper.
struct Keeper {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Drop for Keeper {
    fn drop(&mut self) {
        // closing its input ends it
        self.stdin.take();
        let _ = self.child.wait();
    }
}

fn write_value(f: &File, value: &str) -> std::io::Result<()> {
    // a sysfs value is written whole, at offset 0
    f.write_all_at(value.as_bytes(), 0)?;
    // a plain file (the tests' fake sysfs) would keep old bytes past the new
    // value; on sysfs a truncate succeeds and changes nothing (checked)
    let _ = f.set_len(value.len() as u64);
    Ok(())
}

impl Knobs {
    /// Opens what exists under `root` ("/" for real). Missing parts are
    /// simply not offered.
    pub fn open(root: &Path) -> Self {
        let mut k = Self::default();
        for d in rapl_dirs(root) {
            let max = read(&d.join("constraint_0_max_power_uw")).and_then(|m| m.parse::<u64>().ok()).unwrap_or(0);
            if let (true, Ok(f)) = (max > 0, OpenOptions::new().write(true).open(d.join("constraint_0_power_limit_uw"))) {
                // two interfaces: use the lower maximum
                k.pl1_max_uw = if k.pl1_max_uw == 0 { max } else { k.pl1_max_uw.min(max) };
                k.pl1.push(f);
            }
        }
        k.gpu_control = nvidia_device(root).and_then(|d| OpenOptions::new().write(true).open(d.join("power/control")).ok());
        k
    }

    /// Sets the sustained limit: `Some(watts)` from MIN_WATTS to the CPU's
    /// maximum, or None for the maximum itself (the CPU's own default).
    pub fn set_cpu_watts(&mut self, watts: Option<u32>) -> Result<(), String> {
        if self.pl1.is_empty() {
            return Err("this CPU's power limit can't be changed here".into());
        }
        let max_w = (self.pl1_max_uw / 1_000_000) as u32;
        let uw = match watts {
            None => self.pl1_max_uw,
            Some(w) if (MIN_WATTS..=max_w).contains(&w) => u64::from(w) * 1_000_000,
            Some(w) => return Err(format!("{w} W is outside {MIN_WATTS}..{max_w} W")),
        };
        for f in &self.pl1 {
            write_value(f, &uw.to_string()).map_err(|e| format!("setting the CPU power limit: {e}"))?;
        }
        Ok(())
    }

    /// Keeps the NVIDIA GPU powered (true) or lets it power off when idle.
    pub fn set_gpu_awake(&mut self, on: bool) -> Result<(), String> {
        let f = self.gpu_control.as_ref().ok_or("there is no NVIDIA GPU to keep awake")?;
        write_value(f, if on { "on" } else { "auto" }).map_err(|e| format!("setting the GPU's power control: {e}"))
    }

    /// Helper only, while still root: starts the GPU clock keeper (this
    /// same program with `--gpu-clock-keeper`, from its own fixed path), if
    /// there is an NVIDIA GPU and nvidia-smi.
    pub fn start_gpu_keeper(&mut self, root: &Path) {
        if nvidia_device(root).is_none() || !Path::new(NVIDIA_SMI).is_file() {
            return;
        }
        let Ok(exe) = std::env::current_exe() else { return };
        let spawned = Command::new(exe)
            .arg(KEEPER_ARG)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let Ok(mut child) = spawned else { return };
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else { return };
        let mut k = Keeper { child, stdin: Some(stdin), stdout: BufReader::new(stdout) };
        let mut first = String::new();
        if k.stdout.read_line(&mut first).is_ok() && first.trim() == "READY" {
            self.gpu_keeper = Some(k);
        }
    }

    /// Caps the NVIDIA GPU's core clock at `mhz`, or None for the driver's
    /// own clocks, through the root keeper.
    pub fn set_gpu_clock(&mut self, mhz: Option<u32>) -> Result<(), String> {
        let k = self.gpu_keeper.as_mut().ok_or("the GPU's clock can't be changed here (no NVIDIA GPU or nvidia-smi)")?;
        let stdin = k.stdin.as_mut().ok_or("the GPU clock keeper stopped")?;
        writeln!(stdin, "C {}", mhz.unwrap_or(0)).and_then(|()| stdin.flush()).map_err(|_| "the GPU clock keeper stopped".to_string())?;
        let mut reply = String::new();
        match k.stdout.read_line(&mut reply) {
            Ok(n) if n > 0 => {}
            _ => return Err("the GPU clock keeper stopped".into()),
        }
        let reply = reply.trim();
        if reply == "OK" { Ok(()) } else { Err(reply.strip_prefix("ERR ").unwrap_or(reply).to_string()) }
    }
}

// --------------------------------------------------------- GPU clock cap

/// Fixed path, never PATH: this runs as root.
const NVIDIA_SMI: &str = "/usr/bin/nvidia-smi";
/// The helper's argument that makes it the GPU clock keeper.
pub const KEEPER_ARG: &str = "--gpu-clock-keeper";
/// Lowest cap accepted: below this the GPU is of no use for anything.
pub const GPU_MIN_CAP_MHZ: u32 = 300;

/// Runs nvidia-smi. It exits with 0 even when it refuses ("not supported",
/// or no rights), so its words are checked too.
fn smi(args: &[&str]) -> Result<String, String> {
    let out = Command::new(NVIDIA_SMI).args(args).env_clear().output().map_err(|e| format!("running nvidia-smi: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    let refused = ["not supported", "Insufficient", "Unable", "rror", "No devices"].iter().any(|w| text.contains(w));
    if out.status.success() && !refused {
        Ok(text)
    } else {
        Err(text.lines().find(|l| !l.trim().is_empty()).unwrap_or("nvidia-smi failed").trim().to_string())
    }
}

/// The checks and nvidia-smi arguments for a cap: `-lgc <lowest>,<mhz>`, or
/// `-rgc` for None. `max` is the GPU's highest clock, `lowest` its lowest.
pub fn gpu_clock_args(mhz: Option<u32>, max: u32, lowest: u32) -> Result<Vec<String>, String> {
    let base = ["-i".to_string(), "0".to_string()];
    match mhz {
        None => Ok(base.into_iter().chain(["-rgc".to_string()]).collect()),
        Some(m) if (GPU_MIN_CAP_MHZ..=max).contains(&m) => Ok(base.into_iter().chain(["-lgc".to_string(), format!("{},{m}", lowest.min(m))]).collect()),
        Some(m) => Err(format!("{m} MHz is outside {GPU_MIN_CAP_MHZ}..{max} MHz")),
    }
}

/// Caps (or frees, with None) the NVIDIA GPU's core clock. Needs root.
pub fn apply_gpu_clock(mhz: Option<u32>) -> Result<(), String> {
    let num = |args: &[&str]| -> Option<Vec<u32>> { smi(args).ok().map(|t| t.lines().filter_map(|l| l.trim().parse().ok()).collect()) };
    let (max, lowest) = if mhz.is_some() {
        let max = num(&["-i", "0", "--query-gpu=clocks.max.graphics", "--format=csv,noheader,nounits"]).and_then(|v| v.first().copied()).unwrap_or(3000);
        let lowest = num(&["-i", "0", "--query-supported-clocks=graphics", "--format=csv,noheader,nounits"]).and_then(|v| v.into_iter().min()).unwrap_or(210);
        (max, lowest)
    } else {
        (0, 0)
    };
    let args = gpu_clock_args(mhz, max, lowest)?;
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    let text = smi(&refs)?;
    if mhz.is_some() && !text.contains("GPU clocks set to") {
        return Err(text.lines().next().unwrap_or("nvidia-smi didn't confirm the cap").trim().to_string());
    }
    Ok(())
}

/// The keeper (`dragonslayer-ec-helper --gpu-clock-keeper`): stays root
/// after the helper drops it, and does one thing: `C <mhz>` caps the GPU's
/// core clock (`C 0` frees it). Ends when the helper closes its input.
pub fn gpu_clock_keeper_main() -> std::process::ExitCode {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    // SAFETY: plain query.
    if unsafe { libc::geteuid() } != 0 {
        let _ = writeln!(out, "FAIL needs root");
        return std::process::ExitCode::FAILURE;
    }
    let _ = writeln!(out, "READY");
    let _ = out.flush();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let parts: Vec<&str> = line.split_ascii_whitespace().collect();
        let reply = match parts.as_slice() {
            ["C", n] => match n.parse::<u32>() {
                Ok(n) => apply_gpu_clock((n > 0).then_some(n)).map_or_else(|e| format!("ERR {}", e.replace('\n', " ")), |()| "OK".to_string()),
                Err(_) => "ERR bad clock".to_string(),
            },
            _ => "ERR unknown request".to_string(),
        };
        if writeln!(out, "{reply}").and_then(|()| out.flush()).is_err() {
            break;
        }
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A fake sysfs tree: RAPL at 45 W (max 45 W), an Intel and an NVIDIA GPU.
    pub fn fake_sysfs(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("ds-knobs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let rapl = root.join(RAPL[0]);
        std::fs::create_dir_all(&rapl).unwrap();
        for (f, v) in [("name", "package-0"), ("constraint_0_name", "long_term"), ("constraint_0_power_limit_uw", "45000000"), ("constraint_0_max_power_uw", "45000000")] {
            std::fs::write(rapl.join(f), format!("{v}\n")).unwrap();
        }
        for (dev, vendor, class) in [("0000:00:02.0", "0x8086", "0x030000"), ("0000:02:00.0", "0x10de", "0x030200")] {
            let d = root.join(PCI).join(dev);
            std::fs::create_dir_all(d.join("power")).unwrap();
            std::fs::write(d.join("vendor"), vendor).unwrap();
            std::fs::write(d.join("class"), class).unwrap();
            std::fs::write(d.join("power/control"), "auto\n").unwrap();
        }
        root
    }

    fn pl1(root: &Path) -> String {
        std::fs::read_to_string(root.join(RAPL[0]).join("constraint_0_power_limit_uw")).unwrap().trim().to_string()
    }

    #[test]
    fn reads_and_sets_the_cpu_power_limit() {
        let root = fake_sysfs("pl1");
        assert_eq!(cpu_power(&root), Some((45, 45)));
        let mut k = Knobs::open(&root);
        k.set_cpu_watts(Some(25)).unwrap();
        assert_eq!(pl1(&root), "25000000");
        assert_eq!(cpu_power(&root), Some((25, 45)));
        k.set_cpu_watts(None).unwrap();
        assert_eq!(pl1(&root), "45000000", "None = the CPU's own maximum");
        assert!(k.set_cpu_watts(Some(46)).is_err(), "above the CPU's maximum");
        assert!(k.set_cpu_watts(Some(MIN_WATTS - 1)).is_err(), "too low");
        assert_eq!(pl1(&root), "45000000", "a refused value writes nothing");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn keeps_the_nvidia_gpu_awake() {
        let root = fake_sysfs("gpu");
        assert_eq!(nvidia_device(&root).unwrap().file_name().unwrap(), "0000:02:00.0", "not the Intel one");
        assert_eq!(gpu_kept_awake(&root), Some(false));
        let mut k = Knobs::open(&root);
        k.set_gpu_awake(true).unwrap();
        assert_eq!(gpu_kept_awake(&root), Some(true));
        k.set_gpu_awake(false).unwrap();
        assert_eq!(gpu_kept_awake(&root), Some(false));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn gpu_clock_caps_are_checked() {
        // this laptop: 405..2100 MHz supported
        assert_eq!(gpu_clock_args(Some(600), 2100, 405).unwrap(), ["-i", "0", "-lgc", "405,600"]);
        assert_eq!(gpu_clock_args(None, 0, 0).unwrap(), ["-i", "0", "-rgc"]);
        assert_eq!(gpu_clock_args(Some(350), 2100, 405).unwrap()[3], "350,350", "the floor never above the cap");
        assert!(gpu_clock_args(Some(GPU_MIN_CAP_MHZ - 1), 2100, 405).is_err(), "too low");
        assert!(gpu_clock_args(Some(99_999), 2100, 405).is_err(), "nvidia-smi itself would accept this");
        // no keeper (not the helper, or no NVIDIA GPU): refused, not faked
        assert!(Knobs::default().set_gpu_clock(Some(600)).is_err());
    }

    #[test]
    fn missing_parts_are_refused_not_faked() {
        let root = std::env::temp_dir().join(format!("ds-knobs-empty-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut k = Knobs::open(&root);
        assert_eq!(cpu_power(&root), None);
        assert_eq!(gpu_kept_awake(&root), None);
        assert!(k.set_cpu_watts(Some(25)).is_err());
        assert!(k.set_gpu_awake(true).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn reads_this_machine() {
        // only checks the calls work on whatever machine runs the test
        if let Some((now, max)) = cpu_power(Path::new("/")) {
            assert!(now > 0 && max >= MIN_WATTS, "{now} {max}");
        }
        let _ = gpu_kept_awake(Path::new("/"));
    }
}
