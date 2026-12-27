# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A USB cable's USB-C plug, its boot and a stub of cable falling to the table.

The plug sits 14.37 mm over the table, the height of a small board's USB-C socket on a breadboard:
the breadboard top at 8.5, the board top 4.14 above the header plastic, the socket mouth 1.73 above the board.
cad.cable gives the part frame, the mate frame and the pad anchors, one per contact.
Leads 1 to 7 are A1, A4, A5, A6, A7, A9 and A12 of the plug's A row.
"""

import sys
from pathlib import Path

from cad import glb
from cad.cable import usb_cable_anchors, usb_cable_shape

KIND = "c"
HEIGHT = 14.37

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(usb_cable_shape(KIND, HEIGHT), "usb-cable-c", usb_cable_anchors(KIND, HEIGHT), Path(sys.argv[1]))
