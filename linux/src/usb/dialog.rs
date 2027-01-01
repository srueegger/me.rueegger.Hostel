// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2027 Samuel Rüegger

//! The USB devices of this computer, each with a switch: on means that the
//! virtual machine has it.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::glib;

use hostel_core::usb::{self, Device, Kind};

use super::portal::{self, Entry};
use super::{Problem, Redirection, SYS};
use crate::system_check::texts::fill;

fn icon(kind: Kind) -> &'static str {
    match kind {
        Kind::Storage => "drive-harddisk-usb-symbolic",
        Kind::Printer => "printer-symbolic",
        Kind::Camera => "camera-web-symbolic",
        Kind::Audio => "audio-headphones-symbolic",
        Kind::Input => "input-gaming-symbolic",
        Kind::Other => "media-removable-symbolic",
    }
}

fn name(device: &Device) -> String {
    if device.name.is_empty() {
        gettext("Unknown Device")
    } else {
        device.name.clone()
    }
}

/// A device, what the portal says about it, and whether the machine has it.
type Shown = (Device, Option<Entry>, bool);

fn is_locked((_, entry, connected): &Shown) -> bool {
    !connected && !entry.as_ref().is_some_and(|e| e.writable)
}

struct Dialog {
    dialog: adw::PreferencesDialog,
    page: adw::PreferencesPage,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
    redirection: Rc<Redirection>,
    /// The devices at the last look.
    seen: RefCell<Vec<Device>>,
    looks: Cell<u32>,
    /// The list was built from this; it is rebuilt when something changes.
    shown: RefCell<Option<Vec<Shown>>>,
    /// A device is being handed over: the list stays as it is meanwhile.
    busy: Cell<bool>,
}

/// Shows the devices for the machine of `redirection`.
pub fn present(parent: &impl IsA<gtk::Widget>, redirection: &Rc<Redirection>) {
    let this = Dialog::new(redirection);
    let dialog = this.dialog.clone();
    this.refresh();
    let weak = Rc::downgrade(&this);
    glib::timeout_add_local(Duration::from_secs(1), move || {
        let Some(this) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        this.look();
        glib::ControlFlow::Continue
    });
    // The dialog owns its contents until it is closed.
    let owner = RefCell::new(Some(this));
    dialog.connect_closed(move |_| {
        owner.take();
    });
    dialog.present(Some(parent));
}

impl Dialog {
    fn new(redirection: &Rc<Redirection>) -> Rc<Self> {
        let page = adw::PreferencesPage::new();
        let dialog = adw::PreferencesDialog::builder()
            .title(gettext("USB Devices"))
            .search_enabled(false)
            .content_height(520)
            .build();
        dialog.add(&page);
        Rc::new(Dialog {
            dialog,
            page,
            groups: RefCell::default(),
            redirection: redirection.clone(),
            seen: RefCell::default(),
            looks: Cell::new(0),
            shown: RefCell::default(),
            busy: Cell::new(false),
        })
    }

    /// Refreshes the list when devices came or went, and now and then while
    /// one is locked: the user may be entering the command.
    fn look(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        let devices = usb::devices(Path::new(SYS));
        // Wait for a second look: the system needs a moment for a new device.
        let settled = *self.seen.borrow() == devices;
        self.seen.replace(devices.clone());
        self.looks.set(self.looks.get().wrapping_add(1));
        let wanted = self.shown.borrow().as_ref().is_some_and(|shown| {
            !shown.iter().map(|d| &d.0).eq(&devices)
                || (shown.iter().any(is_locked) && self.looks.get() % 3 == 0)
        });
        if settled && wanted {
            self.refresh();
        }
    }

    fn refresh(self: &Rc<Self>) {
        let this = self.clone();
        glib::spawn_future_local(async move {
            let entries = portal::devices().await;
            if this.busy.get() {
                return;
            }
            let devices = usb::devices(Path::new(SYS));
            this.redirection.prune(&devices);
            match entries {
                Ok(entries) => this.show(devices, &entries),
                Err(error) => {
                    glib::g_warning!("hostel", "USB portal: {error}");
                    this.show_unsupported();
                }
            }
        });
    }

    fn replace_groups(&self, groups: Vec<adw::PreferencesGroup>) {
        for group in self.groups.take() {
            self.page.remove(&group);
        }
        for group in &groups {
            self.page.add(group);
        }
        self.groups.replace(groups);
    }

    fn show_unsupported(&self) {
        self.shown.take();
        let group = adw::PreferencesGroup::new();
        group.add(
            &adw::StatusPage::builder()
                .icon_name("media-removable-symbolic")
                .title(gettext("Not Supported by This System"))
                .description(gettext(
                    "USB devices need Flatpak 1.16 and a current version of xdg-desktop-portal.",
                ))
                .build(),
        );
        self.replace_groups(vec![group]);
    }

    fn show(self: &Rc<Self>, devices: Vec<Device>, entries: &[Entry]) {
        let list: Vec<_> = devices
            .into_iter()
            .map(|device| {
                let entry = entries
                    .iter()
                    .find(|e| (e.bus, e.number) == (device.bus, device.number))
                    .cloned();
                let connected = self.redirection.is_connected(&device);
                (device, entry, connected)
            })
            .collect();
        if self.shown.borrow().as_ref() == Some(&list) {
            return;
        }

        let mut groups = Vec::new();
        for (built_in, title) in [
            (false, gettext("Connected Devices")),
            (true, gettext("Built Into This Computer")),
        ] {
            let group = adw::PreferencesGroup::builder().title(title).build();
            let mut empty = true;
            for (device, entry, connected) in list.iter().filter(|d| d.0.built_in == built_in) {
                empty = false;
                group.add(&self.row(device, entry.as_ref(), *connected));
            }
            if !built_in {
                group.set_description(Some(&gettext(
                    "A device that is switched on belongs to the virtual machine until you switch it off, the machine stops or you quit Hostel. Eject drives in the virtual machine before you switch them off.",
                )));
                if empty {
                    let row = adw::ActionRow::builder()
                        .title(gettext("No devices found"))
                        .build();
                    group.add(&row);
                }
            }
            if !built_in || !empty {
                groups.push(group);
            }
        }
        if list.iter().any(is_locked) {
            groups.insert(1, setup_group());
        }
        self.replace_groups(groups);
        self.shown.replace(Some(list));
    }

    fn row(
        self: &Rc<Self>,
        device: &Device,
        entry: Option<&Entry>,
        connected: bool,
    ) -> adw::SwitchRow {
        let mut device = device.clone();
        if let (true, Some(entry)) = (device.name.is_empty(), entry) {
            device.name.clone_from(&entry.name);
        }
        let usable = connected || entry.is_some_and(|e| e.writable);
        let row = adw::SwitchRow::builder()
            .title(name(&device))
            .use_markup(false)
            .subtitle(if usable {
                device.id.clone()
            } else {
                gettext("Locked by the system")
            })
            .active(connected)
            .sensitive(usable)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(icon(device.kind)));
        let weak = Rc::downgrade(self);
        let id = entry.map(|e| e.id.clone());
        row.connect_active_notify(move |row| {
            let Some(this) = weak.upgrade() else {
                return;
            };
            if this.busy.get() || row.is_active() == this.redirection.is_connected(&device) {
                return;
            }
            if let (true, Some(id)) = (row.is_active(), id.clone()) {
                this.hand_over(row, device.clone(), id);
            } else {
                this.redirection.disconnect(&device);
                this.reload();
            }
        });
        row
    }

    /// Builds the list anew, also if it looks the same as before.
    fn reload(self: &Rc<Self>) {
        self.shown.take();
        self.refresh();
    }

    fn hand_over(self: &Rc<Self>, row: &adw::SwitchRow, device: Device, id: String) {
        self.busy.set(true);
        self.page.set_sensitive(false);
        let (this, row) = (self.clone(), row.clone());
        glib::spawn_future_local(async move {
            match this.try_hand_over(&device, &id).await {
                Ok(true) => {}
                Ok(false) => row.set_active(false),
                Err(problem) => {
                    row.set_active(false);
                    this.show_problem(&device, &problem);
                }
            }
            this.busy.set(false);
            this.page.set_sensitive(true);
            this.reload();
        });
    }

    async fn try_hand_over(&self, device: &Device, id: &str) -> Result<bool, Problem> {
        match self.redirection.check(device).await {
            Ok(()) => {}
            Err(Problem::Mounted(filesystems)) => {
                if !self.ask_to_unmount(device, true).await {
                    return Ok(false);
                }
                for filesystem in filesystems {
                    portal::unmount(&filesystem)
                        .await
                        .map_err(Problem::Failed)?;
                }
            }
            Err(Problem::Unknown) => {
                if !self.ask_to_unmount(device, false).await {
                    return Ok(false);
                }
            }
            Err(problem) => return Err(problem),
        }
        self.redirection.connect(device, id).await
    }

    /// `known`: Hostel knows that it is mounted and unmounts it itself.
    async fn ask_to_unmount(&self, device: &Device, known: bool) -> bool {
        let (title, body, accept) = if known {
            (
                gettext("This Computer Uses “{device}”"),
                gettext(
                    "Hostel unmounts the drive before the virtual machine gets it. Close open files on it first.",
                ),
                gettext("_Unmount and Use"),
            )
        } else {
            (
                gettext("Is “{device}” Unmounted?"),
                gettext(
                    "Hostel cannot tell whether this computer uses the drive. If it does, data can be lost. Unmount it in the file manager first.",
                ),
                gettext("_Use"),
            )
        };
        let dialog = adw::AlertDialog::new(
            Some(&fill(title, &[("device", &name(device))])),
            Some(&body),
        );
        dialog.add_responses(&[("cancel", &gettext("_Cancel")), ("use", &accept)]);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        dialog.choose_future(Some(&self.dialog)).await == "use"
    }

    fn show_problem(&self, device: &Device, problem: &Problem) {
        let title = gettext("“{device}” Cannot Be Used in the Virtual Machine");
        let dialog = adw::AlertDialog::new(
            Some(&fill(title, &[("device", &name(device))])),
            Some(&problem_text(problem)),
        );
        dialog.add_response("close", &gettext("_Close"));
        dialog.present(Some(&self.dialog));
    }
}

fn problem_text(problem: &Problem) -> String {
    match problem {
        Problem::Mounted(_) | Problem::Unknown | Problem::Busy => gettext(
            "This computer uses the drive, for example as an encrypted or a system drive. Lock or eject it first.",
        ),
        Problem::NeedsRestart => gettext(
            "Switch the virtual machine off and start it again. It was started before it could use USB devices.",
        ),
        Problem::TooMany => fill(
            gettext("A virtual machine can use {number} USB devices at the same time."),
            &[("number", &usb::MAX_DEVICES.to_string())],
        ),
        Problem::Failed(details) => fill(gettext("Details: {details}"), &[("details", details)]),
    }
}

/// How to get access to the devices, once per computer.
fn setup_group() -> adw::PreferencesGroup {
    let group = adw::PreferencesGroup::builder()
        .title(gettext("Unlock USB Devices"))
        .description(gettext(
            "Linux reserves most USB devices for the administrator. Enter this command once in a terminal of this computer to unlock them.",
        ))
        .build();
    let row = adw::ActionRow::builder()
        .title(gettext("All Your Apps Get Access"))
        .subtitle(gettext(
            "The command adds a system rule. Afterwards, every app you run outside a sandbox can use USB devices directly, not only Hostel. Keyboards and mice stay protected.",
        ))
        .use_markup(false)
        .build();
    let copy = gtk::Button::builder()
        .label(gettext("_Copy Command"))
        .use_underline(true)
        .valign(gtk::Align::Center)
        .build();
    copy.connect_clicked(|button| {
        button.clipboard().set_text(&usb::setup_command());
        button.set_label(&gettext("Copied"));
        let button = button.clone();
        glib::timeout_add_local_once(Duration::from_secs(3), move || {
            button.set_label(&gettext("_Copy Command"));
        });
    });
    row.add_suffix(&copy);
    group.add(&row);
    group
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::HostelDisplay;
    use crate::test_support::run_ui_test;

    fn device(number: u8, built_in: bool) -> Device {
        Device {
            bus: 8,
            number,
            name: format!("Device {number}"),
            id: "6557:203d".into(),
            kind: Kind::Storage,
            built_in,
            folder: "/nowhere".into(),
        }
    }

    fn entry(number: u8, writable: bool) -> Entry {
        Entry {
            id: number.to_string(),
            bus: 8,
            number,
            writable,
            name: String::new(),
        }
    }

    fn rows(widget: &gtk::Widget, found: &mut Vec<adw::SwitchRow>) {
        if let Some(row) = widget.downcast_ref::<adw::SwitchRow>() {
            found.push(row.clone());
            return;
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            rows(&widget, found);
            child = widget.next_sibling();
        }
    }

    fn titles(dialog: &Dialog) -> Vec<String> {
        let groups = dialog.groups.borrow();
        groups.iter().map(|g| g.title().to_string()).collect()
    }

    #[test]
    fn locked_devices_come_with_instructions() {
        run_ui_test(|| {
            let dialog = Dialog::new(&Redirection::new(&HostelDisplay::new()));
            let devices = vec![device(1, false), device(2, false), device(3, true)];
            dialog.show(devices.clone(), &[entry(1, true), entry(2, false)]);
            let mut found = Vec::new();
            for group in dialog.groups.borrow().iter() {
                rows(group.upcast_ref(), &mut found);
            }
            let state: Vec<_> = found
                .iter()
                .map(|r| (r.title().to_string(), r.is_sensitive(), r.is_active()))
                .collect();
            assert_eq!(
                state,
                [
                    ("Device 1".to_string(), true, false),
                    ("Device 2".to_string(), false, false),
                    ("Device 3".to_string(), false, false),
                ]
            );
            assert_eq!(
                titles(&dialog),
                [
                    "Connected Devices",
                    "Unlock USB Devices",
                    "Built Into This Computer"
                ]
            );

            // After the command everything is unlocked
            let all = [entry(1, true), entry(2, true), entry(3, true)];
            dialog.show(devices, &all);
            assert_eq!(
                titles(&dialog),
                ["Connected Devices", "Built Into This Computer"]
            );
        });
    }

    #[test]
    fn a_device_without_a_machine_switches_back() {
        run_ui_test(|| {
            let redirection = Redirection::new(&HostelDisplay::new());
            let result =
                glib::MainContext::default().block_on(redirection.connect(&device(1, false), "1"));
            assert!(matches!(result, Err(Problem::Failed(_))));
            assert!(!redirection.is_connected(&device(1, false)));
            redirection.clear();
        });
    }
}
