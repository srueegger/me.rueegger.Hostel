// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Exporting a machine into one file and importing it (blocking calls). The
//! file format and the checks are in `hostel_core::transfer`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use hostel_core::config::{self, library::Library};
use hostel_core::system_check::linux::Probe;
use hostel_core::transfer::{self as core, Identity, Progress, Replacement, TransferError};

use super::runtime::{self, State};

/// Work in progress, in the folder of the result; removed at the end.
const EXPORT_PREFIX: &str = ".hostel-export-";
const IMPORT_PREFIX: &str = ".hostel-import-";

fn io(text: impl std::fmt::Display) -> TransferError {
    TransferError::Io(text.to_string())
}

/// A folder for work in progress. Hostel runs once: whatever is there from
/// before is of an interrupted run.
struct Workspace(PathBuf);

impl Workspace {
    fn new(parent: &Path, prefix: &str) -> Result<Workspace, TransferError> {
        for entry in fs::read_dir(parent)?.flatten() {
            if entry.file_name().to_string_lossy().starts_with(prefix) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
        let path = parent.join(format!("{prefix}{}", super::new_id()));
        fs::create_dir(&path)?;
        Ok(Workspace(path))
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Exports the machine in `package` to `target`.
pub fn export(
    package: &Path,
    snapshots: bool,
    target: &Path,
    progress: &Progress,
) -> Result<(), TransferError> {
    let machine = config::load(package).map_err(io)?;
    if runtime::state(&machine).map_err(io)? != State::Stopped {
        return Err(io("The virtual machine is running"));
    }
    super::snapshots::clean_up(package).map_err(io)?;
    export_stopped(package, snapshots, target, progress)
}

fn export_stopped(
    package: &Path,
    snapshots: bool,
    target: &Path,
    progress: &Progress,
) -> Result<(), TransferError> {
    let machine = config::load(package).map_err(io)?;
    if snapshots {
        return core::pack(package, None, target, progress);
    }
    // Without a base the disks stand on their own already.
    if machine.snapshot.is_none() && machine.disks.iter().all(is_qcow2) {
        let flat: Vec<Replacement> = machine
            .disks
            .iter()
            .map(|disk| Replacement {
                disk: disk.id.clone(),
                file: package.join(&disk.file),
            })
            .collect();
        return core::pack(package, Some(&flat), target, progress);
    }
    let workspace = Workspace::new(package, EXPORT_PREFIX)?;
    let mut flat = Vec::new();
    // Roughly what the new files take; enough for the bar to move.
    let estimate: u64 = fs::read_dir(package.join("disks"))?
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .map(|metadata| metadata.len())
        .sum();
    progress.set_total(estimate);
    let mut before = 0;
    for (index, disk) in machine.disks.iter().enumerate() {
        let file = workspace.0.join(format!("{index}.qcow2"));
        let format = if is_qcow2(disk) { "qcow2" } else { "raw" };
        flatten(&package.join(&disk.file), format, &file, progress, before)?;
        before += fs::metadata(&file)?.len();
        flat.push(Replacement {
            disk: disk.id.clone(),
            file,
        });
    }
    core::pack(package, Some(&flat), target, progress)
}

fn is_qcow2(disk: &config::Disk) -> bool {
    disk.format == config::DiskFormat::Qcow2
}

/// Writes a disk and everything it is based on into one new file.
fn flatten(
    disk: &Path,
    format: &str,
    target: &Path,
    progress: &Progress,
    before: u64,
) -> Result<(), TransferError> {
    let log = target.with_extension("log");
    let mut child = Command::new("qemu-img")
        .args(["convert", "-q", "-f", format, "-O", "qcow2"])
        .arg(disk)
        .arg(target)
        .stdin(Stdio::null())
        .stderr(fs::File::create(&log)?)
        .spawn()
        .map_err(|error| io(format!("qemu-img: {error}")))?;
    loop {
        if let Some(status) = child.try_wait()? {
            if status.success() {
                return Ok(());
            }
            let text = fs::read_to_string(&log).unwrap_or_default();
            return Err(if text.contains("No space left") {
                TransferError::NoSpace
            } else {
                io(text.trim())
            });
        }
        if progress.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(TransferError::Cancelled);
        }
        let written = fs::metadata(target).map_or(0, |metadata| metadata.len());
        progress.set_done(before + written);
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Free bytes where `folder` is or will be.
pub fn free_bytes(folder: &Path) -> Option<u64> {
    Probe::free_bytes(folder)
}

/// Whether the machine `id` exists here already: an import becomes a copy.
pub fn is_known(id: &str) -> bool {
    Library::load(&super::data_dir()).is_ok_and(|l| l.machines.iter().any(|m| m.id == id))
}

/// Imports `file` into a new package in `folder`; returns the machine's id.
pub fn import(
    file: &Path,
    name: &str,
    folder: &Path,
    progress: &Progress,
) -> Result<String, TransferError> {
    import_in(file, name, folder, &super::data_dir(), progress)
}

pub(super) fn import_in(
    file: &Path,
    name: &str,
    folder: &Path,
    data: &Path,
    progress: &Progress,
) -> Result<String, TransferError> {
    let summary = core::summary(file)?;
    fs::create_dir_all(folder)?;
    if free_bytes(folder).is_some_and(|free| free < summary.manifest.disk_bytes) {
        return Err(TransferError::NoSpace);
    }
    let workspace = Workspace::new(folder, IMPORT_PREFIX)?;
    core::unpack(file, &workspace.0, progress)?;

    let mut library = Library::load(data).map_err(io)?;
    let identity = library
        .machines
        .iter()
        .any(|machine| machine.id == summary.config.id)
        .then(|| Identity {
            id: super::new_id(),
            mac: super::new_mac(),
        });
    let machine = core::adopt(&workspace.0, name, identity.as_ref())?;
    let package = folder.join(config::package_name(name, |candidate| {
        folder.join(candidate).exists()
    }));
    fs::rename(&workspace.0, &package)?;
    library.add(data, &machine.id, &package);
    if let Err(error) = library.save(data) {
        let _ = fs::remove_dir_all(&package);
        return Err(error.into());
    }
    Ok(machine.id)
}

#[cfg(test)]
mod tests {
    use hostel_core::config::{Architecture, MachineConfig};

    use super::*;

    const SIZE: u64 = 64 * 1024 * 1024;

    fn lab(name: &str) -> Option<PathBuf> {
        if Command::new("qemu-img").arg("--version").output().is_err() {
            assert!(
                std::env::var_os("HOSTEL_REQUIRE_UI_TESTS").is_none(),
                "qemu-img is required for this test"
            );
            return None;
        }
        let lab =
            std::env::temp_dir().join(format!("hostel-transfer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&lab);
        Some(lab)
    }

    fn qemu_io(disk: &Path, command: &str) -> String {
        let output = Command::new("qemu-io")
            .args(["-f", "qcow2", "-c", command])
            .arg(disk)
            .output()
            .unwrap();
        String::from_utf8_lossy(&output.stdout).into_owned()
            + &String::from_utf8_lossy(&output.stderr)
    }

    fn write(package: &Path, mib: u32, value: u8) {
        let config = config::load(package).unwrap();
        let command = format!("write -q -P {value} {mib}M 64k");
        assert_eq!(qemu_io(&package.join(&config.disks[0].file), &command), "");
    }

    fn holds(package: &Path, mib: u32, value: u8) -> bool {
        let config = config::load(package).unwrap();
        let command = format!("read -P {value} {mib}M 64k");
        let text = qemu_io(&package.join(&config.disks[0].file), &command);
        assert!(text.contains("read 65536/65536"), "{text}");
        !text.contains("Pattern verification failed")
    }

    /// A machine whose disk has changed since its only snapshot.
    fn machine(lab: &Path) -> PathBuf {
        let mut config = MachineConfig::new(
            &super::super::new_id(),
            "Lab",
            "now",
            Architecture::host(),
            "52:54:00:00:00:01",
        );
        config.disks[0].size_bytes = SIZE;
        let package =
            super::super::create_in(&config, &lab.join("machines"), &lab.join("data")).unwrap();
        write(&package, 1, 1);
        super::super::snapshots::take_stopped(&package, "Before").unwrap();
        write(&package, 2, 2);
        package
    }

    fn package_of(data: &Path, id: &str) -> PathBuf {
        let library = Library::load(data).unwrap();
        let entry = library.machines.iter().find(|m| m.id == id).unwrap();
        Library::resolve(data, entry)
    }

    fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn export_and_import_with_snapshots() {
        let Some(lab) = lab("full") else { return };
        let (package, file) = (machine(&lab), lab.join("Lab.hostel-export"));
        export_stopped(&package, true, &file, &Progress::default()).unwrap();

        // Here the machine exists already: the import is a copy
        let (folder, data) = (lab.join("machines"), lab.join("data"));
        let id = import_in(&file, "Lab", &folder, &data, &Progress::default()).unwrap();
        let original = config::load(&package).unwrap();
        let copy = package_of(&data, &id);
        assert_eq!(copy.file_name().unwrap(), "Lab 2.hostel");
        let config = config::load(&copy).unwrap();
        assert_ne!(config.id, original.id);
        assert_ne!(config.network.mac, original.network.mac);
        assert!(holds(&copy, 1, 1) && holds(&copy, 2, 2));

        // Its snapshot works and keeps the new identity
        let snapshots = super::super::snapshots::list(&copy).unwrap();
        assert_eq!(snapshots[0].name, "Before");
        super::super::snapshots::restore_stopped(&copy, &snapshots[0].id).unwrap();
        assert!(holds(&copy, 1, 1) && holds(&copy, 2, 0));
        assert_eq!(config::load(&copy).unwrap().id, config.id);
        assert!(holds(&package, 2, 2));

        // On another computer it stays the same machine
        let data = lab.join("elsewhere");
        let id = import_in(&file, "Moved", &data, &data, &Progress::default()).unwrap();
        assert_eq!(id, original.id);
        assert_eq!(names(&data), ["Moved.hostel", "library.json"]);
        fs::remove_dir_all(&lab).unwrap();
    }

    #[test]
    fn export_without_snapshots_is_one_disk() {
        let Some(lab) = lab("flat") else { return };
        let (package, file) = (machine(&lab), lab.join("Lab.hostel-export"));
        let before = names(&package);
        export_stopped(&package, false, &file, &Progress::default()).unwrap();
        assert_eq!(names(&package), before);

        let data = lab.join("elsewhere");
        let id = import_in(&file, "Lab", &data, &data, &Progress::default()).unwrap();
        let imported = package_of(&data, &id);
        assert!(holds(&imported, 1, 1) && holds(&imported, 2, 2));
        assert_eq!(names(&imported.join("disks")), ["system.qcow2"]);
        assert!(super::super::snapshots::list(&imported).unwrap().is_empty());

        // And from there, now that it has no snapshots
        let again = lab.join("again.hostel-export");
        export_stopped(&imported, false, &again, &Progress::default()).unwrap();
        assert_eq!(core::summary(&again).unwrap().manifest.snapshots, 0);
        fs::remove_dir_all(&lab).unwrap();
    }

    #[test]
    fn cancelling_leaves_nothing_behind() {
        let Some(lab) = lab("cancel") else { return };
        let (package, file) = (machine(&lab), lab.join("Lab.hostel-export"));
        export_stopped(&package, true, &file, &Progress::default()).unwrap();
        let before = names(&package);
        let progress = Progress::default();
        progress.cancel();
        for snapshots in [true, false] {
            let target = lab.join("new.hostel-export");
            let result = export_stopped(&package, snapshots, &target, &progress);
            // A small disk can be done before the first look at the button
            assert_eq!(result, Err(TransferError::Cancelled));
            assert!(!target.exists());
        }
        assert_eq!(names(&package), before);

        let data = lab.join("elsewhere");
        let result = import_in(&file, "Lab", &data, &data, &progress);
        assert_eq!(result, Err(TransferError::Cancelled));
        assert!(names(&data).is_empty());

        // What an interrupted run left is removed by the next one
        fs::create_dir_all(data.join(".hostel-import-old/disks")).unwrap();
        import_in(&file, "Lab", &data, &data, &Progress::default()).unwrap();
        assert_eq!(names(&data), ["Lab.hostel", "library.json"]);
        fs::remove_dir_all(&lab).unwrap();
    }
}
