# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A USB cable's type-B plug, its boot and a stub of cable falling to the table.

The plug sits 7.05 mm over the table, the height of an Uno's type-B socket with the board lying on the table.
cad.cable gives the part frame, the mate frame and the pad anchors, one per contact
numbered by USB pin.
"""

import sys
from pathlib import Path

from cad import glb
from cad.cable import usb_cable_anchors, usb_cable_shape

KIND = "b"
HEIGHT = 7.05

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(usb_cable_shape(KIND, HEIGHT), "usb-cable-b", usb_cable_anchors(KIND, HEIGHT), Path(sys.argv[1]))
