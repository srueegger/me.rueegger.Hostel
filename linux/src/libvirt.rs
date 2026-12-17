// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The libvirt side of the system check. These calls block; run them off the
//! GTK main thread.

use hostel_core::system_check::libvirt::{LibvirtFailure, SESSION_URI, SYSTEM_SOCKETS, SYSTEM_URI};
use virt::connect::Connect;

/// libvirt encodes versions as major * 1_000_000 + minor * 1_000 + release.
pub fn format_version(version: u32) -> String {
    format!(
        "{}.{}.{}",
        version / 1_000_000,
        (version / 1_000) % 1_000,
        version % 1_000
    )
}

fn outcome(result: Result<Connect, virt::error::Error>) -> Result<Option<String>, LibvirtFailure> {
    match result {
        // The connection closes when `conn` is dropped.
        Ok(conn) => Ok(conn.lib_version().ok().map(format_version)),
        Err(err) => Err(LibvirtFailure::from_message(err.message())),
    }
}

/// Opens the user's own libvirt connection. In the Flatpak this starts the
/// libvirt daemon that comes with Hostel inside the sandbox.
pub fn check_session() -> Result<Option<String>, LibvirtFailure> {
    virt::error::clear_error_callback();
    outcome(Connect::open(Some(SESSION_URI)))
}

/// Opens the host's system libvirt read-only. A read-write connection could
/// make polkit ask for a password; the system check must never do that.
/// `None` when no daemon socket exists.
pub fn check_system() -> Option<Result<Option<String>, LibvirtFailure>> {
    if !SYSTEM_SOCKETS
        .iter()
        .any(|socket| std::path::Path::new(socket).exists())
    {
        return None;
    }
    virt::error::clear_error_callback();
    Some(outcome(Connect::open_read_only(Some(SYSTEM_URI))))
}

#[cfg(test)]
mod tests {
    use super::format_version;

    #[test]
    fn versions_are_decoded() {
        assert_eq!(format_version(12_010_000), "12.10.0");
        assert_eq!(format_version(9_000_001), "9.0.1");
    }
}
