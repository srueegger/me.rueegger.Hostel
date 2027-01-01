// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

use super::*;

const OTHER: Architecture = Architecture::Aarch64;

/// A folder that disappears with the test.
struct Lab(PathBuf);

impl Lab {
    fn new(name: &str) -> Lab {
        let path =
            std::env::temp_dir().join(format!("hostel-transfer-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Lab(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Lab {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The start of a qcow2 image, all the checks look at.
fn qcow2(base: Option<(&str, &str)>, features: u64, content: u8) -> Vec<u8> {
    let mut image = vec![0u8; 104];
    image[..4].copy_from_slice(b"QFI\xfb");
    image[4..8].copy_from_slice(&3u32.to_be_bytes());
    image[72..80].copy_from_slice(&features.to_be_bytes());
    image[100..104].copy_from_slice(&104u32.to_be_bytes());
    if let Some((file, format)) = base {
        // An unknown extension first
        image.extend([0x12, 0x34, 0x56, 0x78, 0, 0, 0, 3, 1, 2, 3, 0, 0, 0, 0, 0]);
        image.extend(0xE279_2ACAu32.to_be_bytes());
        image.extend((format.len() as u32).to_be_bytes());
        image.extend(format.as_bytes());
        image.resize(image.len().next_multiple_of(8), 0);
        image.extend([0u8; 8]);
        let offset = image.len() as u64;
        image[8..16].copy_from_slice(&offset.to_be_bytes());
        image[16..20].copy_from_slice(&(file.len() as u32).to_be_bytes());
        image.extend(file.as_bytes());
    }
    // A hole in the middle, like an image with freed blocks
    image.resize(4 * BLOCK, 0);
    image.extend([content; 100]);
    image
}

fn write(path: PathBuf, content: impl AsRef<[u8]>) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, content).unwrap();
}

fn machine() -> MachineConfig {
    let mut config = MachineConfig::new(
        "6f1c2b0e",
        "Fedora",
        "2027-01-01T10:00:00Z",
        Architecture::X86_64,
        "52:54:00:00:00:01",
    );
    config.add_installer("/home/someone/Downloads/fedora.iso");
    config
}

/// A machine with one snapshot that was taken while it ran.
fn package(lab: &Lab) -> PathBuf {
    let package = lab.path("Fedora.hostel");
    let old = machine();
    let mut snapshot = Snapshot::begin("snap-1", "Before", "2027-01-01", true, &old);
    snapshot.deleted = false;
    let next = snapshots::on_new_disks(&old, "snap-1", "abc");
    write(package.join("disks/system.qcow2"), qcow2(None, 0, 1));
    write(
        package.join("disks/system-abc.qcow2"),
        qcow2(Some(("./system.qcow2", "qcow2")), 0, 2),
    );
    write(package.join("disks/left-over.qcow2"), "x");
    write(package.join("nvram.fd"), "machine");
    write(package.join("tpm/tpm2/state"), "tpm");
    write(package.join("guest-tools.iso"), "cd");
    write(package.join("snapshots/snap-1/nvram.fd"), "snapshot");
    write(package.join("snapshots/snap-1/memory.save"), "memory");
    snapshots::save(&package, &snapshot).unwrap();
    config::save(&package, &next).unwrap();
    package
}

fn files(folder: &Path) -> Vec<String> {
    let mut entries = Vec::new();
    add_folder(&mut entries, folder, "").unwrap();
    let mut names: Vec<String> = entries.into_iter().map(|(name, _)| name).collect();
    names.sort();
    names
}

#[test]
fn a_machine_survives_the_round_trip() {
    let lab = Lab::new("round-trip");
    let (package, file) = (package(&lab), lab.path("Fedora.hostel-export"));
    let progress = Progress::default();
    pack(&package, None, &file, &progress).unwrap();
    assert_eq!(progress.fraction(), 1.0);

    let found = summary(&file).unwrap();
    assert_eq!(found.config.name, "Fedora");
    assert_eq!(found.manifest.snapshots, 1);
    assert!(found.runs_on(Architecture::X86_64) && !found.runs_on(OTHER));
    assert!(!found.resets_settings());

    let target = lab.path("imported");
    let progress = Progress::default();
    assert_eq!(unpack(&file, &target, &progress).unwrap(), found);
    assert!(progress.fraction() > 0.99);
    assert_eq!(
        files(&target),
        [
            "/config.json",
            "/disks/system-abc.qcow2",
            "/disks/system.qcow2",
            "/nvram.fd",
            "/snapshots/snap-1/nvram.fd",
            "/snapshots/snap-1/snapshot.json",
            "/tpm/tpm2/state",
        ]
    );
    for name in ["disks/system-abc.qcow2", "disks/system.qcow2", "nvram.fd"] {
        assert_eq!(
            fs::read(package.join(name)).unwrap(),
            fs::read(target.join(name)).unwrap()
        );
    }
    // Nothing tells where the user keeps images
    assert!(found.config.media.is_empty());
    assert_eq!(
        found.config.boot_order,
        [BootEntry::Disk("system".to_string())]
    );
    let snapshot = &snapshots::load_all(&target).unwrap()[0];
    assert!(!snapshot.memory && snapshot.config.media.is_empty());
    // The machine itself is as before
    assert_eq!(config::load(&package).unwrap().media.len(), 1);
}

#[test]
fn without_snapshots_only_the_flat_disk_goes_out() {
    let lab = Lab::new("flat");
    let (package, file) = (package(&lab), lab.path("x.hostel-export"));
    write(lab.path("flat.qcow2"), qcow2(None, 0, 3));
    let flat = [Replacement {
        disk: "system".into(),
        file: lab.path("flat.qcow2"),
    }];
    pack(&package, Some(&flat), &file, &Progress::default()).unwrap();
    let target = lab.path("imported");
    let found = unpack(&file, &target, &Progress::default()).unwrap();
    assert_eq!(found.manifest.snapshots, 0);
    assert_eq!(found.config.snapshot, None);
    assert_eq!(
        files(&target),
        [
            "/config.json",
            "/disks/system.qcow2",
            "/nvram.fd",
            "/tpm/tpm2/state"
        ]
    );
}

#[test]
fn holes_stay_holes() {
    let lab = Lab::new("holes");
    let content = [vec![1u8; BLOCK], vec![0; 64 * BLOCK], vec![2; 10]].concat();
    for tail in [&[][..], &[0u8; 2 * BLOCK][..]] {
        let content = [&content[..], tail].concat();
        let path = lab.path(&format!("sparse-{}", tail.len()));
        let mut file = File::create(&path).unwrap();
        copy_sparse(&mut content.as_slice(), &mut file).unwrap();
        file.sync_all().unwrap();
        assert!(fs::read(&path).unwrap() == content);
        #[cfg(target_os = "linux")]
        assert!(allocated(&fs::metadata(&path).unwrap()) < 8 * BLOCK as u64);
    }
}

#[test]
fn cancelling_leaves_nothing_behind() {
    let lab = Lab::new("cancel");
    let (package, file) = (package(&lab), lab.path("x.hostel-export"));
    write(file.clone(), "an older export");
    let progress = Progress::default();
    progress.cancel();
    assert_eq!(
        pack(&package, None, &file, &progress),
        Err(TransferError::Cancelled)
    );
    assert_eq!(fs::read(&file).unwrap(), b"an older export");
    assert!(!lab.path(".x.hostel-export.part").exists());

    pack(&package, None, &file, &Progress::default()).unwrap();
    assert_eq!(
        unpack(&file, &lab.path("t"), &progress),
        Err(TransferError::Cancelled)
    );
}

#[test]
fn incomplete_and_foreign_files_are_recognised() {
    let lab = Lab::new("damaged");
    let (package, file) = (package(&lab), lab.path("x.hostel-export"));
    // Something that does not get small (a simple random sequence)
    let noise = (0..1_000_000u32).scan(1u32, |state, _| {
        *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        Some((*state >> 24) as u8)
    });
    write(package.join("nvram.fd"), noise.collect::<Vec<u8>>());
    pack(&package, None, &file, &Progress::default()).unwrap();
    let whole = fs::read(&file).unwrap();

    let attempt = |content: &[u8], name: &str| {
        write(file.clone(), content);
        unpack(&file, &lab.path(name), &Progress::default())
    };
    // Cut off, also just the checksum
    for (index, length) in [whole.len() / 2, whole.len() - 2].into_iter().enumerate() {
        let result = attempt(&whole[..length], &format!("cut-{index}"));
        assert!(
            matches!(result, Err(TransferError::Damaged(_))),
            "{result:?}"
        );
    }
    // A flipped bit in the checksum
    let mut changed = whole.clone();
    *changed.last_mut().unwrap() ^= 1;
    let result = attempt(&changed, "changed");
    assert!(
        matches!(result, Err(TransferError::Damaged(_))),
        "{result:?}"
    );

    for foreign in [&b""[..], b"PK\x03\x04 a zip file", b"{}"] {
        write(file.clone(), foreign);
        assert_eq!(summary(&file), Err(TransferError::NotAnExport));
    }
    let other = zstd::encode_all(&b"some other text"[..], 1).unwrap();
    write(file.clone(), other);
    assert_eq!(summary(&file), Err(TransferError::NotAnExport));
    assert!(matches!(
        summary(&lab.path("gone")),
        Err(TransferError::Io(_))
    ));
}

/// A prepared export file.
struct Forgery {
    manifest: Value,
    config: MachineConfig,
    entries: Vec<(tar::Header, String, Vec<u8>)>,
}

impl Forgery {
    fn new() -> Forgery {
        Forgery {
            manifest: serde_json::json!({
                "format": FORMAT, "format_version": 1,
                "content_bytes": 100_000_000, "disk_bytes": 1, "snapshots": 0
            }),
            config: {
                let mut config = machine();
                without_host_paths(&mut config);
                config
            },
            entries: Vec::new(),
        }
    }

    fn with(mut self, name: &str, content: impl AsRef<[u8]>) -> Self {
        let content = content.as_ref().to_vec();
        self.entries
            .push((header(content.len() as u64), name.to_string(), content));
        self
    }

    fn disk(self, image: Vec<u8>) -> Self {
        self.with("disks/system.qcow2", image)
    }

    fn unpack(self, lab: &Lab) -> Result<Summary, TransferError> {
        let file = lab.path("forged.hostel-export");
        let encoder = zstd::Encoder::new(File::create(&file).unwrap(), 1).unwrap();
        let mut archive = tar::Builder::new(encoder);
        let manifest = self.manifest.to_string();
        let config = config::to_json(&self.config);
        for (name, text) in [(MANIFEST_FILE, manifest), (CONFIG_FILE, config)] {
            archive
                .append_data(&mut header(text.len() as u64), name, text.as_bytes())
                .unwrap();
        }
        for (mut header, name, content) in self.entries {
            // Written by hand: the library refuses ".." itself
            header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
            header.set_cksum();
            archive.append(&header, content.as_slice()).unwrap();
        }
        archive.into_inner().unwrap().finish().unwrap();
        let target = lab.path("target");
        let _ = fs::remove_dir_all(&target);
        unpack(&file, &target, &Progress::default())
    }
}

fn assert_unsafe(result: Result<Summary, TransferError>, what: &str) {
    assert!(
        matches!(result, Err(TransferError::Unsafe(_))),
        "{what}: {result:?}"
    );
}

#[test]
fn a_plain_forgery_is_accepted() {
    // Otherwise the tests below would prove nothing.
    let lab = Lab::new("plain");
    Forgery::new().disk(qcow2(None, 0, 1)).unpack(&lab).unwrap();
}

#[test]
fn paths_outside_of_the_package_are_refused() {
    let lab = Lab::new("paths");
    for name in [
        "../evil",
        "disks/../../evil",
        "/tmp/hostel-evil",
        "disks",
        "disks/sub/file",
        "run-me.sh",
        "config.json",
        "snapshots/a/memory.save",
        "snapshots/../evil/nvram.fd",
    ] {
        let forgery = Forgery::new().disk(qcow2(None, 0, 1)).with(name, "x");
        assert_unsafe(forgery.unpack(&lab), name);
    }
    assert!(!lab.path("evil").exists());
    // The same file twice
    let forgery = Forgery::new()
        .disk(qcow2(None, 0, 1))
        .disk(qcow2(None, 0, 1));
    assert_unsafe(forgery.unpack(&lab), "twice");
}

#[test]
fn links_and_devices_are_refused() {
    let lab = Lab::new("links");
    for kind in [
        tar::EntryType::Symlink,
        tar::EntryType::Link,
        tar::EntryType::Char,
        tar::EntryType::Fifo,
        tar::EntryType::Directory,
    ] {
        let mut forgery = Forgery::new().with("nvram.fd", "");
        forgery.entries[0].0.set_entry_type(kind);
        forgery.entries[0].0.set_link_name("/etc/passwd").unwrap();
        assert_unsafe(forgery.unpack(&lab), &format!("{kind:?}"));
    }
}

#[test]
fn disks_cannot_reach_other_files() {
    let lab = Lab::new("disks");
    for (base, format) in [
        ("/etc/passwd", "raw"),
        ("/etc/passwd", "qcow2"),
        ("../nvram.fd", "qcow2"),
        ("./../nvram.fd", "qcow2"),
        ("..", "qcow2"),
        ("json:{\"driver\":\"file\"}", "qcow2"),
        ("nbd://example.org/x", "qcow2"),
        ("./missing.qcow2", "qcow2"),
        // A raw base: its first bytes would decide what it is
        ("./base.qcow2", "raw"),
        ("./base.qcow2", ""),
        // In a circle
        ("./system.qcow2", "qcow2"),
    ] {
        let forgery = Forgery::new()
            .disk(qcow2(Some((base, format)), 0, 1))
            .with("disks/base.qcow2", qcow2(None, 0, 1));
        assert_unsafe(forgery.unpack(&lab), base);
    }
    // The base of the base
    let forgery = Forgery::new()
        .disk(qcow2(Some(("base.qcow2", "qcow2")), 0, 1))
        .with(
            "disks/base.qcow2",
            qcow2(Some(("/etc/passwd", "raw")), 0, 1),
        );
    assert_unsafe(forgery.unpack(&lab), "second base");
    let forgery = Forgery::new().disk(qcow2(None, EXTERNAL, 1));
    assert_unsafe(forgery.unpack(&lab), "external data");
    let forgery = Forgery::new().disk(b"raw content, long enough for a header".repeat(9));
    assert_unsafe(forgery.unpack(&lab), "not qcow2");
}

const EXTERNAL: u64 = 4;

#[test]
fn settings_cannot_reach_other_files() {
    let lab = Lab::new("settings");
    for file in ["nvram.fd", "disks", "disks/sub/x", "./x"] {
        let mut forgery = Forgery::new().disk(qcow2(None, 0, 1));
        forgery.config.disks[0].file = file.into();
        assert_unsafe(forgery.unpack(&lab), file);
    }
    for file in ["/etc/passwd", "../x"] {
        let mut forgery = Forgery::new().disk(qcow2(None, 0, 1));
        forgery.config.disks[0].file = file.into();
        assert!(forgery.unpack(&lab).is_err(), "{file}");
    }
    let mut forgery = Forgery::new().disk(qcow2(None, 0, 1));
    forgery.config.id = "../../x".into();
    assert_unsafe(forgery.unpack(&lab), "id");

    // A snapshot whose id names another folder than its own
    let mut snapshot = Snapshot::begin("../../x", "S", "now", false, &machine());
    let json = serde_json::to_vec(&snapshot).unwrap();
    let forgery = Forgery::new()
        .disk(qcow2(None, 0, 1))
        .with("snapshots/a/snapshot.json", json);
    assert_unsafe(forgery.unpack(&lab), "snapshot id");

    // Settings that only come back with the snapshot
    snapshot.id = "a".into();
    snapshot.config.disks[0].file = "/etc/passwd".into();
    let json = serde_json::to_vec(&snapshot).unwrap();
    let forgery = Forgery::new()
        .disk(qcow2(None, 0, 1))
        .with("snapshots/a/snapshot.json", json);
    assert!(forgery.unpack(&lab).is_err());
}

#[test]
fn more_data_than_announced_is_refused() {
    let lab = Lab::new("bomb");
    let mut forgery = Forgery::new().disk(qcow2(None, 0, 1));
    forgery.manifest["content_bytes"] = 1000.into();
    assert!(matches!(
        forgery.unpack(&lab),
        Err(TransferError::Damaged(_))
    ));
}

#[test]
fn newer_versions_are_not_opened() {
    let lab = Lab::new("newer");
    let mut forgery = Forgery::new();
    forgery.manifest["format_version"] = 2.into();
    assert_eq!(
        forgery.unpack(&lab),
        Err(TransferError::TooNew { version: 2 })
    );
    let mut forgery = Forgery::new();
    forgery.config.format_version = 9;
    assert_eq!(
        forgery.unpack(&lab),
        Err(TransferError::TooNew { version: 9 })
    );
}

#[test]
fn an_imported_machine_keeps_to_itself() {
    let lab = Lab::new("adopt");
    let package = package(&lab);
    let reach_out = |config: &mut MachineConfig| {
        config.network.mode = NetworkMode::Bridged;
        config.network.bridge = Some("virbr0".into());
        config.linux.connection = LibvirtConnection::System;
        config.integrations.microphone = true;
        config.integrations.usb_redirection = true;
        config.integrations.shared_folders =
            serde_json::from_str(r#"[{"tag": "hostel", "path": "/home"}]"#).unwrap();
    };
    let mut config = config::load(&package).unwrap();
    reach_out(&mut config);
    assert!(reaches_out(&config));
    config::save(&package, &config).unwrap();
    let mut snapshot = snapshots::load_all(&package).unwrap().remove(0);
    reach_out(&mut snapshot.config);
    snapshots::save(&package, &snapshot).unwrap();

    let identity = Identity {
        id: "new".into(),
        mac: "52:54:00:00:00:02".into(),
    };
    let adopted = adopt(&package, "Copy", Some(&identity)).unwrap();
    assert_eq!(config::load(&package).unwrap(), adopted);
    let snapshot = snapshots::load_all(&package).unwrap().remove(0);
    assert!(!snapshot.memory);
    for config in [&adopted, &snapshot.config] {
        assert!(!reaches_out(config));
        assert_eq!((config.id.as_str(), config.name.as_str()), ("new", "Copy"));
        assert_eq!(config.network.mac, identity.mac);
        assert!(config.media.is_empty());
        assert!(validate(config).is_empty());
    }

    // The same machine on a new computer stays the same
    let again = adopt(&package, "Copy", None).unwrap();
    assert_eq!(again.id, "new");
}
