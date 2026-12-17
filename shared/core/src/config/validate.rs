// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Checks a configuration for values that cannot work. Errors are codes;
//! the frontends turn them into translated text.

use std::collections::HashSet;

use super::{BootEntry, FirmwareType, MachineConfig, NetworkMode};

/// Less memory than this cannot boot a current operating system.
pub const MIN_MEMORY_MIB: u64 = 256;
/// Disks smaller than this are a typing mistake, not a choice.
pub const MIN_DISK_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigError {
    EmptyName,
    NoCores,
    TooLittleMemory { mib: u64 },
    NoDisks,
    DiskTooSmall { disk: String },
    DiskOutsidePackage { disk: String },
    DuplicateId { id: String },
    UnknownBootEntry { entry: String },
    EmptyBootOrder,
    SecureBootNeedsUefi,
    BridgeMissing,
    InvalidMac { mac: String },
}

fn valid_mac(mac: &str) -> bool {
    let parts: Vec<&str> = mac.split(':').collect();
    parts.len() == 6
        && parts
            .iter()
            .all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// All problems of `config`; empty if it is fine.
pub fn validate(config: &MachineConfig) -> Vec<ConfigError> {
    let mut errors = Vec::new();
    if config.name.trim().is_empty() {
        errors.push(ConfigError::EmptyName);
    }
    if config.cpu.cores == 0 {
        errors.push(ConfigError::NoCores);
    }
    if config.memory.mib < MIN_MEMORY_MIB {
        errors.push(ConfigError::TooLittleMemory {
            mib: config.memory.mib,
        });
    }
    if config.disks.is_empty() {
        errors.push(ConfigError::NoDisks);
    }

    let mut ids = HashSet::new();
    for id in config
        .disks
        .iter()
        .map(|d| &d.id)
        .chain(config.media.iter().map(|m| &m.id))
    {
        if !ids.insert(id.as_str()) {
            errors.push(ConfigError::DuplicateId { id: id.clone() });
        }
    }
    for disk in &config.disks {
        if disk.size_bytes < MIN_DISK_BYTES {
            errors.push(ConfigError::DiskTooSmall {
                disk: disk.id.clone(),
            });
        }
        // Disks belong to the package, so copying the package copies them.
        if disk.file.starts_with('/') || disk.file.split('/').any(|part| part == "..") {
            errors.push(ConfigError::DiskOutsidePackage {
                disk: disk.id.clone(),
            });
        }
    }

    if config.boot_order.is_empty() {
        errors.push(ConfigError::EmptyBootOrder);
    }
    for entry in &config.boot_order {
        let known = match entry {
            BootEntry::Disk(id) => config.disks.iter().any(|d| &d.id == id),
            BootEntry::Media(id) => config.media.iter().any(|m| &m.id == id),
        };
        if !known {
            errors.push(ConfigError::UnknownBootEntry {
                entry: entry.to_string(),
            });
        }
    }

    if config.firmware.secure_boot && config.firmware.kind != FirmwareType::Uefi {
        errors.push(ConfigError::SecureBootNeedsUefi);
    }
    if config.network.mode == NetworkMode::Bridged
        && config
            .network
            .bridge
            .as_deref()
            .is_none_or(|b| b.trim().is_empty())
    {
        errors.push(ConfigError::BridgeMissing);
    }
    if !valid_mac(&config.network.mac) {
        errors.push(ConfigError::InvalidMac {
            mac: config.network.mac.clone(),
        });
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Architecture, MachineConfig};

    fn machine() -> MachineConfig {
        MachineConfig::new(
            "id",
            "Test",
            "2026-12-17T20:00:00Z",
            Architecture::X86_64,
            "52:54:00:aa:bb:cc",
        )
    }

    #[test]
    fn defaults_are_valid() {
        assert_eq!(validate(&machine()), vec![]);
    }

    #[test]
    fn finds_every_problem() {
        let mut config = machine();
        config.name = " ".into();
        config.cpu.cores = 0;
        config.memory.mib = 128;
        config.disks[0].size_bytes = 1024;
        config.disks[0].file = "../elsewhere.qcow2".into();
        config.firmware.kind = crate::config::FirmwareType::Bios;
        config.firmware.secure_boot = true;
        config.network.mode = crate::config::NetworkMode::Bridged;
        config.network.mac = "nope".into();
        config.boot_order.push(BootEntry::Media("installer".into()));
        let errors = validate(&config);
        for expected in [
            ConfigError::EmptyName,
            ConfigError::NoCores,
            ConfigError::TooLittleMemory { mib: 128 },
            ConfigError::DiskTooSmall {
                disk: "system".into(),
            },
            ConfigError::DiskOutsidePackage {
                disk: "system".into(),
            },
            ConfigError::SecureBootNeedsUefi,
            ConfigError::BridgeMissing,
            ConfigError::InvalidMac { mac: "nope".into() },
            ConfigError::UnknownBootEntry {
                entry: "media:installer".into(),
            },
        ] {
            assert!(
                errors.contains(&expected),
                "missing {expected:?} in {errors:?}"
            );
        }
    }

    #[test]
    fn duplicate_ids_across_disks_and_media() {
        let mut config = machine();
        config.add_installer("/a.iso");
        config.media[0].id = "system".into();
        config.boot_order = vec![BootEntry::Disk("system".into())];
        assert!(validate(&config).contains(&ConfigError::DuplicateId {
            id: "system".into()
        }));
    }
}
