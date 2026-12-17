// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! UEFI firmware: which QEMU firmware descriptor (`share/qemu/firmware/*.json`)
//! libvirt will pick for a machine.
//!
//! Hostel asks libvirt for firmware by features (`<os firmware='efi'>` with
//! `secure-boot` and `enrolled-keys`); libvirt fails at start when no
//! descriptor fits. This module applies the same rules, so tests and the
//! Flatpak build find a missing firmware before a user does.

use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::config::{Architecture, FirmwareType, MachineConfig};

#[derive(Debug, Clone, Deserialize)]
struct Target {
    architecture: String,
    #[serde(default)]
    machines: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct Mapping {
    device: String,
}

/// A QEMU firmware descriptor (docs/interop/firmware.json in QEMU).
#[derive(Debug, Clone, Deserialize)]
pub struct Descriptor {
    #[serde(skip)]
    pub path: PathBuf,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "interface-types", default)]
    interface_types: Vec<String>,
    mapping: Mapping,
    #[serde(default)]
    targets: Vec<Target>,
    #[serde(default)]
    pub features: Vec<String>,
}

impl Descriptor {
    pub fn parse(text: &str, path: &Path) -> Result<Descriptor, String> {
        let mut descriptor: Descriptor = serde_json::from_str(text).map_err(|e| e.to_string())?;
        descriptor.path = path.to_path_buf();
        Ok(descriptor)
    }

    fn has(&self, feature: &str) -> bool {
        self.features.iter().any(|f| f == feature)
    }
}

/// What a machine asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub architecture: Architecture,
    /// The machine type as libvirt expands it, e.g. `pc-q35-11.0`.
    pub machine: &'static str,
    pub secure_boot: bool,
    /// Secure Boot with keys (Microsoft's) already enrolled, so it is on.
    pub enrolled_keys: bool,
    /// Whether the machine has System Management Mode (Hostel enables it
    /// with Secure Boot).
    pub smm: bool,
}

impl Request {
    /// What `config` asks for; `None` for BIOS machines.
    pub fn for_config(config: &MachineConfig) -> Option<Request> {
        if config.firmware.kind != FirmwareType::Uefi {
            return None;
        }
        let secure = config.firmware.secure_boot;
        Some(Request {
            architecture: config.architecture,
            machine: match config.architecture {
                Architecture::X86_64 => "pc-q35-11.0",
                Architecture::Aarch64 => "virt-11.0",
            },
            secure_boot: secure,
            enrolled_keys: secure,
            smm: secure,
        })
    }
}

/// Shell-style `*` patterns as QEMU descriptors use them.
fn glob(pattern: &str, text: &str) -> bool {
    match pattern.split_once('*') {
        None => pattern == text,
        Some((prefix, rest)) => {
            text.starts_with(prefix)
                && (0..=text.len() - prefix.len()).any(|i| glob(rest, &text[prefix.len() + i..]))
        }
    }
}

/// Whether `descriptor` fits `request` (libvirt's rules: UEFI, flash,
/// architecture and machine type, every requested feature present, every
/// refused feature absent, SMM when the firmware needs it).
pub fn matches(descriptor: &Descriptor, request: &Request) -> bool {
    descriptor.interface_types.iter().any(|t| t == "uefi")
        && descriptor.mapping.device == "flash"
        && descriptor.targets.iter().any(|target| {
            target.architecture == request.architecture.as_str()
                && target.machines.iter().any(|m| glob(m, request.machine))
        })
        && descriptor.has("secure-boot") == request.secure_boot
        && descriptor.has("enrolled-keys") == request.enrolled_keys
        && (!descriptor.has("requires-smm") || request.smm)
}

/// Reads all descriptors of a folder, in the order libvirt considers them
/// (by file name). Unreadable files are skipped.
pub fn load(dir: &Path) -> Vec<Descriptor> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
        .collect();
    paths.sort();
    paths
        .iter()
        .filter_map(|path| {
            let text = fs::read_to_string(path).ok()?;
            Descriptor::parse(&text, path).ok()
        })
        .collect()
}

/// The descriptor libvirt will use, if any.
pub fn select<'a>(descriptors: &'a [Descriptor], request: &Request) -> Option<&'a Descriptor> {
    descriptors.iter().find(|d| matches(d, request))
}

/// Every firmware Hostel can ask for on `architecture`: UEFI, and on x86_64
/// also UEFI with Secure Boot (Windows 11).
pub fn required_requests(architecture: Architecture) -> Vec<Request> {
    let base = Request {
        architecture,
        machine: match architecture {
            Architecture::X86_64 => "pc-q35-11.0",
            Architecture::Aarch64 => "virt-11.0",
        },
        secure_boot: false,
        enrolled_keys: false,
        smm: false,
    };
    let mut requests = vec![base];
    if architecture == Architecture::X86_64 {
        requests.push(Request {
            secure_boot: true,
            enrolled_keys: true,
            smm: true,
            ..base
        });
    }
    requests
}

/// The requests of `required_requests` that no descriptor in `dir` serves.
pub fn missing(dir: &Path, architecture: Architecture) -> Vec<Request> {
    let descriptors = load(dir);
    required_requests(architecture)
        .into_iter()
        .filter(|request| select(&descriptors, request).is_none())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn descriptor(features: &[&str], machines: &[&str]) -> Descriptor {
        let json = serde_json::json!({
            "description": "test",
            "interface-types": ["uefi"],
            "mapping": { "device": "flash" },
            "targets": [{ "architecture": "x86_64", "machines": machines }],
            "features": features,
        });
        Descriptor::parse(&json.to_string(), Path::new("test.json")).unwrap()
    }

    fn request(secure: bool) -> Request {
        required_requests(Architecture::X86_64)[usize::from(secure)]
    }

    #[test]
    fn glob_patterns() {
        assert!(glob("pc-q35-*", "pc-q35-11.0"));
        assert!(!glob("pc-q35-*", "pc-i440fx-11.0"));
        assert!(glob("virt-*", "virt-11.0"));
        assert!(glob("*", "anything"));
        assert!(glob("exact", "exact"));
    }

    #[test]
    fn plain_uefi_needs_a_firmware_without_secure_boot() {
        let plain = descriptor(&["acpi-s3", "verbose-dynamic"], &["pc-q35-*"]);
        let secure = descriptor(&["requires-smm", "secure-boot"], &["pc-q35-*"]);
        assert!(matches(&plain, &request(false)));
        assert!(!matches(&secure, &request(false)));
    }

    /// The bug found on the Minix: QEMU's own Secure Boot firmware has no
    /// keys enrolled, so a request for enrolled keys found nothing.
    #[test]
    fn secure_boot_needs_enrolled_keys() {
        let qemu_secure = descriptor(&["requires-smm", "secure-boot"], &["pc-q35-*"]);
        let enrolled = descriptor(
            &["enrolled-keys", "requires-smm", "secure-boot"],
            &["pc-q35-*"],
        );
        assert!(!matches(&qemu_secure, &request(true)));
        assert!(matches(&enrolled, &request(true)));
        assert_eq!(
            select(std::slice::from_ref(&qemu_secure), &request(true)).map(|d| d.path.clone()),
            None
        );
        assert!(select(&[qemu_secure, enrolled], &request(true)).is_some());
    }

    #[test]
    fn smm_firmware_needs_smm() {
        let mut secure = request(true);
        secure.smm = false;
        let enrolled = descriptor(
            &["enrolled-keys", "requires-smm", "secure-boot"],
            &["pc-q35-*"],
        );
        assert!(!matches(&enrolled, &secure));
    }

    #[test]
    fn architecture_and_machine_must_fit() {
        let i440fx_only = descriptor(&[], &["pc-i440fx-*"]);
        assert!(!matches(&i440fx_only, &request(false)));
        let arm = Request {
            architecture: Architecture::Aarch64,
            machine: "virt-11.0",
            secure_boot: false,
            enrolled_keys: false,
            smm: false,
        };
        assert!(!matches(&descriptor(&[], &["pc-q35-*"]), &arm));
    }

    #[test]
    fn requests_follow_the_configuration() {
        let mut config =
            MachineConfig::new("id", "W", "now", Architecture::X86_64, "52:54:00:00:00:01");
        assert_eq!(Request::for_config(&config), Some(request(false)));
        config.firmware.secure_boot = true;
        assert_eq!(Request::for_config(&config), Some(request(true)));
        config.firmware.kind = FirmwareType::Bios;
        config.firmware.secure_boot = false;
        assert_eq!(Request::for_config(&config), None);
    }

    #[test]
    fn loads_a_folder_and_reports_missing_firmware() {
        let dir = std::env::temp_dir().join(format!("hostel-firmware-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, features: &[&str]| {
            let json = serde_json::json!({
                "interface-types": ["uefi"],
                "mapping": { "device": "flash" },
                "targets": [{ "architecture": "x86_64", "machines": ["pc-q35-*"] }],
                "features": features,
            });
            fs::write(dir.join(name), json.to_string()).unwrap();
        };
        write("60-plain.json", &[]);
        write("50-secure.json", &["requires-smm", "secure-boot"]);
        fs::write(dir.join("broken.json"), "{").unwrap();
        // Without enrolled keys the Secure Boot request is missing
        assert_eq!(missing(&dir, Architecture::X86_64), vec![request(true)]);
        write(
            "30-enrolled.json",
            &["enrolled-keys", "requires-smm", "secure-boot"],
        );
        assert_eq!(missing(&dir, Architecture::X86_64), vec![]);
        // libvirt order: by file name
        assert!(load(&dir)[0].path.ends_with("30-enrolled.json"));
        fs::remove_dir_all(&dir).unwrap();
    }
}
