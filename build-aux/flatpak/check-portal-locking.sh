#!/usr/bin/env bash
# Checks that QEMU opens images on a file system that cannot tell whether a
# file is locked, like the document portal of some distributions: the query
# fails there with "Input/output error". Runs while the Flatpak is built.
# Usage: check-portal-locking.sh <qemu-img>
set -euo pipefail
QEMU_IMG="${1:?Usage: $0 <qemu-img>}"
DIR="$(mktemp -d)"
trap 'rm -rf "$DIR"' EXIT

cat > "$DIR/portal.c" <<'C'
#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <stdarg.h>
#include <sys/stat.h>
#include <unistd.h>

static int portal(const char *name, int fd, int cmd, void *arg)
{
    int (*real)(int, int, ...) = dlsym(RTLD_NEXT, name);
    struct stat file;
    /* QEMU first probes /dev/null, which the portal has no part in. */
    if ((cmd == F_GETLK || cmd == F_OFD_GETLK) &&
        fstat(fd, &file) == 0 && S_ISREG(file.st_mode)) {
        static const char used[] = "portal: lock query refused\n";
        if (write(2, used, sizeof used - 1) < 0) { }
        errno = EIO;
        return -1;
    }
    return real(fd, cmd, arg);
}
#define WRAP(name) int name(int fd, int cmd, ...) { \
    va_list ap; va_start(ap, cmd); void *arg = va_arg(ap, void *); va_end(ap); \
    return portal(#name, fd, cmd, arg); }
WRAP(fcntl)
WRAP(fcntl64)
C
cc -shared -fPIC -o "$DIR/portal.so" "$DIR/portal.c"

head -c 1048576 /dev/zero > "$DIR/image"
if ! LD_PRELOAD="$DIR/portal.so" "$QEMU_IMG" bench -c 1 -f raw "$DIR/image" > "$DIR/log" 2>&1; then
    cat "$DIR/log" >&2
    echo "QEMU does not open images from the document portal" >&2
    exit 1
fi
if ! grep -q 'lock query refused' "$DIR/log"; then
    echo "The check did not reach QEMU's lock query" >&2
    exit 1
fi
echo "QEMU opens images from the document portal"
