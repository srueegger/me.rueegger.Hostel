// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Operating systems that osinfo-db does not know (yet), in osinfo-db's
//! format, written for Hostel. They derive from the system they are based
//! on, so they inherit its recommended resources. An entry without a release
//! date covers versions newer than the list: a dated entry wins over it.
//!
//! Plus the generic fallback: an unknown image with the system id `LINUX`
//! is still a Linux system and gets Linux defaults.

use super::{Database, OsEntry, parse_os_file};

/// The id of the generic Linux entry.
pub const GENERIC_LINUX: &str = "https://rueegger.me/hostel/os/linux";

const SUPPLEMENT: &str = r#"<?xml version="1.0"?>
<libosinfo version="0.0.1">
  <os id="https://linuxmint.com/linuxmint/22">
    <name>Linux Mint 22</name>
    <version>22</version>
    <family>linux</family>
    <release-date>2024-07-25</release-date>
    <derives-from id="http://ubuntu.com/ubuntu/24.04"/>
    <media arch="x86_64" live="true">
      <iso><volume-id>^Linux Mint 22(\.\d+)? .*64-bit$</volume-id></iso>
    </media>
    <resources arch="all">
      <minimum><n-cpus>1</n-cpus><ram>2147483648</ram><storage>21474836480</storage></minimum>
      <recommended><n-cpus>2</n-cpus><ram>4294967296</ram><storage>107374182400</storage></recommended>
    </resources>
  </os>
  <os id="https://linuxmint.com/linuxmint/21">
    <name>Linux Mint 21</name>
    <version>21</version>
    <family>linux</family>
    <release-date>2022-07-31</release-date>
    <derives-from id="http://ubuntu.com/ubuntu/22.04"/>
    <media arch="x86_64" live="true">
      <iso><volume-id>^Linux Mint 21(\.\d+)? .*64-bit$</volume-id></iso>
    </media>
    <resources arch="all">
      <minimum><n-cpus>1</n-cpus><ram>2147483648</ram><storage>21474836480</storage></minimum>
      <recommended><n-cpus>2</n-cpus><ram>4294967296</ram><storage>107374182400</storage></recommended>
    </resources>
  </os>
  <os id="http://ubuntu.com/ubuntu/26.04">
    <name>Ubuntu 26.04 LTS</name>
    <version>26.04</version>
    <family>linux</family>
    <release-date>2026-04-23</release-date>
    <media arch="x86_64" live="true">
      <iso><volume-id>^Ubuntu(-Server)? 26\.04(\.\d+)? LTS amd64$</volume-id></iso>
    </media>
    <media arch="aarch64" live="true">
      <iso><volume-id>^Ubuntu(-Server)? 26\.04(\.\d+)? LTS arm64$</volume-id></iso>
    </media>
    <resources arch="all">
      <recommended><n-cpus>2</n-cpus><ram>4294967296</ram><storage>26843545600</storage></recommended>
    </resources>
  </os>
  <os id="https://rueegger.me/hostel/os/ubuntu">
    <name>Ubuntu</name>
    <family>linux</family>
    <media arch="x86_64" live="true">
      <iso><volume-id>^Ubuntu(-Server)? \d\d\.\d\d(\.\d+)?( LTS)? amd64$</volume-id></iso>
    </media>
    <media arch="aarch64" live="true">
      <iso><volume-id>^Ubuntu(-Server)? \d\d\.\d\d(\.\d+)?( LTS)? arm64$</volume-id></iso>
    </media>
    <resources arch="all">
      <recommended><n-cpus>2</n-cpus><ram>4294967296</ram><storage>26843545600</storage></recommended>
    </resources>
  </os>
  <os id="https://linuxmint.com/linuxmint/unknown">
    <name>Linux Mint</name>
    <family>linux</family>
    <media arch="x86_64" live="true">
      <iso><volume-id>^Linux Mint \d+(\.\d+)? .*64-bit$</volume-id></iso>
    </media>
    <resources arch="all">
      <minimum><n-cpus>1</n-cpus><ram>2147483648</ram><storage>21474836480</storage></minimum>
      <recommended><n-cpus>2</n-cpus><ram>4294967296</ram><storage>107374182400</storage></recommended>
    </resources>
  </os>
  <os id="https://rueegger.me/hostel/os/linux">
    <name>Linux</name>
    <family>linux</family>
    <resources arch="all">
      <recommended><n-cpus>2</n-cpus><ram>4294967296</ram><storage>34359738368</storage></recommended>
    </resources>
  </os>
</libosinfo>"#;

/// Hostel's own entries.
pub fn entries() -> Vec<OsEntry> {
    parse_os_file(SUPPLEMENT).expect("the built-in supplement is valid")
}

impl Database {
    /// Adds Hostel's own entries. Where both know a system, osinfo-db's entry
    /// stays and only gets Hostel's media rules in addition (osinfo-db's rule
    /// for Ubuntu 26.04 misses the "LTS" of the released images).
    pub fn with_supplement(self) -> Database {
        let mut entries = self.entries;
        for own in self::entries() {
            match entries.iter_mut().find(|e| e.id == own.id) {
                Some(known) => known.media.extend(own.media),
                None => entries.push(own),
            }
        }
        Database::from_entries(entries)
    }

    /// The generic Linux entry, for images that only say they are Linux.
    pub fn generic_linux(&self) -> Option<&OsEntry> {
        self.get(GENERIC_LINUX)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Architecture;
    use crate::osinfo::iso::IsoIdentity;

    fn identity(volume: &str) -> IsoIdentity {
        IsoIdentity {
            system_id: "LINUX".into(),
            volume_id: volume.into(),
            ..Default::default()
        }
    }

    #[test]
    fn supplement_parses() {
        assert_eq!(entries().len(), 6);
    }

    #[test]
    fn detects_linux_mint() {
        let db = Database::default().with_supplement();
        for (volume, id) in [
            (
                "Linux Mint 22.1 Cinnamon 64-bit",
                "https://linuxmint.com/linuxmint/22",
            ),
            (
                "Linux Mint 22 Xfce 64-bit",
                "https://linuxmint.com/linuxmint/22",
            ),
            (
                "Linux Mint 21.3 MATE 64-bit",
                "https://linuxmint.com/linuxmint/21",
            ),
            // Newer than the list: still Linux Mint, without a version
            (
                "Linux Mint 27 Cinnamon 64-bit",
                "https://linuxmint.com/linuxmint/unknown",
            ),
            (
                "Linux Mint 28.1 Xfce 64-bit",
                "https://linuxmint.com/linuxmint/unknown",
            ),
        ] {
            let found = db.detect(&identity(volume), Architecture::X86_64).unwrap();
            assert_eq!(found.os.id, id, "{volume}");
        }
    }

    #[test]
    fn extends_the_media_rules_of_known_systems() {
        let known = parse_os_file(
            r#"<libosinfo><os id="http://ubuntu.com/ubuntu/26.04">
                <name>From osinfo-db</name><family>linux</family>
                <release-date>2026-04-23</release-date>
                <media arch="x86_64"><iso><volume-id>^Ubuntu 26.04 amd64$</volume-id></iso></media>
            </os></libosinfo>"#,
        )
        .unwrap();
        let db = Database::from_entries(known).with_supplement();
        for volume in ["Ubuntu 26.04 amd64", "Ubuntu 26.04.1 LTS amd64"] {
            let found = db.detect(&identity(volume), Architecture::X86_64).unwrap();
            assert_eq!(found.os.name, "From osinfo-db", "{volume}");
        }
        // Newer than both lists
        let found = db
            .detect(&identity("Ubuntu 28.04 LTS amd64"), Architecture::X86_64)
            .unwrap();
        assert_eq!(found.os.name, "Ubuntu");
    }

    #[test]
    fn generic_linux_exists() {
        let db = Database::default().with_supplement();
        assert_eq!(db.generic_linux().unwrap().name, "Linux");
    }
}
