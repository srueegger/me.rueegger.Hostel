// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The system check: can this computer run virtual machines, and if not,
//! what can the user do about it?
//!
//! Every check produces a [`Check`]: which check it was ([`CheckId`]), how it
//! went ([`Status`]), what exactly was found ([`Finding`]) and, where possible,
//! a command that fixes it ([`Fix`]). The frontends turn the finding into
//! translated text; the fix command is shown as is, ready to copy.

pub mod host;
pub mod libvirt;
pub mod linux;

/// Which check a result belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CheckId {
    /// The CPU supports hardware virtualization (Intel VT-x, AMD-V, Arm).
    CpuVirtualization,
    /// `/dev/kvm` exists and can be opened for writing.
    Kvm,
    /// No VirtualBox kernel modules that can get in the way of KVM.
    VirtualBox,
    /// The user's own libvirt connection (`qemu:///session`).
    LibvirtSession,
    /// The system-wide libvirt connection (`qemu:///system`), optional.
    LibvirtSystem,
    /// The Flatpak sandbox grants what Hostel needs.
    FlatpakPermissions,
    /// Enough free disk space for virtual machines.
    DiskSpace,
    /// IOMMU for device passthrough, optional.
    Iommu,
    /// Nested virtualization (virtual machines inside guests), optional.
    NestedVirtualization,
}

impl CheckId {
    /// Optional checks never make the overall result fail: they only tell
    /// the user about features that are not available.
    pub fn is_optional(self) -> bool {
        matches!(
            self,
            CheckId::LibvirtSystem | CheckId::Iommu | CheckId::NestedVirtualization
        )
    }
}

/// How a check went. Ordered from best to worst.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Status {
    /// Everything is in order.
    Ok,
    /// An optional feature is not available. Not a problem for normal use.
    Unavailable,
    /// The check could not find out (for example because the sandbox hides
    /// the information).
    Unknown,
    /// Works, but something may cause trouble.
    Warning,
    /// Virtual machines cannot run until this is fixed.
    Error,
}

/// The CPU vendor, as far as it matters for virtualization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpuVendor {
    Intel,
    Amd,
    Arm,
    Other,
}

impl CpuVendor {
    /// The KVM kernel module for this vendor, if there is a separate one.
    pub fn kvm_module(self) -> Option<&'static str> {
        match self {
            CpuVendor::Intel => Some("kvm_intel"),
            CpuVendor::Amd => Some("kvm_amd"),
            CpuVendor::Arm | CpuVendor::Other => None,
        }
    }
}

/// What a check found. Frontends map every variant to a translated title
/// and explanation; the data in the variants fills in the details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Finding {
    // CPU
    CpuVirtualizationSupported {
        vendor: CpuVendor,
    },
    /// No `vmx`/`svm` flag: not supported, or switched off in the firmware.
    CpuVirtualizationMissing {
        vendor: CpuVendor,
    },
    /// On Arm, `/proc/cpuinfo` does not say; KVM decides.
    CpuVirtualizationNotReported,

    // KVM
    KvmAvailable,
    /// The KVM module is not loaded on the host.
    KvmModuleNotLoaded {
        module: Option<&'static str>,
    },
    /// The host has KVM, but the Flatpak sandbox does not pass it through.
    KvmNotInSandbox,
    /// `/dev/kvm` exists but the user may not open it.
    KvmNoPermission,

    // VirtualBox
    VirtualBoxNotLoaded,
    VirtualBoxLoaded {
        modules: Vec<String>,
    },

    // libvirt
    LibvirtConnected {
        uri: String,
        version: Option<String>,
    },
    /// The socket does not exist: libvirt is not installed or not running.
    LibvirtNotRunning {
        uri: String,
    },
    /// The daemon refused the connection (group membership, polkit).
    LibvirtPermissionDenied {
        uri: String,
    },
    /// The sandbox does not allow reaching the host's libvirt socket.
    LibvirtNotInSandbox {
        uri: String,
    },
    LibvirtFailed {
        uri: String,
        message: String,
    },

    // Flatpak
    NotSandboxed,
    FlatpakPermissionsComplete,
    FlatpakPermissionsMissing {
        permissions: Vec<FlatpakPermission>,
    },

    // Disk space
    DiskSpace {
        free_bytes: u64,
        path: String,
    },
    DiskSpaceUnknown {
        path: String,
    },

    // IOMMU
    IommuEnabled,
    IommuDisabled {
        vendor: CpuVendor,
    },

    // Nested virtualization
    NestedEnabled,
    NestedDisabled {
        module: &'static str,
    },
    /// Arm or unknown CPU: the kernel offers no simple switch to read.
    NestedNotApplicable,

    /// The information is hidden from Hostel (usually by the sandbox).
    NotReadable {
        path: String,
    },
}

/// A sandbox permission Hostel asks for in its manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlatpakPermission {
    /// `--device=kvm`: run virtual machines with KVM.
    DeviceKvm,
    /// `--filesystem=/run/libvirt`: reach the host's system libvirt.
    RunLibvirt,
}

impl FlatpakPermission {
    /// The argument for `flatpak override`.
    pub fn override_arg(self) -> &'static str {
        match self {
            FlatpakPermission::DeviceKvm => "--device=kvm",
            FlatpakPermission::RunLibvirt => "--filesystem=/run/libvirt",
        }
    }
}

/// What the user has to do after running a fix command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterFix {
    Nothing,
    /// Group changes take effect after logging out and back in.
    LogOutAndIn,
    Restart,
    /// Restart Hostel (new sandbox permissions).
    RestartApp,
}

/// A shell command that fixes the problem, run by the user in a terminal on
/// the host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fix {
    pub command: String,
    pub after: AfterFix,
}

impl Fix {
    pub fn new(command: impl Into<String>, after: AfterFix) -> Self {
        Fix {
            command: command.into(),
            after,
        }
    }
}

/// The result of one check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub id: CheckId,
    pub status: Status,
    pub finding: Finding,
    pub fix: Option<Fix>,
}

impl Check {
    pub fn new(id: CheckId, status: Status, finding: Finding) -> Self {
        Check {
            id,
            status,
            finding,
            fix: None,
        }
    }

    pub fn with_fix(mut self, fix: Option<Fix>) -> Self {
        self.fix = fix;
        self
    }
}

/// The overall result of a list of checks: the worst status among the
/// required checks. Optional checks never count.
pub fn overall_status(checks: &[Check]) -> Status {
    checks
        .iter()
        .filter(|check| !check.id.is_optional())
        .map(|check| match check.status {
            // Information that could not be read is not a failure by itself.
            Status::Unknown | Status::Unavailable => Status::Ok,
            status => status,
        })
        .max()
        .unwrap_or(Status::Ok)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overall_ignores_optional_checks() {
        let checks = vec![
            Check::new(CheckId::Kvm, Status::Ok, Finding::KvmAvailable),
            Check::new(
                CheckId::Iommu,
                Status::Error,
                Finding::IommuDisabled {
                    vendor: CpuVendor::Intel,
                },
            ),
        ];
        assert_eq!(overall_status(&checks), Status::Ok);
    }

    #[test]
    fn overall_takes_worst_required_status() {
        let checks = vec![
            Check::new(CheckId::Kvm, Status::Ok, Finding::KvmAvailable),
            Check::new(
                CheckId::VirtualBox,
                Status::Warning,
                Finding::VirtualBoxLoaded {
                    modules: vec!["vboxdrv".into()],
                },
            ),
            Check::new(
                CheckId::DiskSpace,
                Status::Unknown,
                Finding::DiskSpaceUnknown { path: "/".into() },
            ),
        ];
        assert_eq!(overall_status(&checks), Status::Warning);
    }

    #[test]
    fn overall_of_nothing_is_ok() {
        assert_eq!(overall_status(&[]), Status::Ok);
    }
}
