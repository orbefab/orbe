# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Unlisted unrated resistance stand-in, drawn as a small chip body.

Part frame: body underside on z = 0, length along X, centred on the origin.
Lead 1 (pin a) is at -X, lead 2 (pin b) at +X.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb
from cad.chip import chip, chip_anchors
from cad.color import plastic

SIZE = (1.6, 0.8, 0.45)  # length, width, height

_BLACK = plastic("#1A1A1A")


def resistor_internal_shape():
    return bd.Compound(children=chip(*SIZE, _BLACK), label="resistor_internal")


def resistor_internal_anchors():
    return chip_anchors(SIZE[0])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(resistor_internal_shape(), "resistor-internal", resistor_internal_anchors(), Path(sys.argv[1]))
