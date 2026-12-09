# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A USB cable's micro-B plug, its boot and a stub of cable falling to the table.

The plug sits 14.19 mm over the table, the height of a DevKitC-1's micro-B socket on a breadboard:
the breadboard top at 8.5, the board top 4.14 above the header plastic, the socket mouth 1.55 above the board.
cad.cable gives the part frame, the mate frame and the pad anchors, one per contact
numbered by USB pin.
"""

import sys
from pathlib import Path

from cad import glb
from cad.cable import usb_cable_anchors, usb_cable_shape

KIND = "micro-b"
HEIGHT = 14.19

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(usb_cable_shape(KIND, HEIGHT), "usb-cable-micro-b", usb_cable_anchors(KIND, HEIGHT), Path(sys.argv[1]))
