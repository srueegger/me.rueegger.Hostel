# Development Notes for Claude Code

Plan, decisions (D1–D18) and phases: [docs/PLAN.md](docs/PLAN.md). Feature
matrix (keep it current with every feature change): [shared/FEATURES.md](shared/FEATURES.md).

## Environment
Development happens directly on a Linux machine with GNOME 51 and KVM
(Ubuntu 26.10: GTK 4.24, libadwaita 1.10, libvirt 12); the focus is the Linux
version. Build output goes to `build/` in the repository, Flatpak build state
to `~/.cache/hostel-flatpak` (override: `HOSTEL_FLATPAK_DIR`).

```bash
scripts/build.sh             # meson compile (debug); release: scripts/build.sh release
scripts/test.sh              # the full test suite (scripts/ci-test.sh), as in CI
scripts/run.sh               # start the debug build on the desktop
scripts/run.sh --screenshot 6 de_CH.UTF-8   # under Xvfb, writes screenshots/run.png
scripts/sources.sh           # regenerate cargo-sources.json after every Cargo.lock change
scripts/flatpak.sh           # build and install the Flatpak (user, branch "devel")
printf 'wait 60\nshot boot\n' | scripts/guest-test.sh <iso> <folder>   # boot a guest headless, screenshot
```

- Packages: the apt list of the `test` job in `.github/workflows/flatpak.yml`
  plus `flatpak-builder`, `imagemagick`, `python3-aiohttp`, `python3-tomlkit`
  and, for bridged networking, `libvirt-daemon-system`. Rust comes from
  rustup (`rustup update stable`). The GNOME SDK and the Rust extension are
  user Flatpaks (see `scripts/flatpak.sh`).
- **Test guests with the Flatpak**, not with `scripts/run.sh`: the debug build
  uses the QEMU, libvirt and firmware of the machine, users get the bundled ones.
  Users need no packages on their system, only KVM.
- `flatpak run --branch=devel me.rueegger.Hostel --check` prints the system check.
- Headless runs go through `scripts/private-session.sh <command>` (own D-Bus
  and `XDG_RUNTIME_DIR`), never plain `dbus-run-session`: a second document
  portal would unmount `/run/user/<uid>/doc` of the desktop, and no Flatpak
  starts any more.

### Second test machine
`compresso@minix1` (Ubuntu 26.04, GNOME on Wayland, no sudo, no system
libvirt), reached by SSH key; override with `HOSTEL_KVM_HOST`. Good for a
check on a machine without development packages before a release:
`scripts/kvm-flatpak.sh` syncs, builds and installs there,
`scripts/kvm-prototype.sh <iso>` starts the display prototype on its desktop.

### On a Mac
The GNOME app is not built on macOS. `scripts/vm-*.sh` do the same as the
scripts above in the Multipass VM `hostel-dev` (Ubuntu 26.10, no KVM; the
repo is mounted at `/home/ubuntu/hostel`, where `sed -i` fails). The core
builds on the Mac itself:
`PATH="/opt/homebrew/opt/rustup/bin:$PATH" cargo test -p hostel-core`.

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
  schema, metainfo) and translation completeness. `scripts/test.sh` runs it
  locally, the workflow's `test` job in `ubuntu:26.10`.
- UI tests use `crate::test_support::run_ui_test`: GTK test thread, memory
  GSettings backend, schema compiled by `build.rs`. They skip without a
  display, except when `HOSTEL_REQUIRE_UI_TESTS` is set (scripts and CI set it).
- `cargo test` outside Meson needs `APP_ID`, `HOSTEL_VERSION`,
  `GETTEXT_PACKAGE`, `LOCALEDIR`, `PKGDATADIR`, `LIBEXECDIR` (`linux/src/config.rs`); the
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
- Snapshots (`hostel_core::snapshots` decides, `linux/src/machines/snapshots.rs`
  carries out): Hostel keeps them itself, libvirt only saves the memory
  (`NO_METADATA`). Keep the order of the steps crash-safe; a disk file is
  only merged or removed when at most one state is based on it. Starting a
  machine reads `config.json` again, because cleaning up changes it. With a
  real guest: `snapshot` and `restore` in `scripts/guest-test.sh`.
- OS detection: osinfo-db (`/app/share/osinfo` in the Flatpak) plus
  Hostel's own entries in `shared/core/src/osinfo/supplement.rs` (Linux
  Mint, newer Ubuntu, generic Linux; `load_osinfo` merges both). Real images
  leave the system id empty: Linux is also recognised by its root folders.
  Guests from many distributions are covered by
  `shared/core/tests/osinfo_db.rs`.
- UEFI firmware: libvirt picks it by features; `hostel_core::firmware`
  applies the same rules. x86_64 uses Hostel's own edk2 build with
  Hostel's boot logo (`build-aux/flatpak/firmware/`; logo: edit
  `boot-logo.svg`, run `scripts/boot-logo.sh`). The patches and the variable
  store with the Secure Boot keys come from Fedora's edk2. Never change the
  firmware sizes: `nvram.fd` of existing machines would no longer fit. After
  a firmware change boot Windows 11 and a Linux with `scripts/guest-test.sh`:
  the build cannot tell whether Secure Boot accepts signatures. Arm guests
  use QEMU's edk2 (TianoCore logo). `hostel --verify-firmware` runs as post-install of the
  Flatpak build and fails it when a firmware is missing.

## Display
- `linux/src/display/`: Hostel's own GTK 4 SPICE widget (`HostelDisplay`),
  keymap (GDK keycode → PC scan code), geometry. Results, design and known
  gaps: [shared/docs/display.md](shared/docs/display.md).
- Clipboard (`display/clipboard.rs`): only the focused guest takes part. Its
  tests use a `gdk::Clipboard` of their own, never the one of the display:
  late X11 events of one test would disturb the next.
- Developer option `hostel --prototype-vm <iso>` (own instance, untranslated
  on purpose) boots an ISO in a temporary `qemu:///session` domain.
- Always use `gdk::Surface::scale()` (fractional) for device pixels, never
  `Widget::scale_factor()` (rounded up).

## Guest tools
- `hostel_core::guest_tools` decides how a guest gets the SPICE agent and when
  Hostel offers it (an installed system runs for a minute without the agent;
  installers and live systems are recognised by how much they read from their
  image). Popup and guide: `linux/src/guest_tools.rs`, `machine_page.rs`. The
  guide is a banner, not a dialog: the user needs the guest meanwhile.
- Windows gets a CD (USB, so it can be added while running) made by the
  module `guest-tools-windows` of the Flatpak from the unchanged virtio-win
  installer; the debug build has none. With a real guest: `tools` in
  `scripts/guest-test.sh`.

## Shared folder
- virtiofs: `hostel_core::shared_folder` (device, guest command), switched on
  and off in the running machine by `runtime::update_shared_folder`; UI:
  `linux/src/shared_folder.rs`. Only the Flatpak has virtiofsd.
- libvirt starts `hostel-share` (`linux/share/`), which locks itself to the
  folder with Landlock and then becomes virtiofsd: its own sandbox needs user
  namespaces, which a Flatpak does not get. **Never start virtiofsd without
  it**, and keep its test that tries to get out.
- A new virtiofsd: change URL and hash in the manifest, then
  `scripts/sources.sh virtiofsd`.
- WinFsp on the CD for Windows: its license allows the unchanged installer
  only next to free software, with the notice in the About dialog, README and
  the CD. A proprietary edition needs a commercial license or must leave it out.
- The Flatpak build runs `build-aux/flatpak/check-share.py`: virtiofsd has to
  answer although it is confined. Restoring a snapshot uses today's folder,
  never the one of the snapshot (`runtime::restore`).
- Windows: `build-aux/flatpak/guest-tools/install.cmd` on the CD installs both
  and switches on the service, which virtio-win leaves off.
- With a real guest: `share` in `scripts/guest-test.sh`; always also
  `share portal`, which is how folders from the file dialog arrive.

## USB devices
- `hostel_core::usb` (sysfs: which devices are offered, disks, udev rule),
  `linux/src/usb/`: `portal.rs` (USB portal, UDisks), `mod.rs` (SPICE usbredir),
  `dialog.rs`. Only in the Flatpak. Devices always come from the portal as open
  files, never by path; spice-gtk is patched so that libusb does not search.
- Keep the check for mounted drives before handing one over: taking a mounted
  drive away from the computer loses data.
- xdg-desktop-portal 1.21 crashes when two USB calls overlap: keep them one
  at a time (`portal::usb`) and create no portal session.
- No snapshot of a running machine that has a USB device: the restored guest
  would go on with a device that is gone. A page whose machine has one stays
  alive when the user leaves it (`parked_pages`).
- Most devices are root-only until the user sets up the rule `usb::RULE`. It
  must sort before `73-seat-late.rules`.

## Export and import
- `hostel_core::transfer` packs, unpacks and checks `.hostel-export` files
  (format: config-format.md); `linux/src/machines/transfer.rs` flattens disks
  with qemu-img and adds the machine to the library; dialogs:
  `linux/src/transfer.rs`.
- **An export file can come from anybody.** Whatever a package gets that
  refers to something outside (a new path, a setting, a file) needs a rule in
  `is_known`, `check` or `adopt` and a forged file in `transfer/tests.rs`.
  The memory of snapshots never goes in: libvirt trusts the machine
  description in it.
- With a real guest: `hostel --test-export <package>`, `--test-import <file>`.

## Product screenshots
- `docs/screenshots/{en,de}/`, used by the README and, through the raw GitHub
  address of `main`, by the metainfo (`scripts/check-screenshots.py` checks
  both). Window 1180x800 at scale 2 with its shadow, taken with test machines
  in a headless GNOME Shell. Such a session needs its own `XDG_CONFIG_HOME`:
  otherwise it changes the settings of the real desktop.

## Website
- `docs/index.html` (GitHub Pages from `docs/` on `main`), in the style of the
  Cargo and Boot Mate sites. The page is English; the script replaces the
  texts for German browsers (formal "Sie", like the app).
  `scripts/check-website.py` checks translations, files and install commands.
- Pictures: `docs/screenshots/web/{en,de}/<name>-{light,dark}.webp`, 2360x1600
  without the shadow; light and dark must show the same content, because a
  slider compares them. Change them together with the features they show.

## Translations
- English source, German (`linux/po/de.po`) always complete, Swiss spelling
  (ss, no ß), formal "Sie", quotes «…».
- Placeholders are named (`{module}`), filled with `texts::fill`.
- After changing texts: `meson compile -C build hostel-update-po`,
  translate, then `scripts/check-translations.sh build`.

## Versioning
- GNOME scheme: `MAJOR.MINOR` (51.0, 51.1), pre-releases `51.alpha`,
  `51.beta`, `51.rc`. **The file `VERSION` is the only source.**
- Bump with `scripts/release.sh X.Y "changelog"` (Python):
  VERSION, Cargo.toml/Cargo.lock (SemVer 51.0.0 / 51.0.0-beta), po headers,
  metainfo release (`type="development"` for pre-releases), later
  `macos/project.yml`. `scripts/check-version.sh` verifies them in CI.
- Release branches `release-X.Y`, tags `vX.Y`.

## Flatpak
- Manifest `me.rueegger.Hostel.yml` (GNOME 51). Bundles QEMU 11 (x86_64 and
  aarch64 targets, SPICE, slirp), edk2 (own build for x86_64), libvirt (with
  the monitor-socket patch in `build-aux/flatpak/`) and spice-client-glib
  without its GTK 3 widget. QEMU is patched to open images from document
  portals that cannot query locks (Ubuntu 26.10); the build checks it
  (`check-portal-locking.sh`). Permissions: `kvm`, `dri`, network, pulseaudio,
  `/run/libvirt`, `--usb=all` (portal), UDisks on the system bus;
  never `--device=all` or `--filesystem=host` (Flathub later).
- All sources pinned with sha256, the build is offline (`cargo-sources.json`).
- **No blanket `cargo update`**; update crates one by one and run
  `scripts/sources.sh` afterwards.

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
