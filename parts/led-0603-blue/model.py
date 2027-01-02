# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Blue 0603 chip LED, 1.6 × 0.8 × 0.75 mm (Kingbright APT1608QBC/D).

Part frame: on its pads, body underside on z = 0, length along X, centred
on the origin. Lead 1 (the anode) is the end cap at -X, lead 2 (the
cathode) the one at +X. The die node `body` is tinted blue under a clear
dome so the viewer lights it blue.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb
from cad.chip import chip_anchors, led
from cad.color import plastic

# Package dimensions from Kingbright APT1608QBC/D, Spec No DSAD9944, Rev V.20B, p1.
SIZE = (1.6, 0.8, 0.75)

_LENS = plastic("#2a62e6")


def led_0603_blue_shape():
    return bd.Compound(children=led(*SIZE, _LENS), label="led_0603_blue")


def led_0603_blue_anchors():
    return chip_anchors(SIZE[0])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(led_0603_blue_shape(), "led-0603-blue", led_0603_blue_anchors(), Path(sys.argv[1]))
