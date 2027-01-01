// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Taking, restoring and deleting snapshots (blocking calls).
//!
//! The rules are in `hostel_core::snapshots`; this module carries them out
//! with qemu-img and libvirt. The order of the steps matters: whatever step
//! is the last one before a crash, the machine and all complete snapshots
//! stay usable.

use std::fs;
use std::io;
use std::path::Path;
use std::process::Command;

use hostel_core::config::{self, DiskFormat, MachineConfig};
use hostel_core::snapshots::{self as core, Child, Cleanup, Snapshot};

use super::runtime::{self, State};

/// UEFI variables and TPM state belong to a snapshot like the disks.
const NVRAM: &str = "nvram.fd";
const TPM: &str = "tpm";

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn load_config(package: &Path) -> Result<MachineConfig, String> {
    config::load(package).map_err(text)
}

/// The snapshots to show, oldest first.
pub fn list(package: &Path) -> Result<Vec<Snapshot>, String> {
    let mut snapshots = core::load_all(package).map_err(text)?;
    snapshots.retain(|s| !s.deleted);
    Ok(snapshots)
}

fn qemu_img(arguments: &[&str], folder: &Path) -> Result<(), String> {
    let output = Command::new("qemu-img")
        .args(arguments)
        .current_dir(folder)
        .output()
        .map_err(|e| format!("qemu-img: {e}"))?;
    if output.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_string())
    }
}

fn remove_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(text(error)),
        _ => Ok(()),
    }
}

fn remove_folder(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(text(error)),
        _ => Ok(()),
    }
}

/// Creates the disk files of `next` on top of those of `base`. They refer to
/// each other by file name only, so the package can be moved.
fn create_overlays(
    package: &Path,
    base: &MachineConfig,
    next: &MachineConfig,
) -> Result<(), String> {
    for (old, new) in base.disks.iter().zip(&next.disks) {
        let (old, new) = (package.join(&old.file), package.join(&new.file));
        let (Some(folder), Some(old), Some(new)) = (new.parent(), old.file_name(), new.file_name())
        else {
            return Err("Invalid disk file name".to_string());
        };
        let (old, new) = (old.to_string_lossy(), new.to_string_lossy());
        // "./" keeps names with a colon from being read as a protocol.
        let (old, new) = (format!("./{old}"), format!("./{new}"));
        qemu_img(
            &[
                "create", "-q", "-f", "qcow2", "-F", "qcow2", "-b", &old, &new,
            ],
            folder,
        )?;
    }
    Ok(())
}

fn remove_disks(package: &Path, config: &MachineConfig) {
    for disk in &config.disks {
        let _ = remove_file(&package.join(&disk.file));
    }
}

/// Copies UEFI variables and TPM state from one folder to another and
/// removes there what the source does not have.
fn copy_firmware_state(from: &Path, to: &Path) -> Result<(), String> {
    if from.join(NVRAM).exists() {
        let temporary = to.join(".nvram.tmp");
        fs::copy(from.join(NVRAM), &temporary).map_err(text)?;
        fs::rename(&temporary, to.join(NVRAM)).map_err(text)?;
    } else {
        remove_file(&to.join(NVRAM))?;
    }
    remove_folder(&to.join(TPM))?;
    if from.join(TPM).is_dir() {
        copy_folder(&from.join(TPM), &to.join(TPM))?;
    }
    Ok(())
}

fn copy_folder(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(text)?;
    for entry in fs::read_dir(from).map_err(text)? {
        let entry = entry.map_err(text)?;
        let (source, target) = (entry.path(), to.join(entry.file_name()));
        let kind = entry.file_type().map_err(text)?;
        if kind.is_dir() {
            copy_folder(&source, &target)?;
        } else if kind.is_file() {
            fs::copy(&source, &target).map_err(text)?;
        }
    }
    Ok(())
}

/// Takes a snapshot; of a running machine including its memory.
pub fn take(package: &Path, name: &str) -> Result<(), String> {
    let config = load_config(package)?;
    let state = runtime::state(&config)?;
    if state == State::Stopped {
        clean_up_stopped(package)?;
        return take_with(package, name, |_, _, _| Ok(()), false);
    }
    // Paused, so that memory, disks, UEFI variables and TPM match.
    if state == State::Running {
        runtime::pause(&config)?;
    }
    let result = take_with(
        package,
        name,
        |config, next, memory| runtime::snapshot(config, next, package, memory),
        true,
    );
    if state == State::Running {
        result.and(runtime::resume(&config))
    } else {
        result
    }
}

/// `switch` moves a running machine to its new disk files and saves its
/// memory.
fn take_with(
    package: &Path,
    name: &str,
    switch: impl FnOnce(&MachineConfig, &MachineConfig, &Path) -> Result<(), String>,
    memory: bool,
) -> Result<(), String> {
    let config = load_config(package)?;
    if config.disks.iter().any(|d| d.format != DiskFormat::Qcow2) {
        return Err("Snapshots need disks in the qcow2 format".to_string());
    }
    let id = super::new_id();
    let mut snapshot = Snapshot::begin(&id, name, &super::now(), memory, &config);
    let next = core::on_new_disks(&config, &id, &super::new_id()[..8]);
    let folder = core::folder(package, &id);

    let switched = create_overlays(package, &config, &next)
        .and_then(|()| core::save(package, &snapshot).map_err(text))
        .and_then(|()| config::save(package, &next).map_err(text))
        .and_then(|()| switch(&config, &next, &folder.join(core::MEMORY_FILE)));
    if let Err(message) = switched {
        // Back to the old files first, then nobody needs the new ones.
        config::save(package, &config).map_err(text)?;
        remove_disks(package, &next);
        remove_folder(&folder)?;
        return Err(message);
    }
    // From here on the machine uses the new files. If the rest fails, the
    // snapshot stays hidden and is merged away later.
    copy_firmware_state(package, &folder)?;
    snapshot.deleted = false;
    core::save(package, &snapshot).map_err(text)
}

/// What became of the machine after restoring a snapshot.
#[derive(Debug, PartialEq, Eq)]
pub enum Restored {
    Stopped,
    Running,
    /// The disks are restored, but the memory could not be loaded (e.g. after
    /// a move to another computer): the machine has to start anew.
    WithoutMemory(String),
}

/// Brings the machine back to a snapshot. Its current state is lost; a
/// running machine is switched off.
pub fn restore(package: &Path, id: &str) -> Result<Restored, String> {
    let current = load_config(package)?;
    runtime::force_off(&current)?;
    clean_up_stopped(package)?;
    let (snapshot, config) = restore_files(package, id)?;
    if !snapshot.memory {
        return Ok(Restored::Stopped);
    }
    let memory = core::folder(package, id).join(core::MEMORY_FILE);
    Ok(
        match runtime::restore(&snapshot.config, &config, package, &memory) {
            Ok(()) => Restored::Running,
            Err(message) => Restored::WithoutMemory(message),
        },
    )
}

fn restore_files(package: &Path, id: &str) -> Result<(Snapshot, MachineConfig), String> {
    let current = load_config(package)?;
    let snapshots = core::load_all(package).map_err(text)?;
    let snapshot = snapshots
        .iter()
        .find(|s| s.id == id && !s.deleted)
        .ok_or("The snapshot does not exist any more")?;
    let next = snapshot.restored_config(&current, &super::new_id()[..8]);
    create_overlays(package, &snapshot.config, &next)
        .and_then(|()| copy_firmware_state(&core::folder(package, id), package))
        .and_then(|()| config::save(package, &next).map_err(text))
        .inspect_err(|_| remove_disks(package, &next))?;
    // The abandoned state; files of snapshots are not among the machine's.
    for disk in &current.disks {
        let frozen = |s: &Snapshot| s.config.disks.iter().any(|d| d.file == disk.file);
        if !snapshots.iter().any(frozen) {
            let _ = remove_file(&package.join(&disk.file));
        }
    }
    clean_up_stopped(package)?;
    Ok((snapshot.clone(), next))
}

/// Deletes a snapshot. Its disk files are merged into their successor at
/// once, or before the next start if the machine runs.
pub fn delete(package: &Path, id: &str) -> Result<(), String> {
    hide(package, id)?;
    clean_up(package)
}

fn hide(package: &Path, id: &str) -> Result<(), String> {
    let mut snapshots = core::load_all(package).map_err(text)?;
    let Some(snapshot) = snapshots.iter_mut().find(|s| s.id == id) else {
        return Ok(());
    };
    snapshot.deleted = true;
    core::save(package, snapshot).map_err(text)?;
    let folder = core::folder(package, id);
    remove_file(&folder.join(core::MEMORY_FILE))?;
    remove_file(&folder.join(NVRAM))?;
    remove_folder(&folder.join(TPM))
}

/// Removes what deleted snapshots left behind, unless the machine runs.
pub fn clean_up(package: &Path) -> Result<(), String> {
    if !package.join(core::SNAPSHOTS_DIR).is_dir() {
        return Ok(());
    }
    if runtime::state(&load_config(package)?)? == State::Stopped {
        clean_up_stopped(package)?;
    }
    Ok(())
}

fn clean_up_stopped(package: &Path) -> Result<(), String> {
    loop {
        let machine = load_config(package)?;
        let snapshots = core::load_all(package).map_err(text)?;
        let Some(cleanup) = core::next_cleanup(&snapshots, &machine) else {
            return Ok(());
        };
        carry_out(package, cleanup, snapshots, machine)?;
    }
}

/// Every step can be repeated after an interruption.
fn carry_out(
    package: &Path,
    cleanup: Cleanup,
    mut snapshots: Vec<Snapshot>,
    mut machine: MachineConfig,
) -> Result<(), String> {
    for merge in &cleanup.merges {
        let (base, child) = (package.join(&merge.base), package.join(&merge.child));
        if !base.exists() {
            continue; // Already renamed to `child`
        }
        let folder = child.parent().unwrap_or(package);
        let name = |path: &Path| {
            format!(
                "./{}",
                path.file_name().unwrap_or_default().to_string_lossy()
            )
        };
        // While this runs, `child` reads the same as before: what it
        // changed comes from itself, the rest of `base` stays.
        qemu_img(
            &[
                "commit",
                "-q",
                "-d",
                "-f",
                "qcow2",
                "-b",
                &name(&base),
                &name(&child),
            ],
            folder,
        )?;
        fs::rename(&base, &child).map_err(text)?;
    }
    match cleanup.child {
        Some((Child::Machine, parent)) => {
            machine.snapshot = parent;
            config::save(package, &machine).map_err(text)?;
        }
        Some((Child::Snapshot(id), parent)) => {
            if let Some(child) = snapshots.iter_mut().find(|s| s.id == id) {
                child.config.snapshot = parent;
                core::save(package, child).map_err(text)?;
            }
        }
        None => {}
    }
    for file in &cleanup.remove {
        remove_file(&package.join(file))?;
    }
    remove_folder(&core::folder(package, &cleanup.id))
}

/// For tests of other modules: no libvirt needed.
#[cfg(test)]
pub(super) fn take_stopped(package: &Path, name: &str) -> Result<(), String> {
    take_with(package, name, |_, _, _| Ok(()), false)
}

#[cfg(test)]
pub(super) fn restore_stopped(package: &Path, id: &str) -> Result<(), String> {
    restore_files(package, id).map(|_| ())
}

#[cfg(test)]
mod tests {
    use hostel_core::config::Architecture;

    use super::*;

    const SIZE: u64 = 64 * 1024 * 1024;

    /// A stopped machine with a real (small) disk.
    struct Lab {
        package: std::path::PathBuf,
    }

    impl Lab {
        fn new(name: &str) -> Option<Lab> {
            if Command::new("qemu-img").arg("--version").output().is_err() {
                assert!(
                    std::env::var_os("HOSTEL_REQUIRE_UI_TESTS").is_none(),
                    "qemu-img is required for this test"
                );
                return None;
            }
            let package = std::env::temp_dir()
                .join(format!("hostel-snapshots-{name}-{}", std::process::id()))
                .join("It's a VM.hostel");
            let _ = fs::remove_dir_all(package.parent().unwrap());
            let mut config =
                MachineConfig::new("m", "VM", "now", Architecture::host(), "52:54:00:00:00:01");
            config.disks[0].size_bytes = SIZE;
            super::super::create_disk(
                &package.join(&config.disks[0].file),
                SIZE,
                DiskFormat::Qcow2,
            )
            .unwrap();
            config::save(&package, &config).unwrap();
            Some(Lab { package })
        }

        fn disk(&self) -> String {
            let config = load_config(&self.package).unwrap();
            let file = self.package.join(&config.disks[0].file);
            file.to_string_lossy().into_owned()
        }

        /// Writes a block of `value` at `mib` and the UEFI variables.
        fn write(&self, mib: u32, value: u8) {
            let status = Command::new("qemu-io")
                .args(["-f", "qcow2", "-c"])
                .arg(format!("write -q -P {value} {mib}M 64k"))
                .arg(self.disk())
                .status()
                .unwrap();
            assert!(status.success());
            fs::write(self.package.join(NVRAM), [value]).unwrap();
            fs::create_dir_all(self.package.join(TPM)).unwrap();
            fs::write(self.package.join(TPM).join("state"), [value]).unwrap();
        }

        fn holds(&self, mib: u32, value: u8) -> bool {
            let output = Command::new("qemu-io")
                .args(["-r", "-f", "qcow2", "-c"])
                .arg(format!("read -P {value} {mib}M 64k"))
                .arg(self.disk())
                .output()
                .unwrap();
            let text = String::from_utf8_lossy(&output.stdout).into_owned()
                + &String::from_utf8_lossy(&output.stderr);
            assert!(text.contains("read 65536/65536"), "{text}");
            !text.contains("Pattern verification failed")
        }

        fn take(&self, name: &str) -> String {
            clean_up_stopped(&self.package).unwrap();
            take_with(&self.package, name, |_, _, _| Ok(()), false).unwrap();
            let config = load_config(&self.package).unwrap();
            config.snapshot.unwrap()
        }

        fn restore(&self, id: &str) {
            restore_files(&self.package, id).unwrap();
        }

        fn delete(&self, id: &str) {
            hide(&self.package, id).unwrap();
            clean_up_stopped(&self.package).unwrap();
        }

        fn files(&self) -> usize {
            fs::read_dir(self.package.join("disks")).unwrap().count()
        }

        fn names(&self) -> Vec<String> {
            let snapshots = list(&self.package).unwrap();
            snapshots.into_iter().map(|s| s.name).collect()
        }
    }

    impl Drop for Lab {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.package.parent().unwrap());
        }
    }

    #[test]
    fn restoring_brings_everything_back() {
        let Some(lab) = Lab::new("restore") else {
            return;
        };
        lab.write(1, 1);
        let first = lab.take("First");
        lab.write(1, 2);
        assert!(lab.holds(1, 2));

        lab.restore(&first);
        assert!(lab.holds(1, 1));
        assert_eq!(fs::read(lab.package.join(NVRAM)).unwrap(), [1]);
        assert_eq!(fs::read(lab.package.join(TPM).join("state")).unwrap(), [1]);
        // The abandoned state takes no space any more
        assert_eq!(lab.files(), 2);

        // Again and again, also after the package was moved
        lab.write(1, 3);
        let moved = lab.package.with_file_name("Moved.hostel");
        fs::rename(&lab.package, &moved).unwrap();
        let lab2 = Lab { package: moved };
        lab2.restore(&first);
        assert!(lab2.holds(1, 1));
    }

    #[test]
    fn deleting_keeps_all_other_states() {
        let Some(lab) = Lab::new("delete") else {
            return;
        };
        lab.write(1, 1);
        let a = lab.take("A");
        lab.write(2, 2);
        let b = lab.take("B");
        lab.write(3, 3);
        let c = lab.take("C");
        lab.write(1, 4);
        assert_eq!(lab.names(), ["A", "B", "C"]);
        assert_eq!(lab.files(), 4);

        // In the middle, then the oldest: one file less each time
        lab.delete(&b);
        assert_eq!(
            (lab.names(), lab.files()),
            (vec!["A".into(), "C".into()], 3)
        );
        assert!(lab.holds(1, 4) && lab.holds(2, 2) && lab.holds(3, 3));
        lab.delete(&a);
        assert_eq!(lab.files(), 2);
        assert!(lab.holds(1, 4) && lab.holds(2, 2) && lab.holds(3, 3));
        lab.restore(&c);
        assert!(lab.holds(1, 1) && lab.holds(2, 2) && lab.holds(3, 3));

        // The last one: a machine without snapshots, as in the beginning
        lab.delete(&c);
        assert_eq!(lab.files(), 1);
        assert_eq!(load_config(&lab.package).unwrap().snapshot, None);
        assert!(lab.holds(1, 1) && lab.holds(2, 2) && lab.holds(3, 3));
    }

    #[test]
    fn deleting_a_shared_snapshot_waits() {
        let Some(lab) = Lab::new("shared") else {
            return;
        };
        lab.write(1, 1);
        let a = lab.take("A");
        lab.write(1, 2);
        let b = lab.take("B");
        lab.restore(&a);
        lab.write(1, 3);

        // B and the machine are both based on A
        lab.delete(&a);
        assert_eq!(lab.names(), ["B"]);
        assert!(lab.holds(1, 3));
        lab.restore(&b);
        assert!(lab.holds(1, 2));
        // Only B's line is left now, so A could be merged into it
        assert_eq!(lab.files(), 2);
    }

    #[test]
    fn a_failed_snapshot_leaves_no_trace() {
        let Some(lab) = Lab::new("failed") else {
            return;
        };
        lab.write(1, 1);
        let before = load_config(&lab.package).unwrap();
        let result = take_with(&lab.package, "X", |_, _, _| Err("full".into()), true);
        assert_eq!(result, Err("full".into()));
        assert_eq!(load_config(&lab.package).unwrap(), before);
        assert_eq!((lab.files(), lab.names().len()), (1, 0));
        assert!(lab.holds(1, 1));
    }

    #[test]
    fn interruptions_lose_nothing() {
        let Some(lab) = Lab::new("interrupted") else {
            return;
        };
        lab.write(1, 1);
        let a = lab.take("A");
        lab.write(2, 2);
        hide(&lab.package, &a).unwrap();
        let snapshots = core::load_all(&lab.package).unwrap();
        let machine = load_config(&lab.package).unwrap();
        clean_up_stopped(&lab.package).unwrap();
        // As if it had crashed after the merge, before writing that down
        config::save(&lab.package, &machine).unwrap();
        core::save(&lab.package, &snapshots[0]).unwrap();
        clean_up_stopped(&lab.package).unwrap();
        assert!(lab.holds(1, 1) && lab.holds(2, 2));
        assert_eq!((lab.files(), lab.names().len()), (1, 0));
        assert_eq!(load_config(&lab.package).unwrap().snapshot, None);
    }
}
