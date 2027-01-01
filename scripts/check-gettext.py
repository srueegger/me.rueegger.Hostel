#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Checks that every gettext("…") of the Rust sources is in the template.

xgettext does not look into Rust macros such as glib::clone!(…): a text there
would stay English without anybody noticing. Move it out of the macro."""
import re
import sys
from pathlib import Path

CALL = re.compile(r'(?<![a-z_])gettext\(\s*"((?:[^"\\]|\\.)*)"', re.S)
template = Path("linux/po/hostel.pot").read_text()
known = {
    "".join(re.findall(r'^(?:msgid )?"(.*)"$', block, re.M))
    for block in re.findall(r'^msgid (?:".*"\n)+', template, re.M)
}
missing = [
    f"{path}:{source.count(chr(10), 0, call.start()) + 1}: {call[1]}"
    for path in sorted(Path("linux/src").rglob("*.rs"))
    for source in [path.read_text()]
    for call in CALL.finditer(source)
    if call[1] not in known
]
if missing:
    sys.exit("Not in the translation template (inside a macro?):\n" + "\n".join(missing))
