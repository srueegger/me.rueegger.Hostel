// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The page of one virtual machine: its screen while it runs, a start
//! button while it is stopped, and the actions in the header bar.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};

use hostel_core::config::Resolution;
use hostel_core::guest_tools::{self as tools, Offer};

use crate::display::HostelDisplay;
use crate::guest_tools::{self, Answer};
use crate::machines::Machine;
use crate::machines::runtime::{self, State};
use crate::usb::{self, Redirection};

/// What the page asks the window to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Start,
    Shutdown,
    ForceOff,
    Pause,
    Resume,
    Settings,
    Snapshots,
    InstallTools,
    /// Never offer the guest tools again.
    DeclineTools,
    Export,
    Delete,
}

pub fn state_text(state: Option<State>) -> String {
    match state {
        Some(State::Running) => gettext("Running"),
        Some(State::Paused) => gettext("Paused"),
        Some(State::Stopped) => gettext("Stopped"),
        None => gettext("Not available"),
    }
}

pub struct MachinePage {
    pub page: adw::NavigationPage,
    pub machine: RefCell<Machine>,
    title: adw::WindowTitle,
    stack: gtk::Stack,
    stopped: adw::StatusPage,
    display: HostelDisplay,
    usb: Rc<Redirection>,
    /// What to do in the guest to install its tools.
    guide: adw::Banner,
    pause_button: gtk::Button,
    shutdown_button: gtk::Button,
    actions: gio::SimpleActionGroup,
    state: Cell<Option<State>>,
    connected: Cell<bool>,
}

impl MachinePage {
    pub fn new(machine: Machine, on_action: impl Fn(&str, Action) + 'static) -> Rc<Self> {
        let on_action = Rc::new(on_action);
        let title = adw::WindowTitle::new(&machine.name(), "");
        let header = adw::HeaderBar::new();
        header.set_title_widget(Some(&title));

        let shutdown_button = gtk::Button::builder()
            .icon_name("system-shutdown-symbolic")
            .tooltip_text(gettext("Shut Down"))
            .build();
        let pause_button = gtk::Button::builder()
            .icon_name("media-playback-pause-symbolic")
            .tooltip_text(gettext("Pause"))
            .build();

        let menu = gio::Menu::new();
        let section = gio::Menu::new();
        section.append(Some(&gettext("_Settings")), Some("machine.settings"));
        section.append(Some(&gettext("S_napshots")), Some("machine.snapshots"));
        section.append(
            Some(&gettext("Install Guest _Tools")),
            Some("machine.install-tools"),
        );
        section.append(Some(&gettext("_USB Devices")), Some("machine.usb"));
        menu.append_section(None, &section);
        let section = gio::Menu::new();
        section.append(Some(&gettext("_Export…")), Some("machine.export"));
        section.append(Some(&gettext("_Force Off")), Some("machine.force-off"));
        section.append(Some(&gettext("_Delete…")), Some("machine.delete"));
        menu.append_section(None, &section);
        let menu_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text(gettext("Machine Menu"))
            .menu_model(&menu)
            .build();
        header.pack_end(&menu_button);
        header.pack_end(&shutdown_button);
        header.pack_end(&pause_button);

        let start_button = gtk::Button::builder()
            .label(gettext("_Start"))
            .use_underline(true)
            .halign(gtk::Align::Center)
            .build();
        start_button.add_css_class("pill");
        start_button.add_css_class("suggested-action");
        let stopped = adw::StatusPage::builder()
            .icon_name("computer-symbolic")
            .child(&start_button)
            .build();

        let display = HostelDisplay::new();
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();
        stack.add_named(&stopped, Some("stopped"));
        stack.add_named(&display, Some("display"));

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        let guide = adw::Banner::builder()
            .use_markup(false)
            .button_label(gettext("Close"))
            .build();
        guide.connect_button_clicked(|guide| guide.set_revealed(false));
        toolbar.add_top_bar(&guide);
        toolbar.set_content(Some(&stack));

        let page = adw::NavigationPage::builder()
            .title(machine.name())
            .tag("machine")
            .child(&toolbar)
            .build();

        let actions = gio::SimpleActionGroup::new();
        page.insert_action_group("machine", Some(&actions));

        let this = Rc::new(MachinePage {
            page,
            machine: RefCell::new(machine),
            title,
            stack,
            stopped,
            usb: Redirection::new(&display),
            display,
            guide,
            pause_button,
            shutdown_button,
            actions,
            state: Cell::new(Some(State::Stopped)),
            connected: Cell::new(false),
        });

        let send = {
            let this = Rc::downgrade(&this);
            let on_action = on_action.clone();
            move |action: Action| {
                if let Some(this) = this.upgrade() {
                    let id = this.machine.borrow().id.clone();
                    on_action(&id, action);
                }
            }
        };
        for (name, action) in [
            ("settings", Action::Settings),
            ("snapshots", Action::Snapshots),
            ("force-off", Action::ForceOff),
            ("install-tools", Action::InstallTools),
            ("export", Action::Export),
            ("delete", Action::Delete),
        ] {
            let entry = gio::SimpleAction::new(name, None);
            let send = send.clone();
            entry.connect_activate(move |_, _| send(action));
            this.actions.add_action(&entry);
        }
        {
            let entry = gio::SimpleAction::new("usb", None);
            let weak = Rc::downgrade(&this);
            entry.connect_activate(move |_, _| {
                if let Some(this) = weak.upgrade() {
                    usb::present(&this.page, &this.usb);
                }
            });
            this.actions.add_action(&entry);
        }
        {
            let send = send.clone();
            start_button.connect_clicked(move |_| send(Action::Start));
        }
        {
            let send = send.clone();
            this.shutdown_button
                .connect_clicked(move |_| send(Action::Shutdown));
        }
        {
            let weak = Rc::downgrade(&this);
            let send = send.clone();
            this.pause_button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    send(if this.state.get() == Some(State::Paused) {
                        Action::Resume
                    } else {
                        Action::Pause
                    });
                }
            });
        }
        {
            // The connection drops when the guest restarts its graphics or
            // the machine stops; reconnect while it still runs.
            let weak = Rc::downgrade(&this);
            this.display.connect_disconnected(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.connected.set(false);
                    this.usb.clear();
                    let weak = Rc::downgrade(&this);
                    glib::timeout_add_local_once(Duration::from_secs(1), move || {
                        if let Some(this) = weak.upgrade() {
                            this.update_display();
                        }
                    });
                }
            });
        }

        {
            let weak = Rc::downgrade(&this);
            let send = Rc::new(send);
            let interval = Duration::from_secs(Offer::INTERVAL_SECONDS.into());
            glib::timeout_add_local(interval, move || {
                let Some(this) = weak.upgrade() else {
                    return glib::ControlFlow::Break;
                };
                let send = send.clone();
                this.check_tools(move |action| send(action));
                glib::ControlFlow::Continue
            });
        }

        this.refresh_texts();
        this.set_state(Some(State::Stopped));
        this
    }

    pub fn id(&self) -> String {
        self.machine.borrow().id.clone()
    }

    /// Whether the machine has a USB device of this computer.
    pub fn uses_usb(&self) -> bool {
        self.usb.is_in_use()
    }

    /// The machine changed (e.g. its settings were saved).
    pub fn set_machine(&self, machine: Machine) {
        self.machine.replace(machine);
        self.refresh_texts();
        self.set_state(self.state.get());
    }

    fn refresh_texts(&self) {
        let machine = self.machine.borrow();
        let name = machine.name();
        self.page.set_title(&name);
        self.title.set_title(&name);
        self.stopped.set_title(&name);
        let description = match &machine.config {
            Ok(config) if !machine.runs_here() => Some(gettext(
                "This virtual machine was made for another processor architecture and cannot run on this computer.",
            ))
            .map(|text| format!("{text} ({})", config.architecture.as_str())),
            Ok(config) => config.os.as_ref().map(|os| os.name.clone()),
            Err(error) => Some(crate::machine_list::load_error_text(error)),
        };
        self.stopped.set_description(description.as_deref());
    }

    /// The state from libvirt; `None` when the machine cannot be used.
    pub fn set_state(&self, state: Option<State>) {
        let usable = {
            let machine = self.machine.borrow();
            machine.config.is_ok() && machine.runs_here()
        };
        let state = if usable { state } else { None };
        self.state.set(state);
        self.title.set_subtitle(&state_text(state));

        let running = matches!(state, Some(State::Running | State::Paused));
        self.shutdown_button.set_visible(running);
        self.pause_button.set_visible(running);
        if state == Some(State::Paused) {
            self.pause_button
                .set_icon_name("media-playback-start-symbolic");
            self.pause_button.set_tooltip_text(Some(&gettext("Resume")));
        } else {
            self.pause_button
                .set_icon_name("media-playback-pause-symbolic");
            self.pause_button.set_tooltip_text(Some(&gettext("Pause")));
        }
        if let Some(action) = self
            .actions
            .lookup_action("force-off")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(running);
        }
        if let Some(action) = self
            .actions
            .lookup_action("snapshots")
            .and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(usable);
        }
        if let Some(action) = self
            .actions
            .lookup_action("install-tools")
            .and_downcast::<gio::SimpleAction>()
        {
            let machine = self.machine.borrow();
            let config = machine.config.as_ref();
            action.set_enabled(running && config.is_ok_and(guest_tools::available));
        }
        if let Some(action) = self
            .actions
            .lookup_action("usb")
            .and_downcast::<gio::SimpleAction>()
        {
            let machine = self.machine.borrow();
            let config = machine.config.as_ref();
            action.set_enabled(running && config.is_ok_and(usb::available));
        }
        // These need a stopped machine, and exporting one that can be read.
        for (name, possible) in [
            ("delete", true),
            ("export", self.machine.borrow().config.is_ok()),
        ] {
            if let Some(action) = self
                .actions
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(!running && possible);
            }
        }
        if let Some(start) = self.stopped.child() {
            start.set_sensitive(usable);
        }
        self.update_display();
    }

    /// Shows what to do in the guest, or that there is nothing to do.
    pub fn show_tools_guide(&self, how: tools::Install) {
        if self.display.is_agent_connected() {
            self.guide
                .set_title(&gettext("The guest tools are already running."));
        } else {
            self.guide.set_title(&guest_tools::guide(how));
        }
        self.guide.set_revealed(true);
    }

    /// Offers the guest tools when an installed system runs without them.
    fn check_tools(self: &Rc<Self>, send: impl Fn(Action) + 'static) {
        let id = self.id();
        match self.state.get() {
            Some(State::Running) if self.connected.get() => {}
            Some(State::Stopped) => {
                guest_tools::with_offer(&id, Offer::reset);
                self.guide.set_revealed(false);
                return;
            }
            _ => return,
        }
        if self.display.is_agent_connected() {
            guest_tools::with_offer(&id, Offer::finish);
            self.guide.set_revealed(false);
            return;
        }
        let Ok(config) = self.machine.borrow().config.clone() else {
            return;
        };
        if !tools::wanted(&config)
            || !guest_tools::available(&config)
            || guest_tools::with_offer(&id, |offer| offer.is_done())
        {
            return;
        }
        let this = self.clone();
        glib::spawn_future_local(async move {
            let from_disk = {
                let config = config.clone();
                gio::spawn_blocking(move || runtime::runs_from_disk(&config)).await
            };
            let missing = from_disk.unwrap_or(false) && !this.display.is_agent_connected();
            let offer = guest_tools::with_offer(&id, |offer| offer.check(missing));
            if let (true, Some(how)) = (offer, tools::install(&config)) {
                guest_tools::popup(how, move |answer| match answer {
                    Answer::Install => send(Action::InstallTools),
                    Answer::Never => send(Action::DeclineTools),
                    Answer::Later => {}
                })
                .present(Some(&this.page));
            }
        });
    }

    fn update_display(&self) {
        let running = matches!(self.state.get(), Some(State::Running | State::Paused));
        if !running {
            if self.connected.replace(false) {
                self.usb.clear();
                self.display.disconnect();
            }
            self.stack.set_visible_child_name("stopped");
            return;
        }
        self.stack.set_visible_child_name("display");
        if !self.connected.get() {
            let config = self.machine.borrow().config.clone();
            if let Ok(config) = config {
                let socket = runtime::spice_socket(&config);
                if socket.exists() {
                    self.display
                        .set_clipboard_shared(config.integrations.clipboard);
                    self.display.set_auto_resize(
                        config.integrations.auto_resize
                            && config.display.resolution == Resolution::Auto,
                    );
                    self.display.connect_unix(&socket.to_string_lossy());
                    self.connected.set(true);
                    self.display.grab_focus();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use hostel_core::config::{Architecture, MachineConfig, OsFamily, OsInfo};

    use super::*;

    #[test]
    fn guest_tools_are_installed_in_running_machines() {
        crate::test_support::run_ui_test(|| {
            let mut config =
                MachineConfig::new("m", "VM", "now", Architecture::host(), "52:54:00:00:00:01");
            config.os = Some(OsInfo {
                id: "http://debian.org/debian/13".into(),
                name: "Debian 13".into(),
                family: OsFamily::Linux,
                extra: Default::default(),
            });
            let how = tools::install(&config).unwrap();
            let machine = Machine {
                id: "m".into(),
                package: "/nonexistent/VM.hostel".into(),
                config: Ok(config),
            };
            let sent = Rc::new(RefCell::new(0));
            let page = MachinePage::new(machine, {
                let sent = sent.clone();
                move |_, action| {
                    assert!(matches!(action, Action::InstallTools));
                    *sent.borrow_mut() += 1;
                }
            });
            let enabled = || page.actions.is_action_enabled("install-tools");
            assert!(!enabled());
            page.set_state(Some(State::Running));
            assert!(enabled());
            page.actions.activate_action("install-tools", None);
            assert_eq!(*sent.borrow(), 1);

            page.show_tools_guide(how);
            assert!(page.guide.is_revealed());
            assert!(page.guide.title().contains("apt install spice-vdagent"));
            page.set_state(Some(State::Stopped));
            page.check_tools(|_| panic!("nothing to offer"));
            assert!(!page.guide.is_revealed());
        });
    }
}
