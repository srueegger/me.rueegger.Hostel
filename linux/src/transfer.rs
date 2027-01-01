// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Exporting and importing machines: dialogs, progress and error texts. The
//! work is done by `machines::transfer`.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};

use hostel_core::config::{Architecture, PACKAGE_EXTENSION, package_name};
use hostel_core::transfer::{self as core, EXTENSION, Progress, Summary, TransferError};

use crate::machines::{self, Machine, transfer};
use crate::system_check::texts::fill;
use crate::window::HostelWindow;

/// What went wrong, in words. `None` if the user cancelled.
pub fn error_text(error: &TransferError) -> Option<String> {
    Some(match error {
        TransferError::Cancelled => return None,
        TransferError::NotAnExport => gettext("This file is not an exported virtual machine."),
        TransferError::TooNew { .. } => gettext(
            "This file was created with a newer version of Hostel. Update Hostel to import it.",
        ),
        TransferError::Damaged(_) => gettext(
            "This file is incomplete or damaged. Copy it again, or export the virtual machine again.",
        ),
        TransferError::Unsafe(_) => gettext(
            "This file tries to access files outside of the virtual machine. Hostel does not import it.",
        ),
        TransferError::NoSpace => gettext("There is not enough free space."),
        TransferError::FileTooBig => gettext(
            "This disk does not support files of this size. USB drives are often formatted with FAT32, which allows 4 GB at most.",
        ),
        TransferError::Io(details) => fill(gettext("Details: {details}"), &[("details", details)]),
    })
}

fn show_error(window: &HostelWindow, heading: &str, error: &TransferError) {
    let Some(text) = error_text(error) else {
        return;
    };
    let dialog = adw::AlertDialog::new(Some(heading), Some(&text));
    dialog.add_response("close", &gettext("_Close"));
    dialog.present(Some(window));
}

/// Runs `work` on another thread and shows how far it is. Returns its result
/// when the dialog is gone again.
async fn with_progress<T: Send + 'static>(
    window: &HostelWindow,
    title: &str,
    work: impl FnOnce(&Progress) -> Result<T, TransferError> + Send + 'static,
) -> Result<T, TransferError> {
    let progress = Arc::new(Progress::default());
    let dialog = progress_dialog(title, &progress);
    dialog.present(Some(window));
    // A computer that goes to sleep would take the work with it.
    let inhibited = window.application().map(|app| {
        let flags = gtk::ApplicationInhibitFlags::SUSPEND | gtk::ApplicationInhibitFlags::LOGOUT;
        let cookie = app.inhibit(Some(window), flags, Some(title));
        (app, cookie)
    });
    let result = gio::spawn_blocking(move || work(&progress))
        .await
        .unwrap_or_else(|_| {
            Err(TransferError::Io(gettext(
                "The operation failed unexpectedly.",
            )))
        });
    if let Some((app, cookie)) = inhibited.filter(|(_, cookie)| *cookie != 0) {
        app.uninhibit(cookie);
    }
    dialog.force_close();
    result
}

fn progress_dialog(title: &str, progress: &Arc<Progress>) -> adw::Dialog {
    let heading = gtk::Label::builder()
        .label(title)
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    heading.add_css_class("title-2");
    let bar = gtk::ProgressBar::builder().show_text(true).build();
    let cancel = gtk::Button::builder()
        .label(gettext("_Cancel"))
        .use_underline(true)
        .halign(gtk::Align::Center)
        .build();
    cancel.add_css_class("pill");
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(24)
        .margin_top(32)
        .margin_bottom(32)
        .margin_start(24)
        .margin_end(24)
        .build();
    content.append(&heading);
    content.append(&bar);
    content.append(&cancel);
    // Only the button cancels: Escape is pressed too easily for that.
    let dialog = adw::Dialog::builder()
        .title(title)
        .content_width(400)
        .can_close(false)
        .child(&content)
        .build();

    let weak = bar.downgrade();
    let watched = progress.clone();
    glib::timeout_add_local(Duration::from_millis(100), move || {
        let Some(bar) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        bar.set_fraction(watched.fraction());
        glib::ControlFlow::Continue
    });
    let progress = progress.clone();
    cancel.connect_clicked(move |button| {
        progress.cancel();
        button.set_sensitive(false);
    });
    dialog
}

fn file_filters() -> (gio::ListStore, gtk::FileFilter) {
    let filter = gtk::FileFilter::new();
    filter.set_name(Some(&gettext("Exported Virtual Machines")));
    filter.add_suffix(EXTENSION);
    let filters = gio::ListStore::new::<gtk::FileFilter>();
    filters.append(&filter);
    (filters, filter)
}

// --- Export ---------------------------------------------------------------

/// The name of the export file, without characters no file name may have.
fn export_name(name: &str) -> String {
    let package = package_name(name, |_| false);
    let stem = package.strip_suffix(PACKAGE_EXTENSION).unwrap_or("Hostel.");
    format!("{stem}{EXTENSION}")
}

/// The question before an export. The switch is there if there are snapshots.
fn export_dialog(name: &str, snapshots: usize) -> (adw::AlertDialog, Option<adw::SwitchRow>) {
    let dialog = adw::AlertDialog::new(
        Some(&fill(gettext("Export “{name}”?"), &[("name", name)])),
        Some(&gettext(
            "The virtual machine with its disks and settings becomes one file, to keep it or to pass it on. Installation images are not included.",
        )),
    );
    let switch = (snapshots > 0).then(|| {
        let switch = adw::SwitchRow::builder()
            .title(gettext("Include Snapshots"))
            .subtitle(fill(
                gettext(
                    "Snapshots: {count}. They start from their disk, without the saved memory.",
                ),
                &[("count", &snapshots.to_string())],
            ))
            .active(true)
            .build();
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .build();
        list.add_css_class("boxed-list");
        list.append(&switch);
        dialog.set_extra_child(Some(&list));
        switch
    });
    dialog.add_responses(&[
        ("cancel", &gettext("_Cancel")),
        ("export", &gettext("_Export…")),
    ]);
    dialog.set_response_appearance("export", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("export"));
    dialog.set_close_response("cancel");
    (dialog, switch)
}

pub fn present_export(window: &HostelWindow, machine: Machine) {
    glib::spawn_future_local(glib::clone!(
        #[weak]
        window,
        async move { ask_export(&window, machine).await }
    ));
}

async fn ask_export(window: &HostelWindow, machine: Machine) {
    let package = machine.package.clone();
    let snapshots = gio::spawn_blocking(move || machines::snapshots::list(&package)).await;
    let count = match snapshots {
        Ok(Ok(snapshots)) => snapshots.len(),
        Ok(Err(message)) => return window.toast(&message),
        Err(_) => return,
    };
    let (dialog, switch) = export_dialog(&machine.name(), count);
    if dialog.choose_future(Some(window)).await != "export" {
        return;
    }
    let snapshots = switch.is_some_and(|switch| switch.is_active());
    let (filters, filter) = file_filters();
    let chooser = gtk::FileDialog::builder()
        .title(gettext("Export Virtual Machine"))
        .initial_name(export_name(&machine.name()))
        .filters(&filters)
        .default_filter(&filter)
        .build();
    let Some(target) = chooser
        .save_future(Some(window))
        .await
        .ok()
        .and_then(|file| file.path())
    else {
        return;
    };
    export(window, machine, snapshots, target).await;
}

async fn export(window: &HostelWindow, machine: Machine, snapshots: bool, target: PathBuf) {
    let name = machine.name();
    let title = fill(gettext("Exporting “{name}”"), &[("name", &name)]);
    let result = with_progress(window, &title, move |progress| {
        transfer::export(&machine.package, snapshots, &target, progress)
    })
    .await;
    match result {
        Ok(()) => window.toast(&fill(gettext("“{name}” was exported"), &[("name", &name)])),
        Err(error) => {
            let heading = fill(gettext("Could Not Export “{name}”"), &[("name", &name)]);
            show_error(window, &heading, &error);
        }
    }
}

// --- Import ---------------------------------------------------------------

pub fn choose_import(window: &HostelWindow) {
    let (filters, filter) = file_filters();
    let chooser = gtk::FileDialog::builder()
        .title(gettext("Import Virtual Machine"))
        .filters(&filters)
        .default_filter(&filter)
        .build();
    chooser.open(
        Some(window),
        gio::Cancellable::NONE,
        glib::clone!(
            #[weak]
            window,
            move |result| {
                if let Some(path) = result.ok().and_then(|file| file.path()) {
                    present_import(&window, path);
                }
            }
        ),
    );
}

/// The name, or the name with a number if a machine has it already.
fn free_name(name: &str, taken: &[String]) -> String {
    let mut candidate = name.to_string();
    let mut number = 2;
    while taken.contains(&candidate) {
        candidate = format!("{name} {number}");
        number += 1;
    }
    candidate
}

struct ImportForm {
    dialog: adw::Dialog,
    name: adw::EntryRow,
    space: adw::ActionRow,
    folder_row: adw::ActionRow,
    problem: adw::Banner,
    import: gtk::Button,
    folder: RefCell<PathBuf>,
    bytes: u64,
    runs_here: bool,
}

/// Shows what is in `file` and imports it on request.
pub fn present_import(window: &HostelWindow, file: PathBuf) {
    glib::spawn_future_local(glib::clone!(
        #[weak]
        window,
        async move { ask_import(&window, file).await }
    ));
}

async fn ask_import(window: &HostelWindow, file: PathBuf) {
    let path = file.clone();
    let found = gio::spawn_blocking(move || {
        core::summary(&path).map(|summary| {
            let known = transfer::is_known(&summary.config.id);
            (summary, known)
        })
    })
    .await;
    let (summary, known) = match found {
        Ok(Ok(found)) => found,
        Ok(Err(error)) => {
            return show_error(
                window,
                &gettext("Could Not Import the Virtual Machine"),
                &error,
            );
        }
        Err(_) => return,
    };
    let form = ImportForm::new(&summary, known, &window.machine_names());
    let weak = window.downgrade();
    form.import.connect_clicked(glib::clone!(
        #[strong]
        form,
        move |_| {
            let Some(window) = weak.upgrade() else {
                return;
            };
            let name = form.name.text().trim().to_string();
            let folder = form.folder.borrow().clone();
            let file = file.clone();
            form.dialog.close();
            glib::spawn_future_local(async move {
                import(&window, file, name, folder).await;
            });
        }
    ));
    form.dialog.present(Some(window));
}

async fn import(window: &HostelWindow, file: PathBuf, name: String, folder: PathBuf) {
    let title = fill(gettext("Importing “{name}”"), &[("name", &name)]);
    let heading = fill(gettext("Could Not Import “{name}”"), &[("name", &name)]);
    let result = with_progress(window, &title, move |progress| {
        transfer::import(&file, &name, &folder, progress)
    })
    .await;
    match result {
        Ok(id) => window.reload_machines_then_open(&id),
        Err(error) => show_error(window, &heading, &error),
    }
}

fn property_row(title: &str, value: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .use_markup(false)
        .subtitle(value)
        .build();
    row.add_css_class("property");
    row
}

impl ImportForm {
    fn new(summary: &Summary, known: bool, names: &[String]) -> Rc<Self> {
        let config = &summary.config;
        let group = adw::PreferencesGroup::new();
        let name = adw::EntryRow::builder()
            .title(gettext("Name"))
            .text(free_name(&config.name, names))
            .activates_default(true)
            .build();
        group.add(&name);
        if let Some(os) = &config.os {
            group.add(&property_row(&gettext("Operating System"), &os.name));
        }
        if summary.manifest.snapshots > 0 {
            group.add(&property_row(
                &gettext("Snapshots"),
                &summary.manifest.snapshots.to_string(),
            ));
        }
        let space = property_row(&gettext("Required Space"), "");
        group.add(&space);
        let folder_row = property_row(&gettext("Location"), "");
        folder_row.set_activatable(true);
        folder_row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
        group.add(&folder_row);

        let mut notes = Vec::new();
        if known {
            notes.push(gettext(
                "This virtual machine exists here already. It is imported as an independent copy.",
            ));
        }
        if summary.resets_settings() {
            notes.push(gettext(
                "For your security, access to the microphone and a network bridge is switched off. You can switch it on again in the settings.",
            ));
        }
        notes.push(gettext(
            "Only start virtual machines from people you trust.",
        ));
        group.set_description(Some(&notes.join("\n\n")));

        let page = adw::PreferencesPage::new();
        page.add(&group);
        let import = gtk::Button::builder()
            .label(gettext("_Import"))
            .use_underline(true)
            .build();
        import.add_css_class("suggested-action");
        let header = adw::HeaderBar::new();
        header.pack_end(&import);
        let problem = adw::Banner::new("");
        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&header);
        toolbar.add_top_bar(&problem);
        toolbar.set_content(Some(&page));
        let dialog = adw::Dialog::builder()
            .title(gettext("Import Virtual Machine"))
            .content_width(480)
            .child(&toolbar)
            .default_widget(&import)
            .build();

        let form = Rc::new(ImportForm {
            dialog,
            name,
            space,
            folder_row,
            problem,
            import,
            folder: RefCell::new(machines::default_machines_dir()),
            bytes: summary.manifest.disk_bytes,
            runs_here: summary.runs_on(Architecture::host()),
        });
        form.name.connect_changed(glib::clone!(
            #[weak]
            form,
            move |_| form.update()
        ));
        form.folder_row.connect_activated(glib::clone!(
            #[weak]
            form,
            move |_| form.choose_folder()
        ));
        form.update();
        form
    }

    fn choose_folder(self: &Rc<Self>) {
        let chooser = gtk::FileDialog::builder()
            .title(gettext("Choose Location"))
            .initial_folder(&gio::File::for_path(&*self.folder.borrow()))
            .build();
        let root = self.dialog.root().and_downcast::<gtk::Window>();
        let form = self.clone();
        chooser.select_folder(root.as_ref(), gio::Cancellable::NONE, move |result| {
            if let Some(path) = result.ok().and_then(|file| file.path()) {
                form.folder.replace(path);
                form.update();
            }
        });
    }

    fn update(&self) {
        let folder = self.folder.borrow();
        self.folder_row.set_subtitle(&folder_text(&folder));
        let free = transfer::free_bytes(&folder);
        self.show(free);
    }

    /// Whether the import is possible with `free` bytes, and why not.
    fn show(&self, free: Option<u64>) {
        let size = |bytes: u64| glib::format_size(bytes).to_string();
        self.space.set_subtitle(&match free {
            Some(free) => fill(
                gettext("{needed} ({free} free)"),
                &[("needed", &size(self.bytes)), ("free", &size(free))],
            ),
            None => size(self.bytes),
        });
        let problem = if !self.runs_here {
            Some(gettext(
                "This virtual machine was made for another processor architecture and cannot run on this computer.",
            ))
        } else if free.is_some_and(|free| free < self.bytes) {
            Some(gettext("There is not enough free space."))
        } else {
            None
        };
        self.problem.set_title(problem.as_deref().unwrap_or(""));
        self.problem.set_revealed(problem.is_some());
        self.import
            .set_sensitive(problem.is_none() && !self.name.text().trim().is_empty());
    }
}

fn folder_text(folder: &Path) -> String {
    if folder == machines::default_machines_dir() {
        gettext("Hostel’s folder")
    } else {
        folder.display().to_string()
    }
}

#[cfg(test)]
mod tests {
    use hostel_core::config::MachineConfig;
    use hostel_core::transfer::Manifest;

    use super::*;

    fn summary(architecture: Architecture) -> Summary {
        let mut config =
            MachineConfig::new("m", "A <b> & {c}", "now", architecture, "52:54:00:00:00:01");
        config.integrations.microphone = true;
        Summary {
            manifest: Manifest {
                format: core::FORMAT.into(),
                format_version: 1,
                content_bytes: 2000,
                disk_bytes: 1000,
                snapshots: 2,
                extra: Default::default(),
            },
            config,
        }
    }

    #[test]
    fn names() {
        assert_eq!(export_name("Fedora 45"), "Fedora 45.hostel-export");
        assert_eq!(export_name("a/b"), "a-b.hostel-export");
        let taken = ["VM".to_string(), "VM 2".to_string()];
        assert_eq!(free_name("VM", &taken), "VM 3");
        assert_eq!(free_name("Other", &taken), "Other");
    }

    #[test]
    fn every_error_but_cancelling_has_a_text() {
        assert_eq!(error_text(&TransferError::Cancelled), None);
        for error in [
            TransferError::NotAnExport,
            TransferError::TooNew { version: 2 },
            TransferError::Damaged("x".into()),
            TransferError::Unsafe("x".into()),
            TransferError::NoSpace,
            TransferError::FileTooBig,
            TransferError::Io("x".into()),
        ] {
            assert!(!error_text(&error).unwrap().is_empty());
        }
    }

    #[test]
    fn the_switch_needs_snapshots() {
        crate::test_support::run_ui_test(|| {
            assert!(export_dialog("VM", 0).1.is_none());
            let (_, switch) = export_dialog("VM", 2);
            let switch = switch.unwrap();
            assert!(switch.is_active());
            assert!(switch.subtitle().unwrap().contains('2'));
        });
    }

    #[test]
    fn importing_needs_space_a_name_and_the_right_processor() {
        crate::test_support::run_ui_test(|| {
            let here = Architecture::host();
            let form = ImportForm::new(&summary(here), true, &["A <b> & {c}".to_string()]);
            assert_eq!(form.name.text(), "A <b> & {c} 2");
            form.show(Some(1000));
            assert!(form.import.is_sensitive() && !form.problem.is_revealed());
            form.show(None);
            assert!(form.import.is_sensitive());
            form.show(Some(999));
            assert!(!form.import.is_sensitive() && form.problem.is_revealed());
            form.name.set_text(" ");
            form.show(Some(1000));
            assert!(!form.import.is_sensitive());

            let other = match here {
                Architecture::X86_64 => Architecture::Aarch64,
                Architecture::Aarch64 => Architecture::X86_64,
            };
            let form = ImportForm::new(&summary(other), false, &[]);
            form.show(Some(1000));
            assert!(!form.import.is_sensitive() && form.problem.is_revealed());
        });
    }

    #[test]
    fn only_the_button_cancels() {
        crate::test_support::run_ui_test(|| {
            let progress = Arc::new(Progress::default());
            let dialog = progress_dialog("Exporting", &progress);
            assert!(!dialog.can_close());
            let mut child = dialog.child().unwrap().last_child();
            while let Some(widget) = child.take() {
                match widget.downcast::<gtk::Button>() {
                    Ok(button) => button.emit_clicked(),
                    Err(widget) => child = widget.prev_sibling(),
                }
            }
            assert!(progress.is_cancelled());
        });
    }
}
