//! Linux: the small root helper the app starts through pkexec to reach the
//! embedded controller (see `src/ec/helper.rs`). It opens the kernel's EC
//! file, drops root, and answers read / checked-write requests on stdin.
//!
//! `dragonslayer-ec-helper --mock` serves a fake EC (no root needed).

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    dragonslayer::ec::helper::helper_main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("dragonslayer-ec-helper is only used on Linux");
    std::process::exit(1);
}
