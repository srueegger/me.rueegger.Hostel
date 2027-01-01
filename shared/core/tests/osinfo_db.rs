// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Detection against the real osinfo-db. Runs when HOSTEL_OSINFO_DB points to
//! an unpacked osinfo-db release (the Flatpak ships one); skipped otherwise.

use std::path::PathBuf;
use std::time::Instant;

use hostel_core::config::{Architecture, FirmwareType, OsFamily};
use hostel_core::defaults::{Host, defaults};
use hostel_core::osinfo::Database;
use hostel_core::osinfo::iso::IsoIdentity;

fn database() -> Option<Database> {
    let root = PathBuf::from(std::env::var_os("HOSTEL_OSINFO_DB")?);
    let start = Instant::now();
    let db = Database::load(&root).with_supplement();
    eprintln!(
        "osinfo-db: {} entries in {:?}",
        db.entries.len(),
        start.elapsed()
    );
    Some(db)
}

fn identity(system: &str, volume: &str, publisher: &str, application: &str) -> IsoIdentity {
    IsoIdentity {
        system_id: system.into(),
        volume_id: volume.into(),
        publisher_id: publisher.into(),
        application_id: application.into(),
        ..Default::default()
    }
}

#[test]
fn detects_well_known_images() {
    let Some(db) = database() else {
        eprintln!("HOSTEL_OSINFO_DB not set, skipped");
        return;
    };
    assert!(db.entries.len() > 500);

    let start = Instant::now();
    let fedora = db
        .detect(
            &identity(
                "LINUX",
                "Fedora-WS-Live-44-1-7",
                "FEDORA PROJECT",
                "FEDORA-WORKSTATION-LIVE-44",
            ),
            Architecture::X86_64,
        )
        .expect("Fedora 44");
    eprintln!("detection took {:?}", start.elapsed());
    assert_eq!(fedora.os.id, "http://fedoraproject.org/fedora/44");
    assert_eq!(fedora.architecture, Architecture::X86_64);

    let windows = db
        .detect(
            &identity("", "CCCOMA_X64FRE_DE-DE_DV9", "MICROSOFT CORPORATION", ""),
            Architecture::X86_64,
        )
        .expect("Windows 11");
    assert_eq!(windows.os.family, OsFamily::Windows);
    assert!(
        windows.os.id.contains("win-11") || windows.os.id.contains("win/11"),
        "{}",
        windows.os.id
    );
}

const HOST: Host = Host {
    cpus: 16,
    memory_bytes: 16 * 1024 * 1024 * 1024,
};

/// Common distributions as guests: recognised, and Linux gets UEFI without
/// Secure Boot (Arch's image is not signed), Windows 11 gets Secure Boot and
/// TPM.
#[test]
fn common_systems_get_working_defaults() {
    let Some(db) = database() else {
        eprintln!("HOSTEL_OSINFO_DB not set, skipped");
        return;
    };
    let cases = [
        (
            identity("LINUX", "Ubuntu 24.04.1 LTS amd64", "", ""),
            "http://ubuntu.com/ubuntu/24.04",
        ),
        (
            identity("LINUX", "Debian 13.2.0 amd64 n", "", ""),
            "http://debian.org/debian/13",
        ),
        (
            identity("LINUX", "Debian 12.8.0 amd64 n", "", ""),
            "http://debian.org/debian/12",
        ),
        (
            identity(
                "LINUX",
                "ARCH_202612",
                "ARCH LINUX <HTTPS://ARCHLINUX.ORG>",
                "ARCH LINUX LIVE/RESCUE DVD",
            ),
            "http://archlinux.org/archlinux/rolling",
        ),
        (
            identity("LINUX", "Linux Mint 22.1 Cinnamon 64-bit", "", ""),
            "https://linuxmint.com/linuxmint/22",
        ),
        (
            identity("LINUX", "Linux Mint 27 Cinnamon 64-bit", "", ""),
            "https://linuxmint.com/linuxmint/unknown",
        ),
        (
            identity("LINUX", "Ubuntu 26.04.1 LTS amd64", "", ""),
            "http://ubuntu.com/ubuntu/26.04",
        ),
        (
            identity(
                "LINUX",
                "Fedora-WS-Live-44-1-7",
                "FEDORA PROJECT",
                "FEDORA-WORKSTATION-LIVE-44",
            ),
            "http://fedoraproject.org/fedora/44",
        ),
        // Unknown to osinfo-db (e.g. newer than the database): generic Linux
        (
            identity("LINUX", "SomeDistro 2027 Live", "", ""),
            "https://rueegger.me/hostel/os/linux",
        ),
    ];
    for (iso, expected) in cases {
        let found = db
            .recognise(&iso, Architecture::X86_64)
            .unwrap_or_else(|| panic!("not recognised: {}", iso.volume_id));
        assert_eq!(found.os.id, expected, "{}", iso.volume_id);
        assert_eq!(found.os.family, OsFamily::Linux);
        let d = defaults(&db, Some(found.os), found.architecture, HOST);
        assert_eq!(d.firmware, FirmwareType::Uefi, "{}", iso.volume_id);
        assert!(!d.secure_boot && !d.tpm, "{}", iso.volume_id);
        assert!(d.memory_mib >= 2048 && d.cores >= 2, "{}", iso.volume_id);
    }

    let windows = db
        .recognise(
            &identity("", "CCCOMA_X64FRE_DE-DE_DV9", "MICROSOFT CORPORATION", ""),
            Architecture::X86_64,
        )
        .unwrap();
    let d = defaults(&db, Some(windows.os), windows.architecture, HOST);
    assert!(d.secure_boot && d.tpm);
    assert!(d.disk_bytes >= 64 * 1024 * 1024 * 1024);
}
