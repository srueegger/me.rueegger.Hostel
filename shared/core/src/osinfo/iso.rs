// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The identity of an installation image: the text fields of the ISO 9660
//! primary volume descriptor, which osinfo-db matches against.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const SECTOR: u64 = 2048;
/// The volume descriptors start at sector 16.
const FIRST_DESCRIPTOR: u64 = 16;
/// Images can carry a few descriptors (boot record, supplementary) before the
/// primary one; real images never need more than a handful.
const MAX_DESCRIPTORS: u64 = 32;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IsoIdentity {
    pub system_id: String,
    pub volume_id: String,
    pub publisher_id: String,
    pub application_id: String,
    /// Names in the root folder, upper case, without the `;1` version.
    pub root_entries: Vec<String>,
}

/// Root folders are one or two sectors; more is not read.
const MAX_ROOT_SIZE: u32 = 64 * 1024;

/// Folders and files that only Linux installation and live images have.
const LINUX_MARKERS: [&str; 9] = [
    "ARCH",
    "CASPER",
    "DISTS",
    "ISOLINUX",
    "LIVE",
    "LIVEOS",
    "REPODATA",
    "SYSLINUX",
    ".TREEINFO",
];

impl IsoIdentity {
    /// Whether the image is some Linux. Most images leave the system id
    /// empty, so the folders in the root count too.
    pub fn looks_like_linux(&self) -> bool {
        self.system_id.eq_ignore_ascii_case("LINUX")
            || self
                .root_entries
                .iter()
                .any(|name| LINUX_MARKERS.contains(&name.as_str()))
    }
}

/// The names in a folder (directory records of ISO 9660).
fn parse_directory(bytes: &[u8]) -> Vec<String> {
    let mut names = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        let length = bytes[at] as usize;
        if length == 0 {
            // Records do not cross sectors: the rest of this one is empty.
            at = (at / SECTOR as usize + 1) * SECTOR as usize;
            continue;
        }
        let Some(record) = bytes.get(at..at + length) else {
            break;
        };
        let name = record
            .get(32)
            .and_then(|&size| record.get(33..33 + size as usize));
        // 0x00 and 0x01 are the folder itself and its parent
        if let Some(name) = name.filter(|name| !matches!(name, [] | [0] | [1])) {
            let name = String::from_utf8_lossy(name).to_uppercase();
            let name = name.split(';').next().unwrap_or_default();
            names.push(name.trim_end_matches('.').to_string());
        }
        at += length;
    }
    names
}

/// The names in the root folder; empty when it cannot be read.
fn read_root(file: &mut File, primary: &[u8]) -> Vec<String> {
    let number = |at: usize| {
        primary
            .get(at..at + 4)
            .and_then(|b| b.try_into().ok())
            .map(u32::from_le_bytes)
    };
    // The root's directory record is at offset 156: sector at +2, size at +10
    let (Some(sector), Some(size)) = (number(158), number(166)) else {
        return Vec::new();
    };
    if size > MAX_ROOT_SIZE {
        return Vec::new();
    }
    let mut bytes = vec![0u8; size as usize];
    let read = file
        .seek(SeekFrom::Start(u64::from(sector) * SECTOR))
        .and_then(|_| file.read_exact(&mut bytes));
    match read {
        Ok(()) => parse_directory(&bytes),
        Err(_) => Vec::new(),
    }
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .trim_end_matches([' ', '\0'])
        .trim()
        .to_string()
}

/// Reads the identity from a primary volume descriptor (one 2048-byte
/// sector). `None` if the sector is not one.
pub fn parse_primary_descriptor(sector: &[u8]) -> Option<IsoIdentity> {
    if sector.len() < 1395 || sector[0] != 1 || &sector[1..6] != b"CD001" {
        return None;
    }
    Some(IsoIdentity {
        system_id: text(&sector[8..40]),
        volume_id: text(&sector[40..72]),
        publisher_id: text(&sector[318..446]),
        application_id: text(&sector[574..702]),
        root_entries: Vec::new(),
    })
}

/// Reads the identity of the image at `path`. `None` if it is not an ISO 9660
/// image (or cannot be read).
pub fn read_identity(path: &Path) -> Option<IsoIdentity> {
    let mut file = File::open(path).ok()?;
    let mut sector = vec![0u8; SECTOR as usize];
    for index in FIRST_DESCRIPTOR..FIRST_DESCRIPTOR + MAX_DESCRIPTORS {
        file.seek(SeekFrom::Start(index * SECTOR)).ok()?;
        file.read_exact(&mut sector).ok()?;
        if &sector[1..6] != b"CD001" {
            return None;
        }
        match sector[0] {
            1 => {
                let mut identity = parse_primary_descriptor(&sector)?;
                identity.root_entries = read_root(&mut file, &sector);
                return Some(identity);
            }
            // Volume descriptor set terminator
            255 => return None,
            _ => continue,
        }
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A primary volume descriptor with the given fields.
    pub fn descriptor(system: &str, volume: &str, publisher: &str, application: &str) -> Vec<u8> {
        let mut sector = vec![b' '; SECTOR as usize];
        sector[0] = 1;
        sector[1..6].copy_from_slice(b"CD001");
        sector[6] = 1;
        let mut put = |offset: usize, value: &str| {
            sector[offset..offset + value.len()].copy_from_slice(value.as_bytes());
        };
        put(8, system);
        put(40, volume);
        put(318, publisher);
        put(574, application);
        sector
    }

    /// A minimal ISO file: empty system area, a boot record, the primary
    /// descriptor and the terminator.
    pub fn write_iso(path: &Path, primary: &[u8]) {
        let mut image = vec![0u8; (FIRST_DESCRIPTOR * SECTOR) as usize];
        let mut boot = vec![0u8; SECTOR as usize];
        boot[0] = 0;
        boot[1..6].copy_from_slice(b"CD001");
        image.extend_from_slice(&boot);
        image.extend_from_slice(primary);
        let mut terminator = vec![0u8; SECTOR as usize];
        terminator[0] = 255;
        terminator[1..6].copy_from_slice(b"CD001");
        image.extend_from_slice(&terminator);
        std::fs::write(path, image).unwrap();
    }

    #[test]
    fn parses_descriptor_fields() {
        let sector = descriptor(
            "LINUX",
            "Fedora-WS-Live-45",
            "FEDORA PROJECT",
            "FEDORA-WORKSTATION-LIVE-45",
        );
        let id = parse_primary_descriptor(&sector).unwrap();
        assert_eq!(id.system_id, "LINUX");
        assert_eq!(id.volume_id, "Fedora-WS-Live-45");
        assert_eq!(id.publisher_id, "FEDORA PROJECT");
        assert_eq!(id.application_id, "FEDORA-WORKSTATION-LIVE-45");
    }

    fn directory(names: &[&[u8]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for name in names {
            let mut record = vec![0u8; 33 + name.len()];
            record[32] = name.len() as u8;
            record[33..].copy_from_slice(name);
            record[0] = record.len() as u8;
            bytes.extend(record);
        }
        bytes.resize(SECTOR as usize, 0);
        bytes
    }

    #[test]
    fn recognises_linux_by_its_folders() {
        // The root of the Ubuntu 26.04 image, which has no system id
        let path = std::env::temp_dir().join(format!("hostel-root-{}.iso", std::process::id()));
        for (names, linux) in [
            (&[&b"\0"[..], b"\x01", b"CASPER", b"MD5SUM.TXT;1"][..], true),
            (&[&b"\0"[..], b"\x01", b"README.TXT;1"][..], false),
        ] {
            let mut primary = descriptor("", "Some Distro", "", "");
            // Sector 19 follows the three descriptors of write_iso
            primary[158..162].copy_from_slice(&19u32.to_le_bytes());
            primary[166..170].copy_from_slice(&2048u32.to_le_bytes());
            write_iso(&path, &primary);
            let mut image = std::fs::read(&path).unwrap();
            image.extend(directory(names));
            std::fs::write(&path, image).unwrap();
            let id = read_identity(&path).unwrap();
            assert_eq!(id.root_entries.len(), names.len() - 2);
            assert_eq!(id.looks_like_linux(), linux, "{:?}", id.root_entries);
        }
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn broken_directories_do_not_matter() {
        assert!(parse_directory(&[40, 0, 0]).is_empty());
        assert!(parse_directory(&[3, 0, 0]).is_empty());
        assert!(parse_directory(&[]).is_empty());
    }

    #[test]
    fn rejects_other_sectors() {
        assert_eq!(parse_primary_descriptor(&[0u8; 2048]), None);
        assert_eq!(parse_primary_descriptor(b"short"), None);
    }

    #[test]
    fn reads_an_image_file() {
        let path = std::env::temp_dir().join(format!("hostel-iso-{}.iso", std::process::id()));
        write_iso(&path, &descriptor("LINUX", "TEST_VOLUME", "", ""));
        let id = read_identity(&path).unwrap();
        assert_eq!(id.volume_id, "TEST_VOLUME");
        std::fs::write(&path, b"not an image").unwrap();
        assert_eq!(read_identity(&path), None);
        std::fs::remove_file(&path).unwrap();
    }
}
