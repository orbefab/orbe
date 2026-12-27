# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The auto-program circuit's hold on GPIO0 or EN: a small block hidden in a transistor's SOT-23 body.

Lead 1 (anode) and lead 2 (cathode) are the chip helper's two pads, at -X and +X.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb
from cad.chip import chip, chip_anchors
from cad.color import plastic

SIZE = (1.6, 0.8, 0.6)

_BODY = plastic("#1E1F22")


def auto_program_hold_shape():
    return bd.Compound(children=chip(*SIZE, _BODY), label="auto_program_hold")


def auto_program_hold_anchors():
    return chip_anchors(SIZE[0])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(auto_program_hold_shape(), "auto-program-hold", auto_program_hold_anchors(), Path(sys.argv[1]))
