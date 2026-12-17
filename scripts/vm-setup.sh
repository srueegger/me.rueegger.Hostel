#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_DIR="$(dirname "$SCRIPT_DIR")"
VM_NAME="hostel-dev"
# The repository is mounted here inside the VM. Build directories live in the
# VM's own home (~/build, ~/build-release, ~/flatpak): the mount is slow and
# does not support everything build tools expect (e.g. atomic renames, sed -i).
VM_REPO="/home/ubuntu/hostel"

if ! command -v multipass >/dev/null 2>&1; then
    echo "Error: multipass is not installed on the host." >&2
    echo "Install it first: https://multipass.run/" >&2
    exit 1
fi

if multipass info "$VM_NAME" >/dev/null 2>&1; then
    echo "VM '$VM_NAME' already exists."
    multipass start "$VM_NAME"
else
    # 40 GB: the Flatpak bundles libvirt and (later) QEMU, which need room to build.
    echo "Creating '$VM_NAME' (Ubuntu 26.10, GNOME 51) ..."
    multipass launch 26.10 --name "$VM_NAME" --cpus 4 --memory 8G --disk 40G
fi

# Mount after launch: passing --mount to 'multipass launch' crashed multipassd
# on macOS and lost the freshly created instance.
if ! multipass info "$VM_NAME" | grep -q "$VM_REPO"; then
    multipass mount "$REPO_DIR" "$VM_NAME:$VM_REPO"
fi

# The VM has no KVM (no nested virtualization on Apple Silicon through
# Multipass). libvirt and QEMU are installed for build and connection tests
# only; real guests run on a separate Linux machine with KVM.
multipass exec "$VM_NAME" -- bash -c '
    set -euo pipefail
    sudo apt-get update
    sudo DEBIAN_FRONTEND=noninteractive apt-get install -y \
        build-essential meson ninja-build pkg-config git cmake clang \
        rustup \
        libgtk-4-dev libadwaita-1-dev libvirt-dev \
        libspice-client-glib-2.0-dev libusb-1.0-0-dev \
        libglib2.0-dev-bin libxml2-utils \
        gettext desktop-file-utils appstream \
        python3-aiohttp python3-tomlkit \
        libvirt-daemon-system libvirt-clients osinfo-db qemu-utils qemu-efi-aarch64 \
        xvfb dbus-daemon xdotool imagemagick fonts-adwaita \
        flatpak flatpak-builder
    rustup default stable
    sudo usermod -aG libvirt,kvm ubuntu
    flatpak --user remote-add --if-not-exists flathub https://flathub.org/repo/flathub.flatpakrepo
'

echo ""
echo "VM ready."
echo "Next steps:"
echo "  scripts/vm-build.sh            # meson debug build"
echo "  scripts/vm-build.sh release    # meson release build"
echo "  scripts/vm-test.sh             # cargo test + meson tests + metainfo validation"
echo "  scripts/vm-run.sh              # start the debug build under Xvfb and take a screenshot"
echo "  scripts/vm-sources.sh          # regenerate cargo-sources.json from Cargo.lock"
echo "  scripts/vm-flatpak.sh          # build the flatpak locally"
echo "  scripts/vm-update.sh           # refresh packages inside the VM"
echo "  scripts/vm-enter.sh            # interactive shell inside the VM"
