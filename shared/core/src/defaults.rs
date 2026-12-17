// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Sensible settings for a new virtual machine: from what osinfo-db
//! recommends for the operating system, within what the host can give.

use crate::config::{Architecture, FirmwareType, MachineConfig, OsFamily, OsInfo};
use crate::osinfo::{Database, OsEntry};

const MIB: u64 = 1024 * 1024;
const GIB: u64 = 1024 * MIB;

/// What the host offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Host {
    pub cpus: u32,
    pub memory_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defaults {
    pub cores: u32,
    pub memory_mib: u64,
    pub disk_bytes: u64,
    pub firmware: FirmwareType,
    pub secure_boot: bool,
    pub tpm: bool,
}

/// Never more than half of the host: the host has to keep working.
fn half(value: u64) -> u64 {
    (value / 2).max(1)
}

/// Defaults for `os` (or a generic machine when the system is unknown).
pub fn defaults(db: &Database, os: Option<&OsEntry>, arch: Architecture, host: Host) -> Defaults {
    let resources = os.map(|os| db.resources(os, arch)).unwrap_or_default();

    let max_cores = half(host.cpus as u64).max(1) as u32;
    let cores = resources
        .cpus
        .unwrap_or(2)
        .clamp(2, max_cores.max(2))
        .min(host.cpus.max(1));

    let wanted_ram = resources.ram_bytes.unwrap_or(2 * GIB).max(2 * GIB);
    let memory_bytes = wanted_ram.min(half(host.memory_bytes)).max(512 * MIB);
    // Whole 256 MiB steps read better in the settings
    let memory_mib = (memory_bytes / MIB / 256).max(2) * 256;

    let storage = resources.storage_bytes.unwrap_or(64 * GIB).max(32 * GIB);
    let disk_bytes = storage.div_ceil(GIB) * GIB;

    let firmware = match os {
        Some(os) => {
            let for_arch: Vec<_> = os
                .firmware
                .iter()
                .filter(|f| f.arch.as_deref().is_none_or(|a| a == arch.as_str()))
                .collect();
            let efi = for_arch.iter().any(|f| f.kind == "efi" && f.supported);
            let bios = for_arch.iter().any(|f| f.kind == "bios" && f.supported);
            if bios && !efi {
                FirmwareType::Bios
            } else {
                FirmwareType::Uefi
            }
        }
        None => FirmwareType::Uefi,
    };
    // Arm machines have no BIOS.
    let firmware = if arch == Architecture::Aarch64 {
        FirmwareType::Uefi
    } else {
        firmware
    };

    // Windows 11 and later refuse to install without Secure Boot and TPM 2.0.
    let windows_11 = os.is_some_and(|os| {
        os.family == OsFamily::Windows
            && os
                .version
                .as_deref()
                .and_then(|v| v.split('.').next())
                .and_then(|major| major.parse::<u32>().ok())
                .is_some_and(|major| major >= 11)
    });

    Defaults {
        cores,
        memory_mib,
        disk_bytes,
        firmware,
        secure_boot: windows_11 && firmware == FirmwareType::Uefi,
        tpm: windows_11,
    }
}

impl MachineConfig {
    /// Takes over the operating system and its defaults.
    pub fn apply_defaults(&mut self, os: Option<&OsEntry>, defaults: &Defaults) {
        self.os = os.map(|os| OsInfo {
            id: os.id.clone(),
            name: os.name.clone(),
            family: os.family,
            extra: Default::default(),
        });
        self.cpu.cores = defaults.cores;
        self.memory.mib = defaults.memory_mib;
        if let Some(disk) = self.disks.first_mut() {
            disk.size_bytes = defaults.disk_bytes;
        }
        self.firmware.kind = defaults.firmware;
        self.firmware.secure_boot = defaults.secure_boot;
        self.tpm.enabled = defaults.tpm;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osinfo::{FirmwareSupport, ResourceValues, Resources};

    fn os(family: OsFamily, version: &str, ram_gib: u64, storage_gib: u64, cpus: u32) -> OsEntry {
        OsEntry {
            id: "http://example.org/os".into(),
            name: "Example".into(),
            family,
            version: Some(version.into()),
            release_date: None,
            derives_from: None,
            media: vec![],
            resources: vec![Resources {
                arch: None,
                minimum: ResourceValues::default(),
                recommended: ResourceValues {
                    cpus: Some(cpus),
                    ram_bytes: Some(ram_gib * GIB),
                    storage_bytes: Some(storage_gib * GIB),
                },
            }],
            firmware: vec![],
        }
    }

    const MINIX: Host = Host {
        cpus: 16,
        memory_bytes: 14 * GIB,
    };

    #[test]
    fn follows_the_recommendation() {
        let db = Database::default();
        let linux = os(OsFamily::Linux, "45", 4, 20, 4);
        let d = defaults(&db, Some(&linux), Architecture::X86_64, MINIX);
        assert_eq!(d.cores, 4);
        assert_eq!(d.memory_mib, 4096);
        // Small recommendations get room to grow
        assert_eq!(d.disk_bytes, 32 * GIB);
        assert_eq!(d.firmware, FirmwareType::Uefi);
        assert!(!d.secure_boot && !d.tpm);
    }

    #[test]
    fn stays_within_half_of_the_host() {
        let db = Database::default();
        let big = os(OsFamily::Linux, "1", 64, 500, 32);
        let small_host = Host {
            cpus: 4,
            memory_bytes: 8 * GIB,
        };
        let d = defaults(&db, Some(&big), Architecture::X86_64, small_host);
        assert_eq!(d.cores, 2);
        assert_eq!(d.memory_mib, 4096);
        assert_eq!(d.disk_bytes, 500 * GIB);
    }

    #[test]
    fn windows_11_gets_secure_boot_and_tpm() {
        let db = Database::default();
        let mut win = os(OsFamily::Windows, "11.0", 4, 64, 2);
        win.firmware = vec![
            FirmwareSupport {
                arch: Some("x86_64".into()),
                kind: "efi".into(),
                supported: true,
            },
            FirmwareSupport {
                arch: Some("x86_64".into()),
                kind: "bios".into(),
                supported: false,
            },
        ];
        let d = defaults(&db, Some(&win), Architecture::X86_64, MINIX);
        assert_eq!(d.firmware, FirmwareType::Uefi);
        assert!(d.secure_boot && d.tpm);
        assert_eq!(d.disk_bytes, 64 * GIB);
        let win10 = os(OsFamily::Windows, "10.0", 2, 32, 1);
        assert!(!defaults(&db, Some(&win10), Architecture::X86_64, MINIX).tpm);
    }

    #[test]
    fn bios_only_systems_get_bios_except_on_arm() {
        let db = Database::default();
        let mut old = os(OsFamily::Linux, "1", 1, 8, 1);
        old.firmware = vec![FirmwareSupport {
            arch: None,
            kind: "bios".into(),
            supported: true,
        }];
        assert_eq!(
            defaults(&db, Some(&old), Architecture::X86_64, MINIX).firmware,
            FirmwareType::Bios
        );
        assert_eq!(
            defaults(&db, Some(&old), Architecture::Aarch64, MINIX).firmware,
            FirmwareType::Uefi
        );
    }

    #[test]
    fn unknown_systems_get_generic_defaults() {
        let d = defaults(&Database::default(), None, Architecture::X86_64, MINIX);
        assert_eq!((d.cores, d.memory_mib, d.disk_bytes), (2, 2048, 64 * GIB));
    }

    #[test]
    fn applying_defaults_updates_the_machine() {
        let db = Database::default();
        let linux = os(OsFamily::Linux, "45", 4, 20, 4);
        let d = defaults(&db, Some(&linux), Architecture::X86_64, MINIX);
        let mut config = MachineConfig::new(
            "id",
            "Test",
            "now",
            Architecture::X86_64,
            "52:54:00:00:00:01",
        );
        config.apply_defaults(Some(&linux), &d);
        assert_eq!(config.memory.mib, 4096);
        assert_eq!(config.os.as_ref().unwrap().family, OsFamily::Linux);
    }
}
