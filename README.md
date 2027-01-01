# Hostel

Run and manage virtual machines, as easy to use as GNOME Boxes but with every
setting that matters: processor cores, memory, disks, firmware, Secure Boot,
TPM, networking and display.

Hostel is a native app on two platforms:

- **Linux (GNOME):** Rust, GTK 4 and libadwaita, with libvirt and QEMU/KVM
- **macOS (Apple Silicon):** Swift and SwiftUI, with Apple's Virtualization
  framework (planned)

Website with more screenshots, in English and German:
[srueegger.github.io/me.rueegger.Hostel](https://srueegger.github.io/me.rueegger.Hostel/).

![Fedora running in Hostel](docs/screenshots/en/fedora.png)

> **Status: beta (51.beta).** The Linux app is complete for version 51.0 and
> is being tested. Please [report problems](https://github.com/srueegger/me.rueegger.Hostel/issues).
> See [docs/PLAN.md](docs/PLAN.md) and the
> [feature matrix](shared/FEATURES.md).

## Features

- **New machines in a few clicks:** choose an installation image, Hostel
  recognises the system and suggests suitable settings, for Windows 11 with
  Secure Boot and TPM 2.0.
- **Snapshots:** keep a machine as it is now, even while it is running, and
  return to it at any time.
- **Shared clipboard, sound and microphone:** each can be switched on and off
  per machine. Hostel offers to install the guest tools when a system needs
  them.
- **Sharp display:** the guest follows the size of the window, also with
  fractional scaling.
- **Shared folder:** the guest uses a folder of your computer like a disk of its
  own, on request read-only. It can be switched on and off while it runs.
- **USB devices:** hand a device of your computer to the guest with a switch.
  The system asks you every time. Needs Flatpak 1.16; most devices have to be
  unlocked once with a command that Hostel shows.
- **Export and import:** a whole machine in one file, to keep it or to move it
  to another computer. Files from others are checked before the import.
- **All the settings that matter:** processor cores, memory, disk size,
  firmware, Secure Boot, TPM and networking.
- **System check:** shows whether this computer can run virtual machines and
  how to fix what is missing.

| | |
|---|---|
| ![Windows 11 with the offer to install the guest tools](docs/screenshots/en/guest-tools.png) | ![Snapshots of a virtual machine](docs/screenshots/en/snapshots.png) |
| ![Settings of a virtual machine](docs/screenshots/en/settings.png) | ![List of virtual machines](docs/screenshots/en/machines.png) |

## Installation

### Linux: Flatpak repository

```bash
flatpak remote-add --if-not-exists rueegger-dev https://flatpak.rueegger.dev/rueegger-dev.flatpakrepo
flatpak install rueegger-dev me.rueegger.Hostel
```

Builds are available for x86_64 and ARM (aarch64) and use the GNOME 51 runtime.
Hostel brings its own libvirt: virtual machines for your user account need no
setup on the host. Optionally Hostel also uses the host's system-wide libvirt
(`qemu:///system`) for bridged networking.

## Building

The GNOME app builds with Meson (which calls Cargo):

```bash
meson setup build
meson compile -C build
```

Requirements: GTK ≥ 4.24, libadwaita ≥ 1.10, libvirt ≥ 6.0, Rust (Edition
2024). `scripts/build.sh`, `scripts/test.sh` and `scripts/flatpak.sh` wrap the
build, the test suite and the Flatpak; see [CLAUDE.md](CLAUDE.md) for the
development setup, also on a Mac.

## Repository layout

| Path | Contents |
|---|---|
| `linux/` | GNOME app (Rust, GTK 4, libadwaita) |
| `shared/core/` | `hostel-core`: toolkit-independent Rust core shared by both apps |
| `shared/FEATURES.md` | Which feature works how on which platform |
| `macos/` | Native macOS app (planned) |
| `docs/` | Plan and project website |
| `scripts/` | Build, test and release scripts |

## Versioning

Hostel follows the GNOME version scheme: version 51 is built for GNOME 51.
Bug fix releases count the second number (51.1, 51.2), pre-releases are
called 51.alpha, 51.beta and 51.rc. Linux and macOS share the version, kept
in the file [VERSION](VERSION).

## License

Hostel is licensed under the [Mozilla Public License 2.0](LICENSE).

The CD with the guest tools for Windows contains the unchanged installers of
[virtio-win](https://github.com/virtio-win/virtio-win-pkg-scripts) and of
[WinFsp - Windows File System Proxy, Copyright (C) Bill Zissimopoulos](https://github.com/winfsp/winfsp)
(GPLv3 with an exception for free software).
