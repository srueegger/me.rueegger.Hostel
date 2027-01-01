// SPDX-License-Identifier: MPL-2.0
// Copyright (C) 2026 Samuel Rüegger

//! `hostel-share`: stands between libvirt and virtiofsd, which gives a virtual
//! machine access to one folder of the computer.
//!
//! virtiofsd's own isolation needs user namespaces, which a Flatpak does not
//! get. This program locks itself to the shared folder with Landlock (the
//! kernel refuses to open, list or change anything else) and then becomes
//! virtiofsd. Without Landlock it refuses to run: the guest may be hostile.

use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use landlock::{
    ABI, Access, AccessFs, CompatLevel, Compatible, PathBeneath, PathFd, Ruleset, RulesetAttr,
    RulesetCreatedAttr, Scope,
};

/// The newest version whose rights are known here.
const LANDLOCK: ABI = ABI::V6;
/// What virtiofsd itself needs to start; read-only.
const SYSTEM: &[&str] = &["/app", "/usr", "/etc", "/proc/self", "/proc/sys/fs/nr_open"];
/// The first user of nearly all Linux systems: the files of the folder belong
/// to them in the guest.
const GUEST_USER: u32 = 1000;

/// libvirt's command line for virtiofsd.
#[derive(Debug, PartialEq)]
struct Request {
    folder: PathBuf,
    read_only: bool,
    arguments: Vec<OsString>,
}

/// Takes libvirt's arguments apart; `None` if no folder is to be shared (libvirt
/// asks for the capabilities only).
fn parse(arguments: impl IntoIterator<Item = OsString>) -> Option<Request> {
    let mut folder = None;
    let mut read_only = false;
    let mut kept = Vec::new();
    let mut arguments = arguments.into_iter();
    while let Some(argument) = arguments.next() {
        let bytes = argument.as_bytes();
        let value_of = |name: &str| {
            bytes
                .strip_prefix(name.as_bytes())
                .and_then(|rest| rest.strip_prefix(b"="))
                .map(|value| OsString::from_vec(value.to_vec()))
        };
        // Replaced below: these need a user namespace.
        let replaced = ["--sandbox", "--uid-map", "--gid-map"];
        if replaced.iter().any(|name| value_of(name).is_some()) {
            continue;
        }
        if replaced.iter().any(|name| bytes == name.as_bytes()) {
            arguments.next();
            continue;
        }
        if bytes == b"--shared-dir" {
            let value = arguments.next()?;
            folder = Some(PathBuf::from(&value));
            kept.extend([argument, value]);
            continue;
        }
        if let Some(value) = value_of("--shared-dir") {
            folder = Some(PathBuf::from(value));
        }
        read_only |= bytes == b"--readonly";
        kept.push(argument);
    }
    Some(Request {
        folder: folder?,
        read_only,
        arguments: kept,
    })
}

/// The arguments for virtiofsd, running as the user `uid`:`gid`.
fn virtiofsd_arguments(request: &Request, uid: u32, gid: u32) -> Vec<OsString> {
    let mut arguments = request.arguments.clone();
    arguments.extend(
        [
            "--sandbox=none".to_string(),
            // Handles need root and the mount point above the folder, which is
            // out of reach.
            "--inode-file-handles=never".to_string(),
            // Whoever writes in the guest, the files belong to the user here.
            format!("--translate-uid=squash-guest:0:{uid}:{}", u32::MAX),
            format!("--translate-gid=squash-guest:0:{gid}:{}", u32::MAX),
            format!("--translate-uid=host:{uid}:{GUEST_USER}:1"),
            format!("--translate-gid=host:{gid}:{GUEST_USER}:1"),
            // A file that is gone must not keep a snapshot from being restored.
            "--migration-on-error=guest-error".to_string(),
        ]
        .map(OsString::from),
    );
    arguments
}

/// Lets this process (and virtiofsd, which it becomes) reach `folder` only.
fn confine(folder: &Path, read_only: bool, system: &[&str]) -> Result<(), String> {
    let text = |error: &dyn std::error::Error| error.to_string();
    let all = AccessFs::from_all(LANDLOCK);
    let read = AccessFs::from_read(LANDLOCK);
    // No programs to run from the folder, no device files in it.
    let shared = if read_only {
        read & !AccessFs::Execute
    } else {
        all & !(AccessFs::Execute | AccessFs::MakeChar | AccessFs::MakeBlock)
    };
    let mut rules = Ruleset::default()
        // Every kernel with Landlock has these rights.
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(ABI::V1))
        .map_err(|e| text(&e))?
        .set_compatibility(CompatLevel::BestEffort)
        .handle_access(all)
        .map_err(|e| text(&e))?
        .scope(Scope::from_all(LANDLOCK))
        .map_err(|e| text(&e))?
        .create()
        .map_err(|e| text(&e))?;
    let mut allow = |path: &Path, access| -> Result<(), String> {
        let file = PathFd::new(path).map_err(|e| text(&e))?;
        (&mut rules)
            .add_rule(PathBeneath::new(file, access))
            .map(|_| ())
            .map_err(|e| text(&e))
    };
    allow(folder, shared)?;
    for path in system.iter().map(Path::new).filter(|path| path.exists()) {
        allow(path, read)?;
    }
    let status = rules.restrict_self().map_err(|e| text(&e))?;
    if status.ruleset == landlock::RulesetStatus::NotEnforced {
        return Err("Landlock is not available".into());
    }
    Ok(())
}

/// virtiofsd is installed next to this program.
fn virtiofsd() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|exe| Some(exe.parent()?.join("virtiofsd")))
        .unwrap_or_else(|| PathBuf::from("virtiofsd"))
}

fn main() -> ExitCode {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut command = Command::new(virtiofsd());
    match parse(arguments.clone()) {
        None => {
            command.args(arguments);
        }
        Some(request) => {
            let user = match std::fs::metadata("/proc/self") {
                Ok(user) => user,
                Err(error) => {
                    eprintln!("hostel-share: {error}");
                    return ExitCode::FAILURE;
                }
            };
            command.args(virtiofsd_arguments(&request, user.uid(), user.gid()));
            if let Err(error) = confine(&request.folder, request.read_only, SYSTEM) {
                eprintln!("hostel-share: cannot protect the computer's files: {error}");
                return ExitCode::FAILURE;
            }
        }
    }
    // Only returns if it fails.
    eprintln!("hostel-share: virtiofsd: {}", command.exec());
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    fn request(arguments: &[&str]) -> Option<Request> {
        parse(arguments.iter().map(OsString::from))
    }

    #[test]
    fn libvirts_command_line() {
        let found = request(&[
            "--fd=27",
            "--shared-dir",
            "/home/me/My Files",
            "--sandbox",
            "namespace",
            "--uid-map=:0:1000:1:",
            "--gid-map=:0:1000:1:",
            "--readonly",
        ])
        .unwrap();
        assert_eq!(found.folder, Path::new("/home/me/My Files"));
        assert!(found.read_only);
        assert_eq!(
            found.arguments,
            ["--fd=27", "--shared-dir", "/home/me/My Files", "--readonly"]
        );
        let arguments = virtiofsd_arguments(&found, 1001, 100);
        assert!(arguments.contains(&"--sandbox=none".into()));
        assert!(arguments.contains(&"--translate-uid=host:1001:1000:1".into()));
        assert!(arguments.contains(&"--translate-gid=squash-guest:0:100:4294967295".into()));

        assert_eq!(
            request(&["--shared-dir=/a"]).unwrap().folder,
            Path::new("/a")
        );
        assert_eq!(request(&["--print-capabilities"]), None);
        assert_eq!(request(&["--shared-dir"]), None);
    }

    /// The restriction is for the rest of a thread's life: one thread each.
    fn confined<T: Send + 'static>(
        folder: PathBuf,
        read_only: bool,
        work: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        std::thread::spawn(move || {
            confine(&folder, read_only, &[]).expect("Landlock is needed for this test");
            work()
        })
        .join()
        .unwrap()
    }

    #[test]
    fn only_the_shared_folder_can_be_reached() {
        if !Path::new("/sys/kernel/security/landlock").exists()
            && fs::read_to_string("/sys/kernel/security/lsm")
                .is_ok_and(|lsm| !lsm.contains("landlock"))
        {
            eprintln!("skipped: the kernel has no Landlock");
            return;
        }
        let lab = std::env::temp_dir().join(format!("hostel-share-{}", std::process::id()));
        let share = lab.join("share");
        fs::create_dir_all(&share).unwrap();
        fs::write(lab.join("secret"), "secret").unwrap();
        fs::write(share.join("file"), "text").unwrap();
        std::os::unix::fs::symlink("../secret", share.join("link")).unwrap();

        let (outside, folder) = (lab.clone(), share.clone());
        confined(share.clone(), false, move || {
            assert_eq!(fs::read(folder.join("file")).unwrap(), b"text");
            fs::write(folder.join("new"), "new").unwrap();
            fs::create_dir(folder.join("sub")).unwrap();
            fs::rename(folder.join("new"), folder.join("renamed")).unwrap();
            // Nothing outside, whatever the way
            assert!(fs::read(outside.join("secret")).is_err());
            assert!(fs::read(folder.join("link")).is_err());
            assert!(fs::read(folder.join("../secret")).is_err());
            assert!(fs::read_dir(&outside).is_err());
            assert!(fs::write(outside.join("evil"), "x").is_err());
            assert!(fs::rename(folder.join("renamed"), outside.join("evil")).is_err());
            assert!(fs::hard_link(outside.join("secret"), folder.join("stolen")).is_err());
        });
        let folder = share.clone();
        confined(share, true, move || {
            assert_eq!(fs::read(folder.join("file")).unwrap(), b"text");
            assert!(fs::write(folder.join("file"), "changed").is_err());
            assert!(fs::remove_file(folder.join("file")).is_err());
        });
        assert_eq!(fs::read(lab.join("secret")).unwrap(), b"secret");
        fs::remove_dir_all(&lab).unwrap();
    }
}
