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
            // Build check, not translated on purpose (see the Flatpak manifest)
            obj.add_main_option(
                "verify-firmware",
                glib::Char::from(0),
                glib::OptionFlags::NONE,
                glib::OptionArg::None,
                "Check that every UEFI firmware Hostel needs is installed, then exit",
                None,
            );
            // Developer option (scripts/guest-test.sh), not translated on purpose
            obj.add_main_option(
                "test-guest",
                glib::Char::from(0),
                glib::OptionFlags::NONE,
                glib::OptionArg::Filename,
                "Create and start a machine for an ISO with the suggested settings, in the current folder",
                Some("ISO"),
            );
            // Developer options (scripts/guest-test.sh), not translated either
            for (name, description) in [
                (
                    "test-snapshot",
                    "Take a snapshot of the machine in a package",
                ),
                (
                    "test-tools",
                    "Insert the CD with the guest tools into the running machine",
                ),
                (
                    "test-export",
                    "Export the machine in a package, with its snapshots, next to it",
                ),
                (
                    "test-share",
                    "Share $HOSTEL_TEST_FOLDER with the running machine in a package (empty: nothing)",
                ),
                (
                    "test-import",
                    "Import an export file into the current folder",
                ),
                (
                    "test-restore",
                    "Restore the newest snapshot of the machine in a package",
                ),
            ] {
                obj.add_main_option(
                    name,
                    glib::Char::from(0),
                    glib::OptionFlags::NONE,
                    glib::OptionArg::Filename,
                    description,
                    Some("PACKAGE"),
                );
            }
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
            if options.contains("verify-firmware") {
                let code = crate::machines::verify_firmware();
                return std::ops::ControlFlow::Break(glib::ExitCode::from(code));
            }
            if let Some(iso) = options
                .lookup::<std::path::PathBuf>("test-guest")
                .ok()
                .flatten()
            {
                let code = crate::machines::guest_test::run(&iso);
                return std::ops::ControlFlow::Break(glib::ExitCode::from(code));
            }
            for (name, run) in [
                (
                    "test-snapshot",
                    crate::machines::guest_test::take_snapshot as fn(&std::path::Path) -> u8,
                ),
                ("test-tools", crate::machines::guest_test::insert_tools),
                ("test-restore", crate::machines::guest_test::restore_newest),
                ("test-export", crate::machines::guest_test::export),
                ("test-import", crate::machines::guest_test::import),
                ("test-share", crate::machines::guest_test::share),
            ] {
                let package = options.lookup::<std::path::PathBuf>(name).ok().flatten();
                if let Some(package) = package {
                    let code = run(&package);
                    return std::ops::ControlFlow::Break(glib::ExitCode::from(code));
                }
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

        /// Export files from the file manager.
        fn open(&self, files: &[gio::File], _hint: &str) {
            self.activate();
            let window = self.obj().active_window().and_downcast::<HostelWindow>();
            let file = files.first().and_then(|file| file.path());
            if let (Some(window), Some(file)) = (window, file) {
                crate::transfer::present_import(&window, file);
            }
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
        Self::with_flags(gio::ApplicationFlags::HANDLES_OPEN)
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
            gio::ApplicationFlags::HANDLES_OPEN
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
        // The release notes come from the untranslated metainfo in the
        // resource; their texts are in Hostel's translation (metainfo
        // strings), so translate them here.
        let notes = about.release_notes();
        if !notes.is_empty() {
            about.set_release_notes(&translate_markup(&notes, |text| gettext(text)));
        }
        about.add_credit_section(
            Some(&gettext("Built On")),
            &[
                "GTK https://gtk.org",
                "Libadwaita https://gnome.pages.gitlab.gnome.org/libadwaita",
                "libvirt https://libvirt.org",
                "QEMU https://www.qemu.org",
            ],
        );
        // Its license asks for this notice; it is on the CD for Windows.
        about.add_legal_section(
            "WinFsp",
            Some("WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos"),
            gtk::License::Gpl30Only,
            Some("https://github.com/winfsp/winfsp"),
        );
        about.present(self.active_window().as_ref());
        fix_untranslated_rows(about.upcast_ref());
    }
}

/// libadwaita 1.10's German translation lacks "What’s _New" (it only has
/// the older "What’s New"). Where libadwaita returns the row title
/// untranslated, Hostel puts in its own translation.
fn fix_untranslated_rows(root: &gtk::Widget) {
    const WHATS_NEW: &str = "What’s _New";
    if gettextrs::dgettext("libadwaita", WHATS_NEW) != WHATS_NEW {
        return;
    }
    // Translators: The row in the About dialog that shows the release notes;
    // the underscore marks the keyboard shortcut.
    let translated = gettext("What’s _New");
    let mut stack = vec![root.clone()];
    while let Some(widget) = stack.pop() {
        if let Some(row) = widget.downcast_ref::<adw::PreferencesRow>()
            && row.title() == WHATS_NEW
        {
            row.set_title(&translated);
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
}

/// Translates the text of release notes markup (`<p>`, `<li>`), keeping the
/// tags. Whitespace is collapsed first, like xgettext does for the msgids.
pub fn translate_markup(markup: &str, translate: impl Fn(&str) -> String) -> String {
    let mut out = String::new();
    let mut rest = markup;
    while let Some(start) = rest.find('<') {
        let text = &rest[..start];
        let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if collapsed.is_empty() {
            out.push_str(text);
        } else {
            out.push_str(&translate(&collapsed));
        }
        let end = rest[start..]
            .find('>')
            .map(|e| start + e + 1)
            .unwrap_or(rest.len());
        out.push_str(&rest[start..end]);
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn release_notes_are_translated_text_by_text() {
        let markup = "<p>First   preview:\n the system check.</p><ul><li>Checks KVM</li></ul>";
        let out = super::translate_markup(markup, |text| format!("[{text}]"));
        assert_eq!(
            out,
            "<p>[First preview: the system check.]</p><ul><li>[Checks KVM]</li></ul>"
        );
    }

    use super::*;

    #[test]
    fn prototype_runs_as_its_own_instance() {
        let args = |list: &[&str]| list.iter().map(|a| a.to_string()).collect::<Vec<_>>();
        let normal = HostelApplication::for_args(&args(&["hostel"]));
        assert!(!normal.flags().contains(gio::ApplicationFlags::NON_UNIQUE));
        assert!(normal.flags().contains(gio::ApplicationFlags::HANDLES_OPEN));
        for prototype in [
            args(&["hostel", "--prototype-vm", "a.iso"]),
            args(&["hostel", "--prototype-vm=a.iso"]),
        ] {
            let app = HostelApplication::for_args(&prototype);
            assert!(app.flags().contains(gio::ApplicationFlags::NON_UNIQUE));
        }
    }
}
