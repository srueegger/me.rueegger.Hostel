// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Reading, migrating and writing `config.json`.

use std::fs;
use std::io::Write;
use std::path::Path;

use serde_json::Value;

use super::{FORMAT, FORMAT_VERSION, MachineConfig};

/// The configuration file inside a `.hostel` package.
pub const CONFIG_FILE: &str = "config.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LoadError {
    /// The file could not be read (missing package, no permission, …).
    Io(String),
    /// Not valid JSON, or a field has the wrong type.
    Invalid(String),
    /// JSON, but not a Hostel machine.
    NotAMachine,
    /// Written by a newer Hostel. It is not opened, so this version cannot
    /// damage settings it does not understand.
    TooNew { version: u32 },
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LoadError::Io(message) | LoadError::Invalid(message) => f.write_str(message),
            LoadError::NotAMachine => f.write_str("not a Hostel virtual machine"),
            LoadError::TooNew { version } => {
                write!(f, "format version {version} is newer than supported")
            }
        }
    }
}

/// Brings a configuration of an older format version up to
/// [`FORMAT_VERSION`]. Version 1 is the first; later versions add their
/// steps here, one per version.
pub fn migrate(mut value: Value) -> Result<Value, LoadError> {
    let object = value.as_object_mut().ok_or(LoadError::NotAMachine)?;
    if object.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(LoadError::NotAMachine);
    }
    let version = object
        .get("format_version")
        .and_then(Value::as_u64)
        .ok_or_else(|| LoadError::Invalid("format_version is missing".into()))?
        as u32;
    if version > FORMAT_VERSION {
        return Err(LoadError::TooNew { version });
    }
    if version == 0 {
        return Err(LoadError::Invalid("format_version 0 does not exist".into()));
    }
    // (No older versions yet.)
    Ok(value)
}

/// Parses the text of a `config.json`.
pub fn from_json(text: &str) -> Result<MachineConfig, LoadError> {
    let value: Value = serde_json::from_str(text).map_err(|e| LoadError::Invalid(e.to_string()))?;
    let value = migrate(value)?;
    serde_json::from_value(value).map_err(|e| LoadError::Invalid(e.to_string()))
}

/// The configuration as text: indented, with a final newline.
pub fn to_json(config: &MachineConfig) -> String {
    let mut text = serde_json::to_string_pretty(config).expect("a configuration always serializes");
    text.push('\n');
    text
}

/// Reads the configuration of the package at `package`.
pub fn load(package: &Path) -> Result<MachineConfig, LoadError> {
    let text =
        fs::read_to_string(package.join(CONFIG_FILE)).map_err(|e| LoadError::Io(e.to_string()))?;
    from_json(&text)
}

/// Writes the configuration into the package. The new file replaces the old
/// one in one step, so a crash never leaves half a file behind.
pub fn save(package: &Path, config: &MachineConfig) -> std::io::Result<()> {
    fs::create_dir_all(package)?;
    write_atomically(&package.join(CONFIG_FILE), to_json(config).as_bytes())
}

/// Replaces `target` as a whole: a crash leaves the old or the new content.
pub(crate) fn write_atomically(target: &Path, content: &[u8]) -> std::io::Result<()> {
    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let temporary = target.with_file_name(format!(".{name}.tmp"));
    {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(content)?;
        file.sync_all()?;
    }
    fs::rename(&temporary, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Architecture, BootEntry, NetworkMode, Resolution};

    const EXAMPLE: &str = include_str!("../../../schema/examples/fedora.json");

    #[test]
    fn example_parses() {
        let config = from_json(EXAMPLE).unwrap();
        assert_eq!(config.name, "Fedora 45");
        assert_eq!(config.architecture, Architecture::X86_64);
        assert_eq!(config.memory.mib, 4096);
        assert_eq!(config.network.mode, NetworkMode::Nat);
        assert_eq!(config.display.resolution, Resolution::Auto);
        assert_eq!(config.boot_order[0], BootEntry::Media("installer".into()));
    }

    #[test]
    fn every_example_is_valid() {
        // The same examples are used by the macOS tests and by CI's libvirt
        // validation (scripts/ci-test.sh).
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../schema/examples");
        let mut count = 0;
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let config = from_json(&fs::read_to_string(&path).unwrap())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(
                crate::config::validate(&config),
                vec![],
                "{}",
                path.display()
            );
            count += 1;
        }
        assert!(count >= 3);
    }

    #[test]
    fn unknown_fields_survive_a_round_trip() {
        let mut value: Value = serde_json::from_str(EXAMPLE).unwrap();
        value["future_feature"] = serde_json::json!({ "on": true });
        value["cpu"]["topology"] = serde_json::json!("2x2");
        let config = from_json(&value.to_string()).unwrap();
        let written: Value = serde_json::from_str(&to_json(&config)).unwrap();
        assert_eq!(written["future_feature"]["on"], true);
        assert_eq!(written["cpu"]["topology"], "2x2");
    }

    #[test]
    fn written_json_equals_the_example() {
        let config = from_json(EXAMPLE).unwrap();
        let written: Value = serde_json::from_str(&to_json(&config)).unwrap();
        let original: Value = serde_json::from_str(EXAMPLE).unwrap();
        assert_eq!(written, original);
    }

    #[test]
    fn newer_versions_are_refused() {
        let mut value: Value = serde_json::from_str(EXAMPLE).unwrap();
        value["format_version"] = serde_json::json!(2);
        assert_eq!(
            from_json(&value.to_string()),
            Err(LoadError::TooNew { version: 2 })
        );
    }

    #[test]
    fn other_json_is_not_a_machine() {
        assert_eq!(
            from_json("{\"format\": \"other\"}"),
            Err(LoadError::NotAMachine)
        );
        assert_eq!(from_json("[]"), Err(LoadError::NotAMachine));
        assert!(matches!(from_json("{"), Err(LoadError::Invalid(_))));
    }

    #[test]
    fn wrong_types_are_invalid() {
        let mut value: Value = serde_json::from_str(EXAMPLE).unwrap();
        value["memory"]["mib"] = serde_json::json!("4 GB");
        assert!(matches!(
            from_json(&value.to_string()),
            Err(LoadError::Invalid(_))
        ));
    }

    #[test]
    fn save_and_load() {
        let dir = std::env::temp_dir().join(format!("hostel-config-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let package = dir.join("Fedora 45.hostel");
        let config = from_json(EXAMPLE).unwrap();
        save(&package, &config).unwrap();
        assert_eq!(load(&package).unwrap(), config);
        assert!(!package.join(".config.json.tmp").exists());
        assert!(matches!(
            load(&dir.join("missing.hostel")),
            Err(LoadError::Io(_))
        ));
        fs::remove_dir_all(&dir).unwrap();
    }
}
