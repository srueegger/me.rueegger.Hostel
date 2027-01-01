# Hostel

Run and manage virtual machines, as easy to use as GNOME Boxes but with every
setting that matters: processor cores, memory, disks, firmware, Secure Boot,
TPM, networking and display.

Hostel is a native app on two platforms:

- **Linux (GNOME):** Rust, GTK 4 and libadwaita, with libvirt and QEMU/KVM
- **macOS (Apple Silicon):** Swift and SwiftUI, with Apple's Virtualization
  framework (planned)

> **Status: early preview (51.alpha).** The Linux app creates, configures
> and runs virtual machines; snapshots, export and guest integration follow. See [docs/PLAN.md](docs/PLAN.md)
> and the [feature matrix](shared/FEATURES.md).

## Features

- **System check** — Shows whether this computer can run virtual machines:
  processor virtualization, KVM, conflicting VirtualBox modules, the virtual
  machine service (libvirt), sandbox permissions, free disk space, and the
  advanced features device passthrough (IOMMU) and nested virtualization.
  Every problem comes with an explanation and, where possible, a command to
  copy that fixes it.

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
