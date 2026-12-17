// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Linux checks that only read files: CPU, KVM, VirtualBox, IOMMU, nested
//! virtualization, Flatpak permissions and disk space.
//!
//! The evaluation functions take file contents, so they are tested without
//! touching the real system. [`Probe`] reads the files, relative to a root
//! directory that tests can replace.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::host::{Distro, FlatpakInfo, HostInfo};
use super::libvirt::flatpak_override;
use super::{AfterFix, Check, CheckId, CpuVendor, Finding, Fix, FlatpakPermission, Status};

/// Below this much free space, creating virtual machines is risky.
pub const DISK_WARNING_BYTES: u64 = 20 * 1024 * 1024 * 1024;
/// Below this much free space, a typical installation does not fit.
pub const DISK_ERROR_BYTES: u64 = 5 * 1024 * 1024 * 1024;

const VIRTUALBOX_MODULES: [&str; 4] = ["vboxnetadp", "vboxnetflt", "vboxpci", "vboxdrv"];

/// The CPU vendor and whether it reports hardware virtualization.
pub fn parse_cpuinfo(cpuinfo: &str) -> (CpuVendor, Option<bool>) {
    let mut vendor = CpuVendor::Other;
    let mut flags_seen = false;
    let mut has_virt = false;
    for line in cpuinfo.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "vendor_id" => {
                vendor = match value.trim() {
                    "GenuineIntel" => CpuVendor::Intel,
                    "AuthenticAMD" | "HygonGenuine" => CpuVendor::Amd,
                    _ => vendor,
                }
            }
            // x86 lists "flags", Arm lists "Features" and "CPU implementer"
            "CPU implementer" => vendor = CpuVendor::Arm,
            "flags" => {
                flags_seen = true;
                has_virt |= value.split_whitespace().any(|f| f == "vmx" || f == "svm");
            }
            _ => {}
        }
    }
    if vendor == CpuVendor::Arm || !flags_seen {
        (vendor, None)
    } else {
        (vendor, Some(has_virt))
    }
}

pub fn cpu_check(cpuinfo: Option<&str>) -> Check {
    let Some(cpuinfo) = cpuinfo else {
        return Check::new(
            CheckId::CpuVirtualization,
            Status::Unknown,
            Finding::NotReadable {
                path: "/proc/cpuinfo".into(),
            },
        );
    };
    match parse_cpuinfo(cpuinfo) {
        (vendor, Some(true)) => Check::new(
            CheckId::CpuVirtualization,
            Status::Ok,
            Finding::CpuVirtualizationSupported { vendor },
        ),
        (vendor, Some(false)) => Check::new(
            CheckId::CpuVirtualization,
            Status::Error,
            Finding::CpuVirtualizationMissing { vendor },
        ),
        (_, None) => Check::new(
            CheckId::CpuVirtualization,
            Status::Ok,
            Finding::CpuVirtualizationNotReported,
        ),
    }
}

/// The names of the loaded kernel modules, from `/proc/modules`.
pub fn loaded_modules(modules: &str) -> Vec<String> {
    modules
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .map(String::from)
        .collect()
}

/// How `/dev/kvm` looked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KvmDevice {
    Writable,
    NotWritable,
    Missing,
}

pub fn kvm_check(
    device: KvmDevice,
    modules: Option<&[String]>,
    vendor: CpuVendor,
    host: &HostInfo,
) -> Check {
    let kvm_loaded = modules.map(|m| m.iter().any(|name| name == "kvm"));
    match device {
        KvmDevice::Writable => Check::new(CheckId::Kvm, Status::Ok, Finding::KvmAvailable),
        KvmDevice::NotWritable => {
            Check::new(CheckId::Kvm, Status::Error, Finding::KvmNoPermission).with_fix(Some(
                Fix::new("sudo usermod -aG kvm \"$USER\"", AfterFix::LogOutAndIn),
            ))
        }
        KvmDevice::Missing => {
            // The sandbox hides /dev/kvm unless the manifest or an override
            // passes it through; the host may well have it.
            let sandbox_blocks = host.flatpak.as_ref().is_some_and(|info| !info.has_kvm());
            if sandbox_blocks && kvm_loaded != Some(false) {
                Check::new(CheckId::Kvm, Status::Error, Finding::KvmNotInSandbox)
                    .with_fix(flatpak_override(host, &[FlatpakPermission::DeviceKvm]))
            } else {
                let module = vendor.kvm_module();
                let fix = module
                    .map(|module| Fix::new(format!("sudo modprobe {module}"), AfterFix::Nothing));
                Check::new(
                    CheckId::Kvm,
                    Status::Error,
                    Finding::KvmModuleNotLoaded { module },
                )
                .with_fix(fix)
            }
        }
    }
}

pub fn virtualbox_check(modules: Option<&[String]>) -> Check {
    let Some(modules) = modules else {
        return Check::new(
            CheckId::VirtualBox,
            Status::Unknown,
            Finding::NotReadable {
                path: "/proc/modules".into(),
            },
        );
    };
    // In unload order: the network modules depend on vboxdrv.
    let loaded: Vec<String> = VIRTUALBOX_MODULES
        .iter()
        .filter(|name| modules.iter().any(|m| m == *name))
        .map(|name| name.to_string())
        .collect();
    if loaded.is_empty() {
        return Check::new(
            CheckId::VirtualBox,
            Status::Ok,
            Finding::VirtualBoxNotLoaded,
        );
    }
    let fix = Fix::new(
        format!("sudo modprobe -r {}", loaded.join(" ")),
        AfterFix::Nothing,
    );
    Check::new(
        CheckId::VirtualBox,
        Status::Warning,
        Finding::VirtualBoxLoaded { modules: loaded },
    )
    .with_fix(Some(fix))
}

/// `iommu_entries`: the number of entries in `/sys/class/iommu`, or `None`
/// if the directory cannot be read.
pub fn iommu_check(iommu_entries: Option<usize>, vendor: CpuVendor, distro: Distro) -> Check {
    match iommu_entries {
        None => Check::new(
            CheckId::Iommu,
            Status::Unknown,
            Finding::NotReadable {
                path: "/sys/class/iommu".into(),
            },
        ),
        Some(0) => {
            let arg = match vendor {
                CpuVendor::Intel => Some("intel_iommu=on iommu=pt"),
                CpuVendor::Amd => Some("iommu=pt"),
                CpuVendor::Arm | CpuVendor::Other => None,
            };
            // Only Fedora has a one-line way to add kernel arguments.
            let fix = match (arg, distro) {
                (Some(arg), Distro::Fedora) => Some(Fix::new(
                    format!("sudo grubby --update-kernel=ALL --args=\"{arg}\""),
                    AfterFix::Restart,
                )),
                (Some(arg), Distro::FedoraAtomic) => Some(Fix::new(
                    format!(
                        "rpm-ostree kargs {}",
                        arg.split(' ')
                            .map(|a| format!("--append-if-missing={a}"))
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    AfterFix::Restart,
                )),
                _ => None,
            };
            Check::new(
                CheckId::Iommu,
                Status::Unavailable,
                Finding::IommuDisabled { vendor },
            )
            .with_fix(fix)
        }
        Some(_) => Check::new(CheckId::Iommu, Status::Ok, Finding::IommuEnabled),
    }
}

/// `nested`: contents of `/sys/module/kvm_{intel,amd}/parameters/nested`.
pub fn nested_check(vendor: CpuVendor, nested: Option<&str>) -> Check {
    let Some(module) = vendor.kvm_module() else {
        return Check::new(
            CheckId::NestedVirtualization,
            Status::Unavailable,
            Finding::NestedNotApplicable,
        );
    };
    match nested.map(str::trim) {
        None => Check::new(
            CheckId::NestedVirtualization,
            Status::Unknown,
            Finding::NotReadable {
                path: format!("/sys/module/{module}/parameters/nested"),
            },
        ),
        Some("Y" | "y" | "1") => Check::new(
            CheckId::NestedVirtualization,
            Status::Ok,
            Finding::NestedEnabled,
        ),
        Some(_) => Check::new(
            CheckId::NestedVirtualization,
            Status::Unavailable,
            Finding::NestedDisabled { module },
        )
        .with_fix(Some(Fix::new(
            format!(
                "echo \"options {module} nested=1\" | sudo tee /etc/modprobe.d/kvm-nested.conf && sudo modprobe -r {module} && sudo modprobe {module}"
            ),
            AfterFix::Nothing,
        ))),
    }
}

pub fn flatpak_check(host: &HostInfo) -> Check {
    let Some(info) = &host.flatpak else {
        return Check::new(
            CheckId::FlatpakPermissions,
            Status::Ok,
            Finding::NotSandboxed,
        );
    };
    let mut missing = Vec::new();
    if !info.has_kvm() {
        missing.push(FlatpakPermission::DeviceKvm);
    }
    // /run/libvirt is optional (system libvirt); it does not make this
    // check fail, the system libvirt check reports it.
    if missing.is_empty() {
        return Check::new(
            CheckId::FlatpakPermissions,
            Status::Ok,
            Finding::FlatpakPermissionsComplete,
        );
    }
    let fix = flatpak_override(host, &missing);
    Check::new(
        CheckId::FlatpakPermissions,
        Status::Error,
        Finding::FlatpakPermissionsMissing {
            permissions: missing,
        },
    )
    .with_fix(fix)
}

pub fn disk_check(path: &Path, free_bytes: Option<u64>) -> Check {
    let path = path.display().to_string();
    let Some(free_bytes) = free_bytes else {
        return Check::new(
            CheckId::DiskSpace,
            Status::Unknown,
            Finding::DiskSpaceUnknown { path },
        );
    };
    let status = if free_bytes < DISK_ERROR_BYTES {
        Status::Error
    } else if free_bytes < DISK_WARNING_BYTES {
        Status::Warning
    } else {
        Status::Ok
    };
    Check::new(
        CheckId::DiskSpace,
        status,
        Finding::DiskSpace { free_bytes, path },
    )
}

/// Reads the system. `root` is `/` in the app and a temporary directory in
/// tests.
#[derive(Debug, Clone)]
pub struct Probe {
    root: PathBuf,
}

impl Default for Probe {
    fn default() -> Self {
        Probe::new("/")
    }
}

impl Probe {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Probe { root: root.into() }
    }

    fn path(&self, absolute: &str) -> PathBuf {
        self.root.join(absolute.trim_start_matches('/'))
    }

    fn read(&self, absolute: &str) -> Option<String> {
        fs::read_to_string(self.path(absolute)).ok()
    }

    /// The host facts: distribution (inside Flatpak from the host's
    /// os-release under `/run/host`) and the sandbox permissions.
    pub fn host_info(&self) -> HostInfo {
        let flatpak = self.read("/.flatpak-info").map(|s| FlatpakInfo::parse(&s));
        let os_release = if flatpak.is_some() {
            self.read("/run/host/os-release")
                .or_else(|| self.read("/run/host/usr/lib/os-release"))
        } else {
            self.read("/etc/os-release")
                .or_else(|| self.read("/usr/lib/os-release"))
        };
        HostInfo {
            distro: os_release
                .as_deref()
                .map(Distro::from_os_release)
                .unwrap_or(Distro::Unknown),
            flatpak,
        }
    }

    pub fn kvm_device(&self) -> KvmDevice {
        let path = self.path("/dev/kvm");
        match fs::OpenOptions::new().read(true).write(true).open(&path) {
            Ok(_) => KvmDevice::Writable,
            Err(err) if err.kind() == io::ErrorKind::NotFound => KvmDevice::Missing,
            Err(_) => KvmDevice::NotWritable,
        }
    }

    fn count_entries(&self, absolute: &str) -> Option<usize> {
        fs::read_dir(self.path(absolute))
            .ok()
            .map(|dir| dir.count())
    }

    /// Free bytes on the file system that holds `path`.
    pub fn free_bytes(path: &Path) -> Option<u64> {
        // The directory may not exist yet: use the nearest existing parent.
        let existing = path.ancestors().find(|p| p.exists())?;
        let stat = rustix::fs::statvfs(existing).ok()?;
        Some(stat.f_bavail.saturating_mul(stat.f_frsize))
    }

    /// Runs every check that only reads files. `data_dir` is where virtual
    /// machines will be stored. The libvirt checks need a libvirt
    /// connection and are added by the app (see [`super::libvirt`]).
    pub fn run(&self, data_dir: &Path) -> (HostInfo, Vec<Check>) {
        let host = self.host_info();
        let cpuinfo = self.read("/proc/cpuinfo");
        let vendor = cpuinfo
            .as_deref()
            .map(|c| parse_cpuinfo(c).0)
            .unwrap_or(CpuVendor::Other);
        let modules = self.read("/proc/modules").map(|m| loaded_modules(&m));
        let nested = vendor
            .kvm_module()
            .and_then(|module| self.read(&format!("/sys/module/{module}/parameters/nested")));

        let checks = vec![
            cpu_check(cpuinfo.as_deref()),
            kvm_check(self.kvm_device(), modules.as_deref(), vendor, &host),
            virtualbox_check(modules.as_deref()),
            flatpak_check(&host),
            disk_check(data_dir, Self::free_bytes(data_dir)),
            iommu_check(self.count_entries("/sys/class/iommu"), vendor, host.distro),
            nested_check(vendor, nested.as_deref()),
        ];
        (host, checks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTEL: &str = "processor\t: 0\nvendor_id\t: GenuineIntel\nflags\t\t: fpu vme vmx sse2\n";
    const INTEL_NO_VMX: &str =
        "processor\t: 0\nvendor_id\t: GenuineIntel\nflags\t\t: fpu vme sse2\n";
    const AMD: &str = "processor\t: 0\nvendor_id\t: AuthenticAMD\nflags\t\t: fpu svm sse2\n";
    const ARM: &str = "processor\t: 0\nFeatures\t: fp asimd\nCPU implementer\t: 0x61\n";

    fn native() -> HostInfo {
        HostInfo {
            distro: Distro::Fedora,
            flatpak: None,
        }
    }

    fn sandbox(context: &str) -> HostInfo {
        HostInfo {
            distro: Distro::Debian,
            flatpak: Some(FlatpakInfo::parse(&format!(
                "[Application]\nname=me.rueegger.Hostel\n[Context]\n{context}\n"
            ))),
        }
    }

    #[test]
    fn cpuinfo_vendors() {
        assert_eq!(parse_cpuinfo(INTEL), (CpuVendor::Intel, Some(true)));
        assert_eq!(parse_cpuinfo(INTEL_NO_VMX), (CpuVendor::Intel, Some(false)));
        assert_eq!(parse_cpuinfo(AMD), (CpuVendor::Amd, Some(true)));
        assert_eq!(parse_cpuinfo(ARM), (CpuVendor::Arm, None));
    }

    #[test]
    fn cpu_check_statuses() {
        assert_eq!(cpu_check(Some(INTEL)).status, Status::Ok);
        assert_eq!(cpu_check(Some(INTEL_NO_VMX)).status, Status::Error);
        assert_eq!(
            cpu_check(Some(ARM)).finding,
            Finding::CpuVirtualizationNotReported
        );
        assert_eq!(cpu_check(None).status, Status::Unknown);
    }

    #[test]
    fn modules_are_parsed() {
        let modules =
            loaded_modules("kvm_intel 409600 0 - Live 0x0\nkvm 1376256 1 kvm_intel, Live 0x0\n");
        assert_eq!(modules, vec!["kvm_intel", "kvm"]);
    }

    #[test]
    fn kvm_missing_in_sandbox_suggests_override() {
        let modules = vec!["kvm".to_string(), "kvm_amd".to_string()];
        let check = kvm_check(
            KvmDevice::Missing,
            Some(&modules),
            CpuVendor::Amd,
            &sandbox("devices=dri;"),
        );
        assert_eq!(check.finding, Finding::KvmNotInSandbox);
        assert_eq!(
            check.fix.unwrap().command,
            "flatpak override --user --device=kvm me.rueegger.Hostel"
        );
    }

    #[test]
    fn kvm_missing_on_host_suggests_modprobe() {
        let modules = vec!["ext4".to_string()];
        let check = kvm_check(
            KvmDevice::Missing,
            Some(&modules),
            CpuVendor::Intel,
            &native(),
        );
        assert_eq!(
            check.finding,
            Finding::KvmModuleNotLoaded {
                module: Some("kvm_intel")
            }
        );
        assert_eq!(check.fix.unwrap().command, "sudo modprobe kvm_intel");
    }

    #[test]
    fn kvm_missing_with_sandbox_permission_is_a_host_problem() {
        let modules = vec!["ext4".to_string()];
        let check = kvm_check(
            KvmDevice::Missing,
            Some(&modules),
            CpuVendor::Amd,
            &sandbox("devices=dri;kvm;"),
        );
        assert_eq!(
            check.finding,
            Finding::KvmModuleNotLoaded {
                module: Some("kvm_amd")
            }
        );
    }

    #[test]
    fn kvm_without_permission_suggests_group() {
        let check = kvm_check(KvmDevice::NotWritable, None, CpuVendor::Intel, &native());
        assert_eq!(check.status, Status::Error);
        assert_eq!(check.fix.unwrap().after, AfterFix::LogOutAndIn);
    }

    #[test]
    fn virtualbox_modules_in_unload_order() {
        let modules = loaded_modules("vboxdrv 1 0\nvboxnetflt 1 0\next4 1 0\n");
        let check = virtualbox_check(Some(&modules));
        assert_eq!(check.status, Status::Warning);
        assert_eq!(
            check.fix.unwrap().command,
            "sudo modprobe -r vboxnetflt vboxdrv"
        );
        assert_eq!(virtualbox_check(Some(&[])).status, Status::Ok);
    }

    #[test]
    fn iommu() {
        assert_eq!(
            iommu_check(Some(1), CpuVendor::Intel, Distro::Fedora).status,
            Status::Ok
        );
        let off = iommu_check(Some(0), CpuVendor::Intel, Distro::Fedora);
        assert_eq!(off.status, Status::Unavailable);
        assert!(off.fix.unwrap().command.contains("intel_iommu=on"));
        assert_eq!(
            iommu_check(Some(0), CpuVendor::Amd, Distro::Debian).fix,
            None
        );
        let atomic = iommu_check(Some(0), CpuVendor::Amd, Distro::FedoraAtomic);
        assert_eq!(
            atomic.fix.unwrap().command,
            "rpm-ostree kargs --append-if-missing=iommu=pt"
        );
        assert_eq!(
            iommu_check(None, CpuVendor::Amd, Distro::Debian).status,
            Status::Unknown
        );
    }

    #[test]
    fn nested() {
        assert_eq!(
            nested_check(CpuVendor::Intel, Some("Y\n")).status,
            Status::Ok
        );
        assert_eq!(nested_check(CpuVendor::Amd, Some("1\n")).status, Status::Ok);
        let off = nested_check(CpuVendor::Amd, Some("0\n"));
        assert_eq!(off.finding, Finding::NestedDisabled { module: "kvm_amd" });
        assert!(
            off.fix
                .unwrap()
                .command
                .contains("options kvm_amd nested=1")
        );
        assert_eq!(
            nested_check(CpuVendor::Arm, None).finding,
            Finding::NestedNotApplicable
        );
        assert_eq!(nested_check(CpuVendor::Intel, None).status, Status::Unknown);
    }

    #[test]
    fn flatpak_permissions() {
        assert_eq!(flatpak_check(&native()).finding, Finding::NotSandboxed);
        assert_eq!(flatpak_check(&sandbox("devices=kvm;")).status, Status::Ok);
        let missing = flatpak_check(&sandbox("devices=dri;"));
        assert_eq!(missing.status, Status::Error);
        assert_eq!(
            missing.finding,
            Finding::FlatpakPermissionsMissing {
                permissions: vec![FlatpakPermission::DeviceKvm]
            }
        );
    }

    #[test]
    fn disk_space_thresholds() {
        let gib = 1024 * 1024 * 1024;
        let path = Path::new("/data");
        assert_eq!(disk_check(path, Some(100 * gib)).status, Status::Ok);
        assert_eq!(disk_check(path, Some(10 * gib)).status, Status::Warning);
        assert_eq!(disk_check(path, Some(gib)).status, Status::Error);
        assert_eq!(disk_check(path, None).status, Status::Unknown);
    }

    #[test]
    fn probe_reads_a_fake_root() {
        let root = std::env::temp_dir().join(format!("hostel-probe-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("proc")).unwrap();
        fs::create_dir_all(root.join("etc")).unwrap();
        fs::create_dir_all(root.join("dev")).unwrap();
        fs::create_dir_all(root.join("sys/class/iommu/dmar0")).unwrap();
        fs::write(root.join("proc/cpuinfo"), INTEL).unwrap();
        fs::write(root.join("proc/modules"), "kvm_intel 1 0\nkvm 1 1\n").unwrap();
        fs::write(root.join("etc/os-release"), "ID=ubuntu\nID_LIKE=debian\n").unwrap();
        fs::write(root.join("dev/kvm"), "").unwrap();

        let (host, checks) = Probe::new(&root).run(&root);
        assert_eq!(host.distro, Distro::Debian);
        assert!(!host.sandboxed());
        let status = |id| checks.iter().find(|c| c.id == id).unwrap().status;
        assert_eq!(status(CheckId::CpuVirtualization), Status::Ok);
        assert_eq!(status(CheckId::Kvm), Status::Ok);
        assert_eq!(status(CheckId::VirtualBox), Status::Ok);
        assert_eq!(status(CheckId::FlatpakPermissions), Status::Ok);
        assert_eq!(status(CheckId::Iommu), Status::Ok);
        // No /sys/module in the fake root
        assert_eq!(status(CheckId::NestedVirtualization), Status::Unknown);
        assert_ne!(status(CheckId::DiskSpace), Status::Unknown);

        fs::remove_dir_all(&root).unwrap();
    }
}
