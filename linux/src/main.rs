// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Hostel: run and manage virtual machines on GNOME.

mod application;
mod config;
mod display;
mod guest_tools;
mod libvirt;
mod machine_list;
mod machine_page;
mod machines;
mod new_machine;
mod settings;
mod shared_folder;
mod snapshots;
mod system_check;
#[cfg(test)]
mod test_support;
mod transfer;
mod usb;
mod window;

use gettextrs::LocaleCategory;
use gtk::{gio, glib, prelude::*};

use self::application::HostelApplication;
use self::config::{GETTEXT_PACKAGE, LOCALEDIR, PKGDATADIR};

fn main() -> glib::ExitCode {
    // SAFETY: called first thing in main, before any other thread exists that
    // could read or modify the locale concurrently.
    unsafe {
        gettextrs::setlocale(LocaleCategory::LcAll, "");
    }

    // One translation directory: the first one that exists of the
    // build-time directory and the usual install locations.
    let candidates = [
        LOCALEDIR.to_string(),
        format!("{PKGDATADIR}/locale"),
        "/app/share/locale".to_string(),
    ];
    let dir = locale_dir(&candidates, |d| std::path::Path::new(d).is_dir());
    gettextrs::bindtextdomain(GETTEXT_PACKAGE, dir).expect("Unable to bind the text domain");
    gettextrs::bind_textdomain_codeset(GETTEXT_PACKAGE, "UTF-8")
        .expect("Unable to set the text domain encoding");
    gettextrs::textdomain(GETTEXT_PACKAGE).expect("Unable to switch to the text domain");

    gio::resources_register_include!("hostel.gresource").expect("Failed to register resources");

    let args: Vec<String> = std::env::args().collect();
    // Shown in the desktop's volume settings
    gtk::glib::set_application_name("Hostel");
    HostelApplication::for_args(&args).run()
}

/// Picks the directory gettext reads translations from: the first candidate
/// that exists, otherwise the first candidate.
fn locale_dir(candidates: &[String], exists: impl Fn(&str) -> bool) -> String {
    candidates
        .iter()
        .find(|dir| exists(dir))
        .or_else(|| candidates.first())
        .cloned()
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::locale_dir;

    fn candidates() -> Vec<String> {
        vec![
            "/usr/local/share/locale".to_string(),
            "/usr/local/share/hostel/locale".to_string(),
            "/app/share/locale".to_string(),
        ]
    }

    #[test]
    fn locale_dir_takes_first_existing() {
        let dir = locale_dir(&candidates(), |d| d == "/app/share/locale");
        assert_eq!(dir, "/app/share/locale");
    }

    #[test]
    fn locale_dir_falls_back_to_first() {
        let dir = locale_dir(&candidates(), |_| false);
        assert_eq!(dir, "/usr/local/share/locale");
    }
}
