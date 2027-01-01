// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2027 Samuel Rüegger

//! USB devices of this computer that a virtual machine can use: which ones
//! are offered, what they are, and how the user gets access to them.
//! Everything is read from sysfs, which is also visible in a Flatpak.

use std::fs;
use std::path::{Path, PathBuf};

/// How many devices a machine can use at the same time.
pub const MAX_DEVICES: usize = 4;

const HUB: &str = "09";

/// Linux lets only root use most USB devices. This rule gives access to the
/// user who sits at the computer; not to hubs and not to plain keyboards and
/// mice, where it could be used to read along.
pub const RULE: &str = r#"SUBSYSTEM=="usb", ENV{DEVTYPE}=="usb_device", ATTR{bDeviceClass}!="09", ENV{ID_USB_INTERFACES}!=":030101:|:030102:|:030101:030102:|:030102:030101:", TAG+="uaccess""#;

/// The command that sets up [`RULE`], once per computer.
pub fn setup_command() -> String {
    format!(
        "echo '{RULE}' | sudo tee /etc/udev/rules.d/70-hostel-usb.rules && sudo udevadm control --reload && sudo udevadm trigger --subsystem-match=usb --action=change"
    )
}

/// What a device is, for its icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Storage,
    Printer,
    Camera,
    Audio,
    Input,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub bus: u8,
    pub number: u8,
    /// Manufacturer and product as the device states them; can be empty.
    pub name: String,
    /// Vendor and product id, e.g. `1d6b:0002`.
    pub id: String,
    pub kind: Kind,
    /// Part of the computer, such as a webcam.
    pub built_in: bool,
    /// Its folder in sysfs.
    pub folder: PathBuf,
}

/// The bus and the number in `/dev/bus/usb/008/002`.
pub fn parse_device_file(path: &str) -> Option<(u8, u8)> {
    let (bus, number) = path.strip_prefix("/dev/bus/usb/")?.split_once('/')?;
    Some((bus.parse().ok()?, number.parse().ok()?))
}

fn read(folder: &Path, file: &str) -> String {
    fs::read_to_string(folder.join(file))
        .map(|text| text.trim().to_string())
        .unwrap_or_default()
}

fn folders(path: &Path) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(path)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.path().canonicalize().ok())
        .collect();
    found.sort();
    found
}

/// Class, subclass and protocol of every interface, e.g. `080650`.
fn interfaces(folder: &Path) -> Vec<String> {
    folders(folder)
        .iter()
        .filter(|path| path.join("bInterfaceClass").is_file())
        .map(|path| {
            [
                "bInterfaceClass",
                "bInterfaceSubClass",
                "bInterfaceProtocol",
            ]
            .map(|file| read(path, file))
            .concat()
        })
        .collect()
}

fn kind(interfaces: &[String]) -> Kind {
    let has = |class: &str| interfaces.iter().any(|i| i.starts_with(class));
    match () {
        () if has("08") => Kind::Storage,
        () if has("07") => Kind::Printer,
        () if has("0e") || has("06") => Kind::Camera,
        () if has("01") => Kind::Audio,
        () if has("03") => Kind::Input,
        () => Kind::Other,
    }
}

/// The devices a machine can get. Hubs, and keyboards and mice, which the
/// user needs for the computer itself, are left out. `sys` is `/sys`.
pub fn devices(sys: &Path) -> Vec<Device> {
    let mut devices: Vec<Device> = folders(&sys.join("bus/usb/devices"))
        .into_iter()
        .filter_map(|folder| {
            let bus = read(&folder, "busnum").parse().ok()?;
            let number = read(&folder, "devnum").parse().ok()?;
            let interfaces = interfaces(&folder);
            let plain_input =
                !interfaces.is_empty() && interfaces.iter().all(|i| i == "030101" || i == "030102");
            if read(&folder, "bDeviceClass") == HUB || plain_input {
                return None;
            }
            let (maker, product) = (read(&folder, "manufacturer"), read(&folder, "product"));
            let name = if product.starts_with(&maker) {
                product
            } else {
                format!("{maker} {product}").trim().to_string()
            };
            Some(Device {
                bus,
                number,
                name,
                id: format!(
                    "{}:{}",
                    read(&folder, "idVendor"),
                    read(&folder, "idProduct")
                ),
                kind: kind(&interfaces),
                built_in: read(&folder, "removable") == "fixed",
                folder,
            })
        })
        .collect();
    devices.sort_by_key(|d| (d.built_in, d.name.to_lowercase(), d.bus, d.number));
    devices
}

/// The disks and partitions of a device.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Blocks {
    /// E.g. `sda`, `sda1`.
    pub names: Vec<String>,
    /// Something is built on them: an opened encryption, a RAID, LVM.
    pub held: bool,
}

pub fn blocks(sys: &Path, device: &Device) -> Blocks {
    let mut blocks = Blocks::default();
    for path in folders(&sys.join("class/block")) {
        if path.starts_with(&device.folder)
            && let Some(name) = path.file_name()
        {
            blocks.names.push(name.to_string_lossy().into_owned());
            blocks.held |= !folders(&path.join("holders")).is_empty();
        }
    }
    blocks
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;

    struct Sys(PathBuf);

    impl Drop for Sys {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl Sys {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("hostel-usb-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            for folder in ["bus/usb/devices", "class/block", "devices"] {
                fs::create_dir_all(path.join(folder)).unwrap();
            }
            Sys(path)
        }

        fn add(&self, name: &str, number: u8, class: &str, interfaces: &[&str]) -> PathBuf {
            let folder = self.0.join("devices").join(name);
            fs::create_dir_all(&folder).unwrap();
            for (file, text) in [
                ("busnum", "8".to_string()),
                ("devnum", number.to_string()),
                ("bDeviceClass", class.into()),
                ("idVendor", "6557".into()),
                ("idProduct", "203d".into()),
                ("manufacturer", "Emtec".into()),
                ("product", name.into()),
                ("removable", "removable".into()),
            ] {
                fs::write(folder.join(file), text + "\n").unwrap();
            }
            for (index, interface) in interfaces.iter().enumerate() {
                let path = folder.join(format!("{name}:1.{index}"));
                fs::create_dir_all(&path).unwrap();
                fs::write(path.join("bInterfaceClass"), &interface[..2]).unwrap();
                fs::write(path.join("bInterfaceSubClass"), &interface[2..4]).unwrap();
                fs::write(path.join("bInterfaceProtocol"), &interface[4..]).unwrap();
            }
            symlink(&folder, self.0.join("bus/usb/devices").join(name)).unwrap();
            folder
        }
    }

    #[test]
    fn hubs_keyboards_and_mice_are_not_offered() {
        let sys = Sys::new("list");
        sys.add("hub", 1, "09", &["090000"]);
        sys.add("keyboard", 2, "00", &["030101"]);
        sys.add("receiver", 3, "00", &["030101", "030102"]);
        // A security key also types, but is more than a keyboard
        sys.add("key", 4, "00", &["030101", "030000", "0b0000"]);
        sys.add("stick", 5, "00", &["080650"]);
        let webcam = sys.add("cam", 6, "ef", &["0e0100", "010100"]);
        fs::write(webcam.join("removable"), "fixed\n").unwrap();

        let found: Vec<_> = devices(&sys.0)
            .into_iter()
            .map(|d| (d.name, d.kind, d.built_in, d.number))
            .collect();
        assert_eq!(
            found,
            [
                ("Emtec key".to_string(), Kind::Input, false, 4),
                ("Emtec stick".to_string(), Kind::Storage, false, 5),
                ("Emtec cam".to_string(), Kind::Camera, true, 6),
            ]
        );
    }

    #[test]
    fn finds_the_disks_of_a_device() {
        let sys = Sys::new("blocks");
        let stick = sys.add("stick", 5, "00", &["080650"]);
        sys.add("other", 6, "00", &["080650"]);
        for path in ["sda", "sda/sda1"] {
            let folder = stick.join("stick:1.0/block").join(path);
            fs::create_dir_all(folder.join("holders")).unwrap();
            let name = folder.file_name().unwrap().to_owned();
            symlink(&folder, sys.0.join("class/block").join(name)).unwrap();
        }
        let devices = devices(&sys.0);
        assert_eq!(blocks(&sys.0, &devices[0]), Blocks::default());
        let found = blocks(&sys.0, &devices[1]);
        assert_eq!(found.names, ["sda", "sda1"]);
        assert!(!found.held);

        let crypt = sys.0.join("devices/dm-0");
        fs::create_dir_all(&crypt).unwrap();
        symlink(&crypt, stick.join("stick:1.0/block/sda/sda1/holders/dm-0")).unwrap();
        assert!(blocks(&sys.0, &devices[1]).held);
    }

    #[test]
    fn device_files() {
        assert_eq!(parse_device_file("/dev/bus/usb/008/012"), Some((8, 12)));
        assert_eq!(parse_device_file("/dev/sda"), None);
    }

    #[test]
    fn the_command_writes_the_rule() {
        // The shell must not touch anything in the rule
        assert!(!RULE.contains('\''));
        assert!(setup_command().contains(&format!("echo '{RULE}' | sudo tee")));
    }
}
