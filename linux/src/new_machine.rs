// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The assistant for a new virtual machine: choose an installation image,
//! Hostel recognises the operating system and suggests settings; the user
//! adjusts them and creates the machine.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};
use hostel_core::config::{Architecture, FirmwareType, MachineConfig, validate};
use hostel_core::defaults::{self, Defaults};
use hostel_core::osinfo::iso;

use crate::machines;
use crate::system_check::texts::fill;
use crate::window::HostelWindow;

const GIB: u64 = 1024 * 1024 * 1024;

/// What the image analysis found.
pub struct Analysis {
    pub os_id: Option<String>,
    pub os_name: Option<String>,
    pub architecture: Architecture,
    pub defaults: Defaults,
}

/// Recognises the operating system of `image` (blocking).
pub fn analyse(image: PathBuf) -> Analysis {
    let db = machines::load_osinfo();
    let host = machines::host();
    let identity = iso::read_identity(&image);
    let detection = identity
        .as_ref()
        .and_then(|identity| db.recognise(identity, Architecture::host()));
    let architecture = detection
        .as_ref()
        .map(|d| d.architecture)
        .unwrap_or(Architecture::host());
    let os = detection.as_ref().map(|d| d.os);
    Analysis {
        os_id: os.map(|os| os.id.clone()),
        os_name: os.map(|os| os.name.clone()),
        architecture,
        defaults: defaults::defaults(&db, os, architecture, host),
    }
}

struct Form {
    dialog: adw::Dialog,
    navigation: adw::NavigationView,
    image: RefCell<Option<PathBuf>>,
    folder: RefCell<PathBuf>,
    os_id: RefCell<Option<String>>,
    architecture: RefCell<Architecture>,
    name: adw::EntryRow,
    os_row: adw::ActionRow,
    arch_banner: adw::Banner,
    cores: adw::SpinRow,
    memory: adw::SpinRow,
    disk: adw::SpinRow,
    uefi: adw::SwitchRow,
    secure_boot: adw::SwitchRow,
    tpm: adw::SwitchRow,
    folder_row: adw::ActionRow,
    create: gtk::Button,
}

pub fn present(window: &HostelWindow) {
    let host = machines::host();

    // Page 1: the image
    let choose = gtk::Button::builder()
        .label(gettext("_Choose Installation Image…"))
        .use_underline(true)
        .halign(gtk::Align::Center)
        .build();
    choose.add_css_class("pill");
    choose.add_css_class("suggested-action");
    let start = adw::StatusPage::builder()
        .icon_name("media-optical-symbolic")
        .title(gettext("Installation Image"))
        .description(gettext(
            "Choose the ISO file of the operating system you want to install. Hostel recognises the system and suggests suitable settings.",
        ))
        .child(&choose)
        .build();
    let start_page = adw::NavigationPage::builder()
        .title(gettext("New Virtual Machine"))
        .child(&with_header(&start, None))
        .build();

    // Page 2: the settings
    let name = adw::EntryRow::builder().title(gettext("Name")).build();
    let os_row = adw::ActionRow::builder()
        .title(gettext("Operating System"))
        .build();
    os_row.add_css_class("property");
    let arch_banner = adw::Banner::builder().revealed(false).build();

    let cores = spin_row(
        &gettext("Processor Cores"),
        1.0,
        host.cpus.max(1) as f64,
        1.0,
    );
    let memory = spin_row(
        &gettext("Memory (GB)"),
        1.0,
        (host.memory_bytes / GIB).max(1) as f64,
        1.0,
    );
    let disk = spin_row(&gettext("Disk Size (GB)"), 8.0, 4096.0, 8.0);
    disk.set_subtitle(&gettext("Takes only the space the system actually uses"));

    let uefi = adw::SwitchRow::builder()
        .title(gettext("UEFI Firmware"))
        .subtitle(gettext("Off: classic BIOS, for older systems"))
        .build();
    let secure_boot = adw::SwitchRow::builder()
        .title(gettext("Secure Boot"))
        .build();
    let tpm = adw::SwitchRow::builder()
        .title(gettext("TPM 2.0"))
        .subtitle(gettext("Needed by Windows 11"))
        .build();
    uefi.bind_property("active", &secure_boot, "sensitive")
        .sync_create()
        .build();

    let folder_row = adw::ActionRow::builder()
        .title(gettext("Location"))
        .activatable(true)
        .build();
    folder_row.add_css_class("property");
    folder_row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));

    let general = adw::PreferencesGroup::new();
    general.add(&name);
    general.add(&os_row);
    let resources = adw::PreferencesGroup::builder()
        .title(gettext("Resources"))
        .build();
    resources.add(&cores);
    resources.add(&memory);
    resources.add(&disk);
    let firmware = adw::PreferencesGroup::builder()
        .title(gettext("Firmware"))
        .build();
    firmware.add(&uefi);
    firmware.add(&secure_boot);
    firmware.add(&tpm);
    let storage = adw::PreferencesGroup::builder()
        .title(gettext("Storage"))
        .build();
    storage.add(&folder_row);

    let preferences = adw::PreferencesPage::new();
    preferences.add(&general);
    preferences.add(&resources);
    preferences.add(&firmware);
    preferences.add(&storage);

    let create = gtk::Button::builder()
        .label(gettext("_Create"))
        .use_underline(true)
        .build();
    create.add_css_class("suggested-action");
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&arch_banner);
    content.append(&preferences);
    let settings_page = adw::NavigationPage::builder()
        .title(gettext("Settings"))
        .tag("settings")
        .child(&with_header(&content, Some(&create)))
        .build();

    let navigation = adw::NavigationView::new();
    navigation.add(&start_page);

    let dialog = adw::Dialog::builder()
        .title(gettext("New Virtual Machine"))
        .content_width(520)
        .content_height(640)
        .child(&navigation)
        .build();

    let form = Rc::new(Form {
        dialog,
        navigation,
        image: RefCell::new(None),
        folder: RefCell::new(machines::default_machines_dir()),
        os_id: RefCell::new(None),
        architecture: RefCell::new(Architecture::host()),
        name,
        os_row,
        arch_banner,
        cores,
        memory,
        disk,
        uefi,
        secure_boot,
        tpm,
        folder_row,
        create,
    });
    form.update_folder_row();

    {
        let form = form.clone();
        choose.connect_clicked(move |button| {
            let filter = gtk::FileFilter::new();
            filter.set_name(Some(&gettext("Installation Images")));
            filter.add_suffix("iso");
            filter.add_mime_type("application/x-cd-image");
            let filters = gio::ListStore::new::<gtk::FileFilter>();
            filters.append(&filter);
            let chooser = gtk::FileDialog::builder()
                .title(gettext("Choose Installation Image"))
                .filters(&filters)
                .default_filter(&filter)
                .build();
            let root = button.root().and_downcast::<gtk::Window>();
            let form = form.clone();
            let settings_page = settings_page.clone();
            chooser.open(root.as_ref(), gio::Cancellable::NONE, move |result| {
                if let Some(path) = result.ok().and_then(|file| file.path()) {
                    form.image_chosen(path, settings_page.clone());
                }
            });
        });
    }
    {
        let form = form.clone();
        form.folder_row.clone().connect_activated(move |row| {
            let chooser = gtk::FileDialog::builder()
                .title(gettext("Choose Location"))
                .initial_folder(&gio::File::for_path(&*form.folder.borrow()))
                .build();
            let root = row.root().and_downcast::<gtk::Window>();
            let form = form.clone();
            chooser.select_folder(root.as_ref(), gio::Cancellable::NONE, move |result| {
                if let Some(path) = result.ok().and_then(|file| file.path()) {
                    form.folder.replace(path);
                    form.update_folder_row();
                }
            });
        });
    }
    {
        let form = form.clone();
        let window = window.downgrade();
        form.create.clone().connect_clicked(move |_| {
            if let Some(window) = window.upgrade() {
                form.create_machine(&window);
            }
        });
    }
    {
        let form = form.clone();
        form.name
            .clone()
            .connect_changed(move |_| form.update_valid());
    }

    form.dialog.present(Some(window));
}

fn with_header(content: &impl IsA<gtk::Widget>, end: Option<&gtk::Button>) -> adw::ToolbarView {
    let header = adw::HeaderBar::new();
    if let Some(end) = end {
        header.pack_end(end);
    }
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(content));
    toolbar
}

fn spin_row(title: &str, min: f64, max: f64, step: f64) -> adw::SpinRow {
    adw::SpinRow::builder()
        .title(title)
        .adjustment(&gtk::Adjustment::new(
            min,
            min,
            max.max(min),
            step,
            step * 4.0,
            0.0,
        ))
        .numeric(true)
        .build()
}

impl Form {
    fn update_folder_row(&self) {
        let folder = self.folder.borrow();
        let subtitle = if *folder == machines::default_machines_dir() {
            gettext("Hostel’s folder")
        } else {
            folder.display().to_string()
        };
        self.folder_row.set_subtitle(&subtitle);
    }

    fn update_valid(&self) {
        self.create
            .set_sensitive(!self.name.text().trim().is_empty());
    }

    fn image_chosen(self: &Rc<Self>, image: PathBuf, settings_page: adw::NavigationPage) {
        self.image.replace(Some(image.clone()));
        let form = self.clone();
        glib::spawn_future_local(async move {
            let Ok(analysis) = gio::spawn_blocking(move || analyse(image)).await else {
                return;
            };
            form.apply(&analysis);
            form.navigation.push(&settings_page);
            form.name.grab_focus();
        });
    }

    fn apply(&self, analysis: &Analysis) {
        let unknown = gettext("Unknown");
        let os_name = analysis.os_name.clone().unwrap_or_else(|| unknown.clone());
        self.name.set_text(
            analysis
                .os_name
                .as_deref()
                .unwrap_or(&gettext("New Virtual Machine")),
        );
        self.os_row.set_subtitle(&os_name);
        self.os_id.replace(analysis.os_id.clone());
        self.architecture.replace(analysis.architecture);

        let foreign = analysis.architecture != Architecture::host();
        self.arch_banner.set_title(&fill(
            gettext("This image is for {arch} and cannot run on this computer."),
            &[("arch", analysis.architecture.as_str())],
        ));
        self.arch_banner.set_revealed(foreign);
        self.create.set_sensitive(!foreign);

        let d = &analysis.defaults;
        self.cores.set_value(d.cores as f64);
        self.memory.set_value((d.memory_mib as f64 / 1024.0).ceil());
        self.disk.set_value((d.disk_bytes / GIB) as f64);
        self.uefi.set_active(d.firmware == FirmwareType::Uefi);
        self.secure_boot.set_active(d.secure_boot);
        self.tpm.set_active(d.tpm);
    }

    fn config(&self) -> MachineConfig {
        let architecture = *self.architecture.borrow();
        let mut config = MachineConfig::new(
            &machines::new_id(),
            self.name.text().trim(),
            &machines::now(),
            architecture,
            &machines::new_mac(),
        );
        let db_os = self.os_id.borrow().clone().and_then(|id| {
            let db = machines::load_osinfo();
            db.get(&id).cloned()
        });
        let defaults = Defaults {
            cores: self.cores.value() as u32,
            memory_mib: self.memory.value() as u64 * 1024,
            disk_bytes: self.disk.value() as u64 * GIB,
            firmware: if self.uefi.is_active() {
                FirmwareType::Uefi
            } else {
                FirmwareType::Bios
            },
            secure_boot: self.uefi.is_active() && self.secure_boot.is_active(),
            tpm: self.tpm.is_active(),
        };
        config.apply_defaults(db_os.as_ref(), &defaults);
        if let Some(image) = self.image.borrow().as_ref() {
            config.add_installer(&image.to_string_lossy());
        }
        config
    }

    fn create_machine(self: &Rc<Self>, window: &HostelWindow) {
        let config = self.config();
        if let Some(error) = validate(&config).first() {
            window.toast(&crate::machine_list::config_error_text(error));
            return;
        }
        self.create.set_sensitive(false);
        let folder = self.folder.borrow().clone();
        let form = self.clone();
        let window = window.downgrade();
        glib::spawn_future_local(async move {
            let id = config.id.clone();
            let result = gio::spawn_blocking(move || machines::create(&config, &folder))
                .await
                .unwrap_or_else(|_| Err(gettext("The operation failed unexpectedly.")));
            let Some(window) = window.upgrade() else {
                return;
            };
            match result {
                Ok(_) => {
                    form.dialog.close();
                    window.reload_machines_then_open(&id);
                }
                Err(message) => {
                    form.create.set_sensitive(true);
                    window.toast(&message);
                }
            }
        });
    }
}
