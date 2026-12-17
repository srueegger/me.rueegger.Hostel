// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Operating system detection and defaults from osinfo-db (the database
//! behind libosinfo), read directly: no libosinfo, so the same code works on
//! Linux and macOS (docs/PLAN.md, D13).
//!
//! osinfo-db is a folder of XML files (`os/<vendor>/<os>.xml`). Hostel ships
//! it next to the app; it is data under its own license (GPL-2.0-or-later)
//! and is not compiled into Hostel.

pub mod iso;
pub mod supplement;

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use regex::Regex;

use self::iso::IsoIdentity;
use crate::config::{Architecture, OsFamily};

/// One `<media>` with an `<iso>` rule.
#[derive(Debug, Clone)]
pub struct MediaRule {
    /// `None`: any architecture (osinfo `all`).
    pub arch: Option<String>,
    pub live: bool,
    pub system_id: Option<String>,
    pub volume_id: Option<String>,
    pub publisher_id: Option<String>,
    pub application_id: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ResourceValues {
    pub cpus: Option<u32>,
    pub ram_bytes: Option<u64>,
    pub storage_bytes: Option<u64>,
}

#[derive(Debug, Clone, Default)]
pub struct Resources {
    pub arch: Option<String>,
    pub minimum: ResourceValues,
    pub recommended: ResourceValues,
}

#[derive(Debug, Clone)]
pub struct FirmwareSupport {
    pub arch: Option<String>,
    /// `efi` or `bios`.
    pub kind: String,
    pub supported: bool,
}

/// An operating system from osinfo-db.
#[derive(Debug, Clone)]
pub struct OsEntry {
    pub id: String,
    pub name: String,
    pub family: OsFamily,
    pub version: Option<String>,
    /// `YYYY-MM-DD`
    pub release_date: Option<String>,
    pub derives_from: Option<String>,
    pub media: Vec<MediaRule>,
    pub resources: Vec<Resources>,
    pub firmware: Vec<FirmwareSupport>,
}

/// osinfo families to Hostel's.
fn family(text: &str) -> OsFamily {
    match text {
        "linux" => OsFamily::Linux,
        "winnt" | "win9x" | "win16" | "msdos" => OsFamily::Windows,
        "darwin" => OsFamily::Macos,
        "freebsd" | "openbsd" | "netbsd" | "dragonfly" | "bsd" => OsFamily::Bsd,
        _ => OsFamily::Other,
    }
}

fn arch_attr(node: roxmltree::Node) -> Option<String> {
    node.attribute("arch")
        .filter(|arch| *arch != "all")
        .map(String::from)
}

fn child_text(node: roxmltree::Node, name: &str) -> Option<String> {
    node.children()
        .find(|child| {
            child.has_tag_name(name)
                && child
                    .attribute(("http://www.w3.org/XML/1998/namespace", "lang"))
                    .is_none()
        })
        .and_then(|child| child.text())
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}

fn resource_values(node: Option<roxmltree::Node>) -> ResourceValues {
    let Some(node) = node else {
        return ResourceValues::default();
    };
    ResourceValues {
        cpus: child_text(node, "n-cpus").and_then(|v| v.parse().ok()),
        ram_bytes: child_text(node, "ram").and_then(|v| v.parse().ok()),
        storage_bytes: child_text(node, "storage").and_then(|v| v.parse().ok()),
    }
}

/// Parses the `<os>` elements of one osinfo-db file.
pub fn parse_os_file(xml: &str) -> Result<Vec<OsEntry>, String> {
    let document = roxmltree::Document::parse(xml).map_err(|e| e.to_string())?;
    let mut entries = Vec::new();
    for os in document
        .root_element()
        .children()
        .filter(|n| n.has_tag_name("os"))
    {
        let Some(id) = os.attribute("id") else {
            continue;
        };
        let media = os
            .children()
            .filter(|n| n.has_tag_name("media"))
            .filter_map(|media| {
                let rule = media.children().find(|n| n.has_tag_name("iso"))?;
                Some(MediaRule {
                    arch: arch_attr(media),
                    live: media.attribute("live") == Some("true"),
                    system_id: child_text(rule, "system-id"),
                    volume_id: child_text(rule, "volume-id"),
                    publisher_id: child_text(rule, "publisher-id"),
                    application_id: child_text(rule, "application-id"),
                })
            })
            .collect();
        let resources = os
            .children()
            .filter(|n| n.has_tag_name("resources"))
            .map(|res| Resources {
                arch: arch_attr(res),
                minimum: resource_values(res.children().find(|n| n.has_tag_name("minimum"))),
                recommended: resource_values(
                    res.children().find(|n| n.has_tag_name("recommended")),
                ),
            })
            .collect();
        let firmware = os
            .children()
            .filter(|n| n.has_tag_name("firmware"))
            .filter_map(|fw| {
                Some(FirmwareSupport {
                    arch: arch_attr(fw),
                    kind: fw.attribute("type")?.to_string(),
                    supported: fw.attribute("supported") != Some("false"),
                })
            })
            .collect();
        entries.push(OsEntry {
            id: id.to_string(),
            name: child_text(os, "name").unwrap_or_else(|| id.to_string()),
            family: child_text(os, "family")
                .as_deref()
                .map(family)
                .unwrap_or(OsFamily::Other),
            version: child_text(os, "version"),
            release_date: child_text(os, "release-date"),
            derives_from: os
                .children()
                .find(|n| n.has_tag_name("derives-from"))
                .and_then(|n| n.attribute("id"))
                .map(String::from),
            media,
            resources,
            firmware,
        });
    }
    Ok(entries)
}

/// The operating systems of an osinfo-db folder.
#[derive(Debug, Default)]
pub struct Database {
    pub entries: Vec<OsEntry>,
    by_id: HashMap<String, usize>,
}

impl Database {
    pub fn from_entries(entries: Vec<OsEntry>) -> Self {
        let by_id = entries
            .iter()
            .enumerate()
            .map(|(i, e)| (e.id.clone(), i))
            .collect();
        Database { entries, by_id }
    }

    /// Reads every `os/*/*.xml` below `root`. Files that do not parse are
    /// skipped: one broken entry must not disable the detection.
    pub fn load(root: &Path) -> Database {
        let mut entries = Vec::new();
        let Ok(vendors) = fs::read_dir(root.join("os")) else {
            return Database::default();
        };
        for vendor in vendors.flatten() {
            let Ok(files) = fs::read_dir(vendor.path()) else {
                continue;
            };
            for file in files.flatten() {
                let path = file.path();
                if path.extension().is_some_and(|ext| ext == "xml")
                    && let Ok(xml) = fs::read_to_string(&path)
                    && let Ok(mut parsed) = parse_os_file(&xml)
                {
                    entries.append(&mut parsed);
                }
            }
        }
        entries.sort_by(|a, b| a.id.cmp(&b.id));
        Database::from_entries(entries)
    }

    pub fn get(&self, id: &str) -> Option<&OsEntry> {
        self.by_id.get(id).map(|&i| &self.entries[i])
    }

    /// The operating system on the image, and the architecture of the image.
    /// When the same image matches several architectures (osinfo lists the
    /// same IDs for x86_64 and aarch64), the host's architecture wins. When
    /// several systems match equally (Windows 10 and 11 images carry the same
    /// labels), the newest one wins: its requirements (TPM, Secure Boot) also
    /// suit the older one.
    pub fn detect(&self, identity: &IsoIdentity, host: Architecture) -> Option<Detection<'_>> {
        let mut best: Option<((u8, &str), Detection)> = None;
        for os in &self.entries {
            for rule in &os.media {
                if !rule_matches(rule, identity) {
                    continue;
                }
                let architecture = match rule.arch.as_deref() {
                    Some("x86_64") | Some("i686") | Some("i386") => Some(Architecture::X86_64),
                    Some("aarch64") => Some(Architecture::Aarch64),
                    None => Some(host),
                    _ => None,
                };
                let Some(architecture) = architecture else {
                    continue;
                };
                // Prefer the host's architecture, then rules with more fields
                let fields = [
                    &rule.system_id,
                    &rule.volume_id,
                    &rule.publisher_id,
                    &rule.application_id,
                ]
                .iter()
                .filter(|f| f.is_some())
                .count() as u8;
                let score = (
                    fields + if architecture == host { 10 } else { 0 },
                    os.release_date.as_deref().unwrap_or(""),
                );
                if best.as_ref().is_none_or(|(s, _)| score > *s) {
                    best = Some((
                        score,
                        Detection {
                            os,
                            architecture,
                            live: rule.live,
                        },
                    ));
                }
            }
        }
        best.map(|(_, detection)| detection)
    }

    /// Like [`Database::detect`], but an image that is not in the database
    /// and says it is Linux (`LINUX` system id) is recognised as generic
    /// Linux, so it still gets Linux defaults (needs [`Database::with_supplement`]).
    pub fn recognise(&self, identity: &IsoIdentity, host: Architecture) -> Option<Detection<'_>> {
        self.detect(identity, host).or_else(|| {
            (identity.system_id.eq_ignore_ascii_case("LINUX"))
                .then(|| self.generic_linux())
                .flatten()
                .map(|os| Detection {
                    os,
                    architecture: host,
                    live: false,
                })
        })
    }

    /// Recommended (or else minimum) resources for `os` on `arch`, following
    /// `derives-from` when an entry lists none itself.
    pub fn resources(&self, os: &OsEntry, arch: Architecture) -> ResourceValues {
        let mut current = Some(os);
        let mut depth = 0;
        while let Some(entry) = current {
            let matching = entry
                .resources
                .iter()
                .find(|r| r.arch.as_deref() == Some(arch.as_str()))
                .or_else(|| entry.resources.iter().find(|r| r.arch.is_none()));
            if let Some(res) = matching {
                return ResourceValues {
                    cpus: res.recommended.cpus.or(res.minimum.cpus),
                    ram_bytes: res.recommended.ram_bytes.or(res.minimum.ram_bytes),
                    storage_bytes: res.recommended.storage_bytes.or(res.minimum.storage_bytes),
                };
            }
            depth += 1;
            current = entry
                .derives_from
                .as_deref()
                .and_then(|id| self.get(id))
                .filter(|_| depth < 16);
        }
        ResourceValues::default()
    }
}

#[derive(Debug, Clone)]
pub struct Detection<'a> {
    pub os: &'a OsEntry,
    pub architecture: Architecture,
    pub live: bool,
}

/// osinfo patterns are regular expressions searched anywhere in the field
/// (like libosinfo). A rule matches when all of its fields match.
fn rule_matches(rule: &MediaRule, identity: &IsoIdentity) -> bool {
    let fields = [
        (&rule.system_id, &identity.system_id),
        (&rule.volume_id, &identity.volume_id),
        (&rule.publisher_id, &identity.publisher_id),
        (&rule.application_id, &identity.application_id),
    ];
    if fields.iter().all(|(pattern, _)| pattern.is_none()) {
        return false;
    }
    fields.iter().all(|(pattern, value)| match pattern {
        None => true,
        Some(pattern) => Regex::new(pattern).is_ok_and(|re| re.is_match(value)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    // Hand-written entries in the format of osinfo-db (not copied from it).
    const LINUX: &str = r#"<?xml version="1.0"?>
<libosinfo version="0.0.1">
  <os id="http://example.org/demolinux/1">
    <name>DemoLinux 1</name>
    <name xml:lang="de">DemoLinux 1 (de)</name>
    <version>1</version>
    <family>linux</family>
    <media arch="x86_64" live="true">
      <iso>
        <volume-id>DemoLinux-Live-1.*</volume-id>
        <publisher-id>DEMO PROJECT</publisher-id>
      </iso>
    </media>
    <media arch="aarch64" live="true">
      <iso>
        <volume-id>DemoLinux-Live-1.*</volume-id>
        <publisher-id>DEMO PROJECT</publisher-id>
      </iso>
    </media>
    <resources arch="all">
      <minimum><n-cpus>1</n-cpus><ram>1073741824</ram></minimum>
      <recommended><n-cpus>4</n-cpus><ram>4294967296</ram><storage>21474836480</storage></recommended>
    </resources>
  </os>
  <os id="http://example.org/demolinux/2">
    <name>DemoLinux 2</name>
    <family>linux</family>
    <derives-from id="http://example.org/demolinux/1"/>
    <media arch="x86_64"><iso><volume-id>^DemoLinux-2$</volume-id></iso></media>
  </os>
</libosinfo>"#;

    const WINDOWS: &str = r#"<?xml version="1.0"?>
<libosinfo version="0.0.1">
  <os id="http://example.org/demowin/11">
    <name>DemoWin 11</name>
    <version>11.0</version>
    <family>winnt</family>
    <firmware arch="x86_64" type="efi"/>
    <firmware arch="x86_64" type="bios" supported="false"/>
    <media arch="x86_64"><iso><volume-id>^DEMO_X64FRE_</volume-id><publisher-id>DEMO CORP</publisher-id></iso></media>
    <resources arch="x86_64"><minimum><n-cpus>2</n-cpus><ram>4294967296</ram><storage>68719476736</storage></minimum></resources>
  </os>
</libosinfo>"#;

    fn db() -> Database {
        let mut entries = parse_os_file(LINUX).unwrap();
        entries.extend(parse_os_file(WINDOWS).unwrap());
        Database::from_entries(entries)
    }

    fn identity(volume: &str, publisher: &str) -> IsoIdentity {
        IsoIdentity {
            system_id: "LINUX".into(),
            volume_id: volume.into(),
            publisher_id: publisher.into(),
            application_id: String::new(),
        }
    }

    #[test]
    fn parses_entries() {
        let db = db();
        let demo = db.get("http://example.org/demolinux/1").unwrap();
        assert_eq!(demo.name, "DemoLinux 1");
        assert_eq!(demo.family, OsFamily::Linux);
        assert_eq!(demo.media.len(), 2);
        assert_eq!(
            db.get("http://example.org/demowin/11").unwrap().family,
            OsFamily::Windows
        );
    }

    #[test]
    fn detects_by_iso_identity_and_prefers_the_host_architecture() {
        let db = db();
        let id = identity("DemoLinux-Live-1-x86_64", "DEMO PROJECT");
        let found = db.detect(&id, Architecture::Aarch64).unwrap();
        assert_eq!(found.os.id, "http://example.org/demolinux/1");
        assert_eq!(found.architecture, Architecture::Aarch64);
        assert!(found.live);
        let found = db.detect(&id, Architecture::X86_64).unwrap();
        assert_eq!(found.architecture, Architecture::X86_64);
    }

    #[test]
    fn all_fields_of_a_rule_must_match() {
        let db = db();
        assert!(
            db.detect(&identity("DemoLinux-Live-1", "OTHER"), Architecture::X86_64)
                .is_none()
        );
        assert!(
            db.detect(&identity("Unknown", ""), Architecture::X86_64)
                .is_none()
        );
        // Anchored patterns stay anchored
        assert!(
            db.detect(&identity("xDemoLinux-2", ""), Architecture::X86_64)
                .is_none()
        );
        assert!(
            db.detect(&identity("DemoLinux-2", ""), Architecture::X86_64)
                .is_some()
        );
    }

    #[test]
    fn equal_matches_prefer_the_newest_system() {
        let xml = |id: &str, date: &str| {
            format!(
                r#"<libosinfo><os id="{id}"><name>{id}</name><family>winnt</family><release-date>{date}</release-date>
                <media arch="x86_64"><iso><volume-id>^SAME_LABEL</volume-id></iso></media></os></libosinfo>"#
            )
        };
        let mut entries = parse_os_file(&xml("http://example.org/old", "2015-07-29")).unwrap();
        entries.extend(parse_os_file(&xml("http://example.org/new", "2021-10-05")).unwrap());
        let db = Database::from_entries(entries);
        let found = db
            .detect(&identity("SAME_LABEL_X64", ""), Architecture::X86_64)
            .unwrap();
        assert_eq!(found.os.id, "http://example.org/new");
    }

    #[test]
    fn resources_follow_derives_from() {
        let db = db();
        let two = db.get("http://example.org/demolinux/2").unwrap();
        let res = db.resources(two, Architecture::X86_64);
        assert_eq!(res.cpus, Some(4));
        assert_eq!(res.ram_bytes, Some(4294967296));
        let win = db.get("http://example.org/demowin/11").unwrap();
        // Only a minimum is listed: it is used
        assert_eq!(
            db.resources(win, Architecture::X86_64).storage_bytes,
            Some(68719476736)
        );
        assert_eq!(
            db.resources(win, Architecture::Aarch64),
            ResourceValues::default()
        );
    }

    #[test]
    fn loads_a_database_folder() {
        let root = std::env::temp_dir().join(format!("hostel-osinfo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("os/example.org")).unwrap();
        fs::write(root.join("os/example.org/demolinux.xml"), LINUX).unwrap();
        fs::write(root.join("os/example.org/broken.xml"), "<libosinfo").unwrap();
        let db = Database::load(&root);
        assert_eq!(db.entries.len(), 2);
        fs::remove_dir_all(&root).unwrap();
        assert!(Database::load(Path::new("/nonexistent")).entries.is_empty());
    }
}
