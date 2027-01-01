#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Checks that every screenshot in the metainfo and the README exists in
docs/screenshots, and that the metainfo gives its real size."""
import re
import struct
import sys
from pathlib import Path

METAINFO = Path("linux/data/me.rueegger.Hostel.metainfo.xml.in")
IMAGE = r'<image type="source" width="(\d+)" height="(\d+)"[^>]*>https://[^<]*/main/(docs/[^<]+)</image>'


def png_size(path):
    data = path.read_bytes()[:24]
    return struct.unpack(">II", data[16:24]) if data[:4] == b"\x89PNG" else None


metainfo = METAINFO.read_text()
images = re.findall(IMAGE, metainfo)
errors = []
if not images or len(images) != metainfo.count("<image "):
    errors.append(f"{METAINFO}: a screenshot without size or outside docs/")
for width, height, name in images:
    if not Path(name).is_file():
        errors.append(f"{name}: missing")
    elif png_size(Path(name)) != (int(width), int(height)):
        errors.append(f"{name}: is not {width}x{height}")
for name in re.findall(r"\]\((docs/screenshots/[^)]+)\)", Path("README.md").read_text()):
    if not Path(name).is_file():
        errors.append(f"{name}: missing, used in README.md")
if errors:
    sys.exit("\n".join(errors))
print(f"{len(images)} screenshots found")
