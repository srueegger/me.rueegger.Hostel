#!/usr/bin/env bash
# Checks that every translation is complete and up to date with the sources.
# Usage: scripts/check-translations.sh <meson build dir>
set -euo pipefail

BUILD_DIR="${1:?Usage: $0 <meson build dir>}"
cd "$(dirname "$0")/.."

# Regenerates linux/po/hostel.pot (ignored by git) from the sources.
meson compile -C "$BUILD_DIR" hostel-pot >/dev/null

python3 scripts/check-gettext.py

status=0
for lang in $(cat linux/po/LINGUAS); do
    merged="$(mktemp)"
    msgmerge --quiet --no-fuzzy-matching "linux/po/$lang.po" linux/po/hostel.pot -o "$merged"
    # In English: the check below reads the words.
    stats="$(LC_ALL=C msgfmt --check --statistics -o /dev/null "$merged" 2>&1)"
    echo "$lang: $stats"
    if echo "$stats" | grep -Eq 'untranslated|fuzzy'; then
        echo "  $lang.po is missing translations (run: meson compile -C $BUILD_DIR hostel-update-po)" >&2
        status=1
    fi
    rm -f "$merged"
done
exit $status
