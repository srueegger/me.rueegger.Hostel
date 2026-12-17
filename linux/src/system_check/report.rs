// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! The system check as text, for `hostel --check`: useful over SSH, in bug
//! reports and in scripts (the exit code tells whether virtual machines can
//! run).

use gettextrs::gettext;
use hostel_core::system_check::{Check, Status, overall_status};

use super::texts::{self, Section};

fn status_mark(status: Status) -> &'static str {
    match status {
        Status::Ok => "✓",
        Status::Unavailable => "–",
        Status::Unknown => "?",
        Status::Warning => "!",
        Status::Error => "✗",
    }
}

/// The whole report. Details and fix commands are shown for everything that
/// is not fine.
pub fn format_report(checks: &[Check]) -> String {
    let mut out = String::new();
    let (title, description) = texts::overall(overall_status(checks));
    out.push_str(&format!("{title}\n{description}\n"));

    for section in Section::ALL {
        let in_section: Vec<_> = checks
            .iter()
            .filter(|check| Section::of(check.id) == section)
            .collect();
        if in_section.is_empty() {
            continue;
        }
        out.push_str(&format!("\n{}\n", section.title()));
        for check in in_section {
            let (summary, explanation) = texts::describe(check);
            out.push_str(&format!(
                "  {} {}: {summary}\n",
                status_mark(check.status),
                texts::title(check.id)
            ));
            if check.status != Status::Ok {
                out.push_str(&format!("      {explanation}\n"));
            }
            if let Some(fix) = &check.fix {
                out.push_str(&format!("      {} {}\n", gettext("Fix:"), fix.command));
                if let Some(after) = texts::after_fix(fix.after) {
                    out.push_str(&format!("      {after}\n"));
                }
            }
        }
    }
    out
}

/// Exit code of `hostel --check`: 0 when virtual machines can run (warnings
/// included), 1 otherwise.
pub fn exit_code(checks: &[Check]) -> i32 {
    match overall_status(checks) {
        Status::Error => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hostel_core::system_check::{AfterFix, CheckId, CpuVendor, Finding, Fix};

    fn checks() -> Vec<Check> {
        vec![
            Check::new(
                CheckId::CpuVirtualization,
                Status::Ok,
                Finding::CpuVirtualizationSupported {
                    vendor: CpuVendor::Intel,
                },
            ),
            Check::new(CheckId::Kvm, Status::Error, Finding::KvmNoPermission).with_fix(Some(
                Fix::new("sudo usermod -aG kvm \"$USER\"", AfterFix::LogOutAndIn),
            )),
        ]
    }

    #[test]
    fn report_lists_checks_and_fixes() {
        let report = format_report(&checks());
        assert!(report.contains("✓ Processor Virtualization: Intel VT-x is available"));
        assert!(report.contains("✗ KVM: No permission"));
        assert!(report.contains("Fix: sudo usermod -aG kvm \"$USER\""));
        assert!(report.contains("Log out and back in afterwards."));
        // Explanations only for checks that are not fine
        assert!(!report.contains("nearly full speed"));
    }

    #[test]
    fn exit_code_follows_the_overall_status() {
        assert_eq!(exit_code(&checks()), 1);
        assert_eq!(exit_code(&checks()[..1]), 0);
    }
}
