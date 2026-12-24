//! Linux: the real `dragonslayer-ec-helper` binary, started directly in
//! `--mock` mode (no root, no pkexec), driven through the same client and
//! Controller the app uses.

#![cfg(target_os = "linux")]

use std::process::Command;

use dragonslayer::controller::Controller;
use dragonslayer::ec::backend::{EcBackend, EcError};
use dragonslayer::ec::helper::HelperEc;
use dragonslayer::ec::map::{self, FanCurve, FanMode, GF63_THIN_10UC};

fn helper() -> HelperEc {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_dragonslayer-ec-helper"));
    cmd.arg("--mock");
    HelperEc::spawn(cmd).expect("helper starts")
}

#[test]
fn reads_and_writes_through_the_helper() {
    let ec = helper();
    assert!(ec.can_write());
    assert_eq!(ec.read_only_reason(), None);
    let mut ctl = Controller::new(ec).unwrap();
    assert_eq!(ctl.firmware(), "16R5EMS1.104");
    assert!(ctl.can_write());

    ctl.set_fan_profile(FanMode::Advanced, Some(FanCurve::COOL)).unwrap();
    ctl.set_cooler_boost(true).unwrap();
    let st = ctl.status().unwrap();
    assert_eq!(st.cpu_temp_c, 52);
    assert_eq!(st.fan_rpm, 2400);
    assert_eq!(st.fan_mode, Ok(FanMode::Advanced));
    assert_eq!(st.cpu_curve, FanCurve::COOL.speeds());
    assert_eq!(st.gpu_curve, FanCurve::COOL.speeds());
    assert!(st.cooler_boost);

    // back to MSI's curve, like the app does when it quits
    ctl.set_fan_profile(FanMode::Auto, None).unwrap();
    assert_eq!(ctl.status().unwrap().cpu_curve, GF63_THIN_10UC.factory.speeds());
    assert_eq!(ctl.dump().unwrap().len(), 256);
}

#[test]
fn the_helper_refuses_what_the_app_may_not_do() {
    let mut ec = helper();
    // a program talking to the helper directly gets the same refusals
    assert!(matches!(ec.write(map::CPU_TEMP, 1), Err(EcError::NotWritable(0x68))));
    assert!(matches!(ec.write(map::FAN_MODE, 0xFF), Err(EcError::InvalidValue { addr: 0xF4, value: 0xFF })));
    assert!(matches!(ec.write(map::CPU_CURVE_SPEEDS + 6, 30), Err(EcError::InvalidValue { .. })), "fan floor");
    assert!(ec.read_range(250, 10).is_err());
    assert_eq!(ec.read(map::CPU_TEMP).unwrap(), 52, "still answering after refusals");
}

#[test]
fn a_helper_that_fails_reports_why() {
    // not root and no --mock: it can't open the EC and says so
    if dragonslayer::ec::ecsys::is_root() {
        return;
    }
    let cmd = Command::new(env!("CARGO_BIN_EXE_dragonslayer-ec-helper"));
    let err = HelperEc::spawn(cmd).err().expect("fails without root");
    assert!(err.to_string().contains("root"), "{err}");
}
