// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Running machines through libvirt (blocking calls).
//!
//! Machines are transient domains, created from `config.json` on every start
//! (see `hostel_core::libvirt_xml`). A running machine keeps running when
//! Hostel closes (D15); the next start of Hostel finds it by its domain name.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use gtk::glib;
use hostel_core::config::{LibvirtConnection, MachineConfig};
use hostel_core::guest_tools;
use hostel_core::libvirt_xml::{self, Environment};
use hostel_core::system_check::libvirt::{SESSION_URI, SYSTEM_URI};
use virt::connect::Connect;
use virt::domain::Domain;

/// What a machine is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Stopped,
    Running,
    Paused,
}

fn uri(connection: LibvirtConnection) -> &'static str {
    match connection {
        LibvirtConnection::Session => SESSION_URI,
        LibvirtConnection::System => SYSTEM_URI,
    }
}

fn connect(connection: LibvirtConnection) -> Result<Connect, String> {
    virt::error::clear_error_callback();
    Connect::open(Some(uri(connection))).map_err(|e| e.message().to_string())
}

fn domain(conn: &Connect, config: &MachineConfig) -> Option<Domain> {
    conn.lookup_domain_by_name(&libvirt_xml::domain_name(config))
        .ok()
}

/// The SPICE socket of a machine: short, in $XDG_RUNTIME_DIR (UNIX socket
/// paths are limited to 108 bytes).
pub fn spice_socket(config: &MachineConfig) -> PathBuf {
    let short: String = config
        .id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();
    glib::user_runtime_dir()
        .join("hostel")
        .join(format!("{short}.spice"))
}

/// What one machine is doing. Fails when libvirt cannot be asked: nobody may
/// touch the disks then.
pub fn state(config: &MachineConfig) -> Result<State, String> {
    let conn = connect(config.linux.connection)?;
    let Some(domain) = domain(&conn, config) else {
        return Ok(State::Stopped);
    };
    if !domain.is_active().map_err(|e| e.message().to_string())? {
        return Ok(State::Stopped);
    }
    let (state, _) = domain.state().map_err(|e| e.message().to_string())?;
    Ok(if state.is(virt::domain::DomainState::Paused) {
        State::Paused
    } else {
        State::Running
    })
}

/// Starts a machine with the configuration in its package.
pub fn start(package: &Path) -> Result<(), String> {
    let config = hostel_core::config::load(package).map_err(|e| e.to_string())?;
    if state(&config)? != State::Stopped {
        return Ok(());
    }
    super::snapshots::clean_up(package)?;
    let _ = std::fs::remove_file(package.join(TOOLS_CD));
    // Cleaning up changes what the disks are based on, not the disks.
    let conn = connect(config.linux.connection)?;
    let env = prepare(&config, package)?;
    conn.create_domain_xml(&libvirt_xml::domain_xml(&config, &env), 0)
        .map(|_| ())
        .map_err(|e| e.message().to_string())
}

/// Saves the memory of a running machine to `memory` and lets it continue on
/// the disk files of `next`.
pub fn snapshot(
    config: &MachineConfig,
    next: &MachineConfig,
    package: &Path,
    memory: &Path,
) -> Result<(), String> {
    let conn = connect(config.linux.connection)?;
    let domain = domain(&conn, config).ok_or("The machine is not running")?;
    // Hostel keeps the snapshots itself: libvirt forgets transient machines.
    let flags = virt::sys::VIR_DOMAIN_SNAPSHOT_CREATE_NO_METADATA
        | virt::sys::VIR_DOMAIN_SNAPSHOT_CREATE_REUSE_EXT
        | virt::sys::VIR_DOMAIN_SNAPSHOT_CREATE_ATOMIC;
    domain
        .create_snapshot_xml(
            &libvirt_xml::snapshot_xml(config, next, package, memory),
            flags,
        )
        .map(|_| ())
        .map_err(|e| e.message().to_string())
}

/// Continues a machine from saved memory. `old` is the configuration at that
/// time, `new` the one with the disk files to continue on.
pub fn restore(
    old: &MachineConfig,
    new: &MachineConfig,
    package: &Path,
    memory: &Path,
) -> Result<(), String> {
    let conn = connect(new.linux.connection)?;
    let env = prepare(new, package)?;
    let memory = memory.to_string_lossy();
    let saved = conn
        .save_image_xml_desc(&memory, 0)
        .map_err(|e| e.message().to_string())?;
    conn.restore_domain_flags(
        &memory,
        Some(&libvirt_xml::restored_xml(&saved, old, new, &env)),
        virt::sys::VIR_DOMAIN_SAVE_RUNNING,
    )
    .map_err(|e| e.message().to_string())
}

/// Creates what a machine needs besides its configuration.
fn prepare(config: &MachineConfig, package: &Path) -> Result<Environment, String> {
    let socket = spice_socket(config);
    if let Some(dir) = socket.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let _ = std::fs::remove_file(&socket);
    if config.tpm.enabled {
        std::fs::create_dir_all(package.join("tpm")).map_err(|e| e.to_string())?;
    }
    Ok(Environment {
        package: package.to_path_buf(),
        kvm: Path::new("/dev/kvm").exists(),
        spice_socket: socket,
    })
}

/// The copy of the CD with the guest tools for machines of the system's
/// libvirt, which cannot see into the Flatpak.
const TOOLS_CD: &str = "guest-tools.iso";

/// Inserts the CD `image` with the guest tools into the running machine. It
/// is gone when the machine is switched off.
pub fn insert_tools_cd(config: &MachineConfig, package: &Path, image: &Path) -> Result<(), String> {
    let conn = connect(config.linux.connection)?;
    let domain = domain(&conn, config).ok_or("The machine is not running")?;
    let xml = domain.xml_desc(0).map_err(|e| e.message().to_string())?;
    if xml.contains(&format!("<target dev='{}'", guest_tools::CD_DEVICE)) {
        return Ok(());
    }
    let image = match config.linux.connection {
        LibvirtConnection::Session => image.to_path_buf(),
        LibvirtConnection::System => {
            let copy = package.join(TOOLS_CD);
            std::fs::copy(image, &copy).map_err(|e| e.to_string())?;
            copy
        }
    };
    domain
        .attach_device_flags(
            &guest_tools::cd_xml(&image),
            virt::sys::VIR_DOMAIN_AFFECT_LIVE,
        )
        .map_err(|e| e.message().to_string())
}

/// Whether the running machine has started an installed system.
pub fn runs_from_disk(config: &MachineConfig) -> bool {
    let Ok(conn) = connect(config.linux.connection) else {
        return false;
    };
    let Some(domain) = domain(&conn, config) else {
        return false;
    };
    let read = |devices: Vec<String>| -> u64 {
        devices
            .iter()
            .filter_map(|device| domain.block_stats(device).ok())
            .map(|stats| stats.rd_bytes.max(0) as u64)
            .sum()
    };
    guest_tools::runs_from_disk(
        read(libvirt_xml::disk_devices(config)),
        read(libvirt_xml::media_devices(config)),
    )
}

/// Asks the guest to shut down (ACPI power button).
pub fn shutdown(config: &MachineConfig) -> Result<(), String> {
    let conn = connect(config.linux.connection)?;
    match domain(&conn, config) {
        Some(d) => d.shutdown().map_err(|e| e.message().to_string()),
        None => Ok(()),
    }
}

/// Switches the machine off at once, like pulling the plug.
pub fn force_off(config: &MachineConfig) -> Result<(), String> {
    let conn = connect(config.linux.connection)?;
    match domain(&conn, config) {
        Some(d) => d.destroy().map_err(|e| e.message().to_string()),
        None => Ok(()),
    }
}

pub fn pause(config: &MachineConfig) -> Result<(), String> {
    let conn = connect(config.linux.connection)?;
    match domain(&conn, config) {
        Some(d) => d.suspend().map_err(|e| e.message().to_string()),
        None => Ok(()),
    }
}

pub fn resume(config: &MachineConfig) -> Result<(), String> {
    let conn = connect(config.linux.connection)?;
    match domain(&conn, config) {
        Some(d) => d.resume().map_err(|e| e.message().to_string()),
        None => Ok(()),
    }
}

/// The states of all Hostel machines on both connections, by machine id.
/// Machines not listed are stopped.
pub fn states() -> HashMap<String, State> {
    let mut states = HashMap::new();
    for connection in [LibvirtConnection::Session, LibvirtConnection::System] {
        // The system connection is optional; a read-only connection is
        // enough to see states and never asks for a password.
        virt::error::clear_error_callback();
        let conn = match connection {
            LibvirtConnection::Session => Connect::open(Some(SESSION_URI)),
            LibvirtConnection::System => {
                if !hostel_core::system_check::libvirt::SYSTEM_SOCKETS
                    .iter()
                    .any(|s| Path::new(s).exists())
                {
                    continue;
                }
                Connect::open_read_only(Some(SYSTEM_URI))
            }
        };
        let Ok(conn) = conn else {
            continue;
        };
        let Ok(domains) = conn.list_all_domains(virt::sys::VIR_CONNECT_LIST_DOMAINS_ACTIVE) else {
            continue;
        };
        for d in domains {
            let Some(id) = d
                .name()
                .ok()
                .and_then(|n| n.strip_prefix("hostel-").map(String::from))
            else {
                continue;
            };
            let state = match d.state() {
                Ok((state, _)) if state.is(virt::domain::DomainState::Paused) => State::Paused,
                Ok(_) => State::Running,
                Err(_) => continue,
            };
            states.insert(id, state);
        }
    }
    states
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostel_core::config::Architecture;

    #[test]
    fn spice_sockets_are_short_and_distinct() {
        let a = MachineConfig::new(
            "6f1c2b0e-8d6a-4c2e-9a51-3b7e2f0c9d41",
            "A",
            "now",
            Architecture::X86_64,
            "52:54:00:00:00:01",
        );
        let mut b = a.clone();
        b.id = "0b9e4a77-2f3c-4d18-8f6e-5c1d2a3b4e5f".into();
        assert!(spice_socket(&a).as_os_str().len() < 108);
        assert_ne!(spice_socket(&a), spice_socket(&b));
        assert!(spice_socket(&a).ends_with("6f1c2b0e8d6a.spice"));
    }
}
