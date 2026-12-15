pub mod backend;
pub mod map;
#[cfg(windows)]
pub mod pawnio;
#[cfg(windows)]
pub mod winio;

#[cfg(target_os = "linux")]
pub mod ecsys;
#[cfg(target_os = "linux")]
pub mod helper;
#[cfg(target_os = "linux")]
pub mod knobs;

#[cfg(windows)]
pub use auto::{AnyEc, open_hardware};
#[cfg(target_os = "linux")]
pub use linux_auto::{AnyEc, open_hardware};

#[cfg(target_os = "linux")]
mod linux_auto {
    use super::backend::{EcBackend, EcError, EcResult};
    use super::ecsys::EcSysEc;
    use super::helper::HelperEc;

    /// Whichever real backend could be opened.
    pub enum AnyEc {
        /// The kernel's ec_sys interface, opened directly (we are root).
        EcSys(EcSysEc),
        /// The same, through the root helper (the app itself runs as you).
        Helper(HelperEc),
    }

    impl AnyEc {
        pub fn name(&self) -> &'static str {
            match self {
                Self::EcSys(e) => e.route().name(),
                Self::Helper(e) => e.route_name(),
            }
        }

        /// Why writes are off, if they are (e.g. Secure Boot).
        pub fn read_only_reason(&self) -> Option<String> {
            match self {
                Self::EcSys(e) => e.read_only_reason(),
                Self::Helper(e) => e.read_only_reason(),
            }
        }
    }

    impl EcBackend for AnyEc {
        fn read(&mut self, addr: u8) -> EcResult<u8> {
            match self {
                Self::EcSys(e) => e.read(addr),
                Self::Helper(e) => e.read(addr),
            }
        }
        fn write(&mut self, addr: u8, value: u8) -> EcResult<()> {
            match self {
                Self::EcSys(e) => e.write(addr, value),
                Self::Helper(e) => e.write(addr, value),
            }
        }
        fn can_write(&self) -> bool {
            match self {
                Self::EcSys(e) => e.can_write(),
                Self::Helper(e) => e.can_write(),
            }
        }
        fn read_range(&mut self, start: u8, len: usize) -> EcResult<Vec<u8>> {
            match self {
                Self::EcSys(e) => e.read_range(start, len),
                Self::Helper(e) => e.read_range(start, len),
            }
        }
        fn set_cpu_power_limit(&mut self, watts: Option<u32>) -> EcResult<()> {
            match self {
                Self::EcSys(e) => e.set_cpu_power_limit(watts),
                Self::Helper(e) => e.set_cpu_power_limit(watts),
            }
        }
        fn set_gpu_awake(&mut self, on: bool) -> EcResult<()> {
            match self {
                Self::EcSys(e) => e.set_gpu_awake(on),
                Self::Helper(e) => e.set_gpu_awake(on),
            }
        }
        fn set_gpu_clock_cap(&mut self, mhz: Option<u32>) -> EcResult<()> {
            match self {
                Self::EcSys(e) => e.set_gpu_clock_cap(mhz),
                Self::Helper(e) => e.set_gpu_clock_cap(mhz),
            }
        }
    }

    /// `which`: "ecsys" (direct, needs root), "helper" (through the root
    /// helper) or "auto" (direct when already root, else the helper).
    pub fn open_hardware(which: &str) -> EcResult<AnyEc> {
        let root = super::ecsys::is_root();
        match which {
            "ecsys" => EcSysEc::open().map(AnyEc::EcSys),
            "helper" => HelperEc::open().map(AnyEc::Helper),
            "auto" | "" => {
                if root {
                    EcSysEc::open().map(AnyEc::EcSys)
                } else {
                    HelperEc::open().map(AnyEc::Helper)
                }
            }
            other => Err(EcError::Io(format!("unknown backend '{other}' (use ecsys, helper or auto)"))),
        }
    }
}

#[cfg(windows)]
mod auto {
    use super::backend::{EcBackend, EcError, EcResult};
    use super::pawnio::PawnIoEc;
    use super::winio::WinIoEc;

    /// Whichever real backend could be opened.
    pub enum AnyEc {
        PawnIo(PawnIoEc),
        WinIo(WinIoEc),
    }

    impl AnyEc {
        pub fn name(&self) -> &'static str {
            match self {
                Self::PawnIo(_) => "PawnIO",
                Self::WinIo(_) => "MSI driver (WinIO)",
            }
        }
    }

    impl EcBackend for AnyEc {
        fn read(&mut self, addr: u8) -> EcResult<u8> {
            match self {
                Self::PawnIo(e) => e.read(addr),
                Self::WinIo(e) => e.read(addr),
            }
        }
        fn write(&mut self, addr: u8, value: u8) -> EcResult<()> {
            match self {
                Self::PawnIo(e) => e.write(addr, value),
                Self::WinIo(e) => e.write(addr, value),
            }
        }
        fn can_write(&self) -> bool {
            match self {
                Self::PawnIo(e) => e.can_write(),
                Self::WinIo(e) => e.can_write(),
            }
        }
    }

    /// `which`: "pawnio", "winio" or "auto" (PawnIO first, MSI driver as a
    /// fallback while Dragon Center is still installed).
    pub fn open_hardware(which: &str) -> EcResult<AnyEc> {
        match which {
            "pawnio" => PawnIoEc::open().map(AnyEc::PawnIo),
            "winio" => WinIoEc::open().map(AnyEc::WinIo),
            _ => match PawnIoEc::open() {
                Ok(e) => Ok(AnyEc::PawnIo(e)),
                Err(pawn_err) => WinIoEc::open().map(AnyEc::WinIo).map_err(|win_err| {
                    EcError::Io(format!("PawnIO: {pawn_err}; MSI driver: {win_err}"))
                }),
            },
        }
    }
}
