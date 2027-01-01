#!/usr/bin/env bash
# Builds the UEFI firmware of x86_64 guests from edk2, with Hostel's boot
# logo. Runs in the edk2 source folder during the Flatpak build.
# Usage: build.sh <output folder>
#
# The sizes must not change: every machine keeps its variables (nvram.fd) in
# its package, and they only fit firmware with the same layout.
#   OVMF_CODE.secboot.fd  2 MB layout; its variable store with Microsoft's
#                         keys comes from Fedora's edk2-ovmf package
#   OVMF_CODE_4M.fd       4 MB layout, as QEMU's own edk2-x86_64-code.fd
set -euo pipefail
OUT="$(realpath "${1:?Usage: $0 <output folder>}")"
# The build flags are for programs, not for firmware
unset CFLAGS CXXFLAGS CPPFLAGS LDFLAGS
export PYTHON_COMMAND=python3
JOBS="${FLATPAK_BUILDER_N_JOBS:-$(nproc)}"
set --

# Folders of parts that are not built, but that edk2 checks as include paths
mkdir -p CryptoPkg/Library/MbedTlsLib/mbedtls/{library,include/mbedtls} \
    SecurityPkg/DeviceSecurity/SpdmLib/libspdm/include \
    MdePkg/Library/ArmTransferListLib/libtl/include

make -C BaseTools -j"$JOBS"
set +eu
. ./edksetup.sh
set -eu

# firmware <file suffix> <CODE size in bytes> <edk2 options>
firmware() {
    local suffix="$1" size="$2"
    shift 2
    rm -rf Build
    build -q -n "$JOBS" -a X64 -b RELEASE -t GCC -p OvmfPkg/OvmfPkgX64.dsc \
        -D NETWORK_IP6_ENABLE=TRUE \
        -D TPM2_ENABLE=TRUE \
        -D TPM2_CONFIG_ENABLE=TRUE \
        "$@"
    local fv=Build/OvmfX64/RELEASE_GCC/FV
    if [ "$(stat -c %s "$fv/OVMF_CODE.fd")" != "$size" ]; then
        echo "OVMF_CODE$suffix has an unexpected size: existing machines would not start" >&2
        exit 1
    fi
    install -m644 "$fv/OVMF_CODE.fd" "$OUT/OVMF_CODE$suffix.fd"
    install -m644 "$fv/OVMF_VARS.fd" "$OUT/OVMF_VARS$suffix.fd"
}

# Memory protection as in Fedora: strict with Secure Boot; without it relaxed,
# because the shim and GRUB of older distributions do not cope with it.
MDE=gEfiMdeModulePkgTokenSpaceGuid
OVMF=gUefiOvmfPkgTokenSpaceGuid
firmware .secboot 1966080 \
    -D FD_SIZE_2MB -D SECURE_BOOT_ENABLE=TRUE -D SMM_REQUIRE=TRUE -D BUILD_SHELL=FALSE \
    --pcd "$MDE.PcdDxeNxMemoryProtectionPolicy=0xC000000000007FD5" \
    --pcd "$MDE.PcdImageProtectionPolicy=0x03" \
    --pcd "$MDE.PcdSetNxForStack=TRUE" \
    --pcd "$MDE.PcdNullPointerDetectionPropertyMask=0x03" \
    --pcd "$OVMF.PcdUninstallMemAttrProtocol=FALSE"
firmware _4M 3653632 \
    -D FD_SIZE_4MB \
    --pcd "$MDE.PcdDxeNxMemoryProtectionPolicy=0" \
    --pcd "$OVMF.PcdUninstallMemAttrProtocol=TRUE"
