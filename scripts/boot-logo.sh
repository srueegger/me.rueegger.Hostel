#!/usr/bin/env bash
# Renders the UEFI boot logo (build-aux/flatpak/firmware/boot-logo.svg) as the
# uncompressed 8-bit BMP that edk2 needs. Needs Inkscape, ImageMagick and the
# Adwaita Sans font (fonts-adwaita).
set -euo pipefail
source "$(dirname "$0")/common.sh"
cd build-aux/flatpak/firmware
PNG="$(mktemp --suffix=.png)"
trap 'rm -f "$PNG"' EXIT

inkscape boot-logo.svg -o "$PNG" 2> /dev/null
magick "$PNG" -alpha off -colors 256 -type Palette -compress none BMP3:boot-logo.bmp
file boot-logo.bmp
