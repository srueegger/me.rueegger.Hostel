// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Turns the outcome of a libvirt connection attempt into a [`Check`].
//!
//! The frontend opens the connection (it links libvirt); the core decides
//! what the outcome means and which fix to suggest. libvirt reports most
//! connection problems only as text, and translated: so a missing daemon is
//! recognised by its missing socket, and the error message is only a
//! fallback for English.

use super::host::{Distro, HostInfo};
use super::{AfterFix, Check, CheckId, Finding, Fix, FlatpakPermission, Status};

pub const SESSION_URI: &str = "qemu:///session";
pub const SYSTEM_URI: &str = "qemu:///system";

/// The read-only sockets of the host's system libvirt: the modular QEMU
/// daemon and the monolithic libvirtd. One of them exists while it runs.
pub const SYSTEM_SOCKETS: [&str; 2] = [
    "/run/libvirt/virtqemud-sock-ro",
    "/run/libvirt/libvirt-sock-ro",
];

/// Why a libvirt connection failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LibvirtFailure {
    /// The daemon socket does not exist.
    NotRunning,
    /// The daemon refused the connection.
    PermissionDenied,
    Other(String),
}

impl LibvirtFailure {
    /// Classifies a libvirt error message.
    pub fn from_message(message: &str) -> LibvirtFailure {
        let lower = message.to_ascii_lowercase();
        if lower.contains("no such file or directory") || lower.contains("connection refused") {
            LibvirtFailure::NotRunning
        } else if lower.contains("permission denied")
            || lower.contains("authentication unavailable")
            || lower.contains("authentication failed")
            || lower.contains("access denied")
        {
            LibvirtFailure::PermissionDenied
        } else {
            LibvirtFailure::Other(message.trim().to_string())
        }
    }
}

/// The result of checking `qemu:///session`.
///
/// Hostel needs this connection. In the Flatpak, libvirt comes with the app
/// and the daemon starts inside the sandbox; outside of Flatpak (development
/// builds) libvirt has to be installed on the host.
pub fn session_check(outcome: Result<Option<String>, LibvirtFailure>, host: &HostInfo) -> Check {
    let uri = SESSION_URI.to_string();
    match outcome {
        Ok(version) => Check::new(
            CheckId::LibvirtSession,
            Status::Ok,
            Finding::LibvirtConnected { uri, version },
        ),
        Err(LibvirtFailure::NotRunning) if !host.sandboxed() => Check::new(
            CheckId::LibvirtSession,
            Status::Error,
            Finding::LibvirtNotRunning { uri },
        )
        .with_fix(install_libvirt(host.distro)),
        Err(LibvirtFailure::PermissionDenied) => Check::new(
            CheckId::LibvirtSession,
            Status::Error,
            Finding::LibvirtPermissionDenied { uri },
        ),
        Err(LibvirtFailure::NotRunning) => Check::new(
            CheckId::LibvirtSession,
            Status::Error,
            Finding::LibvirtNotRunning { uri },
        ),
        Err(LibvirtFailure::Other(message)) => Check::new(
            CheckId::LibvirtSession,
            Status::Error,
            Finding::LibvirtFailed { uri, message },
        ),
    }
}

/// The result of checking the host's `qemu:///system`.
///
/// This connection is optional: it offers bridged networking and virtual
/// machines that keep running without Hostel. Problems therefore only make
/// it unavailable, never an error.
///
/// `outcome` is `None` when no socket exists (see [`SYSTEM_SOCKETS`]); then
/// there is nothing to connect to.
pub fn system_check(
    outcome: Option<Result<Option<String>, LibvirtFailure>>,
    host: &HostInfo,
) -> Check {
    let uri = SYSTEM_URI.to_string();
    let sandbox_blocks = host
        .flatpak
        .as_ref()
        .is_some_and(|info| !info.has_run_libvirt());
    let outcome = outcome.unwrap_or(Err(LibvirtFailure::NotRunning));
    match outcome {
        Ok(version) => Check::new(
            CheckId::LibvirtSystem,
            Status::Ok,
            Finding::LibvirtConnected { uri, version },
        ),
        Err(LibvirtFailure::NotRunning) if sandbox_blocks => Check::new(
            CheckId::LibvirtSystem,
            Status::Unavailable,
            Finding::LibvirtNotInSandbox { uri },
        )
        .with_fix(flatpak_override(host, &[FlatpakPermission::RunLibvirt])),
        Err(LibvirtFailure::NotRunning) => Check::new(
            CheckId::LibvirtSystem,
            Status::Unavailable,
            Finding::LibvirtNotRunning { uri },
        )
        .with_fix(install_libvirt(host.distro)),
        Err(LibvirtFailure::PermissionDenied) => Check::new(
            CheckId::LibvirtSystem,
            Status::Unavailable,
            Finding::LibvirtPermissionDenied { uri },
        )
        .with_fix(Some(Fix::new(
            "sudo usermod -aG libvirt \"$USER\"",
            AfterFix::LogOutAndIn,
        ))),
        Err(LibvirtFailure::Other(message)) => Check::new(
            CheckId::LibvirtSystem,
            Status::Unavailable,
            Finding::LibvirtFailed { uri, message },
        ),
    }
}

/// Installs and starts the system libvirt with the QEMU driver.
pub fn install_libvirt(distro: Distro) -> Option<Fix> {
    let command = match distro {
        Distro::Fedora => {
            "sudo dnf install libvirt-daemon-kvm && sudo systemctl enable --now virtqemud.socket virtnetworkd.socket virtstoraged.socket"
        }
        Distro::FedoraAtomic => {
            return Some(Fix::new(
                "rpm-ostree install libvirt-daemon-kvm",
                AfterFix::Restart,
            ));
        }
        Distro::Debian => "sudo apt install libvirt-daemon-system",
        Distro::Arch => {
            "sudo pacman -S --needed libvirt qemu-base dnsmasq && sudo systemctl enable --now libvirtd.socket"
        }
        Distro::OpenSuse => {
            "sudo zypper install libvirt-daemon-qemu libvirt-daemon-driver-network && sudo systemctl enable --now virtqemud.socket virtnetworkd.socket"
        }
        Distro::Unknown => return None,
    };
    Some(Fix::new(command, AfterFix::Nothing))
}

/// `flatpak override` for the given permissions. Run on the host; takes
/// effect when Hostel is started again.
pub fn flatpak_override(host: &HostInfo, permissions: &[FlatpakPermission]) -> Option<Fix> {
    let app_id = host.app_id()?;
    if permissions.is_empty() {
        return None;
    }
    let args: Vec<&str> = permissions.iter().map(|p| p.override_arg()).collect();
    Some(Fix::new(
        format!("flatpak override --user {} {app_id}", args.join(" ")),
        AfterFix::RestartApp,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system_check::host::FlatpakInfo;

    fn host(flatpak: Option<&str>) -> HostInfo {
        HostInfo {
            distro: Distro::Fedora,
            flatpak: flatpak.map(FlatpakInfo::parse),
        }
    }

    #[test]
    fn classifies_missing_socket() {
        let message =
            "Failed to connect socket to '/run/libvirt/virtqemud-sock': No such file or directory";
        assert_eq!(
            LibvirtFailure::from_message(message),
            LibvirtFailure::NotRunning
        );
    }

    #[test]
    fn classifies_permission_problems() {
        for message in [
            "Failed to connect socket to '/run/libvirt/virtqemud-sock': Permission denied",
            "authentication unavailable: no polkit agent available to authenticate action 'org.libvirt.unix.manage'",
        ] {
            assert_eq!(
                LibvirtFailure::from_message(message),
                LibvirtFailure::PermissionDenied
            );
        }
    }

    #[test]
    fn keeps_other_messages() {
        assert_eq!(
            LibvirtFailure::from_message(" internal error: something "),
            LibvirtFailure::Other("internal error: something".into())
        );
    }

    #[test]
    fn session_ok() {
        let check = session_check(Ok(Some("11.0.0".into())), &host(None));
        assert_eq!(check.status, Status::Ok);
        assert_eq!(check.fix, None);
    }

    #[test]
    fn session_not_running_outside_flatpak_suggests_install() {
        let check = session_check(Err(LibvirtFailure::NotRunning), &host(None));
        assert_eq!(check.status, Status::Error);
        assert!(check.fix.unwrap().command.contains("dnf install"));
    }

    #[test]
    fn session_not_running_in_flatpak_has_no_install_fix() {
        let check = session_check(
            Err(LibvirtFailure::NotRunning),
            &host(Some("[Application]\nname=me.rueegger.Hostel\n")),
        );
        assert_eq!(check.status, Status::Error);
        assert_eq!(check.fix, None);
    }

    #[test]
    fn system_blocked_by_sandbox_suggests_override() {
        let check = system_check(
            None,
            &host(Some(
                "[Application]\nname=me.rueegger.Hostel\n[Context]\ndevices=kvm;\n",
            )),
        );
        assert_eq!(check.status, Status::Unavailable);
        assert_eq!(
            check.finding,
            Finding::LibvirtNotInSandbox {
                uri: SYSTEM_URI.into()
            }
        );
        assert_eq!(
            check.fix.unwrap().command,
            "flatpak override --user --filesystem=/run/libvirt me.rueegger.Hostel"
        );
    }

    #[test]
    fn system_not_installed_suggests_install() {
        let check = system_check(
            None,
            &host(Some(
                "[Application]\nname=me.rueegger.Hostel\n[Context]\nfilesystems=/run/libvirt;\n",
            )),
        );
        assert_eq!(
            check.finding,
            Finding::LibvirtNotRunning {
                uri: SYSTEM_URI.into()
            }
        );
        assert!(check.fix.unwrap().command.starts_with("sudo dnf install"));
    }

    #[test]
    fn system_permission_suggests_group() {
        let check = system_check(Some(Err(LibvirtFailure::PermissionDenied)), &host(None));
        let fix = check.fix.unwrap();
        assert!(fix.command.contains("usermod -aG libvirt"));
        assert_eq!(fix.after, AfterFix::LogOutAndIn);
    }

    #[test]
    fn system_ok_and_translated_errors() {
        let ok = system_check(Some(Ok(Some("12.6.0".into()))), &host(None));
        assert_eq!(ok.status, Status::Ok);
        // A German libvirt message does not match the English patterns; it
        // stays a generic failure instead of a wrong diagnosis.
        let german = LibvirtFailure::from_message(
            "Socket-Erstellung zu '/run/libvirt/virtqemud-sock-ro' fehlgeschlagen: Datei oder Verzeichnis nicht gefunden",
        );
        assert!(matches!(german, LibvirtFailure::Other(_)));
    }

    #[test]
    fn unknown_distro_has_no_install_fix() {
        assert_eq!(install_libvirt(Distro::Unknown), None);
    }
}
