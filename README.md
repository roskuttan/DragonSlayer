<p align="center">
  <img src="assets/logo.png" width="112" alt="DragonSlayer logo">
</p>

<h1 align="center">DragonSlayer</h1>

<p align="center">
  <b>A fast, open-source replacement for MSI Dragon Center</b><br>
  Fan, battery and keyboard control for the <b>MSI GF63 Thin</b> laptop, in one 7 MB app.<br>
  No background services, no MSI drivers, and a fan mode that learns your laptop.<br>
  Native on <b>Windows</b> and <b>Linux</b> (see <a href="#linux">Linux</a>).
</p>

<p align="center">
  <img src="docs/demo-dashboard.png" width="860" alt="DragonSlayer dashboard">
</p>

> **Not affiliated with MSI.** "MSI" and "Dragon Center" are trademarks of
> Micro-Star International, named here only to say what this app replaces.
> It writes to your laptop's embedded controller: it has a firmware check and
> strict limits (see [Safety](#safety)), but use it at your own risk.

---

## Why I made this

I own an MSI GF63 Thin, and Dragon Center, the app MSI ships to control it,
was honestly the worst part of the laptop.

- **The software felt heavy.** Just to set the fan and the keyboard light
  it needed three separate installs and kept four services running all the
  time.
- **I didn't like the UI.** It just didn't look good to me.
- **It wasn't safe.** It loads two MSI kernel drivers. One of them opens
  without admin rights and lets any program on the PC read physical memory.
  The other belongs to a driver family with a published security flaw.
- **MSI's fan tuning is bad for this laptop.** When I measured it, the idle
  temperature sat right on one of the curve's steps, so the fan kept flipping
  between about 2,500 and 2,900 RPM for no reason. And because it only
  reacts to temperature, the fan always starts late: load heats the CPU by
  20 °C in seconds, while the fan needs about 25 seconds to spin up.

So I replaced it. DragonSlayer does the same jobs from one small app in the
tray, talks to the hardware through a signed, open-source driver, and looks
the way I wanted a control app to look. Its Smart fan mode learns how my
laptop actually behaves: at idle it holds about 1,800 RPM steadily instead
of hunting. On top of that it adds things Dragon Center never had: real fan
RPM, automatic heat protection, a battery-health report and a history log.

## DragonSlayer vs Dragon Center

| | Dragon Center | **DragonSlayer** |
|---|---|---|
| What gets installed | Store app + MSI SDK + MSI NBFoundation Service | **one ~7 MB exe** |
| Always-running background services | 4 (Central, Companion, Foundation, Sendevsvc) | **none**: one app, idle in the tray |
| Kernel drivers | MSI's WinIO (`KernCoreLib64.sys`): opens **without admin** and gives raw physical-memory access. MSI's MSIO (`MsIo64.sys`): a driver family with a published memory-access flaw (CVE-2019-18845) | **[PawnIO](https://github.com/namazso/PawnIO)**: signed, open source, admin-only, and only an embedded-controller module is loaded |
| Fan control | fixed curves (Auto / Silent / Basic) + a manual curve | **Smart mode that learns** + Silent + a curve editor with presets measured on the real laptop |
| What the fan reacts to | temperature only, so it is late; reacts to every spike | **load and temperature**: up before the heat arrives, ignores short spikes, knows which programs are heavy |
| Fan speed shown as | percent | **real RPM** from the tachometer, plus a live animated fan |
| Idle fan on a GF63 Thin 10UC | flips between ~2,500 and ~2,900 RPM | Smart holds **~1,800 RPM** steady (measured) |
| Overheating | Cooler Boost by hand | **automatic heat protection** (Cooler Boost on at 85 / 90 / 95 °C, off when cool) |
| Battery | charge limit | charge limit + **battery health** (capacity vs new, wear, charge rate) |
| On battery | — | optional quiet fan, keyboard light off, **48 Hz screen** |
| History | — | **14-day log** of temperatures, load and fan, to compare modes |
| Admin prompt when opening | none | none (see [How it opens without a prompt](#how-it-opens-without-a-prompt)) |
| Source code | closed | **open (MIT)** |

## Screenshots

<p align="center">
  <img src="docs/demo-live.gif" width="640" alt="Dashboard: the fan spinning in step with its RPM, gauges pulsing">
  <br><sub>The Dashboard live: the fan turns in step with its real RPM (in 60× slow motion) and the gauges pulse with the temperature.</sub>
</p>

| | |
|---|---|
| **Smart fan mode**: what it is doing and why, and the map it has learned<br><img src="docs/demo-fans.png" alt="Smart fan mode"> | **Curve editor**: drag 7 bars or pick a preset; hover shows the RPM<br><img src="docs/demo-fans-custom.png" alt="Fan curve editor"> |
| **Tools**: webcam power, Windows-key lock, power plans, scenarios<br><img src="docs/demo-tools.png" alt="Tools tab"> | **System**: CPU, RAM, GPU and battery health<br><img src="docs/demo-system.png" alt="System tab"> |
| **Automation**: heat protection, battery behaviour, screen refresh<br><img src="docs/demo-automation.png" alt="Automation tab"> | |

Screenshots come from demo mode (`--mock`), so the numbers are made up.
On the Dashboard the fan really spins: it is locked to the tachometer in
exact 60× slow motion, because the real fan's 40–115 turns a second can't
be shown on a screen.

## Features

**Fan**
- **Smart mode** (the default). It learns a map of your laptop, the
  temperature each fan speed gives at each load level, and keeps updating
  it, so it follows dust, room temperature and wear. It raises the fan when
  load starts, before the heat arrives, ignores spikes of a few seconds,
  keeps going after load ends until the stored heat is gone, and remembers
  which programs are heavy (by the CPU they use themselves) so it can spin
  up the moment one comes to the front. Under steady load it tries slower
  speeds on its own and keeps the quietest one that is nearly as cool.
  A *Quieter / Balanced / Cooler*
  choice shifts its aim. Everything it learns stays in
  `%APPDATA%\DragonSlayer`; *Forget* wipes it.
- **Silent** and **Custom**: a 7-point curve editor with Quiet / Factory /
  Cool / Max presets built from a measurement of the real laptop (RPM ≈
  59.5 × percent; [notes](docs/how-dragon-center-works.md#fan-measurement-and-preset-tuning-2026-11-17)).
- **Cooler Boost** on demand, and **heat protection** that switches it on
  automatically.
- Live **RPM** from the fan's tachometer. The GF63 Thin has one fan for CPU
  and GPU, and the app treats it that way.

**Battery and power**
- Charge limit 60 / 80 / 100 %, battery health with plain advice.
- Windows power plan switcher and one-click **scenarios** (Silent /
  Balanced / Performance / Extreme).
- **On battery**: optional quiet fan and keyboard light off; your settings
  come back when you plug in.
- **Screen refresh switching**: slow rate on battery, fast when plugged in
  or (Adaptive) while a game is running. Switches are rare, because each one
  blanks the screen for a moment.

**Everything else**
- Keyboard backlight (Off / Low / Mid / High), webcam power cut in hardware,
  Windows-key lock for games.
- **History log**: every 5 s, temperatures, load, fan and mode go to
  `%APPDATA%\DragonSlayer\history\<day>.csv` (14 days kept, no program
  names, nothing leaves the PC).
- Tray icon with temperatures and a quick menu; starts with Windows hidden
  in the tray; re-applies your settings on every start.
- One copy at a time: clicking the icon again brings the window forward.
- Smooth, animated UI: 60 fps while the Dashboard is visible (about 9 % of
  one CPU core), nothing while it is in the tray or minimised. Maximise
  scales the whole layout.
- Command-line tool `dragonslayer-cli` for scripting.

## Supported laptops

DragonSlayer only writes to laptops whose embedded-controller firmware it
has verified. On anything else it opens **read-only**, and its readings
may be wrong.

| Status | Models | Controller firmware |
|---|---|---|
| ✅ **Tested** | MSI GF63 Thin **10UC** | `16R5EMS1.102` |
| 🟡 **Should work, untested** (same firmware family, so the app allows it) | MSI GF63 Thin **10UD**, GF63 Thin **10SC** | `16R5EMS1.1xx` |
| 🟡 **Fan control reported working** by an owner ([#2](https://github.com/roskuttan/DragonSlayer/issues/2)); battery limit and keyboard light not confirmed yet | MSI GF63 **8RD** (and 8RC, same firmware family) | `16R1EMS1.1xx` |
| ⚪ **Same register layout, not enabled yet** | GF63 Thin 9SC / 9SCSR / 10SCX(R) / 10SCS(R), GF65 Thin 9SE / 9SD / 10SCSXR / 10SD / 10SE / 10UE | `16R3`, `16R4`, `16W1`, `16W2` `EMS*.1xx` |

The model list comes from the [msi-ec](https://github.com/BeardOverflow/msi-ec)
project (configuration `CONF_G1_7`). Models in the last row would need their
firmware and their own factory fan curve added to `MODELS` in
`src/ec/map.rs` and to the kernel module, and a careful test, since the GF65
has two fans. If you own one, an issue with the output of
`dragonslayer-cli status` (before changing anything) is very welcome.

## Install

### Download (easiest)

1. Install **[PawnIO](https://github.com/namazso/PawnIO/releases)**, the
   signed driver DragonSlayer talks to the hardware through.
2. Download the zip from **[Releases](https://github.com/roskuttan/DragonSlayer/releases/latest)**
   and unzip it.
3. Double-click **`Install.cmd`** and click **Yes** on the admin prompt.

It copies the app to `C:\Program Files\DragonSlayer`, adds a Start menu
entry and starts it; after that it opens without any admin prompt.
`Uninstall.cmd` removes it again and gives the fan back to the laptop's own
curve. The exe isn't code-signed, so Windows SmartScreen may warn about an
unknown publisher (**More info → Run anyway**), or build it yourself:

### Build from source

You need [PawnIO](https://github.com/namazso/PawnIO) installed, Rust
(stable, MSVC toolchain) and the Windows SDK (for `rc.exe`).

```powershell
git clone https://github.com/roskuttan/DragonSlayer
cd DragonSlayer
cargo build --release
powershell -ExecutionPolicy Bypass -File research\install.ps1
```

`install.ps1` asks for admin once, copies the app to
`C:\Program Files\DragonSlayer`, starts it, and checks that a plain click
opens it without a prompt. It never creates a desktop shortcut; pin the app
from the Start menu or the tray if you want one. Try it without hardware
first: `target\release\dragonslayer.exe --mock`.

### Switching from Dragon Center

1. Open DragonSlayer. The bottom strip must say **PawnIO · read & write**.
2. Pick your settings and turn **Start with Windows** on.
3. Uninstall **Dragon Center**, **MSI NBFoundation Service** (listed twice)
   and **MSI SDK** in Windows Settings → Apps. MSI Afterburner and Nahimic
   are separate apps; keep them if you use them.
4. Restart. DragonSlayer starts in the tray and restores your settings.

MSI's uninstallers can leave the `MSIO` driver behind; check
`sc query MSIO` and remove it if you don't need it.

## Linux

The same app runs natively on Linux (the same Rust code and egui window;
no Wine): the same tabs, controls, Smart fan mode, automation, history log,
tray menu and command-line tool. Where Windows features are tied to the OS,
Linux gets its own equivalent:

| | Windows | Linux |
|---|---|---|
| Reaching the EC | PawnIO, a signed driver, ports 0x62/0x66 | DragonSlayer's own small kernel module (`kernel/`, built with DKMS and signed with your machine's Secure Boot key), or the kernel's `ec_sys` as a fallback: every byte goes through the kernel's own EC driver and lock, so it never races the kernel's EC traffic |
| Admin rights | the whole app, via a Task Scheduler task | the app runs as you; a tiny root helper (`dragonslayer-ec-helper`, started with `pkexec`) opens the EC, **drops root**, and re-checks every write itself (firmware gate, allowlist, valid values, fan floor). Installed, a polkit rule means no password prompt |
| Power plans | Windows power plans | power-profiles-daemon: Power Saver / Balanced / Performance |
| Screen refresh | Windows display settings | GNOME's display settings over D-Bus, or `xrandr` on other X11 desktops (this laptop offers 48 / 60 / 90 / 120 / 144 Hz on Linux) |
| Windows-key lock | keyboard hook | **Super-key lock**: GNOME's Activities key is off while locked, and comes back when unlocked or when the app quits |
| Start with Windows | Task Scheduler | **Start at login** (`~/.config/autostart`) |
| Settings, history | `%APPDATA%\DragonSlayer` | `~/.config/DragonSlayer` |
| Tray | icon, tooltip, click to open | AppIndicator: the tooltip text is the menu's first line, "Open DragonSlayer" opens the window (AppIndicators have no tooltips or click events) |
| NVIDIA GPU stats | `nvidia-smi` | `nvidia-smi`, but only while the GPU is awake anyway: asking would wake a sleeping (runtime-suspended) GPU and drain the battery |
| GPU temperature | always a reading (the GPU stays powered) | Linux powers the NVIDIA GPU off completely while nothing uses it, and the EC then reports 0: shown as **Off · Sleeping** (the chart's GPU line pauses). **System → Graphics → Keep awake** keeps it powered so the temperature always shows, as on Windows (about 11 W more at idle, measured) |
| CPU power | Windows' own power management holds full load to about 70–72 °C | **Tools → Power → CPU power: 25 / 35 / 45 W**, the CPU's sustained (RAPL long-term) limit, set through the helper. Under full load on this laptop: 45 W ≈ 90 °C at 3.5 GHz, 35 W ≈ 83 °C at 3.15 GHz, 25 W ≈ 76 °C at 2.65 GHz (measured). The scenarios set it too: Silent 25 W, Balanced 35 W, Performance and Extreme the CPU's full 45 W |
| GPU power | Windows' own power management | NVIDIA's driver allows no power limit (`nvidia-smi -pl`: "not supported in current scope") and no target temperature on this laptop GPU, so the one control is a **GPU clock cap: Tools → Power → GPU clock: 450 / 600 / 900 MHz / Full**. Measured during ML training on the RTX 3050 Laptop: full 34 W, 900 MHz 32 W, 600 MHz 29 W, 450 MHz 26.5 W. Applying it needs root at that moment, so the helper keeps a tiny root-only keeper process for just this; the app applies the cap whenever the GPU is awake (never waking it for that) |

The window uses X11 (XWayland on a Wayland desktop), because Wayland doesn't
let an app hide to the tray, start hidden, or bring its window back.

### Secure Boot

Secure Boot stays on. With it, the Linux kernel is locked down and refuses
the usual routes to the EC (`ec_sys` write support, `/dev/port`), but it
loads kernel modules signed with a key you enrolled, the way Windows loads
the signed PawnIO driver. So DragonSlayer ships a tiny module,
`dragonslayer_ec` (`kernel/dragonslayer_ec.c`, ~200 lines). It makes a
root-only `/dev/dragonslayer_ec` that reads the EC through the kernel's own
`ec_read`, and writes **only** the registers the app changes, only with
values the app would write (fan floor included), and only on verified EC
firmware. Everything else is refused, even to root.

The installer builds it with DKMS (rebuilt for every new kernel) and signs
it with this machine's key. Once per machine that key must be enrolled:
the installer asks you for a one-time password, then after a reboot the
blue **MOK Manager** screen asks for it again (*Enroll MOK* → *Continue* →
*Yes* → password → *Reboot*). That step is Secure Boot's own: only a person
at the keyboard can add a key.

Until the key is enrolled (or without the module), the app falls back to
`ec_sys`, which a locked-down kernel only lets it **read**. It then says so
at the bottom of the window: temperatures, fan RPM, battery health, the
history log and the System tab work, settings can't be changed, and Smart
mode doesn't learn.

### Install on Linux

From the release tarball: `sudo ./install.sh`. It copies the app to
`/opt/dragonslayer` (owned by root), adds **DragonSlayer** to the app menu
and installs the polkit rule for its helper. `sudo /opt/dragonslayer/uninstall.sh`
removes it and gives the fan back to the laptop's own curve.

From source (Ubuntu / Debian):

```bash
sudo apt install cargo build-essential pkg-config libgtk-3-dev dkms linux-headers-$(uname -r)
cargo build --release
sudo release/linux/install.sh
```

Without installing: `target/release/dragonslayer --mock` (demo), or
`target/release/dragonslayer` (asks for your password once to start its
helper), or `sudo target/release/dragonslayer-cli status`.
`research/build-release-linux.sh` builds the release tarball. Runtime needs:
GTK 3 and libayatana-appindicator3 (both on Ubuntu by default), polkit, and
for the tray on plain GNOME the AppIndicator extension.

## How it works

```
DragonSlayer ── PawnIO (signed driver, LpcACPIEC module) ── ports 0x62/0x66 ── embedded controller
```

The laptop's fan, keyboard light and charging are run by a small chip on
the motherboard, the **embedded controller (EC)**, with its own firmware.
Its settings are single bytes. DragonSlayer reads and writes those bytes
through PawnIO using the standard ACPI EC protocol, and shares the
`Global\Access_EC` lock with other tools. The register map was worked out
from Dragon Center's own files and by watching what it changes:
[docs/how-dragon-center-works.md](docs/how-dragon-center-works.md).

### Safety

- **Firmware gate**: no writes unless the EC firmware is a verified one.
- **Allowlist**: only 5 settings and the 14 fan-speed bytes can be written,
  never the curve's temperature steps, and only with known-valid values.
  Every write is read back.
- **Fan floor**: no curve, including Smart mode's, can go below MSI's own
  speeds at the two hottest steps (70 % at 82 °C, 85 % at 88 °C), so a
  frozen app can never leave the fan slow on a hot laptop.
- **Smart mode limits**: at least 90 % fan from 88 °C, 100 % if the CPU
  stays at 92 °C. When the app quits, it hands the fan back to MSI's curve.

### How it opens without a prompt

PawnIO only lets administrators in, so the app needs admin rights, but the
exe never asks for them. A click starts a normal copy that either wakes the
copy already running, or runs a Task Scheduler task with highest
privileges and exits. That task only exists for a copy under
`C:\Program Files`, which ordinary programs can't overwrite, so it can't be
used to sneak around UAC. For the same reason the app finds PawnIO and every
helper program by fixed system paths, never through `PATH` or environment
variables.

## Tested on a real GF63 Thin 10UC

| What | Result |
|---|---|
| Temperatures, fan %, fan RPM | match MSI's own driver; RPM 1,790 at 30 % … 6,860 with Cooler Boost |
| Fan modes, custom curve, Cooler Boost, battery limit, keyboard light | changed and read back through PawnIO |
| Smart mode | running daily since 2026-11-17; tuned from its history log |
| Start with Windows, no-prompt launch, one copy at a time | verified |
| Windows-key lock | verified with an automatic test (`examples/winkey_check.rs`) |
| Webcam switch | the bit changes, but this unit's camera doesn't appear in Windows either way |
| Screen refresh switching | reads the screen's rates (48 / 144 Hz); switching itself not yet confirmed |
| Stress test (`research/stress-smart.ps1`) | Smart went to full speed within 4 s of load starting; sustained full load held the CPU at 70–72 °C; two weaknesses found and fixed ([details](docs/how-dragon-center-works.md#stress-test-smart-mode-2026-11-17)) |

`cargo test` runs 64 tests, including Smart mode against a simulated laptop
built from the real measurements.

**On Linux** (same laptop, Ubuntu 26.04, kernel 7.0, GNOME on Wayland,
**Secure Boot on**): firmware, temperatures, fan RPM, fan curves and every
setting match the Windows readings; 100 status reads + 100 full dumps with
0 errors. Through the signed `dragonslayer_ec` module
(`research/linux-write-test.sh`): keyboard light, battery limit, a custom
curve in both tables, Cooler Boost (6,857 RPM, as on Windows) and webcam
power were changed and read back, then restored; the module refused a
temperature register, an invalid fan mode, a curve point below the fan
floor and shift mode. Installed with `install.sh`, the app starts its
helper through pkexec with no password prompt, Smart mode steers the fan,
and quitting from the tray hands the fan back to the factory curve. Window,
tabs, tray, one copy at a time, close to tray and start hidden work.
`cargo test` on Linux runs 84 tests (the shared ones plus the Linux
modules and the helper).

## Project layout

```
src/bin/dragonslayer.rs   the app (window, tray, worker)
src/main.rs               dragonslayer-cli
src/smart.rs              Smart fan mode: the learning part (pure logic, simulated-laptop tests)
src/controller.rs         safety layer: firmware gate, allowlist, read-back
src/ec/                   register map, PawnIO backend (ACPI EC protocol); Linux: ec_sys backend, root helper
src/settings.rs           saved settings
src/automation.rs         heat protection, on-battery profile
src/history.rs            history log
src/display.rs            screen refresh rates
src/power.rs, sysinfo.rs  power plans, CPU / GPU / battery readings
src/autostart.rs, elevation.rs   Task Scheduler tasks, admin rights without a prompt
src/linux/                the Linux versions of the OS modules above (same API)
src/bin/dragonslayer-ec-helper.rs   Linux: the root helper (pkexec)
docs/                     reverse-engineering notes, screenshots
release/                  installer and uninstaller that ship in the download zip (release/linux/: the Linux ones)
research/                 install, release build, measurement, stress-test, screenshot and GIF scripts, raw data
vendor/pawnio/            PawnIO's signed LpcACPIEC module (LGPL-2.1)
kernel/                   Linux: DragonSlayer's EC kernel module (DKMS, signed with your machine key)
.github/workflows/        CI: build + tests on Windows and Linux; a pushed v* tag builds both downloads into a draft release
```

## Credits

- [PawnIO](https://github.com/namazso/PawnIO) by namazso: the signed
  driver and the `LpcACPIEC` module (LGPL-2.1, included in `vendor/pawnio`).
- [msi-ec](https://github.com/BeardOverflow/msi-ec): the Linux driver whose
  register map for this family was the starting point.
- Built with [egui](https://github.com/emilk/egui) and
  [tray-icon](https://github.com/tauri-apps/tray-icon).

## License

MIT; see [LICENSE](LICENSE). The bundled PawnIO module keeps its own
LGPL-2.1 license.
