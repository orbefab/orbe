# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A test USB B cable whose plug sits 7.05 mm over the table, as on an Uno lying on it."""

import sys
from pathlib import Path

from cad import glb
from cad.cable import usb_cable_anchors, usb_cable_shape

KIND = "b"
HEIGHT = 7.05

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(usb_cable_shape(KIND, HEIGHT), "test-usb-cable-b", usb_cable_anchors(KIND, HEIGHT), Path(sys.argv[1]))
