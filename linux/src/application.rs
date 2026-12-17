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
    pub struct HostelApplication {}

    #[glib::object_subclass]
    impl ObjectSubclass for HostelApplication {
        const NAME: &'static str = "HostelApplication";
        type Type = super::HostelApplication;
        type ParentType = adw::Application;
    }

    impl ObjectImpl for HostelApplication {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().setup_actions();
        }
    }

    impl ApplicationImpl for HostelApplication {
        fn activate(&self) {
            let app = self.obj();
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
        glib::Object::builder()
            .property("application-id", APP_ID)
            .property("flags", gio::ApplicationFlags::FLAGS_NONE)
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
