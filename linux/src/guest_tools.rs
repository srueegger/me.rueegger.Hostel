// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Offers the tools the guest needs for the clipboard and the resolution
//! (texts and popup; the rules are in `hostel_core::guest_tools`).

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use adw::prelude::*;
use gettextrs::gettext;

use hostel_core::config::MachineConfig;
use hostel_core::guest_tools::{Install, Offer, WINDOWS_CD, install};

use crate::config::PKGDATADIR;
use crate::system_check::texts::fill;

thread_local! {
    /// By machine: closing and opening its page does not ask again.
    static OFFERS: RefCell<HashMap<String, Offer>> = RefCell::default();
}

pub fn with_offer<T>(id: &str, f: impl FnOnce(&mut Offer) -> T) -> T {
    OFFERS.with_borrow_mut(|offers| f(offers.entry(id.to_string()).or_default()))
}

/// The CD for Windows; only the Flatpak has it.
pub fn windows_cd() -> PathBuf {
    Path::new(PKGDATADIR).join(WINDOWS_CD)
}

/// Whether Hostel can help this guest to its tools.
pub fn available(config: &MachineConfig) -> bool {
    match install(config) {
        Some(Install::Cd) => windows_cd().is_file(),
        Some(Install::Package(_)) => true,
        None => false,
    }
}

/// What to do in the guest; shown above its screen, so that it can be used.
pub fn guide(how: Install) -> String {
    match how {
        Install::Cd => gettext(
            "In the virtual machine, open the CD “Hostel Tools” and start “virtio-win-guest-tools”.",
        ),
        Install::Package(Some(command)) => fill(
            gettext("Enter in a terminal of the virtual machine, then restart it: {command}"),
            &[("command", command)],
        ),
        Install::Package(None) => {
            gettext("Install the package “spice-vdagent” in the virtual machine, then restart it.")
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Install,
    Later,
    Never,
}

/// The popup that offers the tools.
pub fn popup(how: Install, on_answer: impl Fn(Answer) + 'static) -> adw::AlertDialog {
    let body = match how {
        // Windows does not follow the window size with these tools alone.
        Install::Cd => gettext(
            "The shared clipboard needs a small program in the virtual machine. Hostel inserts a CD with it.",
        ),
        Install::Package(_) => gettext(
            "The shared clipboard and the adjustment to the window size need a small program in the virtual machine.",
        ),
    };
    let dialog = adw::AlertDialog::new(Some(&gettext("Install Guest Tools?")), Some(&body));
    dialog.add_responses(&[
        ("never", &gettext("Do _Not Ask Again")),
        ("later", &gettext("_Later")),
        ("install", &gettext("_Install")),
    ]);
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    // It may appear while the user types in the guest: Enter does no harm.
    dialog.set_default_response(Some("later"));
    dialog.set_close_response("later");
    dialog.connect_response(None, move |_, response| {
        on_answer(match response {
            "install" => Answer::Install,
            "never" => Answer::Never,
            _ => Answer::Later,
        });
    });
    dialog
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn guide_names_the_command() {
        let command = "sudo apt install spice-vdagent";
        assert!(guide(Install::Package(Some(command))).contains(command));
        assert!(guide(Install::Package(None)).contains("spice-vdagent"));
        assert!(guide(Install::Cd).contains("virtio-win-guest-tools"));
    }

    #[test]
    fn offers_are_kept_by_machine() {
        with_offer("a", Offer::finish);
        assert!(with_offer("a", |offer| offer.is_done()));
        assert!(!with_offer("b", |offer| offer.is_done()));
    }

    #[test]
    fn popup_reports_the_answer() {
        crate::test_support::run_ui_test(|| {
            let answers = Rc::new(RefCell::new(Vec::new()));
            let popup = popup(Install::Cd, {
                let answers = answers.clone();
                move |answer| answers.borrow_mut().push(answer)
            });
            for response in ["install", "never", "later"] {
                popup.emit_by_name::<()>("response", &[&response]);
            }
            assert_eq!(
                *answers.borrow(),
                [Answer::Install, Answer::Never, Answer::Later]
            );
            assert_eq!(popup.default_response().as_deref(), Some("later"));
        });
    }
}
