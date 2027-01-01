// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The folder of this computer that a guest can use (virtiofs).
//!
//! The configuration format allows several, Hostel offers one.

use std::path::Path;

use crate::config::{MachineConfig, OsFamily, SharedFolder};
use crate::libvirt_xml::escape;

/// The name of the folder for the guest: Linux mounts it, the Windows service
/// uses it as the name of the drive.
pub const TAG: &str = "hostel";

/// The folder to share, if it is switched on.
pub fn active(config: &MachineConfig) -> Option<&SharedFolder> {
    config
        .integrations
        .shared_folders
        .first()
        .filter(|folder| folder.enabled && !folder.path.is_empty())
}

/// Enter this once in a terminal of a Linux guest. The folder is mounted when
/// somebody opens it, so nothing waits for it while it is switched off, and
/// released when unused: after switching it off and on it works again.
pub const LINUX_COMMAND: &str = "echo 'hostel /mnt/hostel virtiofs nofail,x-systemd.automount,x-systemd.idle-timeout=10,x-gvfs-show,x-gvfs-name=Hostel 0 0' | sudo tee -a /etc/fstab && sudo mkdir -p /mnt/hostel && sudo systemctl daemon-reload && sudo systemctl start mnt-hostel.automount";

/// What to do in the guest to see the folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setup {
    Command(&'static str),
    /// Windows: the guest tools bring the driver.
    Tools,
    Unknown,
}

pub fn setup(config: &MachineConfig) -> Setup {
    match config.os.as_ref().map(|os| &os.family) {
        Some(OsFamily::Linux) => Setup::Command(LINUX_COMMAND),
        Some(OsFamily::Windows) => Setup::Tools,
        _ => Setup::Unknown,
    }
}

/// The device for libvirt. `helper` is the program `hostel-share`, which
/// confines virtiofsd; it replaces the user mapping, which libvirt cannot
/// determine inside a Flatpak.
pub fn device_xml(folder: &SharedFolder, helper: &Path) -> String {
    let read_only = if folder.read_only {
        "\n  <readonly/>"
    } else {
        ""
    };
    format!(
        "<filesystem type='mount' accessmode='passthrough'>
  <driver type='virtiofs'/>
  <binary path='{}'/>
  <source dir='{}'/>
  <target dir='{TAG}'/>{read_only}
  <idmap><uid start='0' target='0' count='1'/><gid start='0' target='0' count='1'/></idmap>
</filesystem>",
        escape(&helper.to_string_lossy()),
        escape(&folder.path),
    )
}

/// The shared folder's device in the description of a running machine.
pub fn find_device(domain_xml: &str) -> Option<&str> {
    let end = "</filesystem>";
    domain_xml
        .match_indices("<filesystem ")
        .filter_map(|(start, _)| {
            let rest = &domain_xml[start..];
            Some(&rest[..rest.find(end)? + end.len()])
        })
        .find(|device| {
            device.contains(&format!("<target dir='{TAG}'"))
                || device.contains(&format!("<target dir=\"{TAG}\""))
        })
}

/// The description of a saved machine with another folder behind its shared
/// folder; unchanged if it has none. Everything else has to stay, libvirt
/// refuses to load the memory otherwise.
pub fn with_folder(domain_xml: &str, path: &str) -> String {
    let parts = find_device(domain_xml).and_then(|device| {
        let (before, rest) = device.split_once("<source dir=")?;
        let (_, after) = rest.split_once("/>")?;
        Some((device, before, after))
    });
    let Some((device, before, after)) = parts else {
        return domain_xml.to_string();
    };
    let changed = format!("{before}<source dir='{}'/>{after}", escape(path));
    domain_xml.replace(device, &changed)
}

/// Whether the shared folder of this machine is read-only; `None` without one.
pub fn is_read_only(domain_xml: &str) -> Option<bool> {
    find_device(domain_xml).map(|device| device.contains("<readonly/>"))
}

/// Whether a folder can be added to this running machine: its memory has to be
/// shared with virtiofsd from the start.
pub fn can_attach(domain_xml: &str) -> bool {
    domain_xml.contains("<access mode='shared'")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Architecture, OsInfo};

    fn folder(read_only: bool) -> SharedFolder {
        SharedFolder {
            tag: TAG.into(),
            path: "/home/me/A & B's".into(),
            enabled: true,
            read_only,
            extra: Default::default(),
        }
    }

    #[test]
    fn only_an_enabled_folder_is_shared() {
        let mut config = MachineConfig::new("m", "VM", "now", Architecture::X86_64, "");
        assert_eq!(active(&config), None);
        config.integrations.shared_folders = vec![folder(false)];
        assert!(active(&config).is_some());
        config.integrations.shared_folders[0].enabled = false;
        assert_eq!(active(&config), None);
    }

    #[test]
    fn the_device_names_the_helper() {
        let xml = device_xml(&folder(false), Path::new("/app/libexec/hostel-share"));
        assert!(xml.contains("<binary path='/app/libexec/hostel-share'/>"));
        assert!(xml.contains("<source dir='/home/me/A &amp; B&apos;s'/>"));
        assert!(!xml.contains("readonly"));
        assert!(device_xml(&folder(true), Path::new("/x")).contains("<readonly/>"));
    }

    #[test]
    fn finds_its_device_among_others() {
        let other = "<filesystem type='mount'><target dir='other'/></filesystem>";
        let own = device_xml(&folder(false), Path::new("/x"));
        let domain = format!("<domain><devices>{other}{own}</devices></domain>");
        assert_eq!(find_device(&domain), Some(own.as_str()));
        assert_eq!(find_device(&format!("<domain>{other}</domain>")), None);
    }

    #[test]
    fn a_saved_machine_gets_todays_folder() {
        let own = device_xml(&folder(true), Path::new("/x"));
        let domain = format!("<domain><source dir='/other'/>{own}</domain>");
        let changed = with_folder(&domain, "/new's");
        assert!(changed.contains("<source dir='/new&apos;s'/>"));
        assert!(changed.contains("<source dir='/other'/>"));
        // Back again: nothing else changed.
        assert_eq!(with_folder(&changed, &folder(true).path), domain);
        assert_eq!(with_folder("<domain/>", "/new"), "<domain/>");

        assert_eq!(is_read_only(&changed), Some(true));
        let writable = device_xml(&folder(false), Path::new("/x"));
        assert_eq!(is_read_only(&writable), Some(false));
        assert_eq!(is_read_only("<domain/>"), None);
    }

    #[test]
    fn every_guest_gets_its_instructions() {
        let mut config = MachineConfig::new("m", "VM", "now", Architecture::X86_64, "");
        assert_eq!(setup(&config), Setup::Unknown);
        for (family, expected) in [
            (OsFamily::Linux, Setup::Command(LINUX_COMMAND)),
            (OsFamily::Windows, Setup::Tools),
        ] {
            config.os = Some(OsInfo {
                id: String::new(),
                name: String::new(),
                family,
                extra: Default::default(),
            });
            assert_eq!(setup(&config), expected);
        }
        assert!(LINUX_COMMAND.contains(&format!("'{TAG} /mnt/hostel virtiofs nofail")));
    }
}
