// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};

use crate::config::{APP_ID, RESOURCE_BASE, VERSION};
use crate::window::HostelWindow;

mod imp {
    use super::*;

    #[derive(Debug, Default)]
    pub struct HostelApplication {
        /// `--prototype-vm`: the ISO for the display prototype.
        pub prototype_iso: std::cell::RefCell<Option<std::path::PathBuf>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HostelApplication {
        const NAME: &'static str = "HostelApplication";
        type Type = super::HostelApplication;
        type ParentType = adw::Application;
    }

    impl ObjectImpl for HostelApplication {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.setup_actions();
            obj.add_main_option(
                "check",
                glib::Char::from(0),
                glib::OptionFlags::NONE,
                glib::OptionArg::None,
                &gettext("Print the system check and exit"),
                None,
            );
            // Developer option (Phase 3), not translated on purpose
            obj.add_main_option(
                "prototype-vm",
                glib::Char::from(0),
                glib::OptionFlags::NONE,
                glib::OptionArg::Filename,
                "Boot an ISO in a temporary virtual machine and show it (display prototype)",
                Some("ISO"),
            );
        }
    }

    impl ApplicationImpl for HostelApplication {
        fn handle_local_options(
            &self,
            options: &glib::VariantDict,
        ) -> std::ops::ControlFlow<glib::ExitCode> {
            if options.contains("check") {
                // Runs without a window: useful over SSH and in scripts.
                let checks = crate::system_check::run_checks(crate::system_check::data_dir());
                print!("{}", crate::system_check::report::format_report(&checks));
                let code = crate::system_check::report::exit_code(&checks);
                return std::ops::ControlFlow::Break(glib::ExitCode::from(code as u8));
            }
            if let Some(iso) = options
                .lookup::<std::path::PathBuf>("prototype-vm")
                .ok()
                .flatten()
            {
                self.prototype_iso.replace(Some(iso));
            }
            self.parent_handle_local_options(options)
        }

        fn activate(&self) {
            let app = self.obj();
            if let Some(iso) = self.prototype_iso.take() {
                crate::display::prototype::open_window(app.upcast_ref(), iso);
                return;
            }
            let window = app
                .active_window()
                .unwrap_or_else(|| HostelWindow::new(&app).upcast());
            window.present();
        }
    }

    impl GtkApplicationImpl for HostelApplication {}
    impl AdwApplicationImpl for HostelApplication {}
}

glib::wrapper! {
    pub struct HostelApplication(ObjectSubclass<imp::HostelApplication>)
        @extends gio::Application, gtk::Application, adw::Application,
        @implements gio::ActionGroup, gio::ActionMap;
}

impl Default for HostelApplication {
    fn default() -> Self {
        Self::new()
    }
}

impl HostelApplication {
    pub fn new() -> Self {
        Self::with_flags(gio::ApplicationFlags::FLAGS_NONE)
    }

    /// The application for these command line arguments. The display
    /// prototype runs as its own instance: handed to an already running
    /// Hostel, the ISO would be lost (it is read in the new process only).
    pub fn for_args(args: &[String]) -> Self {
        let prototype = args
            .iter()
            .any(|arg| arg == "--prototype-vm" || arg.starts_with("--prototype-vm="));
        Self::with_flags(if prototype {
            gio::ApplicationFlags::NON_UNIQUE
        } else {
            gio::ApplicationFlags::FLAGS_NONE
        })
    }

    fn with_flags(flags: gio::ApplicationFlags) -> Self {
        glib::Object::builder()
            .property("application-id", APP_ID)
            .property("flags", flags)
            .property("resource-base-path", RESOURCE_BASE)
            .build()
    }

    fn setup_actions(&self) {
        let quit = gio::ActionEntry::builder("quit")
            .activate(|app: &Self, _, _| app.quit())
            .build();
        let about = gio::ActionEntry::builder("about")
            .activate(|app: &Self, _, _| app.show_about())
            .build();
        self.add_action_entries([quit, about]);

        self.set_accels_for_action("app.quit", &["<primary>q"]);
        self.set_accels_for_action("window.close", &["<primary>w"]);
        self.set_accels_for_action("win.system-check", &["<primary>k"]);
    }

    fn show_about(&self) {
        // Name, developer, license, links and the release notes come from the
        // metainfo, so they are maintained in one place.
        let about = adw::AboutDialog::from_appdata(
            &format!("{RESOURCE_BASE}/{APP_ID}.metainfo.xml"),
            Some(VERSION),
        );
        about.set_version(VERSION);
        about.set_developers(&["Samuel Rüegger"]);
        about.set_copyright("© 2026 Samuel Rüegger");
        // Translators: Replace "translator-credits" with your name/username,
        // and optionally an email or URL.
        about.set_translator_credits(&gettext("translator-credits"));
        about.add_credit_section(
            Some(&gettext("Built On")),
            &[
                "GTK https://gtk.org",
                "Libadwaita https://gnome.pages.gitlab.gnome.org/libadwaita",
                "libvirt https://libvirt.org",
                "QEMU https://www.qemu.org",
            ],
        );
        about.present(self.active_window().as_ref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prototype_runs_as_its_own_instance() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let normal = HostelApplication::for_args(&args(&["hostel"]));
        assert!(!normal.flags().contains(gio::ApplicationFlags::NON_UNIQUE));
        for prototype in [
            args(&["hostel", "--prototype-vm", "a.iso"]),
            args(&["hostel", "--prototype-vm=a.iso"]),
        ] {
            let app = HostelApplication::for_args(&prototype);
            assert!(app.flags().contains(gio::ApplicationFlags::NON_UNIQUE));
        }
    }
}
