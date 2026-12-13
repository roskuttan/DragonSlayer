//! Linux: the two settings besides the EC that need root, and that the
//! root helper may change:
//!
//! - **CPU power limit**: the CPU's sustained (long-term, PL1) power limit
//!   through RAPL (`/sys/class/powercap/intel-rapl:0`, and the MMIO copy
//!   where a laptop has one; the lower of the two applies). Linux runs this
//!   laptop's i5 at its full 45 W under load, about 90 °C; Windows held it
//!   lower. Only values from 10 W up to the CPU's own maximum are accepted.
//! - **Keep the GPU awake**: the NVIDIA GPU's runtime power control
//!   (`power/control`: `auto` lets the driver switch it off when idle, `on`
//!   keeps it powered, as Windows does). Only those two values.
//!
//! Reading both needs no root. Every path is under a `root` folder so tests
//! can use a fake sysfs tree.

use std::fs::{File, OpenOptions};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};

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
