// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The snapshots of a machine: take, restore, delete.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};

use hostel_core::config::LibvirtConnection;
use hostel_core::snapshots::Snapshot;

use crate::machines::Machine;
use crate::machines::snapshots::{self, Restored};
use crate::system_check::texts::fill;
use crate::window::HostelWindow;

/// A point in time in the user's language and time zone.
fn time_text(created: &str) -> String {
    glib::DateTime::from_iso8601(created, None)
        .and_then(|time| time.to_local())
        .and_then(|time| time.format("%x, %H:%M"))
        .map(|text| text.to_string())
        .unwrap_or_else(|_| created.to_string())
}

/// What a row says below the name.
fn subtitle(snapshot: &Snapshot) -> String {
    let state = if snapshot.memory {
        gettext("While running")
    } else {
        gettext("Switched off")
    };
    format!("{} · {state}", time_text(&snapshot.created))
}

/// The first free name of the form "Snapshot 3".
fn suggested_name(snapshots: &[Snapshot]) -> String {
    (snapshots.len() + 1..)
        .map(|number| {
            fill(
                gettext("Snapshot {number}"),
                &[("number", &number.to_string())],
            )
        })
        .find(|name| snapshots.iter().all(|s| &s.name != name))
        .unwrap_or_default()
}

/// Asks for the name of a new snapshot; typing replaces the suggestion.
fn name_dialog(suggested: &str) -> (adw::AlertDialog, adw::EntryRow) {
    let name = adw::EntryRow::builder()
        .title(gettext("Name"))
        .text(suggested)
        .activates_default(true)
        .build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .build();
    list.add_css_class("boxed-list");
    list.append(&name);
    let dialog = adw::AlertDialog::new(
        Some(&gettext("Take Snapshot")),
        Some(&gettext(
            "A running virtual machine pauses for a moment while its memory is saved.",
        )),
    );
    dialog.set_extra_child(Some(&list));
    dialog.add_responses(&[
        ("cancel", &gettext("_Cancel")),
        ("take", &gettext("_Take Snapshot")),
    ]);
    dialog.set_response_appearance("take", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("take"));
    dialog.set_close_response("cancel");
    name.connect_changed(glib::clone!(
        #[weak]
        dialog,
        move |name| dialog.set_response_enabled("take", !name.text().trim().is_empty())
    ));
    dialog.set_focus(Some(&name));
    (dialog, name)
}

pub struct SnapshotsDialog {
    dialog: adw::Dialog,
    window: glib::WeakRef<HostelWindow>,
    machine: Machine,
    stack: gtk::Stack,
    busy_text: gtk::Label,
    take_button: gtk::Button,
    list: gtk::ListBox,
    snapshots: RefCell<Vec<Snapshot>>,
    /// The snapshot the machine is based on.
    current: RefCell<Option<String>>,
    busy: Cell<bool>,
}

/// Shows the snapshots of `machine`.
pub fn present(window: &HostelWindow, machine: Machine) {
    let dialog = SnapshotsDialog::new(window, machine);
    dialog.reload();
    dialog.dialog.present(Some(window));
}

impl SnapshotsDialog {
    fn new(window: &HostelWindow, machine: Machine) -> Rc<Self> {
        let header = adw::HeaderBar::new();
        let take_button = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(gettext("Take Snapshot"))
            .build();
        header.pack_start(&take_button);

        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .valign(gtk::Align::Start)
            .build();
        list.add_css_class("boxed-list");
        let clamp = adw::Clamp::builder()
            .child(&list)
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(12)
            .margin_end(12)
            .build();
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build();

        let empty_button = gtk::Button::builder()
            .label(gettext("_Take Snapshot"))
            .use_underline(true)
            .halign(gtk::Align::Center)
            .build();
        empty_button.add_css_class("pill");
        empty_button.add_css_class("suggested-action");
        let empty = adw::StatusPage::builder()
            .icon_name("document-open-recent-symbolic")
            .title(gettext("No Snapshots"))
            .description(gettext(
                "A snapshot keeps the virtual machine as it is now, even while it is running. You can return to it at any time, for example after a failed update.",
            ))
            .child(&empty_button)
            .build();

        // Not with Hostel's own service: its files would belong to root.
        let unavailable = adw::StatusPage::builder()
            .icon_name("dialog-information-symbolic")
            .title(gettext("Snapshots Not Available"))
            .description(gettext(
                "This virtual machine runs with the system service. Set “Run With” to Hostel in its settings to use snapshots.",
            ))
            .build();

        let busy_text = gtk::Label::builder()
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        let busy = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .valign(gtk::Align::Center)
            .margin_start(24)
            .margin_end(24)
            .build();
        let spinner = adw::Spinner::builder()
            .width_request(48)
            .height_request(48)
            .halign(gtk::Align::Center)
            .build();
        busy.append(&spinner);
        busy.append(&busy_text);

        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::Crossfade)
            .build();
        stack.add_named(&busy, Some("busy"));
        stack.add_named(&empty, Some("empty"));
        stack.add_named(&scrolled, Some("list"));
        stack.add_named(&unavailable, Some("unavailable"));

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&stack));
        let dialog = adw::Dialog::builder()
            .title(gettext("Snapshots"))
            .content_width(480)
            .content_height(520)
            .child(&toolbar)
            .build();

        let this = Rc::new(SnapshotsDialog {
            dialog,
            window: window.downgrade(),
            machine,
            stack,
            busy_text,
            take_button,
            list,
            snapshots: RefCell::default(),
            current: RefCell::default(),
            busy: Cell::new(false),
        });
        for button in [&this.take_button, &empty_button] {
            let weak = Rc::downgrade(&this);
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    this.ask_name();
                }
            });
        }
        // The dialog keeps its state alive until it is closed.
        let keep = RefCell::new(Some(this.clone()));
        this.dialog.connect_closed(move |_| {
            keep.take();
        });
        this
    }

    fn available(&self) -> bool {
        self.machine
            .config
            .as_ref()
            .is_ok_and(|config| config.linux.connection == LibvirtConnection::Session)
    }

    fn reload(self: &Rc<Self>) {
        let package = self.machine.package.clone();
        let this = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let current = hostel_core::config::load(&package)
                    .map_err(|e| e.to_string())?
                    .snapshot;
                Ok((snapshots::list(&package)?, current))
            })
            .await
            .unwrap_or_else(|_| Err(gettext("The operation failed unexpectedly.")));
            match result {
                Ok((snapshots, current)) => this.show(snapshots, current),
                Err(message) => {
                    this.show(Vec::new(), None);
                    this.take_button.set_sensitive(false);
                    this.show_error(&gettext("Could Not Read the Snapshots"), &message);
                }
            }
        });
    }

    fn show(self: &Rc<Self>, snapshots: Vec<Snapshot>, current: Option<String>) {
        self.list.remove_all();
        self.current.replace(current);
        // The newest one first
        for snapshot in snapshots.iter().rev() {
            self.list.append(&self.row(snapshot));
        }
        let page = match (self.available(), snapshots.is_empty()) {
            (false, _) => "unavailable",
            (true, true) => "empty",
            (true, false) => "list",
        };
        self.take_button.set_visible(page == "list");
        self.stack.set_visible_child_name(page);
        self.snapshots.replace(snapshots);
    }

    fn row(self: &Rc<Self>, snapshot: &Snapshot) -> adw::ActionRow {
        let row = adw::ActionRow::builder()
            .title(&snapshot.name)
            .subtitle(subtitle(snapshot))
            .use_markup(false)
            .build();
        if self.current.borrow().as_deref() == Some(&snapshot.id) {
            let icon = gtk::Image::from_icon_name("object-select-symbolic");
            let text = gettext("The virtual machine continues from this snapshot");
            icon.set_tooltip_text(Some(&text));
            icon.update_property(&[gtk::accessible::Property::Label(&text)]);
            row.add_prefix(&icon);
        }
        let button = |icon: &str, tooltip: String| {
            let button = gtk::Button::builder()
                .icon_name(icon)
                .tooltip_text(tooltip)
                .valign(gtk::Align::Center)
                .build();
            button.add_css_class("flat");
            button
        };
        let restore = button("document-revert-symbolic", gettext("Restore"));
        let delete = button("user-trash-symbolic", gettext("Delete"));
        row.add_suffix(&restore);
        row.add_suffix(&delete);
        for (button, action) in [
            (restore, Self::ask_restore as fn(&Rc<Self>, Snapshot)),
            (delete, Self::ask_delete),
        ] {
            let weak = Rc::downgrade(self);
            let snapshot = snapshot.clone();
            button.connect_clicked(move |_| {
                if let Some(this) = weak.upgrade() {
                    action(&this, snapshot.clone());
                }
            });
        }
        row
    }

    fn ask_name(self: &Rc<Self>) {
        // The guest would find a device that is long gone when it returns to
        // the snapshot, and could damage the files on it.
        let window = self.window.upgrade();
        if window.is_some_and(|window| window.uses_usb(&self.machine.id)) {
            self.show_error(
                &gettext("A USB Device Is in Use"),
                &gettext(
                    "Eject the USB devices in the virtual machine, then switch them off under “USB Devices”. After the snapshot you can use them again.",
                ),
            );
            return;
        }
        let (dialog, name) = name_dialog(&suggested_name(&self.snapshots.borrow()));
        let this = self.clone();
        dialog.connect_response(Some("take"), move |_, _| {
            let name = name.text().trim().to_string();
            let package = this.machine.package.clone();
            this.run(
                gettext("Taking snapshot…"),
                gettext("Could Not Take the Snapshot"),
                move || snapshots::take(&package, &name).map(|()| None),
            );
        });
        dialog.present(Some(&self.dialog));
    }

    fn ask_restore(self: &Rc<Self>, snapshot: Snapshot) {
        let dialog = adw::AlertDialog::new(
            Some(&fill(
                gettext("Restore “{name}”?"),
                &[("name", &snapshot.name)],
            )),
            Some(&gettext(
                "The virtual machine returns to this snapshot, including its settings. Everything that changed since the last snapshot is lost. Take a snapshot first to keep it.",
            )),
        );
        dialog.add_responses(&[
            ("cancel", &gettext("_Cancel")),
            ("restore", &gettext("_Restore")),
        ]);
        dialog.set_response_appearance("restore", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let this = self.clone();
        dialog.connect_response(Some("restore"), move |_, _| {
            let (package, id) = (this.machine.package.clone(), snapshot.id.clone());
            this.run(
                gettext("Restoring snapshot…"),
                gettext("Could Not Restore the Snapshot"),
                move || {
                    Ok(match snapshots::restore(&package, &id)? {
                        Restored::WithoutMemory(details) => Some(details),
                        Restored::Running | Restored::Stopped => None,
                    })
                },
            );
        });
        dialog.present(Some(&self.dialog));
    }

    fn ask_delete(self: &Rc<Self>, snapshot: Snapshot) {
        let dialog = adw::AlertDialog::new(
            Some(&fill(
                gettext("Delete “{name}”?"),
                &[("name", &snapshot.name)],
            )),
            Some(&gettext(
                "You can no longer return to this snapshot. The virtual machine and the other snapshots stay as they are.",
            )),
        );
        dialog.add_responses(&[
            ("cancel", &gettext("_Cancel")),
            ("delete", &gettext("_Delete")),
        ]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let this = self.clone();
        dialog.connect_response(Some("delete"), move |_, _| {
            let (package, id) = (this.machine.package.clone(), snapshot.id.clone());
            this.run(
                gettext("Deleting snapshot…"),
                gettext("Could Not Delete the Snapshot"),
                move || snapshots::delete(&package, &id).map(|()| None),
            );
        });
        dialog.present(Some(&self.dialog));
    }

    /// Runs `work` in the background. It may return why the memory of a
    /// restored snapshot could not be loaded.
    fn run(
        self: &Rc<Self>,
        text: String,
        error_heading: String,
        work: impl FnOnce() -> Result<Option<String>, String> + Send + 'static,
    ) {
        if self.busy.replace(true) {
            return;
        }
        self.busy_text.set_label(&text);
        self.stack.set_visible_child_name("busy");
        self.take_button.set_visible(false);
        self.dialog.set_can_close(false);
        let this = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(work)
                .await
                .unwrap_or_else(|_| Err(gettext("The operation failed unexpectedly.")));
            this.busy.set(false);
            this.dialog.set_can_close(true);
            match result {
                Ok(None) => {}
                Ok(Some(details)) => this.show_error(
                    &gettext("Restored Without the Running State"),
                    &fill(
                        gettext("The disks are restored, but the saved memory could not be loaded. Start the virtual machine anew. Details: {details}"),
                        &[("details", &details)],
                    ),
                ),
                Err(message) => this.show_error(
                    &error_heading,
                    &fill(gettext("Details: {details}"), &[("details", &message)]),
                ),
            }
            this.reload();
            if let Some(window) = this.window.upgrade() {
                window.reload_machines();
            }
        });
    }

    fn show_error(&self, heading: &str, body: &str) {
        let dialog = adw::AlertDialog::new(Some(heading), Some(body));
        dialog.add_response("close", &gettext("_Close"));
        dialog.present(Some(&self.dialog));
    }
}

#[cfg(test)]
mod tests {
    use hostel_core::config::{Architecture, MachineConfig};

    use super::*;

    fn machine() -> Machine {
        Machine {
            id: "m".into(),
            package: "/nonexistent/VM.hostel".into(),
            config: Ok(MachineConfig::new(
                "m",
                "VM",
                "now",
                Architecture::host(),
                "52:54:00:00:00:01",
            )),
        }
    }

    fn snapshot(id: &str, name: &str, memory: bool) -> Snapshot {
        let config = machine().config.unwrap();
        Snapshot::begin(id, name, "2027-01-01T10:00:00Z", memory, &config)
    }

    #[test]
    fn names_are_suggested_once() {
        assert!(suggested_name(&[]).contains('1'));
        let taken = suggested_name(&[snapshot("a", "x", false)]);
        let next = suggested_name(&[snapshot("a", &taken, false)]);
        assert_ne!(taken, next);
    }

    #[test]
    fn dialog_lists_the_newest_first() {
        crate::test_support::run_ui_test(|| {
            let app = crate::application::HostelApplication::new();
            let window = HostelWindow::new(&app);
            let dialog = SnapshotsDialog::new(&window, machine());
            dialog.show(vec![], None);
            assert_eq!(dialog.stack.visible_child_name().as_deref(), Some("empty"));

            let all = vec![
                snapshot("a", "<First>", false),
                snapshot("b", "Second", true),
            ];
            dialog.show(all, Some("b".into()));
            assert_eq!(dialog.stack.visible_child_name().as_deref(), Some("list"));
            let row = |index| {
                let row = dialog.list.row_at_index(index).unwrap();
                row.downcast::<adw::ActionRow>().unwrap()
            };
            assert_eq!(row(0).title(), "Second");
            assert_eq!(row(1).title(), "<First>");
            assert_ne!(row(0).subtitle(), row(1).subtitle());
            assert!(dialog.list.row_at_index(2).is_none());
        });
    }

    #[test]
    fn a_snapshot_needs_a_name() {
        crate::test_support::run_ui_test(|| {
            let (dialog, name) = name_dialog("Snapshot 1");
            let focus = dialog.focus().expect("the name has the focus");
            assert!(focus == name || focus.is_ancestor(&name));
            assert!(dialog.is_response_enabled("take"));
            name.set_text("  ");
            assert!(!dialog.is_response_enabled("take"));
        });
    }

    #[test]
    fn system_service_has_no_snapshots() {
        crate::test_support::run_ui_test(|| {
            let app = crate::application::HostelApplication::new();
            let window = HostelWindow::new(&app);
            let mut machine = machine();
            if let Ok(config) = &mut machine.config {
                config.linux.connection = LibvirtConnection::System;
            }
            let dialog = SnapshotsDialog::new(&window, machine);
            dialog.show(vec![snapshot("a", "A", false)], None);
            let page = dialog.stack.visible_child_name();
            assert_eq!(page.as_deref(), Some("unavailable"));
            assert!(!dialog.take_button.is_visible());
        });
    }
}
