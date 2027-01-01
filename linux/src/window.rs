// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

use adw::prelude::*;
use adw::subclass::prelude::*;
use gettextrs::gettext;
use gtk::{CompositeTemplate, gio, glib};

use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;

use hostel_core::guest_tools;

use crate::application::HostelApplication;
use crate::config::APP_ID;
use crate::machine_page::{Action, MachinePage};
use crate::machines::runtime::{self, ShareError, State};
use crate::machines::{self, Machine};
use crate::system_check::HostelSystemCheckPage;

/// How often the window asks libvirt for the machines' states.
const STATE_INTERVAL: Duration = Duration::from_secs(2);

mod imp {
    use super::*;
    use std::cell::{OnceCell, RefCell};

    #[derive(Default, CompositeTemplate)]
    #[template(resource = "/me/rueegger/Hostel/ui/window.ui")]
    pub struct HostelWindow {
        #[template_child]
        pub navigation_view: TemplateChild<adw::NavigationView>,
        #[template_child]
        pub toast_overlay: TemplateChild<adw::ToastOverlay>,
        #[template_child]
        pub machines_stack: TemplateChild<gtk::Stack>,
        #[template_child]
        pub machine_list: TemplateChild<gtk::ListBox>,
        pub settings: OnceCell<gio::Settings>,
        pub machines: RefCell<Vec<Machine>>,
        pub states: RefCell<HashMap<String, State>>,
        /// The open machine page, if any.
        pub page: RefCell<Option<Rc<MachinePage>>>,
        /// Pages the user left while their machine uses USB devices: these
        /// depend on the connection of the page.
        pub parked_pages: RefCell<Vec<Rc<MachinePage>>>,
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
            klass.install_action("win.new-machine", None, |window, _, _| {
                crate::new_machine::present(window);
            });
            klass.install_action("win.import", None, |window, _, _| {
                crate::transfer::choose_import(window);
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
            obj.reload_machines();
            glib::timeout_add_local(
                STATE_INTERVAL,
                glib::clone!(
                    #[weak]
                    obj,
                    #[upgrade_or]
                    glib::ControlFlow::Break,
                    move || {
                        obj.refresh_states();
                        glib::ControlFlow::Continue
                    }
                ),
            );
            self.navigation_view.connect_popped(glib::clone!(
                #[weak]
                obj,
                move |_, page| {
                    if page.tag().as_deref() == Some("machine") {
                        let page = obj.imp().page.take();
                        obj.imp()
                            .parked_pages
                            .borrow_mut()
                            .extend(page.filter(|page| page.uses_usb()));
                    }
                }
            ));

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

    pub fn toast(&self, text: &str) {
        self.imp().toast_overlay.add_toast(adw::Toast::new(text));
    }

    /// Reads the library and the machines' states again.
    pub fn reload_machines(&self) {
        self.reload_machines_and(None);
    }

    /// Reloads, then opens the machine `id` (a machine that was just created).
    pub fn reload_machines_then_open(&self, id: &str) {
        self.reload_machines_and(Some(id.to_string()));
    }

    fn reload_machines_and(&self, open: Option<String>) {
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                let result =
                    gio::spawn_blocking(|| (machines::load_machines(), runtime::states())).await;
                let Ok((machines, states)) = result else {
                    return;
                };
                match machines {
                    Ok(machines) => {
                        window.imp().machines.replace(machines);
                        window.imp().states.replace(states);
                        window.update_machines();
                        if let Some(id) = open {
                            window.open_machine(&id);
                        }
                    }
                    Err(message) => window.toast(&message),
                }
            }
        ));
    }

    fn refresh_states(&self) {
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                let Ok(states) = gio::spawn_blocking(runtime::states).await else {
                    return;
                };
                if *window.imp().states.borrow() != states {
                    window.imp().states.replace(states);
                    window.update_machines();
                }
            }
        ));
    }

    /// Rebuilds the list and updates the open machine page.
    fn update_machines(&self) {
        let imp = self.imp();
        let list = &imp.machine_list;
        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
        let machines = imp.machines.borrow();
        let states = imp.states.borrow();
        for machine in machines.iter() {
            let window = self.downgrade();
            list.append(&crate::machine_list::row(machine, &states, move |id| {
                if let Some(window) = window.upgrade() {
                    window.open_machine(&id);
                }
            }));
        }
        imp.machines_stack
            .set_visible_child_name(if machines.is_empty() { "empty" } else { "list" });

        imp.parked_pages.borrow_mut().retain(|page| page.uses_usb());
        let (page, parked) = (imp.page.borrow(), imp.parked_pages.borrow());
        for page in page.iter().chain(parked.iter()) {
            let id = page.id();
            if let Some(machine) = machines.iter().find(|m| m.id == id) {
                page.set_machine(machine.clone());
                page.set_state(Some(states.get(&id).copied().unwrap_or(State::Stopped)));
            }
        }
    }

    pub fn open_machine(&self, id: &str) {
        let imp = self.imp();
        let Some(machine) = imp.machines.borrow().iter().find(|m| m.id == id).cloned() else {
            return;
        };
        if imp.navigation_view.find_page("machine").is_some() {
            imp.navigation_view.pop_to_tag("machines");
        }
        let parked = {
            let mut pages = imp.parked_pages.borrow_mut();
            let index = pages.iter().position(|page| page.id() == id);
            index.map(|index| pages.remove(index))
        };
        let window = self.downgrade();
        let page = parked.unwrap_or_else(|| {
            MachinePage::new(machine, move |id, action| {
                if let Some(window) = window.upgrade() {
                    window.machine_action(id, action);
                }
            })
        });
        let state = imp
            .states
            .borrow()
            .get(id)
            .copied()
            .unwrap_or(State::Stopped);
        page.set_state(Some(state));
        imp.navigation_view.push(&page.page);
        imp.page.replace(Some(page));
    }

    /// Whether the machine has a USB device of this computer.
    pub fn uses_usb(&self, id: &str) -> bool {
        let imp = self.imp();
        let (page, parked) = (imp.page.borrow(), imp.parked_pages.borrow());
        page.iter()
            .chain(parked.iter())
            .any(|page| page.id() == id && page.uses_usb())
    }

    /// The names of all machines, to suggest a new one.
    pub fn machine_names(&self) -> Vec<String> {
        self.imp()
            .machines
            .borrow()
            .iter()
            .map(Machine::name)
            .collect()
    }

    fn machine(&self, id: &str) -> Option<Machine> {
        self.imp()
            .machines
            .borrow()
            .iter()
            .find(|m| m.id == id)
            .cloned()
    }

    fn machine_action(&self, id: &str, action: Action) {
        let Some(machine) = self.machine(id) else {
            return;
        };
        match action {
            Action::Settings => {
                let running = matches!(
                    self.imp().states.borrow().get(id),
                    Some(State::Running | State::Paused)
                );
                crate::settings::present(self, machine, running);
                return;
            }
            Action::Snapshots => {
                crate::snapshots::present(self, machine);
                return;
            }
            Action::InstallTools => {
                self.install_tools(machine);
                return;
            }
            Action::DeclineTools => {
                self.decline_tools(machine);
                return;
            }
            Action::Export => {
                crate::transfer::present_export(self, machine);
                return;
            }
            Action::Delete => {
                self.confirm_delete(machine);
                return;
            }
            _ => {}
        }
        let Ok(config) = machine.config.clone() else {
            return;
        };
        let name = machine.name();
        let package = machine.package.clone();
        let folder_missing = crate::shared_folder::is_missing(&config);
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                let result = gio::spawn_blocking(move || match action {
                    Action::Start => runtime::start(&package),
                    Action::Shutdown => runtime::shutdown(&config),
                    Action::ForceOff => runtime::force_off(&config),
                    Action::Pause => runtime::pause(&config),
                    Action::Resume => runtime::resume(&config),
                    Action::Settings
                    | Action::Snapshots
                    | Action::InstallTools
                    | Action::DeclineTools
                    | Action::Export
                    | Action::Delete => Ok(()),
                })
                .await
                .unwrap_or_else(|_| Err(gettext("The operation failed unexpectedly.")));
                match result {
                    Err(message) => window.show_action_error(action, &name, &message),
                    Ok(()) if action == Action::Start && folder_missing => {
                        window.toast(&folder_missing_text())
                    }
                    Ok(()) => {}
                }
                window.refresh_states();
            }
        ));
    }

    /// Inserts the CD if the guest needs one and shows what to do next.
    fn install_tools(&self, machine: Machine) {
        let Ok(config) = machine.config.clone() else {
            return;
        };
        let Some(how) = guest_tools::install(&config) else {
            return;
        };
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                let package = machine.package.clone();
                let result = gio::spawn_blocking(move || match how {
                    guest_tools::Install::Cd => {
                        let image = crate::guest_tools::windows_cd();
                        runtime::insert_tools_cd(&config, &package, &image)
                    }
                    guest_tools::Install::Package(_) => Ok(()),
                })
                .await
                .unwrap_or_else(|_| Err(gettext("The operation failed unexpectedly.")));
                if let Err(message) = result {
                    window.show_action_error(Action::InstallTools, &machine.name(), &message);
                    return;
                }
                let page = window.imp().page.borrow().clone();
                if let Some(page) = page.filter(|page| page.id() == machine.id) {
                    page.show_tools_guide(how);
                }
            }
        ));
    }

    /// Remembers in the machine's settings not to offer the tools again.
    fn decline_tools(&self, machine: Machine) {
        glib::spawn_future_local(glib::clone!(
            #[weak(rename_to = window)]
            self,
            async move {
                let result = gio::spawn_blocking(move || {
                    let mut config =
                        hostel_core::config::load(&machine.package).map_err(|e| e.to_string())?;
                    config.integrations.offer_tools = false;
                    machines::save(&machine, &config)
                })
                .await
                .unwrap_or_else(|_| Err(gettext("The operation failed unexpectedly.")));
                match result {
                    Ok(()) => window.reload_machines(),
                    Err(message) => window.toast(&message),
                }
            }
        ));
    }

    /// A failed start, shutdown, … explained in words; libvirt's own message
    /// (untranslated, technical) follows as details.
    fn show_action_error(&self, action: Action, name: &str, details: &str) {
        let fill = crate::system_check::texts::fill;
        let heading = match action {
            Action::Start => fill(gettext("Could Not Start “{name}”"), &[("name", name)]),
            Action::Shutdown => fill(gettext("Could Not Shut Down “{name}”"), &[("name", name)]),
            Action::ForceOff => fill(gettext("Could Not Switch Off “{name}”"), &[("name", name)]),
            Action::Pause => fill(gettext("Could Not Pause “{name}”"), &[("name", name)]),
            Action::Resume => fill(gettext("Could Not Resume “{name}”"), &[("name", name)]),
            Action::InstallTools => gettext("Could Not Insert the CD With the Guest Tools"),
            Action::Settings
            | Action::Snapshots
            | Action::DeclineTools
            | Action::Export
            | Action::Delete => name.to_string(),
        };
        let body = format!(
            "{}\n\n{}",
            crate::machine_list::action_error_text(details),
            fill(gettext("Details: {details}"), &[("details", details)])
        );
        let dialog = adw::AlertDialog::new(Some(&heading), Some(&body));
        dialog.add_response("close", &gettext("_Close"));
        dialog.present(Some(self));
    }

    /// The shared folder of a running machine did not change as wanted.
    pub fn show_share_error(&self, error: &ShareError) {
        let body = match error {
            ShareError::NeedsRestart => gettext(
                "The change takes effect when you switch the virtual machine off and start it again. Until then, a folder that was shared stays shared.",
            ),
            ShareError::Failed(details) => crate::system_check::texts::fill(
                gettext("Details: {details}"),
                &[("details", details)],
            ),
        };
        let dialog = adw::AlertDialog::new(
            Some(&gettext("The Shared Folder Could Not Be Changed Now")),
            Some(&body),
        );
        dialog.add_response("close", &gettext("_Close"));
        dialog.present(Some(self));
    }

    fn confirm_delete(&self, machine: Machine) {
        let dialog = adw::AlertDialog::new(
            Some(&crate::system_check::texts::fill(
                gettext("Delete “{name}”?"),
                &[("name", &machine.name())],
            )),
            Some(&gettext(
                "The virtual machine and its disks are moved to the trash. You can restore them from there.",
            )),
        );
        dialog.add_responses(&[
            ("cancel", &gettext("_Cancel")),
            ("delete", &gettext("_Delete")),
        ]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let window = self.downgrade();
        dialog.connect_response(None, move |_, response| {
            if response != "delete" {
                return;
            }
            let Some(window) = window.upgrade() else {
                return;
            };
            let machine = machine.clone();
            glib::spawn_future_local(async move {
                let result = gio::spawn_blocking(move || machines::delete(&machine))
                    .await
                    .unwrap_or_else(|_| Err(gettext("The operation failed unexpectedly.")));
                match result {
                    Ok(()) => {
                        window.imp().navigation_view.pop_to_tag("machines");
                        window.reload_machines();
                    }
                    Err(message) => window.toast(&message),
                }
            });
        });
        dialog.present(Some(self));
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

fn folder_missing_text() -> String {
    gettext("The shared folder was not found. The virtual machine started without it.")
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
