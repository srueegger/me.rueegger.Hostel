// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Export files (D18): a whole machine in one file, `Name.hostel-export`.
//!
//! The file is a tar archive compressed with Zstandard: [`Manifest`], then
//! `config.json`, then the rest of the package. An export file can come from
//! anybody, so an import trusts nothing in it: only known paths are unpacked,
//! disks may only refer to each other, and settings that reach out of the
//! machine are reset ([`adopt`]). The memory of snapshots is never part of
//! the file: libvirt and QEMU trust its content.

pub mod qcow2;

use std::collections::{BTreeSet, HashSet};
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::config::{
    self, Architecture, BootEntry, CONFIG_FILE, DiskFormat, LibvirtConnection, LoadError,
    MachineConfig, NetworkMode, validate,
};
use crate::snapshots::{self, SNAPSHOTS_DIR, Snapshot};

pub const EXTENSION: &str = "hostel-export";
pub const FORMAT: &str = "hostel-export";
pub const FORMAT_VERSION: u32 = 1;
const MANIFEST_FILE: &str = "export.json";
const NVRAM_FILE: &str = "nvram.fd";
const TPM_DIR: &str = "tpm";
const DISKS_DIR: &str = "disks";
const SNAPSHOT_FILE: &str = "snapshot.json";

const ZSTD_MAGIC: [u8; 4] = [0x28, 0xB5, 0x2F, 0xFD];
/// Fast, and disks of installed systems hardly get smaller above it.
const LEVEL: i32 = 3;
const MAX_THREADS: u32 = 8;
/// More than any real `config.json`; keeps a prepared file out of memory.
const MAX_JSON_BYTES: u64 = 4 * 1024 * 1024;
const BLOCK: usize = 64 * 1024;

/// The first entry of an export file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub format: String,
    pub format_version: u32,
    /// The size of all files together.
    pub content_bytes: u64,
    /// The space they take: disk files can have holes.
    pub disk_bytes: u64,
    pub snapshots: usize,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    Cancelled,
    /// Not an export file of Hostel.
    NotAnExport,
    /// Written by a newer Hostel.
    TooNew {
        version: u32,
    },
    /// Incomplete or changed.
    Damaged(String),
    /// Reaches for files outside of the machine.
    Unsafe(String),
    /// The target is full.
    NoSpace,
    /// The file system of the target does not take files this big (FAT).
    FileTooBig,
    Io(String),
}

impl std::fmt::Display for TransferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TransferError::Cancelled => f.write_str("cancelled"),
            TransferError::NotAnExport => f.write_str("not a Hostel export file"),
            TransferError::TooNew { version } => {
                write!(f, "format version {version} is newer than supported")
            }
            TransferError::Damaged(text) => write!(f, "damaged: {text}"),
            TransferError::Unsafe(text) => write!(f, "refused: {text}"),
            TransferError::NoSpace => f.write_str("no space left"),
            TransferError::FileTooBig => f.write_str("file too big for the file system"),
            TransferError::Io(text) => f.write_str(text),
        }
    }
}

/// The text of the error a cancelled reader ends with.
const CANCELLED: &str = "hostel: cancelled";

impl From<io::Error> for TransferError {
    fn from(error: io::Error) -> Self {
        match error.kind() {
            io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => TransferError::NoSpace,
            io::ErrorKind::FileTooLarge => TransferError::FileTooBig,
            _ if error.to_string().contains(CANCELLED) => TransferError::Cancelled,
            _ => TransferError::Io(error.to_string()),
        }
    }
}

/// An error while reading the archive: its content is the problem.
fn damaged(error: io::Error) -> TransferError {
    match TransferError::from(error) {
        TransferError::Io(text) => TransferError::Damaged(text),
        other => other,
    }
}

fn load_error(error: LoadError) -> TransferError {
    match error {
        LoadError::TooNew { version } => TransferError::TooNew { version },
        other => TransferError::Damaged(other.to_string()),
    }
}

/// Shared between the thread that works and the one that shows it.
#[derive(Debug, Default)]
pub struct Progress {
    done: AtomicU64,
    total: AtomicU64,
    cancelled: AtomicBool,
}

impl Progress {
    /// Between 0 and 1.
    pub fn fraction(&self) -> f64 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        (self.done.load(Ordering::Relaxed) as f64 / total as f64).min(1.0)
    }

    pub fn set_total(&self, bytes: u64) {
        self.total.store(bytes, Ordering::Relaxed);
    }

    pub fn set_done(&self, bytes: u64) {
        self.done.store(bytes, Ordering::Relaxed);
    }

    fn add(&self, bytes: u64) {
        self.done.fetch_add(bytes, Ordering::Relaxed);
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    fn check(&self) -> io::Result<()> {
        if self.is_cancelled() {
            Err(io::Error::other(CANCELLED))
        } else {
            Ok(())
        }
    }
}

/// Counts what is read and stops when the user cancels.
struct Watched<'a, R> {
    inner: R,
    progress: &'a Progress,
}

impl<R: Read> Read for Watched<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.progress.check()?;
        let count = self.inner.read(buffer)?;
        self.progress.add(count as u64);
        Ok(count)
    }
}

// --- Export ---------------------------------------------------------------

/// A disk file that goes into the archive in place of the one in the package.
#[derive(Debug, Clone)]
pub struct Replacement {
    /// The disk's id.
    pub disk: String,
    pub file: PathBuf,
}

/// Without what only means something on this computer. Paths would also tell
/// others the names of the user's folders.
fn without_host_paths(config: &mut MachineConfig) {
    config.media.clear();
    config
        .boot_order
        .retain(|entry| matches!(entry, BootEntry::Disk(_)));
    if config.boot_order.is_empty() {
        config.boot_order = config
            .disks
            .iter()
            .map(|disk| BootEntry::Disk(disk.id.clone()))
            .collect();
    }
    config.integrations.shared_folders.clear();
}

enum Content {
    Bytes(Vec<u8>),
    File(PathBuf),
}

fn add_folder(
    entries: &mut Vec<(String, Content)>,
    folder: &Path,
    name: &str,
) -> Result<(), TransferError> {
    if !folder.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let inner = format!("{name}/{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if kind.is_dir() {
            add_folder(entries, &entry.path(), &inner)?;
        } else if kind.is_file() {
            entries.push((inner, Content::File(entry.path())));
        }
    }
    Ok(())
}

/// The space a file takes; less than its length if it has holes.
fn allocated(metadata: &fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    metadata.len().min(metadata.blocks() * 512)
}

/// Writes the machine in `package` to `target`. The machine must not run, and
/// its deleted snapshots should be cleaned up. Without snapshots the caller
/// passes disks that stand on their own in `flat`, one per disk.
///
/// `target` only appears when it is complete.
pub fn pack(
    package: &Path,
    flat: Option<&[Replacement]>,
    target: &Path,
    progress: &Progress,
) -> Result<(), TransferError> {
    let mut machine = config::load(package).map_err(load_error)?;
    let mut entries = Vec::new();
    let mut count = 0;
    without_host_paths(&mut machine);

    if let Some(flat) = flat {
        machine.snapshot = None;
        for (index, disk) in machine.disks.iter_mut().enumerate() {
            let replacement = flat
                .iter()
                .find(|r| r.disk == disk.id)
                .ok_or_else(|| TransferError::Io(format!("no file for the disk {}", disk.id)))?;
            disk.format = DiskFormat::Qcow2;
            disk.file = if index == 0 {
                format!("{DISKS_DIR}/system.qcow2")
            } else {
                format!("{DISKS_DIR}/disk-{}.qcow2", index + 1)
            };
            entries.push((disk.file.clone(), Content::File(replacement.file.clone())));
        }
    } else {
        let mut disks: BTreeSet<String> = machine.disks.iter().map(|d| d.file.clone()).collect();
        for mut snapshot in snapshots::load_all(package).map_err(load_error)? {
            disks.extend(snapshot.config.disks.iter().map(|d| d.file.clone()));
            without_host_paths(&mut snapshot.config);
            snapshot.memory = false;
            count += usize::from(!snapshot.deleted);
            let folder = snapshots::folder(package, &snapshot.id);
            let name = format!("{SNAPSHOTS_DIR}/{}", snapshot.id);
            let json = serde_json::to_vec_pretty(&snapshot).map_err(io::Error::other)?;
            entries.push((format!("{name}/{SNAPSHOT_FILE}"), Content::Bytes(json)));
            let nvram = folder.join(NVRAM_FILE);
            if nvram.is_file() {
                entries.push((format!("{name}/{NVRAM_FILE}"), Content::File(nvram)));
            }
            add_folder(
                &mut entries,
                &folder.join(TPM_DIR),
                &format!("{name}/{TPM_DIR}"),
            )?;
        }
        for file in disks {
            entries.push((file.clone(), Content::File(package.join(&file))));
        }
    }
    let nvram = package.join(NVRAM_FILE);
    if nvram.is_file() {
        entries.push((NVRAM_FILE.to_string(), Content::File(nvram)));
    }
    add_folder(&mut entries, &package.join(TPM_DIR), TPM_DIR)?;
    entries.insert(
        0,
        (
            CONFIG_FILE.to_string(),
            Content::Bytes(config::to_json(&machine).into_bytes()),
        ),
    );

    let (mut content_bytes, mut disk_bytes) = (0, 0);
    for (name, content) in &entries {
        // What would not come in again does not go out either.
        if !is_known(Path::new(name)) {
            return Err(TransferError::Io(format!("unexpected file name {name}")));
        }
        let (length, space) = match content {
            Content::Bytes(bytes) => (bytes.len() as u64, bytes.len() as u64),
            Content::File(path) => {
                let metadata = fs::metadata(path)?;
                (metadata.len(), allocated(&metadata))
            }
        };
        content_bytes += length;
        disk_bytes += space;
    }
    progress.set_done(0);
    progress.set_total(content_bytes);
    let manifest = Manifest {
        format: FORMAT.to_string(),
        format_version: FORMAT_VERSION,
        content_bytes,
        disk_bytes,
        snapshots: count,
        extra: Map::new(),
    };
    let manifest = serde_json::to_vec_pretty(&manifest).map_err(io::Error::other)?;

    let name = target.file_name().unwrap_or_default().to_string_lossy();
    let temporary = target.with_file_name(format!(".{name}.part"));
    let result = write_archive(&temporary, manifest, entries, progress)
        .and_then(|()| Ok(fs::rename(&temporary, target)?));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn header(size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_mode(0o600);
    header.set_size(size);
    header
}

fn write_archive(
    path: &Path,
    manifest: Vec<u8>,
    entries: Vec<(String, Content)>,
    progress: &Progress,
) -> Result<(), TransferError> {
    let mut encoder = zstd::Encoder::new(BufWriter::new(File::create(path)?), LEVEL)?;
    encoder.include_checksum(true)?;
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
    encoder.multithread(threads.min(MAX_THREADS))?;
    let mut archive = tar::Builder::new(encoder);
    archive.append_data(
        &mut header(manifest.len() as u64),
        MANIFEST_FILE,
        manifest.as_slice(),
    )?;
    for (name, content) in entries {
        match content {
            Content::Bytes(bytes) => {
                let inner = bytes.as_slice();
                let reader = Watched { inner, progress };
                archive.append_data(&mut header(bytes.len() as u64), &name, reader)?;
            }
            Content::File(file) => {
                let file = File::open(file)?;
                let size = file.metadata()?.len();
                let inner = BufReader::with_capacity(BLOCK, file);
                archive.append_data(&mut header(size), &name, Watched { inner, progress })?;
            }
        }
    }
    let file = archive
        .into_inner()?
        .finish()?
        .into_inner()
        .map_err(|e| e.into_error())?;
    file.sync_all()?;
    Ok(())
}

// --- Import ---------------------------------------------------------------

/// What an export file holds, for the question before the import.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub manifest: Manifest,
    pub config: MachineConfig,
}

impl Summary {
    pub fn runs_on(&self, architecture: Architecture) -> bool {
        self.config.architecture == architecture
    }

    /// Whether [`adopt`] changes settings the user should know about.
    pub fn resets_settings(&self) -> bool {
        reaches_out(&self.config)
    }
}

type Decoder = zstd::Decoder<'static, BufReader<File>>;

fn open(path: &Path) -> Result<tar::Archive<Decoder>, TransferError> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 4];
    if file.read_exact(&mut magic).is_err() || magic != ZSTD_MAGIC {
        return Err(TransferError::NotAnExport);
    }
    file.seek(SeekFrom::Start(0))?;
    Ok(tar::Archive::new(zstd::Decoder::new(file)?))
}

fn entry_path<R: Read>(entry: &tar::Entry<'_, R>) -> Result<PathBuf, TransferError> {
    Ok(entry.path().map_err(damaged)?.into_owned())
}

/// Reads the next entry, which has to be the small text file `name`.
fn read_text<'a, R: Read + 'a>(
    entries: &mut impl Iterator<Item = io::Result<tar::Entry<'a, R>>>,
    name: &str,
) -> Result<String, TransferError> {
    let entry = entries
        .next()
        .ok_or_else(|| TransferError::Damaged(format!("{name} is missing")))?
        .map_err(damaged)?;
    if entry_path(&entry)? != Path::new(name) || entry.size() > MAX_JSON_BYTES {
        return Err(TransferError::Damaged(format!("{name} is missing")));
    }
    let mut text = String::new();
    entry
        .take(MAX_JSON_BYTES)
        .read_to_string(&mut text)
        .map_err(damaged)?;
    Ok(text)
}

fn read_summary<'a, R: Read + 'a>(
    entries: &mut impl Iterator<Item = io::Result<tar::Entry<'a, R>>>,
) -> Result<Summary, TransferError> {
    // Any other compressed archive ends up here, too.
    let text = read_text(entries, MANIFEST_FILE).map_err(|_| TransferError::NotAnExport)?;
    let value: Value = serde_json::from_str(&text).map_err(|_| TransferError::NotAnExport)?;
    if value.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(TransferError::NotAnExport);
    }
    match value.get("format_version").and_then(Value::as_u64) {
        Some(version) if version > u64::from(FORMAT_VERSION) => {
            return Err(TransferError::TooNew {
                version: version as u32,
            });
        }
        Some(1..) => {}
        _ => return Err(TransferError::Damaged("format_version is missing".into())),
    }
    let manifest =
        serde_json::from_value(value).map_err(|e| TransferError::Damaged(e.to_string()))?;
    let config = config::from_json(&read_text(entries, CONFIG_FILE)?).map_err(load_error)?;
    Ok(Summary { manifest, config })
}

/// Looks into an export file without unpacking it.
pub fn summary(path: &Path) -> Result<Summary, TransferError> {
    let mut archive = open(path)?;
    let mut entries = archive.entries().map_err(damaged)?;
    read_summary(&mut entries)
}

/// The name if it is a single, normal path component.
fn plain(component: Option<&Component>) -> Option<String> {
    match component {
        Some(Component::Normal(name)) => name.to_str().map(String::from),
        _ => None,
    }
}

/// Whether a package can hold a file at `path`.
fn is_known(path: &Path) -> bool {
    let parts: Vec<Component> = path.components().collect();
    let Some(names) = parts
        .iter()
        .map(|part| plain(Some(part)))
        .collect::<Option<Vec<String>>>()
    else {
        return false;
    };
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    matches!(
        names.as_slice(),
        [CONFIG_FILE | NVRAM_FILE]
            | [DISKS_DIR, _]
            | [TPM_DIR, _, ..]
            | [SNAPSHOTS_DIR, _, SNAPSHOT_FILE | NVRAM_FILE]
            | [SNAPSHOTS_DIR, _, TPM_DIR, _, ..]
    )
}

/// Copies and leaves out blocks of zeros, so that holes stay holes.
fn copy_sparse(reader: &mut impl Read, file: &mut File) -> io::Result<u64> {
    let mut buffer = vec![0u8; BLOCK];
    let mut length = 0;
    loop {
        let mut filled = 0;
        while filled < BLOCK {
            match reader.read(&mut buffer[filled..])? {
                0 => break,
                count => filled += count,
            }
        }
        if filled == 0 {
            break;
        }
        length += filled as u64;
        if buffer[..filled].iter().all(|byte| *byte == 0) {
            file.seek(SeekFrom::Current(filled as i64))?;
        } else {
            file.write_all(&buffer[..filled])?;
        }
    }
    file.set_len(length)?;
    Ok(length)
}

/// Unpacks the file into the empty folder `staging` and checks it. Call
/// [`adopt`] next. The caller removes the folder if this fails.
pub fn unpack(path: &Path, staging: &Path, progress: &Progress) -> Result<Summary, TransferError> {
    let mut archive = open(path)?;
    let summary;
    {
        let mut entries = archive.entries().map_err(damaged)?;
        summary = read_summary(&mut entries)?;
        let total = summary.manifest.content_bytes;
        progress.set_done(0);
        progress.set_total(total);
        config::save(staging, &summary.config)?;

        let mut written = 0u64;
        for entry in entries {
            let mut entry = entry.map_err(damaged)?;
            let name = entry_path(&entry)?;
            let refuse = || TransferError::Unsafe(name.display().to_string());
            if entry.header().entry_type() != tar::EntryType::Regular
                || !is_known(&name)
                || name == Path::new(CONFIG_FILE)
            {
                return Err(refuse());
            }
            // More than announced: the free space was checked for that.
            written = written.saturating_add(entry.size());
            if written > total {
                return Err(TransferError::Damaged("more data than announced".into()));
            }
            let target = staging.join(&name);
            if let Some(folder) = target.parent() {
                fs::create_dir_all(folder)?;
            }
            // Never an existing file: each name comes once.
            let mut file = File::create_new(&target).map_err(|error| {
                if error.kind() == io::ErrorKind::AlreadyExists {
                    refuse()
                } else {
                    error.into()
                }
            })?;
            let size = entry.size();
            let copied = copy_sparse(
                &mut Watched {
                    inner: &mut entry,
                    progress,
                },
                &mut file,
            )
            // The system's errors have a number, those of the archive do not.
            .map_err(|error| match error.raw_os_error() {
                Some(_) => TransferError::from(error),
                None => damaged(error),
            })?;
            if copied != size {
                return Err(TransferError::Damaged("incomplete file".into()));
            }
            file.sync_all()?;
        }
    }
    // The checksum comes at the very end.
    io::copy(&mut archive.into_inner(), &mut io::sink()).map_err(damaged)?;
    check(staging)?;
    Ok(summary)
}

/// The identity of an imported machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    pub id: String,
    pub mac: String,
}

fn reaches_out(config: &MachineConfig) -> bool {
    config.network.mode == NetworkMode::Bridged
        || config.linux.connection != LibvirtConnection::Session
        || config.integrations.microphone
        || config.integrations.usb_redirection
        || !config.integrations.shared_folders.is_empty()
}

fn adopt_config(config: &mut MachineConfig, name: &str, identity: Option<&Identity>) {
    without_host_paths(config);
    config.name = name.to_string();
    if config.network.mode == NetworkMode::Bridged {
        config.network.mode = NetworkMode::Nat;
    }
    config.network.bridge = None;
    config.linux.connection = LibvirtConnection::Session;
    config.integrations.microphone = false;
    config.integrations.usb_redirection = false;
    if let Some(identity) = identity {
        config.id = identity.id.clone();
        config.network.mac = identity.mac.clone();
    }
}

/// Makes the unpacked machine one of this computer: with the name `name`,
/// without access to anything outside (network bridge, microphone, files),
/// and with an identity of its own if it exists here already. Snapshots carry
/// settings, too: restoring one must not bring the old ones back.
pub fn adopt(
    package: &Path,
    name: &str,
    identity: Option<&Identity>,
) -> Result<MachineConfig, TransferError> {
    let mut machine = config::load(package).map_err(load_error)?;
    adopt_config(&mut machine, name, identity);
    for mut snapshot in snapshots::load_all(package).map_err(load_error)? {
        adopt_config(&mut snapshot.config, name, identity);
        snapshot.memory = false;
        snapshots::save(package, &snapshot)?;
    }
    config::save(package, &machine)?;
    Ok(machine)
}

fn is_id(text: &str) -> bool {
    !text.is_empty()
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// Checks an unpacked machine: nothing in it may refer to anything outside.
fn check(package: &Path) -> Result<(), TransferError> {
    let machine = config::load(package).map_err(load_error)?;
    let mut all = snapshots::load_all(package).map_err(load_error)?;
    // The ids become names of folders, which cleaning up removes.
    let folders = match fs::read_dir(package.join(SNAPSHOTS_DIR)) {
        Ok(entries) => entries
            .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
            .collect::<io::Result<HashSet<String>>>()?,
        Err(_) => HashSet::new(),
    };
    let ids: HashSet<String> = all.iter().map(|s| s.id.clone()).collect();
    if ids != folders || !ids.iter().all(|id| is_id(id)) || !is_id(&machine.id) {
        return Err(TransferError::Unsafe("invalid id".into()));
    }

    let mut files: Vec<(String, DiskFormat)> = Vec::new();
    let machine_as_snapshot = Snapshot::begin("", "", "", false, &machine);
    all.push(machine_as_snapshot);
    for Snapshot { config, .. } in &all {
        let mut config = config.clone();
        without_host_paths(&mut config);
        if config.network.mode == NetworkMode::Bridged {
            config.network.mode = NetworkMode::Nat;
        }
        if let Some(error) = validate(&config).first() {
            return Err(TransferError::Damaged(format!("{error:?}")));
        }
        for disk in &config.disks {
            files.push((disk.file.clone(), disk.format));
        }
    }
    for (file, format) in files {
        let mut parts = Path::new(&file).components();
        let (folder, name) = (plain(parts.next().as_ref()), plain(parts.next().as_ref()));
        if folder.as_deref() != Some(DISKS_DIR) || name.is_none() || parts.next().is_some() {
            return Err(TransferError::Unsafe(file));
        }
        check_disk(package, &file, format)?;
    }
    Ok(())
}

/// Follows a disk to its last base: all of them are in the disks' folder.
fn check_disk(package: &Path, file: &str, format: DiskFormat) -> Result<(), TransferError> {
    let mut path = package.join(file);
    if !path.is_file() {
        return Err(TransferError::Damaged(format!("{file} is missing")));
    }
    // libvirt tells QEMU that a raw image is one; it refers to nothing.
    if format == DiskFormat::Raw {
        return Ok(());
    }
    let folder = package.join(DISKS_DIR);
    let mut seen = HashSet::from([path.clone()]);
    loop {
        let base = qcow2::backing(&path)
            .map_err(|error| TransferError::Unsafe(format!("{file}: {error}")))?;
        let Some(base) = base else {
            return Ok(());
        };
        let refuse = || TransferError::Unsafe(format!("{file} is based on {}", base.file));
        // "name:rest" is a protocol to QEMU, unless "./" comes first.
        let name = match base.file.strip_prefix("./") {
            Some(name) => name,
            None if base.file.contains(':') => return Err(refuse()),
            None => base.file.as_str(),
        };
        if name.contains('/') || name == ".." || base.format.as_deref() != Some("qcow2") {
            return Err(refuse());
        }
        path = folder.join(name);
        if !path.is_file() || !seen.insert(path.clone()) {
            return Err(refuse());
        }
    }
}

#[cfg(test)]
mod tests;
