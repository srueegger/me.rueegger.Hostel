// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! `hostel --test-guest <iso>`: creates and starts a machine for an
//! installation image exactly as the assistant suggests it, without a window
//! and without adding it to the library; for a `.hostel` package it starts
//! that machine as it is. `scripts/guest-test.sh` uses it to
//! check real guests with the Flatpak. Output is for scripts and developers,
//! not translated on purpose.

use std::path::Path;

use hostel_core::config::{MachineConfig, SharedFolder, validate};
use hostel_core::libvirt_xml::domain_name;

use hostel_core::shared_folder;
use hostel_core::transfer::{self as core, EXTENSION, Progress};

use super::{runtime, snapshots, transfer};

/// The configuration the assistant suggests for `image`.
fn suggested(image: &Path) -> MachineConfig {
    let analysis = crate::new_machine::analyse(image.to_path_buf());
    let db = super::load_osinfo();
    let os = analysis.os_id.as_deref().and_then(|id| db.get(id));
    let mut config = MachineConfig::new(
        &super::new_id(),
        analysis.os_name.as_deref().unwrap_or("Test"),
        &super::now(),
        analysis.architecture,
        &super::new_mac(),
    );
    config.apply_defaults(os, &analysis.defaults);
    config.add_installer(&image.to_string_lossy());
    config
}

fn create_and_start(image: &Path, folder: &Path) -> Result<MachineConfig, String> {
    let image = image.canonicalize().map_err(|e| e.to_string())?;
    if image.is_dir() {
        runtime::start(&image)?;
        return hostel_core::config::load(&image).map_err(|e| e.to_string());
    }
    let config = suggested(&image);
    if let Some(error) = validate(&config).first() {
        return Err(format!("{error:?}"));
    }
    // A library of its own, next to the package
    let package = super::create_in(&config, folder, &folder.join("library"))?;
    runtime::start(&package)?;
    Ok(config)
}

/// Returns the exit code; prints the libvirt domain as `domain=<name>`.
pub fn run(image: &Path) -> u8 {
    let folder = match std::env::current_dir() {
        Ok(folder) => folder,
        Err(error) => {
            eprintln!("{error}");
            return 1;
        }
    };
    match create_and_start(image, &folder) {
        Ok(config) => {
            println!("os={}", config.os.as_ref().map_or("-", |os| os.id.as_str()));
            println!(
                "cores={} memory_mib={} firmware={:?} secure_boot={} tpm={}",
                config.cpu.cores,
                config.memory.mib,
                config.firmware.kind,
                config.firmware.secure_boot,
                config.tpm.enabled
            );
            println!("domain={}", domain_name(&config));
            0
        }
        Err(message) => {
            eprintln!("{message}");
            1
        }
    }
}

fn report(result: Result<String, String>) -> u8 {
    match result {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(message) => {
            eprintln!("{message}");
            1
        }
    }
}

/// `--test-snapshot`: like the button in the snapshots dialog.
pub fn take_snapshot(package: &Path) -> u8 {
    report(snapshots::take(package, "Test").map(|()| "snapshot taken".into()))
}

/// `--test-tools`: also tells whether Hostel sees an installed system.
pub fn insert_tools(package: &Path) -> u8 {
    report(
        hostel_core::config::load(package)
            .map_err(|e| e.to_string())
            .and_then(|config| {
                let from_disk = runtime::runs_from_disk(&config);
                runtime::insert_tools_cd(&config, package, &crate::guest_tools::windows_cd())?;
                Ok(format!("tools inserted, installed system: {from_disk}"))
            }),
    )
}

/// `--test-restore`
pub fn restore_newest(package: &Path) -> u8 {
    report(snapshots::list(package).and_then(|all| {
        let newest = all.last().ok_or("There is no snapshot")?;
        snapshots::restore(package, &newest.id).map(|restored| format!("restored: {restored:?}"))
    }))
}

/// `--test-share`
pub fn share(package: &Path) -> u8 {
    let path = std::env::var("HOSTEL_TEST_FOLDER").unwrap_or_default();
    let result = hostel_core::config::load(package)
        .map_err(|e| e.to_string())
        .and_then(|mut config| {
            config.integrations.shared_folders = vec![SharedFolder {
                tag: shared_folder::TAG.into(),
                enabled: !path.is_empty(),
                path: path.clone(),
                read_only: std::env::var_os("HOSTEL_TEST_READ_ONLY").is_some(),
                extra: Default::default(),
            }];
            hostel_core::config::save(package, &config).map_err(|e| e.to_string())?;
            runtime::update_shared_folder(&config).map_err(|e| format!("{e:?}"))
        });
    report(result.map(|()| format!("shared: {path}")))
}

/// `--test-export`
pub fn export(package: &Path) -> u8 {
    let target = package.with_extension(EXTENSION);
    report(
        transfer::export(package, true, &target, &Progress::default())
            .map(|()| format!("exported: {}", target.display()))
            .map_err(|e| e.to_string()),
    )
}

/// `--test-import`: with a library of its own in the current folder.
pub fn import(file: &Path) -> u8 {
    let result = std::env::current_dir()
        .map_err(|e| e.to_string())
        .and_then(|folder| {
            let name = core::summary(file).map_err(|e| e.to_string())?.config.name;
            let data = folder.join("library");
            transfer::import_in(file, &name, &folder, &data, &Progress::default())
                .map_err(|e| e.to_string())
        });
    report(result.map(|id| format!("imported: {id}")))
}

#[cfg(test)]
mod tests {
    use hostel_core::config::BootEntry;

    use super::*;

    #[test]
    fn suggests_a_valid_machine_that_boots_the_image() {
        let image = std::env::temp_dir().join(format!("hostel-guest-{}.iso", std::process::id()));
        std::fs::write(&image, b"not an image").unwrap();
        let config = suggested(&image);
        std::fs::remove_file(&image).unwrap();
        assert!(validate(&config).is_empty());
        assert_eq!(config.media.len(), 1);
        // The empty disk first: after the installation it starts by itself
        assert_eq!(
            config.boot_order,
            [
                BootEntry::Disk("system".into()),
                BootEntry::Media("installer".into())
            ]
        );
    }
}
