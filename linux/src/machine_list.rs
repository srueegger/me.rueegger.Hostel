// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The rows of the machine list and texts about machines.

use std::collections::HashMap;

use adw::prelude::*;
use gettextrs::gettext;
use hostel_core::config::{ConfigError, LoadError};

use crate::machine_page::state_text;
use crate::machines::Machine;
use crate::machines::runtime::State;
use crate::system_check::texts::fill;

/// Why a package cannot be opened, in words.
pub fn load_error_text(error: &LoadError) -> String {
    match error {
        LoadError::Io(_) => gettext(
            "The folder of this virtual machine is not available. It may be on a disk that is not connected.",
        ),
        LoadError::TooNew { .. } => gettext(
            "This virtual machine was created with a newer version of Hostel. Update Hostel to use it.",
        ),
        LoadError::NotAMachine | LoadError::Invalid(_) => {
            gettext("The settings of this virtual machine are damaged and cannot be read.")
        }
    }
}

/// An explanation for a failed machine action, from libvirt's (English,
/// technical) message.
pub fn action_error_text(details: &str) -> String {
    let lower = details.to_lowercase();
    if lower.contains("firmware") {
        gettext(
            "No suitable UEFI firmware was found for these settings. Switch off Secure Boot in the settings, or report this as a bug.",
        )
    } else if lower.contains("/dev/kvm") || lower.contains("kvm") {
        gettext("Hardware acceleration (KVM) is not available. The system check shows what to do.")
    } else if lower.contains("no such file") || lower.contains("cannot access") {
        gettext("A file of the virtual machine is missing, for example the installation image.")
    } else if lower.contains("permission denied") {
        gettext("Hostel is not allowed to access a file of the virtual machine.")
    } else {
        gettext("The virtual machine service reported a problem.")
    }
}

/// A configuration problem, in words.
pub fn config_error_text(error: &ConfigError) -> String {
    match error {
        ConfigError::EmptyName => gettext("The name must not be empty."),
        ConfigError::NoCores => gettext("At least one processor core is needed."),
        ConfigError::TooLittleMemory { .. } => gettext("At least 256 MB of memory are needed."),
        ConfigError::NoDisks => gettext("A disk is needed."),
        ConfigError::DiskTooSmall { disk } => fill(
            gettext("The disk “{disk}” is too small."),
            &[("disk", disk)],
        ),
        ConfigError::DiskOutsidePackage { disk } => fill(
            gettext("The disk “{disk}” must be inside the virtual machine’s folder."),
            &[("disk", disk)],
        ),
        ConfigError::DuplicateId { id } => {
            fill(gettext("The name “{id}” is used twice."), &[("id", id)])
        }
        ConfigError::UnknownBootEntry { entry } => fill(
            gettext("The boot order lists an unknown device ({entry})."),
            &[("entry", entry)],
        ),
        ConfigError::EmptyBootOrder => gettext("At least one boot device is needed."),
        ConfigError::SecureBootNeedsUefi => gettext("Secure Boot needs UEFI firmware."),
        ConfigError::BridgeMissing => gettext("A bridged network needs the name of a bridge."),
        ConfigError::InvalidMac { .. } => gettext("The network address (MAC) is invalid."),
    }
}

/// One row of the list. Activating it opens the machine.
pub fn row(
    machine: &Machine,
    states: &HashMap<String, State>,
    open: impl Fn(String) + 'static,
) -> adw::ActionRow {
    let state = match &machine.config {
        Ok(_) if machine.runs_here() => {
            Some(states.get(&machine.id).copied().unwrap_or(State::Stopped))
        }
        _ => None,
    };
    let os = machine
        .config
        .as_ref()
        .ok()
        .and_then(|c| c.os.as_ref())
        .map(|os| os.name.clone());
    let subtitle = match (&os, state) {
        (Some(os), Some(state)) => format!("{} · {os}", state_text(Some(state))),
        (None, Some(state)) => state_text(Some(state)),
        (_, None) => state_text(None),
    };
    let row = adw::ActionRow::builder()
        .title(machine.name())
        .subtitle(subtitle)
        .activatable(true)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name("computer-symbolic"));
    if matches!(state, Some(State::Running | State::Paused)) {
        let running = gtk::Image::from_icon_name(if state == Some(State::Paused) {
            "media-playback-pause-symbolic"
        } else {
            "media-playback-start-symbolic"
        });
        running.add_css_class("accent");
        row.add_suffix(&running);
    }
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    if state.is_none() {
        row.add_css_class("dim-label");
    }
    let id = machine.id.clone();
    row.connect_activated(move |_| open(id.clone()));
    row
}

#[cfg(test)]
mod tests {
    use super::action_error_text;

    #[test]
    fn known_errors_get_an_explanation() {
        let firmware = action_error_text(
            "operation failed: Unable to find 'efi' firmware that is compatible with the current configuration",
        );
        assert!(firmware.contains("UEFI"));
        assert!(
            action_error_text("Could not access KVM kernel module: No such file").contains("KVM")
        );
        assert!(
            action_error_text("Cannot access storage file '/x.iso': No such file or directory")
                .contains("missing")
        );
        assert!(action_error_text("something else").contains("problem"));
    }
}
