# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Two bare solder pads side by side, which a blob of solder joins.

Part frame: flat on the board's top at z = 0, centred on the origin, lead 1
at -X and lead 2 at +X. Boards differ, so every size is a representative one.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import tin
from cad.geom import box

PAD = (0.8, 1.0, 0.05)  # x, y, thickness  # verify
GAP = 0.25  # verify

_TIN = tin()


def _pad_x(lead):
    return (GAP + PAD[0]) / 2.0 * (-1 if lead == 1 else 1)


def solder_jumper_shape():
    x, y, t = PAD
    pads = [paint(box(_pad_x(n), 0, t / 2.0, x, y, t), f"lead-{n}", _TIN) for n in (1, 2)]
    return bd.Compound(children=pads, label="solder_jumper")


def solder_jumper_anchors():
    return [glb.Anchor(n, f"lead-{n}", (_pad_x(n), 0.0, 0.0), kind="pad") for n in (1, 2)]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(solder_jumper_shape(), "solder-jumper", solder_jumper_anchors(), Path(sys.argv[1]))
