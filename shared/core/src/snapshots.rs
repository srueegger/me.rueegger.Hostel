// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Snapshots of a machine (D17): `snapshots/<id>/` in the package.
//!
//! A snapshot freezes the disk files the machine used until then; the
//! machine continues on new files on top of them. `MachineConfig::snapshot`
//! names the snapshot a state is based on, for the machine and for each
//! snapshot, which makes the snapshots a tree.
//!
//! A frozen file can only go when at most one other state is based on it.
//! Until then a deleted snapshot stays as a hidden entry (`deleted`), and
//! [`next_cleanup`] tells when it can be merged away. The same marker covers
//! a snapshot that was interrupted while it was taken.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{LoadError, MachineConfig, write_atomically};

pub const FORMAT: &str = "hostel-snapshot";
pub const FORMAT_VERSION: u32 = 1;
/// The folder of all snapshots in a package.
pub const SNAPSHOTS_DIR: &str = "snapshots";
/// The guest's memory, in the format of `virsh save`.
pub const MEMORY_FILE: &str = "memory.save";
const SNAPSHOT_FILE: &str = "snapshot.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub format: String,
    pub format_version: u32,
    pub id: String,
    pub name: String,
    /// RFC 3339 time stamp.
    pub created: String,
    /// Whether the machine was running and its memory is saved.
    pub memory: bool,
    /// Deleted by the user or never completed; only the disk files remain,
    /// because others are based on them.
    #[serde(default)]
    pub deleted: bool,
    /// The machine at that moment. Its disks are the frozen files.
    pub config: MachineConfig,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Snapshot {
    /// A snapshot that is being taken: hidden until it is complete.
    pub fn begin(
        id: &str,
        name: &str,
        created: &str,
        memory: bool,
        config: &MachineConfig,
    ) -> Self {
        Snapshot {
            format: FORMAT.to_string(),
            format_version: FORMAT_VERSION,
            id: id.to_string(),
            name: name.to_string(),
            created: created.to_string(),
            memory,
            deleted: true,
            config: config.clone(),
            extra: Map::new(),
        }
    }

    /// The machine when it continues from this snapshot on new disk files.
    /// Its name stays what it is now, and so does the shared folder: a folder
    /// that was switched off since must not be shared again.
    pub fn restored_config(&self, current: &MachineConfig, token: &str) -> MachineConfig {
        let mut config = on_new_disks(&self.config, &self.id, token);
        config.name = current.name.clone();
        config.integrations.shared_folders = current.integrations.shared_folders.clone();
        config
    }
}

/// `config` continued on new disk files on top of its current ones, which
/// belong to the snapshot `id` from now on. `token` makes the names unique.
pub fn on_new_disks(config: &MachineConfig, id: &str, token: &str) -> MachineConfig {
    let mut next = config.clone();
    next.snapshot = Some(id.to_string());
    for disk in &mut next.disks {
        let folder = disk.file.rsplit_once('/').map_or("", |(folder, _)| folder);
        let name = format!("{}-{token}.qcow2", disk.id.replace('/', "-"));
        disk.file = if folder.is_empty() {
            name
        } else {
            format!("{folder}/{name}")
        };
    }
    next
}

/// The folder of a snapshot.
pub fn folder(package: &Path, id: &str) -> PathBuf {
    package.join(SNAPSHOTS_DIR).join(id)
}

pub fn save(package: &Path, snapshot: &Snapshot) -> io::Result<()> {
    let folder = folder(package, &snapshot.id);
    fs::create_dir_all(&folder)?;
    let json = serde_json::to_string_pretty(snapshot).map_err(io::Error::other)?;
    write_atomically(&folder.join(SNAPSHOT_FILE), json.as_bytes())
}

/// All snapshots of a package, oldest first, the hidden ones included.
///
/// Fails if one cannot be read: without knowing all of them nobody can tell
/// which disk files are still needed.
pub fn load_all(package: &Path) -> Result<Vec<Snapshot>, LoadError> {
    let io_error = |error: io::Error| LoadError::Io(error.to_string());
    let entries = match fs::read_dir(package.join(SNAPSHOTS_DIR)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(io_error(error)),
    };
    let mut snapshots = Vec::new();
    for entry in entries {
        let file = entry.map_err(io_error)?.path().join(SNAPSHOT_FILE);
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            // Nothing was frozen yet when this one was interrupted.
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(io_error(error)),
        };
        let value: Value =
            serde_json::from_str(&text).map_err(|e| LoadError::Invalid(e.to_string()))?;
        let version = value.get("format_version").and_then(Value::as_u64);
        if let Some(version) = version.filter(|v| *v > FORMAT_VERSION as u64) {
            return Err(LoadError::TooNew {
                version: version as u32,
            });
        }
        snapshots
            .push(serde_json::from_value(value).map_err(|e| LoadError::Invalid(e.to_string()))?);
    }
    snapshots.sort_by(|a: &Snapshot, b| (&a.created, &a.id).cmp(&(&b.created, &b.id)));
    Ok(snapshots)
}

/// Who continues on the disk files of a snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Child {
    /// The machine itself.
    Machine,
    Snapshot(String),
}

/// Two disk files that become one: the changes of `child` are written into
/// `base`, which then takes the name of `child`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merge {
    pub base: String,
    pub child: String,
}

/// How a hidden snapshot disappears.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cleanup {
    pub id: String,
    pub merges: Vec<Merge>,
    /// Disk files nobody needs any more.
    pub remove: Vec<String>,
    /// Takes over the parent of the removed snapshot.
    pub child: Option<(Child, Option<String>)>,
}

/// The next hidden snapshot that can go, if any. Carry it out, then ask
/// again: it can make the next one possible. The machine must not run.
pub fn next_cleanup(snapshots: &[Snapshot], machine: &MachineConfig) -> Option<Cleanup> {
    snapshots.iter().filter(|s| s.deleted).find_map(|hidden| {
        let mut children: Vec<(Child, &MachineConfig)> = snapshots
            .iter()
            .filter(|s| s.config.snapshot.as_deref() == Some(&hidden.id))
            .map(|s| (Child::Snapshot(s.id.clone()), &s.config))
            .collect();
        if machine.snapshot.as_deref() == Some(&hidden.id) {
            children.push((Child::Machine, machine));
        }
        if children.len() > 1 {
            return None;
        }
        let child = children.pop();
        let mut merges = Vec::new();
        let mut remove = Vec::new();
        for disk in &hidden.config.disks {
            let continued = child
                .as_ref()
                .and_then(|(_, config)| config.disks.iter().find(|d| d.id == disk.id));
            match continued {
                Some(next) if next.file != disk.file => merges.push(Merge {
                    base: disk.file.clone(),
                    child: next.file.clone(),
                }),
                Some(_) => {}
                None => remove.push(disk.file.clone()),
            }
        }
        // Never a file that somebody else uses, whatever the tree says.
        let used = |file: &String| {
            machine.disks.iter().any(|d| &d.file == file)
                || snapshots
                    .iter()
                    .filter(|s| s.id != hidden.id)
                    .any(|s| s.config.disks.iter().any(|d| &d.file == file))
        };
        remove.retain(|file| !used(file));
        merges.retain(|merge| !used(&merge.base));
        Some(Cleanup {
            id: hidden.id.clone(),
            merges,
            remove,
            child: child.map(|(child, _)| (child, hidden.config.snapshot.clone())),
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Architecture;

    fn machine() -> MachineConfig {
        MachineConfig::new("m", "VM", "now", Architecture::X86_64, "52:54:00:00:00:01")
    }

    /// Takes a snapshot the way the frontends do.
    fn take(snapshots: &mut Vec<Snapshot>, machine: &mut MachineConfig, id: &str) {
        let mut snapshot = Snapshot::begin(id, id, id, false, machine);
        snapshot.deleted = false;
        *machine = on_new_disks(machine, id, id);
        snapshots.push(snapshot);
    }

    fn hide(snapshots: &mut [Snapshot], id: &str) {
        snapshots.iter_mut().find(|s| s.id == id).unwrap().deleted = true;
    }

    fn merge(base: &str, child: &str) -> Vec<Merge> {
        vec![Merge {
            base: base.into(),
            child: child.into(),
        }]
    }

    #[test]
    fn the_machine_continues_on_new_files() {
        let (mut snapshots, mut m) = (Vec::new(), machine());
        take(&mut snapshots, &mut m, "a");
        assert_eq!(snapshots[0].config.disks[0].file, "disks/system.qcow2");
        assert_eq!(snapshots[0].config.snapshot, None);
        assert_eq!(m.disks[0].file, "disks/system-a.qcow2");
        assert_eq!(m.snapshot.as_deref(), Some("a"));

        // Restoring keeps today's name and brings back the old settings
        m.name = "New Name".into();
        m.cpu.cores = 8;
        // … but not a folder that was shared then
        let folder: crate::config::SharedFolder =
            serde_json::from_str(r#"{"tag": "hostel", "path": "/home/me"}"#).unwrap();
        snapshots[0].config.integrations.shared_folders = vec![folder];
        let restored = snapshots[0].restored_config(&m, "r");
        assert!(restored.integrations.shared_folders.is_empty());
        assert_eq!(restored.name, "New Name");
        assert_eq!(restored.cpu.cores, 2);
        assert_eq!(restored.disks[0].file, "disks/system-r.qcow2");
        assert_eq!(restored.snapshot.as_deref(), Some("a"));
    }

    #[test]
    fn nothing_to_clean_up_without_hidden_snapshots() {
        let (mut snapshots, mut m) = (Vec::new(), machine());
        assert_eq!(next_cleanup(&snapshots, &m), None);
        take(&mut snapshots, &mut m, "a");
        assert_eq!(next_cleanup(&snapshots, &m), None);
    }

    #[test]
    fn deleting_in_a_chain_merges_into_the_next() {
        let (mut snapshots, mut m) = (Vec::new(), machine());
        take(&mut snapshots, &mut m, "a");
        take(&mut snapshots, &mut m, "b");
        hide(&mut snapshots, "a");
        let cleanup = next_cleanup(&snapshots, &m).unwrap();
        assert_eq!(
            cleanup.merges,
            merge("disks/system.qcow2", "disks/system-a.qcow2")
        );
        assert!(cleanup.remove.is_empty());
        assert_eq!(cleanup.child, Some((Child::Snapshot("b".into()), None)));

        // The newest one is merged into the machine, which then is based on
        // the one before
        snapshots[0].deleted = false;
        hide(&mut snapshots, "b");
        let cleanup = next_cleanup(&snapshots, &m).unwrap();
        assert_eq!(
            cleanup.merges,
            merge("disks/system-a.qcow2", "disks/system-b.qcow2")
        );
        assert_eq!(cleanup.child, Some((Child::Machine, Some("a".into()))));
    }

    #[test]
    fn shared_files_stay_until_one_user_is_left() {
        let (mut snapshots, mut m) = (Vec::new(), machine());
        take(&mut snapshots, &mut m, "a");
        take(&mut snapshots, &mut m, "b");
        // Back to a: b and the machine are both based on a now
        m = snapshots[0].restored_config(&m, "r");
        hide(&mut snapshots, "a");
        assert_eq!(next_cleanup(&snapshots, &m), None);

        // b has nobody on top: its files go, then a can be merged
        hide(&mut snapshots, "b");
        let cleanup = next_cleanup(&snapshots, &m).unwrap();
        assert_eq!(cleanup.id, "b");
        assert_eq!(cleanup.remove, ["disks/system-a.qcow2"]);
        assert_eq!(cleanup.child, None);
        snapshots.retain(|s| s.id != "b");
        let cleanup = next_cleanup(&snapshots, &m).unwrap();
        assert_eq!(
            cleanup.merges,
            merge("disks/system.qcow2", "disks/system-r.qcow2")
        );
    }

    #[test]
    fn files_in_use_are_never_touched() {
        // A snapshot interrupted before the machine moved to its new files
        let m = machine();
        let interrupted = Snapshot::begin("a", "a", "a", false, &m);
        let cleanup = next_cleanup(&[interrupted], &m).unwrap();
        assert!(cleanup.merges.is_empty() && cleanup.remove.is_empty());
    }

    #[test]
    fn save_and_load() {
        let package = std::env::temp_dir().join(format!("hostel-snap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&package);
        assert_eq!(load_all(&package), Ok(vec![]));
        let (mut snapshots, mut m) = (Vec::new(), machine());
        take(&mut snapshots, &mut m, "b");
        take(&mut snapshots, &mut m, "a");
        snapshots[0].created = "1".into();
        snapshots[1].created = "2".into();
        for snapshot in &snapshots {
            save(&package, snapshot).unwrap();
        }
        assert_eq!(load_all(&package).unwrap(), snapshots);

        // One that cannot be read blocks all: its files are unknown
        let file = folder(&package, "b").join(SNAPSHOT_FILE);
        fs::write(&file, r#"{"format_version": 2}"#).unwrap();
        assert_eq!(load_all(&package), Err(LoadError::TooNew { version: 2 }));
        fs::write(&file, "{").unwrap();
        assert!(matches!(load_all(&package), Err(LoadError::Invalid(_))));
        fs::remove_dir_all(&package).unwrap();
    }
}
