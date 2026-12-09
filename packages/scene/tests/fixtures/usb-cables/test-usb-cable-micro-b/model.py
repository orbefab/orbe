# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A test USB micro-B cable whose plug sits 13.69 mm over the table, as on a DevKitC-1 on its header pins."""

import sys
from pathlib import Path

from cad import glb
from cad.cable import usb_cable_anchors, usb_cable_shape

KIND = "micro-b"
HEIGHT = 13.69

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        usb_cable_shape(KIND, HEIGHT), "test-usb-cable-micro-b", usb_cable_anchors(KIND, HEIGHT), Path(sys.argv[1])
    )
