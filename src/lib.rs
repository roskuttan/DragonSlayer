//! DragonSlayer: a lightweight replacement for MSI Dragon Center on the
//! MSI GF63 Thin 10UC.
//!
//! Windows and Linux share everything except how the app reaches the
//! system: the Linux versions of the OS modules live in `src/linux/` and
//! have the same public API as the Windows ones.

pub mod automation;
#[cfg(windows)]
pub mod autostart;
#[cfg(target_os = "linux")]
#[path = "linux/autostart.rs"]
pub mod autostart;
pub mod controller;
#[cfg(any(windows, target_os = "linux"))]
pub mod display;
pub mod ec;
pub mod history;
#[cfg(windows)]
pub mod elevation;
#[cfg(target_os = "linux")]
#[path = "linux/elevation.rs"]
pub mod elevation;
pub mod icon;
#[cfg(windows)]
pub mod power;
#[cfg(target_os = "linux")]
#[path = "linux/power.rs"]
pub mod power;
pub mod settings;
pub mod smart;
#[cfg(windows)]
pub mod sysinfo;
#[cfg(target_os = "linux")]
#[path = "linux/sysinfo.rs"]
pub mod sysinfo;
#[cfg(windows)]
pub mod winkey;
#[cfg(target_os = "linux")]
#[path = "linux/winkey.rs"]
pub mod winkey;
