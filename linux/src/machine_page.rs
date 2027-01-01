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

use crate::display::HostelDisplay;
use crate::machines::Machine;
use crate::machines::runtime::{self, State};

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
        menu.append_section(None, &section);
        let section = gio::Menu::new();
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
            display,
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
            ("delete", Action::Delete),
        ] {
            let entry = gio::SimpleAction::new(name, None);
            let send = send.clone();
            entry.connect_activate(move |_, _| send(action));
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
                    let weak = Rc::downgrade(&this);
                    glib::timeout_add_local_once(Duration::from_secs(1), move || {
                        if let Some(this) = weak.upgrade() {
                            this.update_display();
                        }
                    });
                }
            });
        }

        this.refresh_texts();
        this.set_state(Some(State::Stopped));
        this
    }

    pub fn id(&self) -> String {
        self.machine.borrow().id.clone()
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
        // Settings and deleting need a stopped machine.
        for name in ["settings", "delete"] {
            if let Some(action) = self
                .actions
                .lookup_action(name)
                .and_downcast::<gio::SimpleAction>()
            {
                action.set_enabled(!running);
            }
        }
        if let Some(start) = self.stopped.child() {
            start.set_sensitive(usable);
        }
        self.update_display();
    }

    fn update_display(&self) {
        let running = matches!(self.state.get(), Some(State::Running | State::Paused));
        if !running {
            if self.connected.replace(false) {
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
