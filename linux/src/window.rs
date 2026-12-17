// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::{CompositeTemplate, gio, glib};

use crate::application::HostelApplication;
use crate::config::APP_ID;
use crate::system_check::HostelSystemCheckPage;

mod imp {
    use super::*;
    use std::cell::OnceCell;

    #[derive(Debug, Default, CompositeTemplate)]
    #[template(resource = "/me/rueegger/Hostel/ui/window.ui")]
    pub struct HostelWindow {
        #[template_child]
        pub navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub toast_overlay: TemplateChild<adw::ToastOverlay>,
        pub settings: OnceCell<gio::Settings>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for HostelWindow {
        const NAME: &'static str = "HostelWindow";
        type Type = super::HostelWindow;
        type ParentType = adw::ApplicationWindow;

        fn class_init(klass: &mut Self::Class) {
            HostelSystemCheckPage::ensure_type();
            klass.bind_template();

            klass.install_action("win.system-check", None, |window, _, _| {
                window.show_system_check();
            });
            klass.install_action("win.show-shortcuts", None, |window, _, _| {
                window.show_shortcuts();
            });
        }

        fn instance_init(obj: &glib::subclass::InitializingObject<Self>) {
            obj.init_template();
        }
    }

    impl ObjectImpl for HostelWindow {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.load_window_size();

            // The first start opens the system check by itself.
            let settings = obj.settings();
            if !settings.boolean("system-check-shown") {
                obj.show_system_check();
                let _ = settings.set_boolean("system-check-shown", true);
            }
        }
    }

    impl WidgetImpl for HostelWindow {}

    impl WindowImpl for HostelWindow {
        fn close_request(&self) -> glib::Propagation {
            self.obj().save_window_size();
            self.parent_close_request()
        }
    }

    impl ApplicationWindowImpl for HostelWindow {}
    impl AdwApplicationWindowImpl for HostelWindow {}
}

glib::wrapper! {
    pub struct HostelWindow(ObjectSubclass<imp::HostelWindow>)
        @extends gtk::Widget, gtk::Window, gtk::ApplicationWindow, adw::ApplicationWindow,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable,
                    gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;
}

impl HostelWindow {
    pub fn new(app: &HostelApplication) -> Self {
        glib::Object::builder().property("application", app).build()
    }

    fn settings(&self) -> &gio::Settings {
        self.imp()
            .settings
            .get_or_init(|| gio::Settings::new(APP_ID))
    }

    fn load_window_size(&self) {
        let settings = self.settings();
        self.set_default_size(settings.int("window-width"), settings.int("window-height"));
        if settings.boolean("is-maximized") {
            self.maximize();
        }
    }

    fn save_window_size(&self) {
        let settings = self.settings();
        let (width, height) = self.default_size();
        let _ = settings.set_int("window-width", width);
        let _ = settings.set_int("window-height", height);
        let _ = settings.set_boolean("is-maximized", self.is_maximized());
    }

    /// Shows the system check page and runs the checks. If it is already
    /// shown, runs them again.
    pub fn show_system_check(&self) {
        let navigation = &self.imp().navigation_view;
        let page = match navigation
            .find_page("system-check")
            .and_downcast::<HostelSystemCheckPage>()
        {
            Some(page) => {
                navigation.pop_to_page(&page);
                page
            }
            None => {
                let page = HostelSystemCheckPage::new();
                navigation.push(&page);
                page
            }
        };
        page.run();
    }

    fn show_shortcuts(&self) {
        let dialog = adw::ShortcutsDialog::new();
        let section = adw::ShortcutsSection::new(None);
        for (title, accelerator) in [
            (gettext("System Check"), "<primary>k"),
            (gettext("Show Keyboard Shortcuts"), "<primary>question"),
            (gettext("Close Window"), "<primary>w"),
            (gettext("Quit"), "<primary>q"),
        ] {
            section.add(adw::ShortcutsItem::new(&title, accelerator));
        }
        dialog.add(section);
        dialog.present(Some(self));
    }

    /// The navigation view (for tests).
    #[cfg(test)]
    pub fn visible_page_tag(&self) -> Option<String> {
        self.imp()
            .navigation_view
            .visible_page()
            .and_then(|page| page.tag())
            .map(|tag| tag.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_start_opens_the_system_check() {
        crate::test_support::run_ui_test(|| {
            let app = HostelApplication::new();
            let settings = gio::Settings::new(APP_ID);
            settings.set_boolean("system-check-shown", false).unwrap();

            let window = HostelWindow::new(&app);
            assert_eq!(window.visible_page_tag().as_deref(), Some("system-check"));
            assert!(settings.boolean("system-check-shown"));

            // Later starts show the (empty) machine list.
            let window = HostelWindow::new(&app);
            assert_eq!(window.visible_page_tag().as_deref(), Some("machines"));
        });
    }
}
