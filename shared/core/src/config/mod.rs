// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The virtual machine configuration format (`config.json` in a `.hostel`
//! package), version 1. Specification: `shared/docs/config-format.md`.
//!
//! Every object keeps fields it does not know in `extra` and writes them back,
//! so an older Hostel never drops what a newer one wrote.

mod io;
pub mod library;
mod validate;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::{Map, Value};

pub(crate) use io::write_atomically;
pub use io::{CONFIG_FILE, LoadError, from_json, load, migrate, save, to_json};
pub use validate::{ConfigError, MIN_MEMORY_MIB, validate};

/// The `format` field of every machine configuration.
pub const FORMAT: &str = "hostel-vm";
/// The newest format version this Hostel reads and writes.
pub const FORMAT_VERSION: u32 = 1;
/// The extension of a VM package (a folder; on macOS a document package).
pub const PACKAGE_EXTENSION: &str = "hostel";

type Extra = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Architecture {
    #[serde(rename = "x86_64")]
    X86_64,
    #[serde(rename = "aarch64")]
    Aarch64,
}

impl Architecture {
    /// The architecture this program was built for.
    pub fn host() -> Architecture {
        if cfg!(target_arch = "aarch64") {
            Architecture::Aarch64
        } else {
            Architecture::X86_64
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Architecture::X86_64 => "x86_64",
            Architecture::Aarch64 => "aarch64",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OsInfo {
    /// The osinfo-db identifier, e.g. `http://fedoraproject.org/fedora/45`.
    pub id: String,
    pub name: String,
    pub family: OsFamily,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OsFamily {
    Linux,
    Windows,
    Macos,
    Bsd,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cpu {
    pub cores: u32,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Memory {
    pub mib: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FirmwareType {
    Uefi,
    Bios,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Firmware {
    #[serde(rename = "type")]
    pub kind: FirmwareType,
    #[serde(default)]
    pub secure_boot: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tpm {
    pub enabled: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DiskFormat {
    Qcow2,
    Raw,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    pub id: String,
    /// Relative to the package.
    pub file: String,
    pub format: DiskFormat,
    pub size_bytes: u64,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Media {
    pub id: String,
    /// An installation image; may be absolute.
    pub file: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// An entry of `boot_order`: `disk:<id>` or `media:<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BootEntry {
    Disk(String),
    Media(String),
}

impl fmt::Display for BootEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BootEntry::Disk(id) => write!(f, "disk:{id}"),
            BootEntry::Media(id) => write!(f, "media:{id}"),
        }
    }
}

impl FromStr for BootEntry {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text.split_once(':') {
            Some(("disk", id)) if !id.is_empty() => Ok(BootEntry::Disk(id.to_string())),
            Some(("media", id)) if !id.is_empty() => Ok(BootEntry::Media(id.to_string())),
            _ => Err(format!("invalid boot entry {text:?}")),
        }
    }
}

impl Serialize for BootEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for BootEntry {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkMode {
    /// The guest reaches the network through the host (user-mode networking).
    Nat,
    /// The guest is a machine of its own on the host's network.
    Bridged,
    None,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Network {
    pub mode: NetworkMode,
    pub mac: String,
    /// The host bridge for `bridged`, e.g. `virbr0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bridge: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// `"auto"` (follows the window) or a fixed size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resolution {
    Auto,
    Fixed { width: u32, height: u32 },
}

impl Serialize for Resolution {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Resolution::Auto => serializer.serialize_str("auto"),
            Resolution::Fixed { width, height } => {
                serde_json::json!({ "width": width, "height": height }).serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for Resolution {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Raw {
            Text(String),
            Size { width: u32, height: u32 },
        }
        match Raw::deserialize(deserializer)? {
            Raw::Text(text) if text == "auto" => Ok(Resolution::Auto),
            Raw::Text(text) => Err(serde::de::Error::custom(format!(
                "invalid resolution {text:?}"
            ))),
            Raw::Size { width, height } => Ok(Resolution::Fixed { width, height }),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Display {
    pub resolution: Resolution,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SharedFolder {
    /// The name the guest mounts.
    pub tag: String,
    pub path: String,
    /// Switched off, the folder is remembered but not shared.
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub read_only: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Integrations {
    pub clipboard: bool,
    pub auto_resize: bool,
    /// The guest may use the microphone.
    #[serde(default)]
    pub microphone: bool,
    /// Hostel offers the guest tools when they are missing.
    #[serde(default = "yes")]
    pub offer_tools: bool,
    #[serde(default)]
    pub shared_folders: Vec<SharedFolder>,
    #[serde(default)]
    pub usb_redirection: bool,
    #[serde(flatten)]
    pub extra: Extra,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LibvirtConnection {
    /// The libvirt that comes with Hostel (qemu:///session).
    Session,
    /// The host's system-wide libvirt (qemu:///system).
    System,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LinuxSettings {
    pub connection: LibvirtConnection,
    /// The QEMU machine type, e.g. `q35` or `virt`.
    pub machine: String,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A virtual machine. See `shared/docs/config-format.md`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MachineConfig {
    pub format: String,
    pub format_version: u32,
    pub id: String,
    pub name: String,
    /// RFC 3339 time stamp.
    pub created: String,
    pub architecture: Architecture,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<OsInfo>,
    pub cpu: Cpu,
    pub memory: Memory,
    pub firmware: Firmware,
    pub tpm: Tpm,
    pub disks: Vec<Disk>,
    /// The snapshot these disks are based on (`crate::snapshots`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snapshot: Option<String>,
    #[serde(default)]
    pub media: Vec<Media>,
    pub boot_order: Vec<BootEntry>,
    pub network: Network,
    pub display: Display,
    pub integrations: Integrations,
    pub linux: LinuxSettings,
    #[serde(default)]
    pub macos: Extra,
    #[serde(flatten)]
    pub extra: Extra,
}

impl MachineConfig {
    /// A new machine with Hostel's defaults: 2 cores, 2 GiB, UEFI, a 64 GiB
    /// qcow2 system disk, NAT. `id` and `mac` come from the caller (random);
    /// `created` is an RFC 3339 time stamp.
    pub fn new(id: &str, name: &str, created: &str, architecture: Architecture, mac: &str) -> Self {
        let machine = match architecture {
            Architecture::X86_64 => "q35",
            Architecture::Aarch64 => "virt",
        };
        MachineConfig {
            format: FORMAT.to_string(),
            format_version: FORMAT_VERSION,
            id: id.to_string(),
            name: name.to_string(),
            created: created.to_string(),
            architecture,
            os: None,
            cpu: Cpu {
                cores: 2,
                extra: Extra::new(),
            },
            memory: Memory {
                mib: 2048,
                extra: Extra::new(),
            },
            firmware: Firmware {
                kind: FirmwareType::Uefi,
                secure_boot: false,
                extra: Extra::new(),
            },
            tpm: Tpm {
                enabled: false,
                extra: Extra::new(),
            },
            disks: vec![Disk {
                id: "system".to_string(),
                file: "disks/system.qcow2".to_string(),
                format: DiskFormat::Qcow2,
                size_bytes: 64 * 1024 * 1024 * 1024,
                extra: Extra::new(),
            }],
            snapshot: None,
            media: Vec::new(),
            boot_order: vec![BootEntry::Disk("system".to_string())],
            network: Network {
                mode: NetworkMode::Nat,
                mac: mac.to_string(),
                bridge: None,
                extra: Extra::new(),
            },
            display: Display {
                resolution: Resolution::Auto,
                extra: Extra::new(),
            },
            integrations: Integrations {
                clipboard: true,
                auto_resize: true,
                microphone: false,
                offer_tools: true,
                shared_folders: Vec::new(),
                usb_redirection: false,
                extra: Extra::new(),
            },
            linux: LinuxSettings {
                connection: LibvirtConnection::Session,
                machine: machine.to_string(),
                extra: Extra::new(),
            },
            macos: Extra::new(),
            extra: Extra::new(),
        }
    }

    /// Adds an installation medium, started while the disk has no system yet:
    /// the firmware skips an empty disk. After the installation the machine
    /// starts from its disk without any change.
    pub fn add_installer(&mut self, file: &str) {
        let id = "installer".to_string();
        self.media.retain(|m| m.id != id);
        self.media.push(Media {
            id: id.clone(),
            file: file.to_string(),
            extra: Extra::new(),
        });
        self.boot_order
            .retain(|entry| *entry != BootEntry::Media(id.clone()));
        self.boot_order.push(BootEntry::Media(id));
    }
}

/// A locally administered MAC address in QEMU's range (52:54:00) from three
/// random bytes.
pub fn mac_from_bytes(bytes: [u8; 3]) -> String {
    format!(
        "52:54:00:{:02x}:{:02x}:{:02x}",
        bytes[0], bytes[1], bytes[2]
    )
}

/// The folder name of a new VM package: the machine name without
/// characters that are not allowed in file names, plus `.hostel`. `taken`
/// tells whether a name is already used; then " 2", " 3", … is added.
pub fn package_name(name: &str, taken: impl Fn(&str) -> bool) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c.is_control() {
                '-'
            } else {
                c
            }
        })
        .collect();
    let base = cleaned.trim().trim_start_matches('.').trim();
    let base = if base.is_empty() {
        "Virtual Machine"
    } else {
        base
    };
    let mut candidate = format!("{base}.{PACKAGE_EXTENSION}");
    let mut n = 2;
    while taken(&candidate) {
        candidate = format!("{base} {n}.{PACKAGE_EXTENSION}");
        n += 1;
    }
    candidate
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_entries_round_trip() {
        for text in ["disk:system", "media:installer"] {
            assert_eq!(text.parse::<BootEntry>().unwrap().to_string(), text);
        }
        assert!("cdrom:x".parse::<BootEntry>().is_err());
        assert!("disk:".parse::<BootEntry>().is_err());
    }

    #[test]
    fn new_machine_boots_the_disk_then_the_installer() {
        let mut config = MachineConfig::new(
            "id",
            "Test",
            "2026-12-17T20:00:00Z",
            Architecture::X86_64,
            "52:54:00:00:00:01",
        );
        config.add_installer("/isos/fedora.iso");
        assert_eq!(
            config.boot_order,
            vec![
                BootEntry::Disk("system".into()),
                BootEntry::Media("installer".into())
            ]
        );
        // Adding it again does not duplicate it
        config.add_installer("/isos/other.iso");
        assert_eq!(config.media.len(), 1);
        assert_eq!(config.boot_order.len(), 2);
        assert_eq!(config.linux.machine, "q35");
    }

    #[test]
    fn macs_are_in_the_qemu_range() {
        assert_eq!(mac_from_bytes([0x3a, 0x9f, 0x12]), "52:54:00:3a:9f:12");
    }

    #[test]
    fn package_names() {
        let none = |_: &str| false;
        assert_eq!(package_name("Fedora 45", none), "Fedora 45.hostel");
        assert_eq!(package_name("a/b\\c", none), "a-b-c.hostel");
        assert_eq!(package_name("  ", none), "Virtual Machine.hostel");
        assert_eq!(package_name("..hidden", none), "hidden.hostel");
        let taken = |n: &str| n == "Fedora.hostel" || n == "Fedora 2.hostel";
        assert_eq!(package_name("Fedora", taken), "Fedora 3.hostel");
    }
}
