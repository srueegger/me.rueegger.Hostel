# Development Notes for Claude Code

Plan, decisions (D1–D13) and phases: [docs/PLAN.md](docs/PLAN.md). Feature
matrix (keep it current with every feature change): [shared/FEATURES.md](shared/FEATURES.md).

## Environment
- Development host: macOS (Apple Silicon)
- **The GNOME app is not built on the host.** Linux builds run in the
  Multipass VM `hostel-dev` (Ubuntu 26.10, GNOME 51: GTK 4.24, libadwaita
  1.10, libvirt 12) through `scripts/vm-*.sh`. Rust comes from rustup in the
  VM (`scripts/vm-update.sh` updates it).
- The VM has **no KVM** (no nested virtualization through Multipass on Apple
  Silicon). Builds, unit/UI tests and the system check work there; real
  guests run on the KVM test machine below.

### KVM test machine
- `compresso@minix1` (Minix, i5-12600H, 14 GB, Ubuntu 26.04, GNOME on
  Wayland), reached by SSH key; override with `HOSTEL_KVM_HOST`.
- **No sudo** (it asks for a password): everything runs as user Flatpaks.
  `org.flatpak.Builder`, `org.gnome.Sdk//51` and the rust-stable extension
  are user installations there. Ubuntu's own GTK (4.22) is too old to build
  Hostel directly.
- `scripts/kvm-flatpak.sh` syncs the tree (`kvm-sync.sh`) and builds and
  installs the x86_64 Flatpak there; `scripts/kvm-prototype.sh <iso>` starts
  the display prototype on its desktop (ISOs in `~/Downloads`, e.g.
  `Fedora-Workstation-Live-45-1.4.x86_64.iso`). Samuel looks at the screen;
  screenshots from outside are not possible under Wayland.
- `flatpak run me.rueegger.Hostel --check` prints the system check over SSH.
- The repo is mounted at `/home/ubuntu/hostel`. Build dirs stay in the VM's
  own home (`~/build`, `~/build-run`, `~/flatpak`); `sed -i` fails on the mount.
- The VM has no graphical session: `scripts/vm-run.sh [seconds] [locale]`
  installs the debug build into `~/hostel-prefix`, starts it under Xvfb and
  writes `screenshots/vm-run.png`.
- The core (`shared/core`) also builds and tests on the Mac:
  `PATH="/opt/homebrew/opt/rustup/bin:$PATH" cargo test -p hostel-core`

```bash
scripts/vm-setup.sh          # one-time: create the VM, mount the repo, install the toolchain
scripts/vm-build.sh          # meson compile (debug); release: scripts/vm-build.sh release
scripts/vm-test.sh           # the full test suite (scripts/ci-test.sh), as in CI
scripts/vm-run.sh            # run under Xvfb and take a screenshot
scripts/vm-sources.sh        # regenerate cargo-sources.json after every Cargo.lock change
scripts/vm-flatpak.sh        # local flatpak-builder test build (aarch64)
scripts/vm-enter.sh          # shell inside the VM
```

## App Identity
- App ID: `me.rueegger.Hostel` (capital H, decided; appstreamcli --pedantic
  notes it, that is fine), binary `hostel`, gettext domain `hostel`
- Resource and settings path: `/me/rueegger/Hostel`
- GitHub: `srueegger/me.rueegger.Hostel`; license MPL-2.0 (SPDX header in
  every source file)

## Code Layout
- Cargo workspace in the root: `hostel` (GNOME app, `linux/`) and
  `hostel-core` (`shared/core/`). `macos/ffi` (UniFFI) joins in Phase 5.
- Meson project in the root (`meson.build`, `meson.options`), sources in
  `linux/{src,data,po}`.
- `hostel-core` must stay free of GTK, GLib, gettext, libvirt (`virt`),
  UniFFI and Apple frameworks; `scripts/ci-test.sh` checks this with `cargo tree`.
  The core never produces user-facing text: it returns structured results
  (`Finding`, `Fix`), the frontends translate them (`linux/src/system_check/texts.rs`).
- Blocking work (file probes, libvirt) runs in `gio::spawn_blocking`; results
  return to the main loop with `glib::spawn_future_local`.
- The system check never opens a read-write connection to `qemu:///system`
  (polkit could ask for a password): it uses a read-only connection.

## Tests
**Every change comes with automated tests, run locally and in CI.**
- `scripts/ci-test.sh <builddir>` is the whole suite: version consistency,
  release script, `cargo fmt --check`, `cargo clippy -D warnings`, unit and
  UI tests under Xvfb, core dependency check, Meson tests (desktop file,
  schema, metainfo) and translation completeness. `scripts/vm-test.sh` runs it
  in the VM, the workflow's `test` job in `ubuntu:26.10`.
- UI tests use `crate::test_support::run_ui_test`: GTK test thread, memory
  GSettings backend, schema compiled by `build.rs`. They skip without a
  display, except when `HOSTEL_REQUIRE_UI_TESTS` is set (scripts and CI set it).
- `cargo test` outside Meson needs `APP_ID`, `HOSTEL_VERSION`,
  `GETTEXT_PACKAGE`, `LOCALEDIR`, `PKGDATADIR` (`linux/src/config.rs`); the
  scripts set them.

## VM management (Phase 4)
- Format and rules: [shared/docs/config-format.md](shared/docs/config-format.md);
  schema and examples in `shared/schema/` (every example must validate in
  the core tests and with `virt-xml-validate` in `scripts/ci-test.sh`).
- Machines are **transient** libvirt domains named `hostel-<id>`, created
  from `config.json` on every start (`hostel_core::libvirt_xml`): libvirt
  stores nothing outside the `.hostel` package.
- `linux/src/machines/`: library, packages (qemu-img), runtime (libvirt).
  UI: `machine_list.rs`, `machine_page.rs`, `new_machine.rs`, `settings.rs`.
- OS detection: osinfo-db (`/app/share/osinfo` in the Flatpak) plus
  Hostel's own entries in `shared/core/src/osinfo/supplement.rs` (Linux
  Mint, generic Linux). Guests from many distributions are covered by
  `shared/core/tests/osinfo_db.rs`.
- UEFI firmware: libvirt picks it by features; `hostel_core::firmware`
  applies the same rules. Secure Boot needs enrolled keys (Fedora's edk2
  in the manifest). `hostel --verify-firmware` runs as post-install of the
  Flatpak build and fails it when a firmware is missing.

## Display
- `linux/src/display/`: Hostel's own GTK 4 SPICE widget (`HostelDisplay`),
  keymap (GDK keycode → PC scan code), geometry. Results, design and known
  gaps: [shared/docs/display.md](shared/docs/display.md).
- Developer option `hostel --prototype-vm <iso>` (own instance, untranslated
  on purpose) boots an ISO in a temporary `qemu:///session` domain.
- Always use `gdk::Surface::scale()` (fractional) for device pixels, never
  `Widget::scale_factor()` (rounded up).

## Translations
- English source, German (`linux/po/de.po`) always complete, Swiss spelling
  (ss, no ß), formal "Sie", quotes «…».
- Placeholders are named (`{module}`), filled with `texts::fill`.
- After changing texts: `meson compile -C ~/build hostel-update-po` in the VM,
  translate, then `scripts/check-translations.sh ~/build`.

## Versioning
- GNOME scheme: `MAJOR.MINOR` (51.0, 51.1), pre-releases `51.alpha`,
  `51.beta`, `51.rc`. **The file `VERSION` is the only source.**
- Bump with `scripts/release.sh X.Y "changelog"` (Python, runs on the Mac):
  VERSION, Cargo.toml/Cargo.lock (SemVer 51.0.0 / 51.0.0-beta), po headers,
  metainfo release (`type="development"` for pre-releases), later
  `macos/project.yml`. `scripts/check-version.sh` verifies them in CI.
- Release branches `release-X.Y`, tags `vX.Y`.

## Flatpak
- Manifest `me.rueegger.Hostel.yml` (GNOME 51). Bundles QEMU 11 (x86_64 and
  aarch64 targets, SPICE, slirp, edk2 from the QEMU tarball), libvirt (with
  the monitor-socket patch in `build-aux/flatpak/`) and spice-client-glib
  without its GTK 3 widget. Permissions: `kvm`, `dri`, network, pulseaudio,
  `/run/libvirt`;
  never `--device=all` or `--filesystem=host` (Flathub later).
- All sources pinned with sha256, the build is offline (`cargo-sources.json`).
- **No blanket `cargo update`**; update crates one by one and run
  `scripts/vm-sources.sh` afterwards.

## Distribution
- Flatpak repository `https://flatpak.rueegger.dev` (shared with Cargo and
  Boot Mate, branch `stable`), published by `.github/workflows/flatpak.yml`
  on a `v*` tag, gated by the environment `flatpak-publish` (required
  reviewer; secrets `FLATPAK_GPG_PRIVATE_KEY_B64`, `FLATPAK_GPG_PASSPHRASE`,
  `DEPLOY_SSH_KEY`, `DEPLOY_KNOWN_HOSTS`; no passphrase secret, the key has
  none). Set up on 2026-12-17.
- The signing key lives in its own GPG home on the Mac:
  `~/Sites/flatpak.rueegger.dev/gpg` (not `~/.gnupg`). Hostel's deploy key
  is `~/.ssh/hostel_deploy` (comment `github-actions-hostel`, listed in the
  server's `authorized_keys` next to the Cargo and Boot Mate keys).
- Never read, print or pipe the GPG signing key or SSH deploy keys in this
  session. Secret setup commands are handed to the user to run.

## Git Commits
- English Conventional Commits (`feat(linux): …`, `fix(core): …`)
- No traces of Claude/AI in commits, PRs or issues; no `Co-Authored-By: Claude`
