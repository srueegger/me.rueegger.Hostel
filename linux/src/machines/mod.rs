// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Virtual machines: the library, `.hostel` packages and their state.
//!
//! Everything here blocks (file system, libvirt, qemu-img): call it through
//! `gio::spawn_blocking`.

pub mod guest_test;
pub mod runtime;
pub mod snapshots;
pub mod transfer;

use std::path::{Path, PathBuf};
use std::process::Command;

use gtk::gio::prelude::*;
use gtk::glib;
use hostel_core::config::{
    self, Architecture, LoadError, MachineConfig, library::Library, library::MACHINES_DIR,
};
use hostel_core::defaults::Host;
use hostel_core::osinfo::Database;

/// Hostel's data folder (Flatpak: ~/.var/app/me.rueegger.Hostel/data/hostel).
pub fn data_dir() -> PathBuf {
    glib::user_data_dir().join("hostel")
}

/// Where new packages go unless the user picks another folder (D14).
pub fn default_machines_dir() -> PathBuf {
    data_dir().join(MACHINES_DIR)
}

/// The osinfo-db folder: shipped with the Flatpak, from the distribution in
/// development builds, or from HOSTEL_OSINFO_DB.
pub fn osinfo_dir() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("HOSTEL_OSINFO_DB").map(PathBuf::from),
        Some(PathBuf::from("/app/share/osinfo")),
        Some(PathBuf::from("/usr/share/osinfo")),
    ];
    candidates
        .into_iter()
        .flatten()
        .find(|dir| dir.join("os").is_dir())
}

/// All known operating systems: osinfo-db and Hostel's own entries.
pub fn load_osinfo() -> Database {
    osinfo_dir()
        .map(|dir| Database::load(&dir))
        .unwrap_or_default()
        .with_supplement()
}

/// The QEMU firmware descriptors libvirt reads.
pub fn firmware_dir() -> PathBuf {
    std::env::var_os("HOSTEL_FIRMWARE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let app = PathBuf::from("/app/share/qemu/firmware");
            if app.is_dir() {
                app
            } else {
                PathBuf::from("/usr/share/qemu/firmware")
            }
        })
}

/// `hostel --verify-firmware`: 0 when every firmware Hostel asks for on this
/// architecture is installed, 1 otherwise (the Flatpak build runs it).
pub fn verify_firmware() -> u8 {
    let dir = firmware_dir();
    let missing = hostel_core::firmware::missing(&dir, Architecture::host());
    if missing.is_empty() {
        println!("All UEFI firmware found in {}", dir.display());
        0
    } else {
        for request in missing {
            eprintln!("Missing UEFI firmware in {}: {request:?}", dir.display());
        }
        1
    }
}

/// What this computer offers new machines.
pub fn host() -> Host {
    let cpus = std::thread::available_parallelism()
        .map(|n| n.get() as u32)
        .unwrap_or(2);
    let memory_bytes = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find(|line| line.starts_with("MemTotal:"))
                .and_then(|line| line.split_whitespace().nth(1))
                .and_then(|kib| kib.parse::<u64>().ok())
        })
        .map(|kib| kib * 1024)
        .unwrap_or(4 * 1024 * 1024 * 1024);
    Host { cpus, memory_bytes }
}

/// A machine as the list shows it.
#[derive(Debug, Clone)]
pub struct Machine {
    pub id: String,
    pub package: PathBuf,
    /// `Err` when the package is missing (e.g. an unplugged disk) or broken.
    pub config: Result<MachineConfig, LoadError>,
}

impl Machine {
    pub fn name(&self) -> String {
        match &self.config {
            Ok(config) => config.name.clone(),
            Err(_) => self
                .package
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_else(|| self.id.clone()),
        }
    }

    /// Whether this computer can run it (architecture, KVM-less emulation
    /// of another architecture is not offered).
    pub fn runs_here(&self) -> bool {
        self.config
            .as_ref()
            .is_ok_and(|config| config.architecture == Architecture::host())
    }
}

/// All machines of the library, sorted by name.
pub fn load_machines() -> Result<Vec<Machine>, String> {
    load_machines_from(&data_dir())
}

fn load_machines_from(data: &Path) -> Result<Vec<Machine>, String> {
    let data = data.to_path_buf();
    let library = Library::load(&data)?;
    let mut machines: Vec<Machine> = library
        .machines
        .iter()
        .map(|entry| {
            let package = Library::resolve(&data, entry);
            Machine {
                id: entry.id.clone(),
                config: config::load(&package),
                package,
            }
        })
        .collect();
    machines.sort_by_key(|m| m.name().to_lowercase());
    Ok(machines)
}

/// Random bytes from the kernel, for ids and MAC addresses.
fn random_bytes<const N: usize>() -> [u8; N] {
    let mut bytes = [0u8; N];
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read;
        let _ = file.read_exact(&mut bytes);
    }
    bytes
}

/// A random (version 4) UUID.
pub fn new_id() -> String {
    let mut b = random_bytes::<16>();
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let hex: String = b.iter().map(|byte| format!("{byte:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

pub fn new_mac() -> String {
    config::mac_from_bytes(random_bytes::<3>())
}

/// The current time as RFC 3339.
pub fn now() -> String {
    glib::DateTime::now_utc()
        .and_then(|time| time.format_iso8601())
        .map(|text| text.to_string())
        .unwrap_or_default()
}

/// Creates the package of a new machine in `folder`: disks, configuration,
/// library entry. Returns the package path.
pub fn create(config: &MachineConfig, folder: &Path) -> Result<PathBuf, String> {
    create_in(config, folder, &data_dir())
}

fn create_in(config: &MachineConfig, folder: &Path, data: &Path) -> Result<PathBuf, String> {
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let name = config::package_name(&config.name, |candidate| folder.join(candidate).exists());
    let package = folder.join(name);
    std::fs::create_dir_all(package.join("disks")).map_err(|e| e.to_string())?;

    let result = (|| {
        for disk in &config.disks {
            create_disk(&package.join(&disk.file), disk.size_bytes, disk.format)?;
        }
        config::save(&package, config).map_err(|e| e.to_string())?;
        let mut library = Library::load(data)?;
        library.add(data, &config.id, &package);
        library.save(data).map_err(|e| e.to_string())
    })();
    if let Err(message) = result {
        // Leave nothing half-made behind.
        let _ = std::fs::remove_dir_all(&package);
        return Err(message);
    }
    Ok(package)
}

/// Creates an empty disk image with qemu-img (sparse: it only takes the
/// space the guest writes).
pub fn create_disk(path: &Path, size_bytes: u64, format: config::DiskFormat) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let format = match format {
        config::DiskFormat::Qcow2 => "qcow2",
        config::DiskFormat::Raw => "raw",
    };
    let output = Command::new("qemu-img")
        .args(["create", "-q", "-f", format])
        .arg(path)
        .arg(size_bytes.to_string())
        .output()
        .map_err(|e| format!("qemu-img: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// Enlarges a disk image (never shrinks it: that would destroy data).
pub fn grow_disk(path: &Path, size_bytes: u64) -> Result<(), String> {
    let output = Command::new("qemu-img")
        .arg("resize")
        .arg(path)
        .arg(size_bytes.to_string())
        .output()
        .map_err(|e| format!("qemu-img: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

/// Saves a changed configuration into its package.
pub fn save(machine: &Machine, config: &MachineConfig) -> Result<(), String> {
    config::save(&machine.package, config).map_err(|e| e.to_string())
}

/// Removes a machine from the library and moves its package to the trash
/// (it can be restored from there).
pub fn delete(machine: &Machine) -> Result<(), String> {
    let data = data_dir();
    let mut library = Library::load(&data)?;
    library.remove(&machine.id);
    library.save(&data).map_err(|e| e.to_string())?;
    if machine.package.exists() {
        gtk::gio::File::for_path(&machine.package)
            .trash(gtk::gio::Cancellable::NONE)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_version_4_uuids() {
        let id = new_id();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
        assert!(matches!(&id[19..20], "8" | "9" | "a" | "b"));
        assert_ne!(new_id(), id);
    }

    #[test]
    fn macs_are_valid() {
        let mac = new_mac();
        assert!(mac.starts_with("52:54:00:"));
        assert_eq!(mac.len(), 17);
    }

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hostel-machines-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn qemu_img_available() -> bool {
        Command::new("qemu-img")
            .arg("--version")
            .output()
            .is_ok_and(|o| o.status.success())
    }

    #[test]
    fn create_load_and_grow() {
        if !qemu_img_available() {
            assert!(
                std::env::var_os("HOSTEL_REQUIRE_UI_TESTS").is_none(),
                "qemu-img is required for this test"
            );
            eprintln!("Skipping: qemu-img not found");
            return;
        }
        let data = temp("create");
        let mut config = MachineConfig::new(
            &new_id(),
            "Test / VM",
            &now(),
            Architecture::host(),
            &new_mac(),
        );
        config.disks[0].size_bytes = 128 * 1024 * 1024;
        let package = create_in(&config, &data.join("machines"), &data).unwrap();
        assert_eq!(package.file_name().unwrap(), "Test - VM.hostel");
        assert!(package.join("disks/system.qcow2").exists());

        let machines = load_machines_from(&data).unwrap();
        assert_eq!(machines.len(), 1);
        assert_eq!(machines[0].config.as_ref().unwrap(), &config);
        assert!(machines[0].runs_here());

        // A second machine with the same name gets its own package
        let mut second = config.clone();
        second.id = new_id();
        let other = create_in(&second, &data.join("machines"), &data).unwrap();
        assert_eq!(other.file_name().unwrap(), "Test - VM 2.hostel");
        assert_eq!(load_machines_from(&data).unwrap().len(), 2);

        grow_disk(&package.join("disks/system.qcow2"), 256 * 1024 * 1024).unwrap();
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn missing_packages_are_listed_as_unavailable() {
        let data = temp("missing");
        let mut library = Library::default();
        library.add(&data, "gone", Path::new("/nonexistent/Gone.hostel"));
        library.save(&data).unwrap();
        let machines = load_machines_from(&data).unwrap();
        assert_eq!(machines[0].name(), "Gone");
        assert!(matches!(machines[0].config, Err(LoadError::Io(_))));
        assert!(!machines[0].runs_here());
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn now_is_rfc3339() {
        let now = now();
        assert!(
            now.contains('T') && (now.ends_with('Z') || now.contains('+')),
            "{now}"
        );
    }

    #[test]
    fn the_app_knows_hostels_own_systems() {
        let db = load_osinfo();
        assert!(db.get("https://linuxmint.com/linuxmint/unknown").is_some());
        assert!(db.generic_linux().is_some());
    }

    #[test]
    fn host_reports_something() {
        let host = host();
        assert!(host.cpus >= 1);
        assert!(host.memory_bytes > 0);
    }
}
