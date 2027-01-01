// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The advanced settings of a (stopped) virtual machine. Changes are saved
//! to `config.json` when the dialog closes and take effect at the next start.
//! While the machine runs, only the shared folder can change.

use adw::prelude::*;
use gettextrs::gettext;
use gtk::{gio, glib};
use hostel_core::config::{
    Architecture, BootEntry, FirmwareType, LibvirtConnection, MachineConfig, NetworkMode,
    Resolution, validate,
};

use crate::machines::runtime::{self, ShareError};
use crate::machines::{self, Machine};
use crate::shared_folder;
use crate::window::HostelWindow;

const GIB: u64 = 1024 * 1024 * 1024;

fn spin_row(title: &str, value: f64, min: f64, max: f64, step: f64) -> adw::SpinRow {
    let row = adw::SpinRow::builder()
        .title(title)
        .adjustment(&gtk::Adjustment::new(
            value,
            min,
            max.max(min).max(value),
            step,
            step * 4.0,
            0.0,
        ))
        .numeric(true)
        .build();
    row.set_value(value);
    row
}

fn combo_row(title: &str, items: &[String], selected: u32) -> adw::ComboRow {
    let model = gtk::StringList::new(&items.iter().map(String::as_str).collect::<Vec<_>>());
    adw::ComboRow::builder()
        .title(title)
        .model(&model)
        .selected(selected)
        .build()
}

pub fn present(window: &HostelWindow, machine: Machine, running: bool) {
    let Ok(config) = machine.config.clone() else {
        return;
    };
    if running {
        present_running(window, machine, config);
        return;
    }
    let host = machines::host();
    let disk_gib = config
        .disks
        .first()
        .map(|d| d.size_bytes / GIB)
        .unwrap_or(0);

    // General
    let name = adw::EntryRow::builder()
        .title(gettext("Name"))
        .text(&config.name)
        .build();
    let general = adw::PreferencesGroup::new();
    general.add(&name);
    if let Some(os) = &config.os {
        let os_row = adw::ActionRow::builder()
            .title(gettext("Operating System"))
            .subtitle(&os.name)
            .build();
        os_row.add_css_class("property");
        general.add(&os_row);
    }

    // System
    let cores = spin_row(
        &gettext("Processor Cores"),
        config.cpu.cores as f64,
        1.0,
        host.cpus as f64,
        1.0,
    );
    let memory = spin_row(
        &gettext("Memory (GB)"),
        (config.memory.mib as f64 / 1024.0).max(1.0),
        1.0,
        (host.memory_bytes / GIB) as f64,
        1.0,
    );
    let disk = spin_row(
        &gettext("Disk Size (GB)"),
        disk_gib as f64,
        disk_gib as f64,
        4096.0,
        8.0,
    );
    disk.set_subtitle(&gettext(
        "Can only grow; enlarge the partition in the guest afterwards",
    ));
    let system = adw::PreferencesGroup::builder()
        .title(gettext("System"))
        .build();
    system.add(&cores);
    system.add(&memory);
    system.add(&disk);

    // Firmware
    let uefi = adw::SwitchRow::builder()
        .title(gettext("UEFI Firmware"))
        .subtitle(gettext("Off: classic BIOS, for older systems"))
        .active(config.firmware.kind == FirmwareType::Uefi)
        .build();
    let secure_boot = adw::SwitchRow::builder()
        .title(gettext("Secure Boot"))
        .active(config.firmware.secure_boot)
        .build();
    uefi.bind_property("active", &secure_boot, "sensitive")
        .sync_create()
        .build();
    let tpm = adw::SwitchRow::builder()
        .title(gettext("TPM 2.0"))
        .subtitle(gettext("Needed by Windows 11"))
        .active(config.tpm.enabled)
        .build();
    let firmware = adw::PreferencesGroup::builder()
        .title(gettext("Firmware"))
        .build();
    firmware.add(&uefi);
    firmware.add(&secure_boot);
    firmware.add(&tpm);

    // Boot
    let boot = adw::PreferencesGroup::builder()
        .title(gettext("Boot"))
        .build();
    let has_media = !config.media.is_empty();
    let media_first = adw::SwitchRow::builder()
        .title(gettext("Start From Installation Image"))
        .subtitle(gettext(
            "Otherwise the image is only used while the disk is empty",
        ))
        .active(matches!(
            config.boot_order.first(),
            Some(BootEntry::Media(_))
        ))
        .sensitive(has_media)
        .build();
    let remove_media = adw::SwitchRow::builder()
        .title(gettext("Remove Installation Image"))
        .subtitle(gettext(
            "After the installation, the image is no longer needed",
        ))
        .sensitive(has_media)
        .build();
    remove_media
        .bind_property("active", &media_first, "sensitive")
        .transform_to(|_, active: bool| Some(!active))
        .build();
    boot.add(&media_first);
    boot.add(&remove_media);

    // Network
    let modes = [
        gettext("Shared with the computer (NAT)"),
        gettext("Bridged"),
        gettext("None"),
    ];
    let mode_index = match config.network.mode {
        NetworkMode::Nat => 0,
        NetworkMode::Bridged => 1,
        NetworkMode::None => 2,
    };
    let network_mode = combo_row(&gettext("Network"), &modes, mode_index);
    let bridge = adw::EntryRow::builder()
        .title(gettext("Bridge"))
        .text(config.network.bridge.clone().unwrap_or_default())
        .build();
    network_mode
        .bind_property("selected", &bridge, "visible")
        .transform_to(|_, selected: u32| Some(selected == 1))
        .sync_create()
        .build();
    let connections = [
        gettext("Hostel (for your account)"),
        gettext("System service (libvirt)"),
    ];
    let connection = combo_row(
        &gettext("Run With"),
        &connections,
        match config.linux.connection {
            LibvirtConnection::Session => 0,
            LibvirtConnection::System => 1,
        },
    );
    connection.set_subtitle(&gettext("Bridged networking needs the system service"));
    let network = adw::PreferencesGroup::builder()
        .title(gettext("Network"))
        .build();
    network.add(&network_mode);
    network.add(&bridge);
    network.add(&connection);

    // Display and integration
    let auto_resize = adw::SwitchRow::builder()
        .title(gettext("Adjust Resolution to Window"))
        .active(config.integrations.auto_resize && config.display.resolution == Resolution::Auto)
        .build();
    let clipboard = adw::SwitchRow::builder()
        .title(gettext("Shared Clipboard"))
        .active(config.integrations.clipboard)
        .build();
    let microphone = adw::SwitchRow::builder()
        .title(gettext("Microphone"))
        .subtitle(gettext("The guest can record sound"))
        .active(config.integrations.microphone)
        .build();
    let sound = adw::PreferencesGroup::builder()
        .title(gettext("Sound"))
        .visible(config.architecture == Architecture::X86_64)
        .build();
    sound.add(&microphone);
    let integration = adw::PreferencesGroup::builder()
        .title(gettext("Display and Integration"))
        .description(gettext(
            "The resolution and the clipboard need the guest tools (spice-vdagent)",
        ))
        .build();
    integration.add(&auto_resize);
    integration.add(&clipboard);
    let offer_tools = adw::SwitchRow::builder()
        .title(gettext("Offer Guest Tools"))
        .subtitle(gettext("Asks when they are missing in the virtual machine"))
        .active(config.integrations.offer_tools)
        .visible(crate::guest_tools::available(&config))
        .build();
    integration.add(&offer_tools);

    let folder = shared_folder::Form::new(&config);

    let page = adw::PreferencesPage::new();
    for group in [
        &general,
        &system,
        &firmware,
        &boot,
        &network,
        &integration,
        &folder.group,
        &sound,
    ] {
        page.add(group);
    }
    let dialog = adw::PreferencesDialog::builder()
        .title(gettext("Settings"))
        .search_enabled(false)
        .build();
    dialog.add(&page);

    let window_weak = window.downgrade();
    dialog.connect_closed(move |_| {
        let Some(window) = window_weak.upgrade() else {
            return;
        };
        let mut changed = config.clone();
        changed.name = name.text().trim().to_string();
        changed.cpu.cores = cores.value() as u32;
        changed.memory.mib = memory.value() as u64 * 1024;
        let new_disk_bytes = disk.value() as u64 * GIB;
        let grow = config
            .disks
            .first()
            .is_some_and(|d| new_disk_bytes > d.size_bytes);
        if let Some(first) = changed.disks.first_mut() {
            first.size_bytes = first.size_bytes.max(new_disk_bytes);
        }
        changed.firmware.kind = if uefi.is_active() {
            FirmwareType::Uefi
        } else {
            FirmwareType::Bios
        };
        changed.firmware.secure_boot = uefi.is_active() && secure_boot.is_active();
        changed.tpm.enabled = tpm.is_active();

        let disks: Vec<BootEntry> = changed
            .disks
            .iter()
            .map(|d| BootEntry::Disk(d.id.clone()))
            .collect();
        if remove_media.is_active() {
            changed.media.clear();
            changed.boot_order = disks;
        } else if has_media {
            let media: Vec<BootEntry> = changed
                .media
                .iter()
                .map(|m| BootEntry::Media(m.id.clone()))
                .collect();
            changed.boot_order = if media_first.is_active() {
                media.into_iter().chain(disks).collect()
            } else {
                disks.into_iter().chain(media).collect()
            };
        }

        changed.network.mode = match network_mode.selected() {
            1 => NetworkMode::Bridged,
            2 => NetworkMode::None,
            _ => NetworkMode::Nat,
        };
        let bridge_name = bridge.text().trim().to_string();
        changed.network.bridge = (!bridge_name.is_empty()).then_some(bridge_name);
        changed.linux.connection = if connection.selected() == 1 {
            LibvirtConnection::System
        } else {
            LibvirtConnection::Session
        };
        changed.integrations.auto_resize = auto_resize.is_active();
        changed.display.resolution = Resolution::Auto;
        changed.integrations.offer_tools = offer_tools.is_active();
        changed.integrations.microphone = microphone.is_active();
        changed.integrations.clipboard = clipboard.is_active();

        folder.apply(&mut changed);

        if changed == config {
            return;
        }
        if let Some(error) = validate(&changed).first() {
            window.toast(&crate::machine_list::config_error_text(error));
            return;
        }
        let machine = machine.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                if grow && let Some(first) = changed.disks.first() {
                    machines::grow_disk(&machine.package.join(&first.file), first.size_bytes)?;
                }
                machines::save(&machine, &changed)
            })
            .await
            .unwrap_or_else(|_| Err(gettext("The operation failed unexpectedly.")));
            match result {
                Ok(()) => window.reload_machines(),
                Err(message) => window.toast(&message),
            }
        });
    });

    dialog.present(Some(window));
}

fn present_running(window: &HostelWindow, machine: Machine, config: MachineConfig) {
    let folder = shared_folder::Form::new(&config);
    let page = adw::PreferencesPage::new();
    page.set_description(&gettext(
        "Switch the virtual machine off to change the other settings.",
    ));
    page.add(&folder.group);
    let dialog = adw::PreferencesDialog::builder()
        .title(gettext("Settings"))
        .search_enabled(false)
        .content_height(520)
        .build();
    dialog.add(&page);
    let window_weak = window.downgrade();
    dialog.connect_closed(move |_| {
        let Some(window) = window_weak.upgrade() else {
            return;
        };
        let mut changed = config.clone();
        folder.apply(&mut changed);
        if changed == config {
            return;
        }
        let machine = machine.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                machines::save(&machine, &changed).map_err(ShareError::Failed)?;
                runtime::update_shared_folder(&changed)
            })
            .await
            .unwrap_or_else(|_| {
                Err(ShareError::Failed(gettext(
                    "The operation failed unexpectedly.",
                )))
            });
            window.reload_machines();
            if let Err(error) = result {
                window.show_share_error(&error);
            }
        });
    });
    dialog.present(Some(window));
}
