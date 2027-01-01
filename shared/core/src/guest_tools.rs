// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The tools inside the guest (SPICE agent) that make the shared clipboard
//! and the resolution work: how a guest gets them and when to offer them.

use std::path::Path;

use crate::config::{Architecture, MachineConfig, OsFamily};
use crate::libvirt_xml::escape;

/// The CD with the tools for Windows, in Hostel's data folder.
pub const WINDOWS_CD: &str = "guest-tools-windows.iso";

/// How the tools get into a guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Install {
    /// Hostel inserts a CD with an installer (Windows).
    Cd,
    /// The distribution has the package `spice-vdagent`; the command that
    /// installs it, if the distribution is known.
    Package(Option<&'static str>),
}

const APT: &str = "sudo apt install spice-vdagent";
const DNF: &str = "sudo dnf install spice-vdagent";
const PACMAN: &str = "sudo pacman -S spice-vdagent";
const ZYPPER: &str = "sudo zypper install spice-vdagent";

/// Parts of osinfo ids and names, with the command of that distribution.
const DISTRIBUTIONS: &[(&[&str], &str)] = &[
    (
        &[
            "ubuntu",
            "debian",
            "linuxmint",
            "linux mint",
            "pop!_os",
            "elementary",
            "zorin",
            "kali",
        ],
        APT,
    ),
    (
        &[
            "fedora",
            "centos",
            "redhat",
            "red hat",
            "rocky",
            "almalinux",
        ],
        DNF,
    ),
    (&["archlinux", "arch linux", "manjaro", "endeavour"], PACMAN),
    (&["suse"], ZYPPER),
];

/// How the guest of `config` gets the tools; `None` if Hostel has none.
pub fn install(config: &MachineConfig) -> Option<Install> {
    let os = config.os.as_ref()?;
    match os.family {
        // The installer has drivers for x86 only.
        OsFamily::Windows if config.architecture == Architecture::X86_64 => Some(Install::Cd),
        OsFamily::Linux => {
            let text = format!("{} {}", os.id, os.name).to_lowercase();
            let command = DISTRIBUTIONS
                .iter()
                .find(|(parts, _)| parts.iter().any(|part| text.contains(part)))
                .map(|(_, command)| *command);
            Some(Install::Package(command))
        }
        _ => None,
    }
}

/// Whether Hostel offers the tools by itself when they are missing.
pub fn wanted(config: &MachineConfig) -> bool {
    let integrations = &config.integrations;
    integrations.offer_tools
        && (integrations.clipboard || integrations.auto_resize)
        && install(config).is_some()
}

/// Whether an installed system is running, judging by the bytes read since
/// the machine was switched on. An installer and a live system read a lot
/// from their image: nobody wants to hear of guest tools then.
pub fn runs_from_disk(disk_bytes: u64, media_bytes: u64) -> bool {
    const MUCH: u64 = 64 * 1024 * 1024;
    disk_bytes >= MUCH && media_bytes < MUCH
}

/// How many checks in a row must find the agent missing.
const CHECKS: u32 = 12;

/// Decides when to offer the tools. Asked every [`Offer::INTERVAL_SECONDS`]
/// while the machine is shown; offers once per run of the machine.
#[derive(Debug, Default)]
pub struct Offer {
    missing: u32,
    done: bool,
}

impl Offer {
    pub const INTERVAL_SECONDS: u32 = 5;

    /// The machine was switched off.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Nothing to offer (any more) in this run.
    pub fn finish(&mut self) {
        self.done = true;
    }

    pub fn is_done(&self) -> bool {
        self.done
    }

    /// One check; `true` exactly when the tools should be offered now.
    /// A minute gives the guest time to start the agent.
    pub fn check(&mut self, runs_from_disk: bool) -> bool {
        if self.done {
            return false;
        }
        self.missing = if runs_from_disk { self.missing + 1 } else { 0 };
        self.done = self.missing >= CHECKS;
        self.done
    }
}

/// The CD drive that appears in the running machine. USB, because SATA
/// drives cannot be added while it runs.
pub fn cd_xml(image: &Path) -> String {
    format!(
        "<disk type='file' device='cdrom'>
  <driver name='qemu' type='raw'/>
  <source file='{}'/>
  <target dev='{CD_DEVICE}' bus='usb'/>
  <readonly/>
</disk>",
        escape(&image.to_string_lossy())
    )
}

/// Far behind the disks and images of the configuration.
pub const CD_DEVICE: &str = "sdz";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::OsInfo;

    fn machine(id: &str, name: &str, family: OsFamily) -> MachineConfig {
        let mut config =
            MachineConfig::new("m", "VM", "now", Architecture::X86_64, "52:54:00:00:00:01");
        config.os = Some(OsInfo {
            id: id.into(),
            name: name.into(),
            family,
            extra: Default::default(),
        });
        config
    }

    fn command(id: &str) -> Option<&'static str> {
        match install(&machine(id, "Linux", OsFamily::Linux)) {
            Some(Install::Package(command)) => command,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn every_distribution_gets_its_command() {
        assert_eq!(command("https://linuxmint.com/linuxmint/22"), Some(APT));
        assert_eq!(command("http://debian.org/debian/13"), Some(APT));
        assert_eq!(command("http://fedoraproject.org/fedora/45"), Some(DNF));
        assert_eq!(
            command("http://archlinux.org/archlinux/rolling"),
            Some(PACMAN)
        );
        assert_eq!(
            command("http://opensuse.org/opensuse/tumbleweed"),
            Some(ZYPPER)
        );
        assert_eq!(command("https://rueegger.me/hostel/os/linux"), None);
    }

    #[test]
    fn windows_gets_a_cd_where_there_are_drivers() {
        let mut windows = machine("http://microsoft.com/win/11", "Windows", OsFamily::Windows);
        assert_eq!(install(&windows), Some(Install::Cd));
        windows.architecture = Architecture::Aarch64;
        assert_eq!(install(&windows), None);
        windows.os = None;
        assert_eq!(install(&windows), None);
    }

    #[test]
    fn offered_only_when_useful_and_allowed() {
        let mut config = machine("http://debian.org/debian/13", "Debian", OsFamily::Linux);
        assert!(wanted(&config));
        config.integrations.clipboard = false;
        assert!(wanted(&config));
        config.integrations.auto_resize = false;
        assert!(!wanted(&config));
        config.integrations.clipboard = true;
        config.integrations.offer_tools = false;
        assert!(!wanted(&config));
    }

    #[test]
    fn installers_and_live_systems_are_left_alone() {
        const MIB: u64 = 1024 * 1024;
        assert!(!runs_from_disk(0, 900 * MIB), "live system");
        assert!(!runs_from_disk(3000 * MIB, 4000 * MIB), "being installed");
        assert!(!runs_from_disk(2 * MIB, 0), "still starting");
        assert!(runs_from_disk(500 * MIB, 2 * MIB), "image still inserted");
    }

    #[test]
    fn offers_once_after_a_minute() {
        let mut offer = Offer::default();
        for _ in 1..CHECKS {
            assert!(!offer.check(true));
        }
        assert!(!offer.check(false), "starts over");
        for _ in 1..CHECKS {
            assert!(!offer.check(true));
        }
        assert!(offer.check(true));
        assert!(!offer.check(true), "only once");
        offer.reset();
        assert!(!offer.is_done());
        offer.finish();
        assert!((0..100).all(|_| !offer.check(true)));
    }

    #[test]
    fn cd_is_read_only_and_escaped() {
        let xml = cd_xml(Path::new("/a & b/tools.iso"));
        assert!(xml.contains("file='/a &amp; b/tools.iso'") && xml.contains("<readonly/>"));
    }
}
