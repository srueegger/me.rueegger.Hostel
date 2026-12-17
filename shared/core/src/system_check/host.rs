// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Facts about the host that decide which fix commands to suggest: the
//! distribution and the Flatpak sandbox.

use std::collections::HashSet;

/// Distribution families that differ in how libvirt is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Distro {
    Fedora,
    /// Fedora Silverblue, Kinoite and other image-based variants (rpm-ostree).
    FedoraAtomic,
    Debian,
    Arch,
    OpenSuse,
    Unknown,
}

impl Distro {
    /// Reads `ID` and `ID_LIKE` from the contents of an `os-release` file.
    pub fn from_os_release(contents: &str) -> Distro {
        let mut ids = Vec::new();
        let mut atomic = false;
        for line in contents.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let value = value.trim().trim_matches(|c| c == '"' || c == '\'');
            match key.trim() {
                "ID" | "ID_LIKE" => {
                    ids.extend(value.split_whitespace().map(str::to_ascii_lowercase))
                }
                "VARIANT_ID" => {
                    atomic = matches!(
                        value.to_ascii_lowercase().as_str(),
                        "silverblue" | "kinoite" | "sericea" | "onyx" | "cosmic-atomic" | "atomic"
                    )
                }
                _ => {}
            }
        }
        // ID comes first in the list, so a derivative is matched by its own
        // ID before the family in ID_LIKE.
        for id in &ids {
            let distro = match id.as_str() {
                "fedora" if atomic => Distro::FedoraAtomic,
                "fedora" | "rhel" | "centos" => Distro::Fedora,
                "debian" | "ubuntu" => Distro::Debian,
                "arch" => Distro::Arch,
                "opensuse" | "suse" | "opensuse-tumbleweed" | "opensuse-leap" => Distro::OpenSuse,
                _ => continue,
            };
            return distro;
        }
        Distro::Unknown
    }
}

/// The parts of `/.flatpak-info` the system check needs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlatpakInfo {
    pub app_id: String,
    pub devices: HashSet<String>,
    pub filesystems: HashSet<String>,
}

impl FlatpakInfo {
    /// Parses the key file `/.flatpak-info` that Flatpak puts into every
    /// sandbox. It contains the permissions in effect, including overrides.
    pub fn parse(contents: &str) -> FlatpakInfo {
        let mut info = FlatpakInfo::default();
        let mut section = "";
        for line in contents.lines() {
            let line = line.trim();
            if line.starts_with('[') && line.ends_with(']') {
                section = &line[1..line.len() - 1];
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let list = || {
                value
                    .split(';')
                    .map(str::trim)
                    .filter(|item| !item.is_empty())
                    .map(String::from)
                    .collect::<HashSet<_>>()
            };
            match (section, key.trim()) {
                ("Application", "name") => info.app_id = value.trim().to_string(),
                ("Context", "devices") => info.devices = list(),
                ("Context", "filesystems") => info.filesystems = list(),
                _ => {}
            }
        }
        info
    }

    /// Whether `/dev/kvm` is passed into the sandbox.
    pub fn has_kvm(&self) -> bool {
        self.devices.contains("kvm") || self.devices.contains("all")
    }

    /// Whether the host's `/run/libvirt` is visible in the sandbox.
    pub fn has_run_libvirt(&self) -> bool {
        self.filesystems.iter().any(|fs| {
            let path = fs.split(':').next().unwrap_or_default();
            matches!(path, "/run/libvirt" | "host" | "host-os")
                || (path == "/run" || path == "/run/")
        })
    }
}

/// Everything about the host that shapes the fix commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInfo {
    pub distro: Distro,
    /// `None` outside of Flatpak.
    pub flatpak: Option<FlatpakInfo>,
}

impl HostInfo {
    pub fn sandboxed(&self) -> bool {
        self.flatpak.is_some()
    }

    /// The app ID to use in `flatpak override` commands.
    pub fn app_id(&self) -> Option<&str> {
        self.flatpak
            .as_ref()
            .map(|info| info.app_id.as_str())
            .filter(|id| !id.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distro_from_id() {
        assert_eq!(Distro::from_os_release("ID=fedora\n"), Distro::Fedora);
        assert_eq!(Distro::from_os_release("ID=\"arch\"\n"), Distro::Arch);
        assert_eq!(
            Distro::from_os_release(
                "NAME=\"openSUSE Tumbleweed\"\nID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n"
            ),
            Distro::OpenSuse
        );
    }

    #[test]
    fn distro_from_id_like() {
        let pop = "NAME=\"Pop!_OS\"\nID=pop\nID_LIKE=\"ubuntu debian\"\n";
        assert_eq!(Distro::from_os_release(pop), Distro::Debian);
        let bazzite = "ID=bazzite\nID_LIKE=\"fedora\"\n";
        assert_eq!(Distro::from_os_release(bazzite), Distro::Fedora);
    }

    #[test]
    fn distro_fedora_atomic() {
        let silverblue = "ID=fedora\nVARIANT_ID=silverblue\n";
        assert_eq!(Distro::from_os_release(silverblue), Distro::FedoraAtomic);
    }

    #[test]
    fn distro_unknown() {
        assert_eq!(Distro::from_os_release("ID=nixos\n"), Distro::Unknown);
        assert_eq!(Distro::from_os_release(""), Distro::Unknown);
    }

    const FLATPAK_INFO: &str = "\
[Application]
name=me.rueegger.Hostel
runtime=runtime/org.gnome.Platform/aarch64/51

[Instance]
flatpak-version=1.16.1

[Context]
shared=network;ipc;
sockets=x11;wayland;fallback-x11;
devices=dri;kvm;usb;
filesystems=/run/libvirt;xdg-download:ro;
";

    #[test]
    fn flatpak_info_parses_context() {
        let info = FlatpakInfo::parse(FLATPAK_INFO);
        assert_eq!(info.app_id, "me.rueegger.Hostel");
        assert!(info.has_kvm());
        assert!(info.has_run_libvirt());
        assert!(info.filesystems.contains("xdg-download:ro"));
    }

    #[test]
    fn flatpak_info_without_permissions() {
        let info =
            FlatpakInfo::parse("[Application]\nname=me.rueegger.Hostel\n[Context]\ndevices=dri;\n");
        assert!(!info.has_kvm());
        assert!(!info.has_run_libvirt());
    }

    #[test]
    fn flatpak_info_device_all_includes_kvm() {
        let info = FlatpakInfo::parse("[Context]\ndevices=all;\nfilesystems=host;\n");
        assert!(info.has_kvm());
        assert!(info.has_run_libvirt());
    }
}
