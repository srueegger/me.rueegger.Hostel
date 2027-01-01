// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! libvirt domain XML from a machine configuration (D10).
//!
//! Hostel starts machines as transient libvirt domains, created from
//! `config.json` on every start: libvirt keeps nothing outside the `.hostel`
//! package, so a package can be moved or copied (D18) and there is never a
//! second, diverging configuration.

use std::fmt::Write;
use std::path::{Path, PathBuf};

use crate::config::{
    Architecture, BootEntry, DiskFormat, FirmwareType, MachineConfig, NetworkMode, OsFamily,
};
use crate::shared_folder;

/// The libvirt domain name of a machine: unique and independent of the
/// (changeable) display name.
pub fn domain_name(config: &MachineConfig) -> String {
    format!("hostel-{}", config.id)
}

/// The XML namespace of Hostel's metadata in a domain.
pub const METADATA_NAMESPACE: &str = "https://rueegger.me/hostel/1";

/// What the domain needs besides the configuration.
#[derive(Debug, Clone)]
pub struct Environment {
    /// The `.hostel` package.
    pub package: PathBuf,
    /// Whether KVM is available (otherwise QEMU emulates the CPU).
    pub kvm: bool,
    /// The UNIX socket SPICE listens on.
    pub spice_socket: PathBuf,
    /// The program `hostel-share`, if folders can be shared here.
    pub share_helper: Option<PathBuf>,
    /// Whether QEMU can take USB devices of the computer over SPICE.
    pub usb_devices: bool,
}

pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

fn path_text(path: &Path) -> String {
    escape(&path.to_string_lossy())
}

/// Device names: `vda`, `vdb`, … / `sda`, …
fn device_name(prefix: &str, index: usize) -> String {
    let letter = (b'a' + (index % 26) as u8) as char;
    format!("{prefix}{letter}")
}

/// Windows has no virtio drivers on its installation media.
fn windows(config: &MachineConfig) -> bool {
    config
        .os
        .as_ref()
        .is_some_and(|os| os.family == OsFamily::Windows)
}

/// The boot position (1-based) of an entry, if it is in `boot_order`.
fn boot_index(config: &MachineConfig, entry: &BootEntry) -> Option<usize> {
    config
        .boot_order
        .iter()
        .position(|e| e == entry)
        .map(|i| i + 1)
}

/// Disks: virtio where the guest has drivers, SATA for Windows (x86).
fn disk_bus(config: &MachineConfig) -> (&'static str, &'static str) {
    if windows(config) && config.architecture != Architecture::Aarch64 {
        ("sata", "sd")
    } else {
        ("virtio", "vd")
    }
}

/// The names of the disks in the domain.
pub fn disk_devices(config: &MachineConfig) -> Vec<String> {
    let (_, prefix) = disk_bus(config);
    (0..config.disks.len())
        .map(|index| device_name(prefix, index))
        .collect()
}

/// The names of the installation media, behind disks on the same bus.
pub fn media_devices(config: &MachineConfig) -> Vec<String> {
    let offset = match disk_bus(config) {
        ("sata", _) => config.disks.len(),
        _ => 0,
    };
    (offset..offset + config.media.len())
        .map(|index| device_name("sd", index))
        .collect()
}

/// The XML for a snapshot of the running machine `config`: its memory goes
/// to `memory`, the machine continues on the (existing) disk files of `next`.
pub fn snapshot_xml(
    config: &MachineConfig,
    next: &MachineConfig,
    package: &Path,
    memory: &Path,
) -> String {
    let (_, prefix) = disk_bus(config);
    let mut x = String::from("<domainsnapshot>\n");
    let _ = writeln!(
        x,
        "  <memory snapshot='external' file='{}'/>",
        path_text(memory)
    );
    let _ = writeln!(x, "  <disks>");
    for (index, disk) in next.disks.iter().enumerate() {
        let _ = writeln!(
            x,
            "    <disk name='{}' snapshot='external'><driver type='qcow2'/><source file='{}'/></disk>",
            device_name(prefix, index),
            path_text(&package.join(&disk.file))
        );
    }
    let _ = writeln!(x, "  </disks>");
    x.push_str("</domainsnapshot>\n");
    x
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

/// The value of the first `name=` attribute after `start`, as written.
fn attribute<'a>(xml: &'a str, start: &str, name: &str) -> Option<&'a str> {
    let rest = &xml[xml.find(start)?..];
    let rest = &rest[rest.find(&format!(" {name}="))? + name.len() + 2..];
    let quote = rest.chars().next()?;
    rest[1..].split(quote).next()
}

/// The XML saved with a snapshot's memory, adapted to where the machine
/// continues: new disk files (`old` → `new`), the package if it was moved,
/// the SPICE socket. Everything else must stay: the memory fits only
/// the same virtual hardware.
pub fn restored_xml(
    saved: &str,
    old: &MachineConfig,
    new: &MachineConfig,
    env: &Environment,
) -> String {
    let mut xml = saved.to_string();
    if let Some(package) = attribute(saved, "<hostel:machine", "package") {
        let package = format!("{}/", escape(&unescape(package)));
        xml = xml.replace(&package, &format!("{}/", path_text(&env.package)));
    }
    for disk in &old.disks {
        if let Some(next) = new.disks.iter().find(|d| d.id == disk.id) {
            xml = xml.replace(
                &format!("'{}'", path_text(&env.package.join(&disk.file))),
                &format!("'{}'", path_text(&env.package.join(&next.file))),
            );
        }
    }
    if let Some(socket) = attribute(&xml, "<listen type='socket'", "socket").map(String::from) {
        xml = xml.replace(
            &format!("socket='{socket}'"),
            &format!("socket='{}'", path_text(&env.spice_socket)),
        );
    }
    xml
}

/// The domain XML for `config`.
pub fn domain_xml(config: &MachineConfig, env: &Environment) -> String {
    let windows = windows(config);
    let arm = config.architecture == Architecture::Aarch64;
    let mut x = String::new();

    let domain_type = if env.kvm { "kvm" } else { "qemu" };
    let _ = writeln!(x, "<domain type='{domain_type}'>");
    let _ = writeln!(x, "  <name>{}</name>", escape(&domain_name(config)));
    if is_uuid(&config.id) {
        let _ = writeln!(x, "  <uuid>{}</uuid>", config.id);
    }
    let _ = writeln!(x, "  <title>{}</title>", escape(&config.name));
    let _ = writeln!(
        x,
        "  <metadata><hostel:machine xmlns:hostel='{METADATA_NAMESPACE}' package='{}'/></metadata>",
        path_text(&env.package)
    );
    let _ = writeln!(x, "  <memory unit='MiB'>{}</memory>", config.memory.mib);
    let _ = writeln!(x, "  <vcpu>{}</vcpu>", config.cpu.cores);
    // Needed by virtiofsd, also for a folder that is switched on later.
    if env.share_helper.is_some() {
        x.push_str(
            "  <memoryBacking><source type='memfd'/><access mode='shared'/></memoryBacking>\n",
        );
    }

    // Firmware and machine
    let uefi = config.firmware.kind == FirmwareType::Uefi;
    let secure = uefi && config.firmware.secure_boot;
    if uefi {
        let _ = writeln!(x, "  <os firmware='efi'>");
    } else {
        let _ = writeln!(x, "  <os>");
    }
    let _ = writeln!(
        x,
        "    <type arch='{}' machine='{}'>hvm</type>",
        config.architecture.as_str(),
        escape(&config.linux.machine)
    );
    if uefi {
        let enabled = |on: bool| if on { "yes" } else { "no" };
        let _ = writeln!(
            x,
            "    <firmware><feature enabled='{}' name='secure-boot'/><feature enabled='{}' name='enrolled-keys'/></firmware>",
            enabled(secure),
            enabled(secure)
        );
        if secure {
            let _ = writeln!(x, "    <loader secure='yes'/>");
        }
        let _ = writeln!(
            x,
            "    <nvram>{}</nvram>",
            path_text(&env.package.join("nvram.fd"))
        );
    }
    let _ = writeln!(x, "  </os>");

    let _ = write!(x, "  <features><acpi/>");
    if !arm {
        let _ = write!(x, "<apic/>");
    }
    if secure {
        let _ = write!(x, "<smm state='on'/>");
    }
    if windows && env.kvm {
        let _ = write!(
            x,
            "<hyperv mode='custom'><relaxed state='on'/><vapic state='on'/><spinlocks state='on' retries='8191'/></hyperv>"
        );
    }
    let _ = writeln!(x, "</features>");
    if env.kvm {
        let _ = writeln!(x, "  <cpu mode='host-passthrough'/>");
    }
    // Windows expects the hardware clock in local time.
    let offset = if windows { "localtime" } else { "utc" };
    let _ = writeln!(x, "  <clock offset='{offset}'/>");
    let _ = writeln!(x, "  <on_poweroff>destroy</on_poweroff>");
    let _ = writeln!(x, "  <on_reboot>restart</on_reboot>");
    let _ = writeln!(x, "  <on_crash>destroy</on_crash>");

    let _ = writeln!(x, "  <devices>");

    let (disk_bus, disk_prefix) = disk_bus(config);
    for (index, disk) in config.disks.iter().enumerate() {
        let format = match disk.format {
            DiskFormat::Qcow2 => "qcow2",
            DiskFormat::Raw => "raw",
        };
        let _ = writeln!(x, "    <disk type='file' device='disk'>");
        let _ = writeln!(
            x,
            "      <driver name='qemu' type='{format}' discard='unmap'/>"
        );
        let _ = writeln!(
            x,
            "      <source file='{}'/>",
            path_text(&env.package.join(&disk.file))
        );
        let _ = writeln!(
            x,
            "      <target dev='{}' bus='{disk_bus}'/>",
            device_name(disk_prefix, index)
        );
        if let Some(order) = boot_index(config, &BootEntry::Disk(disk.id.clone())) {
            let _ = writeln!(x, "      <boot order='{order}'/>");
        }
        let _ = writeln!(x, "    </disk>");
    }

    // Installation media: SATA on x86 (q35), SCSI on Arm (virt has no AHCI).
    let media_bus = if arm { "scsi" } else { "sata" };
    let media_devices = media_devices(config);
    for (index, media) in config.media.iter().enumerate() {
        let _ = writeln!(x, "    <disk type='file' device='cdrom'>");
        let _ = writeln!(x, "      <driver name='qemu' type='raw'/>");
        let _ = writeln!(x, "      <source file='{}'/>", escape(&media.file));
        let _ = writeln!(
            x,
            "      <target dev='{}' bus='{media_bus}'/>",
            media_devices[index]
        );
        let _ = writeln!(x, "      <readonly/>");
        if let Some(order) = boot_index(config, &BootEntry::Media(media.id.clone())) {
            let _ = writeln!(x, "      <boot order='{order}'/>");
        }
        let _ = writeln!(x, "    </disk>");
    }
    if arm && !config.media.is_empty() {
        let _ = writeln!(x, "    <controller type='scsi' model='virtio-scsi'/>");
    }

    let _ = writeln!(
        x,
        "    <controller type='usb' model='qemu-xhci' ports='15'/>"
    );
    if env.usb_devices {
        for _ in 0..crate::usb::MAX_DEVICES {
            let _ = writeln!(x, "    <redirdev bus='usb' type='spicevmc'/>");
        }
    }
    // Absolute pointer: the pointer follows the host's without capturing.
    let _ = writeln!(x, "    <input type='tablet' bus='usb'/>");
    let _ = writeln!(x, "    <input type='keyboard' bus='usb'/>");

    // Network
    let model = if windows { "e1000e" } else { "virtio" };
    match config.network.mode {
        NetworkMode::Nat => {
            let _ = writeln!(
                x,
                "    <interface type='user'><mac address='{}'/><model type='{model}'/></interface>",
                escape(&config.network.mac)
            );
        }
        NetworkMode::Bridged => {
            let _ = writeln!(
                x,
                "    <interface type='bridge'><mac address='{}'/><source bridge='{}'/><model type='{model}'/></interface>",
                escape(&config.network.mac),
                escape(config.network.bridge.as_deref().unwrap_or_default())
            );
        }
        NetworkMode::None => {}
    }

    // Display over SPICE on a UNIX socket (no network port).
    let _ = writeln!(x, "    <graphics type='spice'>");
    let _ = writeln!(
        x,
        "      <listen type='socket' socket='{}'/>",
        path_text(&env.spice_socket)
    );
    let _ = writeln!(x, "      <image compression='off'/>");
    if !config.integrations.clipboard {
        // The guest's agent also serves the resolution: refuse its clipboard.
        let _ = writeln!(x, "      <clipboard copypaste='no'/>");
    }
    let _ = writeln!(x, "    </graphics>");
    // virtio-gpu follows the window size through the SPICE agent; Windows
    // installs without virtio drivers and gets a standard VGA.
    let video = if windows && !arm { "vga" } else { "virtio" };
    let _ = writeln!(x, "    <video><model type='{video}' heads='1'/></video>");
    if config.integrations.clipboard || config.integrations.auto_resize {
        let _ = writeln!(
            x,
            "    <channel type='spicevmc'><target type='virtio' name='com.redhat.spice.0'/></channel>"
        );
    }
    // QEMU guest agent: clean shutdown and more
    let _ = writeln!(
        x,
        "    <channel type='unix'><target type='virtio' name='org.qemu.guest_agent.0'/></channel>"
    );

    if !arm {
        // The guest gets the microphone only when the user allows it.
        let codec = if config.integrations.microphone {
            "duplex"
        } else {
            "output"
        };
        let _ = writeln!(
            x,
            "    <sound model='ich9'><codec type='{codec}'/><audio id='1'/></sound>"
        );
        let _ = writeln!(x, "    <audio id='1' type='spice'/>");
    }

    if let (Some(helper), Some(folder)) = (&env.share_helper, shared_folder::active(config)) {
        x.push_str(&shared_folder::device_xml(folder, helper));
        x.push('\n');
    }

    if config.tpm.enabled {
        let model = if arm { "tpm-tis" } else { "tpm-crb" };
        let _ = writeln!(x, "    <tpm model='{model}'>");
        // libvirt deletes the state of a transient domain when it stops, and
        // with it the keys of BitLocker and Windows Hello.
        let _ = writeln!(
            x,
            "      <backend type='emulator' version='2.0' persistent_state='yes'>"
        );
        let _ = writeln!(
            x,
            "        <source type='dir' path='{}'/>",
            path_text(&env.package.join("tpm"))
        );
        let _ = writeln!(x, "      </backend>");
        let _ = writeln!(x, "    </tpm>");
    }

    let _ = writeln!(
        x,
        "    <rng model='virtio'><backend model='random'>/dev/urandom</backend></rng>"
    );
    let _ = writeln!(x, "    <memballoon model='virtio'/>");
    let _ = writeln!(x, "  </devices>");
    let _ = writeln!(x, "</domain>");
    x
}

fn is_uuid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let lengths = [8, 4, 4, 4, 12];
    parts.len() == 5
        && parts
            .iter()
            .zip(lengths)
            .all(|(part, len)| part.len() == len && part.chars().all(|c| c.is_ascii_hexdigit()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{MachineConfig, OsInfo};

    const ID: &str = "6f1c2b0e-8d6a-4c2e-9a51-3b7e2f0c9d41";

    fn env() -> Environment {
        Environment {
            package: PathBuf::from("/data/machines/Fedora & Co.hostel"),
            kvm: true,
            spice_socket: PathBuf::from("/run/user/1000/hostel/6f1c.spice"),
            share_helper: None,
            usb_devices: false,
        }
    }

    fn linux() -> MachineConfig {
        let mut config = MachineConfig::new(
            ID,
            "Fedora <45>",
            "now",
            Architecture::X86_64,
            "52:54:00:3a:9f:12",
        );
        config.add_installer("/isos/fedora.iso");
        config.os = Some(OsInfo {
            id: "http://fedoraproject.org/fedora/45".into(),
            name: "Fedora".into(),
            family: OsFamily::Linux,
            extra: Default::default(),
        });
        config
    }

    fn assert_well_formed(xml: &str) {
        roxmltree::Document::parse(xml).unwrap_or_else(|e| panic!("{e}\n{xml}"));
    }

    #[test]
    fn linux_machine() {
        let xml = domain_xml(&linux(), &env());
        assert_well_formed(&xml);
        assert!(xml.contains(&format!("<name>hostel-{ID}</name>")));
        assert!(xml.contains(&format!("<uuid>{ID}</uuid>")));
        assert!(xml.contains("<title>Fedora &lt;45&gt;</title>"));
        assert!(xml.contains("<os firmware='efi'>"));
        assert!(xml.contains("<nvram>/data/machines/Fedora &amp; Co.hostel/nvram.fd</nvram>"));
        assert!(
            xml.contains(
                "<source file='/data/machines/Fedora &amp; Co.hostel/disks/system.qcow2'/>"
            )
        );
        assert!(xml.contains("<target dev='vda' bus='virtio'/>"));
        assert!(xml.contains("<cpu mode='host-passthrough'/>"));
        assert!(xml.contains("socket='/run/user/1000/hostel/6f1c.spice'"));
        assert!(xml.contains("com.redhat.spice.0"));
        assert!(xml.contains("<model type='virtio' heads='1'/>"));
        assert!(xml.contains("<interface type='user'><mac address='52:54:00:3a:9f:12'/>"));
        assert!(!xml.contains("<tpm"));
        assert!(!xml.contains("secure='yes'"));
    }

    #[test]
    fn boot_order_follows_the_configuration() {
        let xml = domain_xml(&linux(), &env());
        let cdrom = xml.find("device='cdrom'").unwrap();
        let cdrom_boot = xml[cdrom..].find("<boot order='2'/>").unwrap();
        assert!(cdrom_boot < xml[cdrom..].find("</disk>").unwrap());
        let disk = xml.find("device='disk'").unwrap();
        assert!(
            xml[disk..].find("<boot order='1'/>").unwrap() < xml[disk..].find("</disk>").unwrap()
        );
    }

    #[test]
    fn device_names_are_those_of_the_domain() {
        for family in [OsFamily::Linux, OsFamily::Windows] {
            let mut config = linux();
            config.os.as_mut().unwrap().family = family;
            let xml = domain_xml(&config, &env());
            let names = [disk_devices(&config), media_devices(&config)].concat();
            assert_eq!(names.len(), 2);
            assert_ne!(names[0], names[1]);
            for name in names {
                assert!(xml.contains(&format!("<target dev='{name}'")), "{name}");
            }
        }
    }

    #[test]
    fn shared_folder() {
        let mut config = linux();
        config.integrations.shared_folders = vec![crate::config::SharedFolder {
            tag: "hostel".into(),
            path: "/home/me/Share".into(),
            enabled: true,
            read_only: false,
            extra: Default::default(),
        }];
        // The system's libvirt cannot start the helper.
        let xml = domain_xml(&config, &env());
        assert!(!xml.contains("<filesystem") && !xml.contains("memoryBacking"));

        let mut env = env();
        env.share_helper = Some("/app/libexec/hostel-share".into());
        let xml = domain_xml(&config, &env);
        assert_well_formed(&xml);
        assert!(crate::shared_folder::find_device(&xml).is_some());
        assert!(crate::shared_folder::can_attach(&xml));

        config.integrations.shared_folders[0].enabled = false;
        let xml = domain_xml(&config, &env);
        assert!(crate::shared_folder::find_device(&xml).is_none());
        assert!(crate::shared_folder::can_attach(&xml));
    }

    #[test]
    fn usb_devices() {
        let mut env = env();
        assert!(!domain_xml(&linux(), &env).contains("redirdev"));
        env.usb_devices = true;
        let xml = domain_xml(&linux(), &env);
        assert_well_formed(&xml);
        assert_eq!(xml.matches("<redirdev").count(), crate::usb::MAX_DEVICES);
    }

    #[test]
    fn windows_11_machine() {
        let mut config = linux();
        config.os.as_mut().unwrap().family = OsFamily::Windows;
        config.firmware.secure_boot = true;
        config.tpm.enabled = true;
        let xml = domain_xml(&config, &env());
        assert_well_formed(&xml);
        assert!(xml.contains("<feature enabled='yes' name='secure-boot'/>"));
        assert!(xml.contains("<loader secure='yes'/>"));
        assert!(xml.contains("<smm state='on'/>"));
        assert!(xml.contains("<target dev='sda' bus='sata'/>"));
        // The installer follows the system disk on the same bus
        assert!(xml.contains("<target dev='sdb' bus='sata'/>"));
        assert!(xml.contains("<model type='e1000e'/>"));
        assert!(xml.contains("<model type='vga' heads='1'/>"));
        assert!(xml.contains("<clock offset='localtime'/>"));
        assert!(xml.contains("<tpm model='tpm-crb'>"));
        assert!(xml.contains("persistent_state='yes'"));
        assert!(
            xml.contains("<source type='dir' path='/data/machines/Fedora &amp; Co.hostel/tpm'/>")
        );
        assert!(xml.contains("<hyperv mode='custom'>"));
    }

    #[test]
    fn bios_and_emulation() {
        let mut config = linux();
        config.firmware.kind = FirmwareType::Bios;
        let mut env = env();
        env.kvm = false;
        let xml = domain_xml(&config, &env);
        assert_well_formed(&xml);
        assert!(xml.contains("<domain type='qemu'>"));
        assert!(xml.contains("  <os>\n"));
        assert!(!xml.contains("<nvram>"));
        assert!(!xml.contains("host-passthrough"));
    }

    #[test]
    fn arm_machine() {
        let mut config =
            MachineConfig::new(ID, "Arm", "now", Architecture::Aarch64, "52:54:00:00:00:02");
        config.add_installer("/isos/arm.iso");
        let xml = domain_xml(&config, &env());
        assert_well_formed(&xml);
        assert!(xml.contains("<type arch='aarch64' machine='virt'>hvm</type>"));
        assert!(xml.contains("bus='scsi'"));
        assert!(xml.contains("<controller type='scsi' model='virtio-scsi'/>"));
        assert!(!xml.contains("<apic/>"));
        assert!(!xml.contains("<sound"));
    }

    #[test]
    fn network_modes() {
        let mut config = linux();
        config.network.mode = NetworkMode::Bridged;
        config.network.bridge = Some("virbr0".into());
        let xml = domain_xml(&config, &env());
        assert!(
            xml.contains("<interface type='bridge'>") && xml.contains("<source bridge='virbr0'/>")
        );
        config.network.mode = NetworkMode::None;
        assert!(!domain_xml(&config, &env()).contains("<interface"));
    }

    #[test]
    fn snapshot_of_a_running_machine() {
        let config = linux();
        let next = crate::snapshots::on_new_disks(&config, "s", "1");
        let xml = snapshot_xml(
            &config,
            &next,
            Path::new("/v/A & B.hostel"),
            Path::new("/m"),
        );
        assert_well_formed(&xml);
        assert!(xml.contains("<memory snapshot='external' file='/m'/>"));
        assert!(xml.contains("<disk name='vda' snapshot='external'>"));
        assert!(xml.contains("/v/A &amp; B.hostel/disks/system-1.qcow2"));
    }

    #[test]
    fn restoring_adapts_only_the_paths() {
        let old = linux();
        let new = crate::snapshots::on_new_disks(&old, "s", "1");
        let mut before = env();
        before.package = "/old/It's.hostel".into();
        before.spice_socket = "/run/user/1/x.spice".into();
        let mut after = env();
        after.package = "/new/It's.hostel".into();
        // libvirt writes metadata with double quotes
        let saved = domain_xml(&old, &before).replace(
            "package='/old/It&apos;s.hostel'",
            "package=\"/old/It's.hostel\"",
        );
        let xml = restored_xml(&saved, &old, &new, &after);
        assert_well_formed(&xml);
        assert!(!xml.contains("/old/It&apos;s.hostel/") && !xml.contains("/run/user/1/"));
        assert!(xml.contains("'/new/It&apos;s.hostel/disks/system-1.qcow2'"));
        assert!(xml.contains("/new/It&apos;s.hostel/nvram.fd"));
        assert!(xml.contains(&format!("socket='{}'", after.spice_socket.display())));
        assert_eq!(xml.lines().count(), saved.lines().count());
    }

    #[test]
    fn clipboard_and_sound() {
        let mut config = linux();
        let xml = domain_xml(&config, &env());
        assert!(!xml.contains("<clipboard"));
        assert!(xml.contains("<sound model='ich9'><codec type='output'/><audio id='1'/></sound>"));
        assert!(xml.contains("<audio id='1' type='spice'/>"));
        config.integrations.microphone = true;
        assert!(domain_xml(&config, &env()).contains("<codec type='duplex'/>"));
        // Switched off, the SPICE server refuses it; the agent stays for the
        // resolution
        config.integrations.clipboard = false;
        let xml = domain_xml(&config, &env());
        assert_well_formed(&xml);
        assert!(xml.contains("<clipboard copypaste='no'/>"));
        assert!(xml.contains("com.redhat.spice.0"));
        config.integrations.auto_resize = false;
        assert!(!domain_xml(&config, &env()).contains("com.redhat.spice.0"));
    }

    #[test]
    fn non_uuid_ids_get_no_uuid_element() {
        let mut config = linux();
        config.id = "not-a-uuid".into();
        let xml = domain_xml(&config, &env());
        assert!(!xml.contains("<uuid>"));
        assert!(xml.contains("<name>hostel-not-a-uuid</name>"));
    }
}
