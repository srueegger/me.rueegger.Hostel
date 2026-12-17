// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! Translated texts for the system check. The core reports what it found;
//! this module says it in words.

use gettextrs::gettext;
use hostel_core::system_check::{
    AfterFix, Check, CheckId, CpuVendor, Finding, FlatpakPermission, Status,
};

/// Fills `{name}` placeholders. Placeholders keep translations readable
/// and let translators reorder them.
pub fn fill(template: String, args: &[(&str, &str)]) -> String {
    args.iter().fold(template, |text, (name, value)| {
        text.replace(&format!("{{{name}}}"), value)
    })
}

/// The sections of the system check page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Section {
    Virtualization,
    Libvirt,
    Storage,
    Optional,
}

impl Section {
    pub const ALL: [Section; 4] = [
        Section::Virtualization,
        Section::Libvirt,
        Section::Storage,
        Section::Optional,
    ];

    pub fn of(id: CheckId) -> Section {
        match id {
            CheckId::CpuVirtualization
            | CheckId::Kvm
            | CheckId::VirtualBox
            | CheckId::FlatpakPermissions => Section::Virtualization,
            CheckId::LibvirtSession | CheckId::LibvirtSystem => Section::Libvirt,
            CheckId::DiskSpace => Section::Storage,
            CheckId::Iommu | CheckId::NestedVirtualization => Section::Optional,
        }
    }

    pub fn title(self) -> String {
        match self {
            Section::Virtualization => gettext("Virtualization"),
            Section::Libvirt => gettext("Virtual Machine Service"),
            Section::Storage => gettext("Storage"),
            Section::Optional => gettext("Advanced Features"),
        }
    }

    pub fn description(self) -> Option<String> {
        match self {
            Section::Optional => Some(gettext(
                "Not needed for everyday use. Only required for device passthrough and virtual machines inside virtual machines.",
            )),
            _ => None,
        }
    }
}

pub fn title(id: CheckId) -> String {
    match id {
        CheckId::CpuVirtualization => gettext("Processor Virtualization"),
        CheckId::Kvm => gettext("KVM"),
        CheckId::VirtualBox => gettext("VirtualBox"),
        CheckId::FlatpakPermissions => gettext("Sandbox Permissions"),
        CheckId::LibvirtSession => gettext("Personal Virtual Machines"),
        CheckId::LibvirtSystem => gettext("System Virtual Machines"),
        CheckId::DiskSpace => gettext("Free Disk Space"),
        CheckId::Iommu => gettext("Device Passthrough (IOMMU)"),
        CheckId::NestedVirtualization => gettext("Nested Virtualization"),
    }
}

fn vendor_tech(vendor: CpuVendor) -> String {
    match vendor {
        CpuVendor::Intel => "Intel VT-x".to_string(),
        CpuVendor::Amd => "AMD-V".to_string(),
        CpuVendor::Arm | CpuVendor::Other => gettext("hardware virtualization"),
    }
}

/// Formats a size in bytes as GB with one decimal (1 GB = 10^9 bytes, like
/// the GNOME file manager and disk usage tools).
pub fn format_size(bytes: u64) -> String {
    gtk::glib::format_size(bytes).to_string()
}

/// A short result shown under the check's title, and a longer explanation
/// shown when the row is expanded.
pub fn describe(check: &Check) -> (String, String) {
    match &check.finding {
        Finding::CpuVirtualizationSupported { vendor } => (
            fill(
                gettext("{tech} is available"),
                &[("tech", &vendor_tech(*vendor))],
            ),
            gettext("The processor can run virtual machines at nearly full speed."),
        ),
        Finding::CpuVirtualizationMissing { vendor } => (
            fill(
                gettext("{tech} is not available"),
                &[("tech", &vendor_tech(*vendor))],
            ),
            gettext(
                "The processor does not offer hardware virtualization, or it is switched off. Most computers can switch it on in the firmware settings (UEFI or BIOS), often called “Virtualization Technology”, “VT-x”, “AMD-V” or “SVM”.",
            ),
        ),
        Finding::CpuVirtualizationNotReported => (
            gettext("Decided by KVM"),
            gettext(
                "This processor does not report virtualization support directly. If KVM is available, virtual machines can run.",
            ),
        ),
        Finding::KvmAvailable => (
            gettext("Ready"),
            gettext("Hostel can use KVM to run virtual machines with hardware acceleration."),
        ),
        Finding::KvmModuleNotLoaded { module } => (
            gettext("Not loaded"),
            match module {
                Some(module) => fill(
                    gettext(
                        "The kernel module {module} is not loaded, so /dev/kvm does not exist.",
                    ),
                    &[("module", module)],
                ),
                None => gettext("The KVM kernel module is not loaded, so /dev/kvm does not exist."),
            },
        ),
        Finding::KvmNotInSandbox => (
            gettext("Not available in the sandbox"),
            gettext(
                "The computer has KVM, but the Flatpak sandbox does not give Hostel access to /dev/kvm.",
            ),
        ),
        Finding::KvmNoPermission => (
            gettext("No permission"),
            gettext(
                "/dev/kvm exists, but your user account is not allowed to use it. Adding it to the kvm group fixes this.",
            ),
        ),
        Finding::VirtualBoxNotLoaded => (
            gettext("No conflict"),
            gettext("No VirtualBox kernel modules are loaded."),
        ),
        Finding::VirtualBoxLoaded { modules } => (
            gettext("Kernel modules loaded"),
            fill(
                gettext(
                    "VirtualBox modules are loaded ({modules}). They can prevent KVM virtual machines from starting. Unload them while you use Hostel, or quit VirtualBox first.",
                ),
                &[("modules", &modules.join(", "))],
            ),
        ),
        Finding::LibvirtConnected { version, .. } => (
            match version {
                Some(version) => fill(
                    gettext("Connected, libvirt {version}"),
                    &[("version", version)],
                ),
                None => gettext("Connected"),
            },
            match check.id {
                CheckId::LibvirtSystem => gettext(
                    "The system-wide virtual machine service is running. It offers bridged networking and virtual machines that keep running when Hostel is closed.",
                ),
                _ => gettext("Hostel can create and run virtual machines for your user account."),
            },
        ),
        Finding::LibvirtNotRunning { .. } => (
            gettext("Not running"),
            match check.id {
                CheckId::LibvirtSystem => gettext(
                    "The system-wide virtual machine service (libvirt) is not installed or not running. Hostel works without it; it is only needed for bridged networking and virtual machines that keep running when Hostel is closed.",
                ),
                _ => gettext("The virtual machine service (libvirt) could not be started."),
            },
        ),
        Finding::LibvirtPermissionDenied { .. } => (
            gettext("No permission"),
            gettext(
                "The virtual machine service refused the connection. Members of the libvirt group may use it.",
            ),
        ),
        Finding::LibvirtNotInSandbox { .. } => (
            gettext("Not available in the sandbox"),
            gettext(
                "The Flatpak sandbox does not give Hostel access to the system-wide virtual machine service.",
            ),
        ),
        Finding::LibvirtFailed { message, .. } => (
            gettext("Connection failed"),
            fill(
                gettext("The virtual machine service reported an error: {message}"),
                &[("message", message)],
            ),
        ),
        Finding::NotSandboxed => (
            gettext("Not running in a sandbox"),
            gettext("Hostel runs without Flatpak, so there are no sandbox permissions to check."),
        ),
        Finding::FlatpakPermissionsComplete => (
            gettext("Complete"),
            gettext("The sandbox gives Hostel everything it needs."),
        ),
        Finding::FlatpakPermissionsMissing { permissions } => (
            gettext("Permissions missing"),
            fill(
                gettext(
                    "The sandbox lacks: {permissions}. The command below grants them; restart Hostel afterwards.",
                ),
                &[(
                    "permissions",
                    &permissions
                        .iter()
                        .map(|p| match p {
                            FlatpakPermission::DeviceKvm => gettext("access to KVM"),
                            FlatpakPermission::RunLibvirt => {
                                gettext("access to the system virtual machine service")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                )],
            ),
        ),
        Finding::DiskSpace { free_bytes, path } => (
            fill(
                gettext("{size} free"),
                &[("size", &format_size(*free_bytes))],
            ),
            match check.status {
                Status::Error => fill(
                    gettext(
                        "Very little space is left where virtual machines are stored ({path}). An operating system usually needs 20 GB or more.",
                    ),
                    &[("path", path)],
                ),
                Status::Warning => fill(
                    gettext(
                        "Space is getting low where virtual machines are stored ({path}). An operating system usually needs 20 GB or more.",
                    ),
                    &[("path", path)],
                ),
                _ => fill(
                    gettext("Virtual machines are stored in {path}."),
                    &[("path", path)],
                ),
            },
        ),
        Finding::DiskSpaceUnknown { path } => (
            gettext("Unknown"),
            fill(
                gettext("The free space in {path} could not be determined."),
                &[("path", path)],
            ),
        ),
        Finding::IommuEnabled => (
            gettext("Enabled"),
            gettext("Devices such as graphics cards can be passed through to virtual machines."),
        ),
        Finding::IommuDisabled { .. } => (
            gettext("Not enabled"),
            gettext(
                "To pass devices such as graphics cards to a virtual machine, the IOMMU must be switched on in the firmware settings and on the kernel command line.",
            ),
        ),
        Finding::NestedEnabled => (
            gettext("Enabled"),
            gettext("Virtual machines can run virtual machines of their own."),
        ),
        Finding::NestedDisabled { module } => (
            gettext("Not enabled"),
            fill(
                gettext(
                    "Virtual machines cannot run virtual machines of their own. The option “nested” of the kernel module {module} switches this on.",
                ),
                &[("module", module)],
            ),
        ),
        Finding::NestedNotApplicable => (
            gettext("Not available"),
            gettext(
                "This processor has no setting for nested virtualization that Hostel can check.",
            ),
        ),
        Finding::NotReadable { path } => (
            gettext("Unknown"),
            fill(
                gettext("Hostel cannot read {path}. The sandbox may hide it."),
                &[("path", path)],
            ),
        ),
    }
}

/// What to do after running the fix command.
pub fn after_fix(after: AfterFix) -> Option<String> {
    match after {
        AfterFix::Nothing => None,
        AfterFix::LogOutAndIn => Some(gettext("Log out and back in afterwards.")),
        AfterFix::Restart => Some(gettext("Restart the computer afterwards.")),
        AfterFix::RestartApp => Some(gettext("Restart Hostel afterwards.")),
    }
}

/// Title and description of the overall result.
pub fn overall(status: Status) -> (String, String) {
    match status {
        Status::Error => (
            gettext("Virtual Machines Cannot Run Yet"),
            gettext("Fix the problems marked below. Each one explains what to do."),
        ),
        Status::Warning => (
            gettext("Ready, With Warnings"),
            gettext("Virtual machines can run, but something below may cause trouble."),
        ),
        _ => (
            gettext("Ready for Virtual Machines"),
            gettext("This computer can run virtual machines."),
        ),
    }
}

pub fn status_icon(status: Status) -> (&'static str, &'static str) {
    match status {
        Status::Ok => ("object-select-symbolic", "success"),
        Status::Unavailable => ("action-unavailable-symbolic", "dim-label"),
        Status::Unknown => ("dialog-question-symbolic", "dim-label"),
        Status::Warning => ("dialog-warning-symbolic", "warning"),
        Status::Error => ("dialog-error-symbolic", "error"),
    }
}

/// The status in words, for screen readers.
pub fn status_label(status: Status) -> String {
    match status {
        Status::Ok => gettext("OK"),
        Status::Unavailable => gettext("Not available"),
        Status::Unknown => gettext("Unknown"),
        Status::Warning => gettext("Warning"),
        Status::Error => gettext("Problem"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostel_core::system_check::{Check, CheckId, Finding, Status};

    #[test]
    fn fill_replaces_named_placeholders() {
        assert_eq!(
            fill("{a} and {b}, {a}".into(), &[("a", "x"), ("b", "y")]),
            "x and y, x"
        );
    }

    #[test]
    fn every_check_has_a_section_and_title() {
        let ids = [
            CheckId::CpuVirtualization,
            CheckId::Kvm,
            CheckId::VirtualBox,
            CheckId::FlatpakPermissions,
            CheckId::LibvirtSession,
            CheckId::LibvirtSystem,
            CheckId::DiskSpace,
            CheckId::Iommu,
            CheckId::NestedVirtualization,
        ];
        for id in ids {
            assert!(Section::ALL.contains(&Section::of(id)));
            assert!(!title(id).is_empty());
        }
    }

    #[test]
    fn descriptions_contain_details() {
        let check = Check::new(
            CheckId::VirtualBox,
            Status::Warning,
            Finding::VirtualBoxLoaded {
                modules: vec!["vboxnetflt".into(), "vboxdrv".into()],
            },
        );
        let (_, explanation) = describe(&check);
        assert!(explanation.contains("vboxnetflt, vboxdrv"));
        assert!(!explanation.contains('{'));
    }

    #[test]
    fn status_icons_exist_in_the_icon_theme() {
        crate::test_support::run_ui_test(|| {
            let display = gtk::gdk::Display::default().expect("a display");
            let theme = gtk::IconTheme::for_display(&display);
            for status in [
                Status::Ok,
                Status::Unavailable,
                Status::Unknown,
                Status::Warning,
                Status::Error,
            ] {
                let (icon, _) = status_icon(status);
                assert!(theme.has_icon(icon), "missing icon {icon}");
            }
        });
    }
}
