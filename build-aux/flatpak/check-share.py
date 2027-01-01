#!/usr/bin/env python3
# SPDX-License-Identifier: MPL-2.0
# Copyright (C) 2026 Samuel Rüegger
"""Runs in the Flatpak build: virtiofsd has to start although hostel-share
has locked it to the shared folder, and has to answer QEMU's first question.

Usage: check-share.py <hostel-share>
"""

import os
import socket
import struct
import subprocess
import sys
import tempfile

GET_FEATURES = struct.pack("<III", 1, 1, 0)

for options in ([], ["--readonly"]):
    with tempfile.TemporaryDirectory() as folder:
        # Below the mount point: nothing above the folder may be needed.
        shared = os.path.join(folder, "shared")
        os.mkdir(shared)
        with socket.socket(socket.AF_UNIX) as server, socket.socket(socket.AF_UNIX) as client:
            server.bind(os.path.join(folder, "socket"))
            server.listen(1)
            helper = subprocess.Popen(
                [sys.argv[1], f"--fd={server.fileno()}", "--shared-dir", shared, *options],
                pass_fds=[server.fileno()],
                stderr=subprocess.PIPE,
                text=True,
            )
            client.settimeout(10)
            client.connect(server.getsockname())
            client.sendall(GET_FEATURES)
            server.close()
            try:
                answer = client.recv(20)
            except OSError:
                answer = b""
            client.close()
            helper.kill()
            log = helper.communicate()[1]
        if len(answer) != 20:
            sys.exit(f"virtiofsd does not work behind hostel-share {options}:\n{log}")
print("Shared folders: virtiofsd answers behind hostel-share.")
