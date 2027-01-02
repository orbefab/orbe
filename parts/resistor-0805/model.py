# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""0805 chip resistor, 2.0 × 1.25 × 0.50: Yageo RC0805 outline.

Part frame: on its pads, body underside on z = 0, length along X, centred
on the origin. Lead 1 (pin a) is the end cap at -X,
lead 2 (pin b) the one at +X.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb
from cad.chip import chip, chip_anchors
from cad.color import plastic

SIZE = (2.0, 1.25, 0.50)  # length, width, height (Yageo RC0805)

_BLACK = plastic("#1A1A1A")


def resistor_0805_shape():
    return bd.Compound(children=chip(*SIZE, _BLACK), label="resistor_0805")


def resistor_0805_anchors():
    return chip_anchors(SIZE[0])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(resistor_0805_shape(), "resistor-0805", resistor_0805_anchors(), Path(sys.argv[1]))
