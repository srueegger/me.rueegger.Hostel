#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
"""Checks the project website docs/index.html: every text has a German
translation, every file it uses exists in both languages, and its install
commands match the README."""
import json
import re
import sys
from pathlib import Path

DOCS = Path("docs")
page = (DOCS / "index.html").read_text()
body, script = page.split("<script>")
errors = []

block = re.search(r"const german = (\{.*?\n        \});", script, re.S)
german = json.loads(block.group(1)) if block else {}
used = set(re.findall(r'data-i18n(?:-label|-alt)?="([^"]+)"', body)) | {"title", "copied"}
errors += [f"no German text for {key}" for key in sorted(used - german.keys())]
errors += [f"German text {key} is not used" for key in sorted(german.keys() - used)]
errors += [f"{key}: Swiss spelling has no ß" for key, text in german.items() if "ß" in text]

files = re.findall(r'(?:src|href)="(?!https?:|#)([^"]+)"', body)
if not files:
    errors.append("no files found in the page")
for name in files:
    for path in {name, name.replace("/en/", "/de/")}:
        if not (DOCS / path).is_file():
            errors.append(f"docs/{path}: missing")
for anchor in re.findall(r'href="#([^"]+)"', body):
    if f'id="{anchor}"' not in body:
        errors.append(f"#{anchor}: no such section")

readme = Path("README.md").read_text()
for command in re.findall(r"<code>(flatpak (?:remote-add|install) [^<]+)</code>", body):
    if command not in readme:
        errors.append(f"not in README.md: {command}")

if errors:
    sys.exit("docs/index.html:\n  " + "\n  ".join(errors))
print(f"Website: {len(german)} German texts, {len(files)} files")
