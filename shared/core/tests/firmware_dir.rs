// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The firmware Hostel asks for against a real descriptor folder. Runs when
//! HOSTEL_FIRMWARE_DIR is set (scripts/ci-test.sh sets it to the
//! distribution's /usr/share/qemu/firmware); the Flatpak build checks its own
//! firmware with `hostel --verify-firmware`.

use std::path::PathBuf;

use hostel_core::config::Architecture;
use hostel_core::firmware;

#[test]
fn every_requested_firmware_exists() {
    let Some(dir) = std::env::var_os("HOSTEL_FIRMWARE_DIR").map(PathBuf::from) else {
        eprintln!("HOSTEL_FIRMWARE_DIR not set, skipped");
        return;
    };
    let missing = firmware::missing(&dir, Architecture::host());
    assert!(
        missing.is_empty(),
        "missing in {}: {missing:?}",
        dir.display()
    );
}
