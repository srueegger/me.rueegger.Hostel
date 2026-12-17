// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The library (`library.json` in Hostel's data folder): which virtual
//! machines Hostel knows and where their packages are. It holds references
//! only; every machine's settings stay in its own package.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const LIBRARY_FILE: &str = "library.json";
pub const LIBRARY_FORMAT: &str = "hostel-library";
pub const LIBRARY_VERSION: u32 = 1;
/// The default folder for packages, relative to the data folder.
pub const MACHINES_DIR: &str = "machines";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub id: String,
    /// Relative paths start at the data folder.
    pub path: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Library {
    pub format: String,
    pub format_version: u32,
    pub machines: Vec<LibraryEntry>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for Library {
    fn default() -> Self {
        Library {
            format: LIBRARY_FORMAT.to_string(),
            format_version: LIBRARY_VERSION,
            machines: Vec::new(),
            extra: Map::new(),
        }
    }
}

impl Library {
    /// Reads the library from the data folder; a missing file is an empty
    /// library.
    pub fn load(data_dir: &Path) -> Result<Library, String> {
        let path = data_dir.join(LIBRARY_FILE);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Library::default()),
            Err(e) => return Err(e.to_string()),
        };
        let library: Library = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        if library.format != LIBRARY_FORMAT {
            return Err(format!("{} is not a Hostel library", path.display()));
        }
        if library.format_version > LIBRARY_VERSION {
            return Err(format!(
                "library format version {} is newer than supported",
                library.format_version
            ));
        }
        Ok(library)
    }

    /// Writes the library in one step (temporary file, then rename).
    pub fn save(&self, data_dir: &Path) -> std::io::Result<()> {
        fs::create_dir_all(data_dir)?;
        let temporary = data_dir.join(format!(".{LIBRARY_FILE}.tmp"));
        {
            let mut file = fs::File::create(&temporary)?;
            let mut text = serde_json::to_string_pretty(self).expect("a library always serializes");
            text.push('\n');
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
        }
        fs::rename(temporary, data_dir.join(LIBRARY_FILE))
    }

    /// The absolute package path of an entry.
    pub fn resolve(data_dir: &Path, entry: &LibraryEntry) -> PathBuf {
        let path = Path::new(&entry.path);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            data_dir.join(path)
        }
    }

    /// Adds a machine (or moves it, if the id is known). Packages inside the
    /// data folder are stored relative to it, so the data folder can move.
    pub fn add(&mut self, data_dir: &Path, id: &str, package: &Path) {
        let path = package
            .strip_prefix(data_dir)
            .map(Path::to_path_buf)
            .unwrap_or_else(|_| package.to_path_buf());
        let path = path.to_string_lossy().into_owned();
        if let Some(entry) = self.machines.iter_mut().find(|e| e.id == id) {
            entry.path = path;
        } else {
            self.machines.push(LibraryEntry {
                id: id.to_string(),
                path,
                extra: Map::new(),
            });
        }
    }

    pub fn remove(&mut self, id: &str) {
        self.machines.retain(|e| e.id != id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hostel-library-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn missing_library_is_empty() {
        let dir = temp_dir("missing");
        assert_eq!(Library::load(&dir).unwrap(), Library::default());
    }

    #[test]
    fn add_resolve_remove_and_save() {
        let data = temp_dir("roundtrip");
        let mut library = Library::default();
        library.add(&data, "a", &data.join("machines/Fedora.hostel"));
        library.add(&data, "b", Path::new("/media/ssd/Windows.hostel"));
        assert_eq!(library.machines[0].path, "machines/Fedora.hostel");
        assert_eq!(
            Library::resolve(&data, &library.machines[0]),
            data.join("machines/Fedora.hostel")
        );
        assert_eq!(
            Library::resolve(&data, &library.machines[1]),
            PathBuf::from("/media/ssd/Windows.hostel")
        );

        // Moving a known machine updates its entry
        library.add(&data, "a", Path::new("/elsewhere/Fedora.hostel"));
        assert_eq!(library.machines.len(), 2);

        library.save(&data).unwrap();
        assert_eq!(Library::load(&data).unwrap(), library);

        library.remove("a");
        assert_eq!(library.machines.len(), 1);
        fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn newer_library_is_refused() {
        let data = temp_dir("newer");
        fs::create_dir_all(&data).unwrap();
        fs::write(
            data.join(LIBRARY_FILE),
            "{\"format\":\"hostel-library\",\"format_version\":9,\"machines\":[]}",
        )
        .unwrap();
        assert!(Library::load(&data).is_err());
        fs::remove_dir_all(&data).unwrap();
    }
}
