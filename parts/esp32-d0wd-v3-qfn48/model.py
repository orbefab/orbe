# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Espressif ESP32-D0WD-V3, QFN-48, 5 x 5.

Part frame: on the board's top at z = 0, centred on the origin, edges along
X and Y. Leads count counter-clockwise from the top: 1 to 14 down the -X
edge from +Y, 15 to 24 along -Y, 25 to 38 up +X and 39 to 48 back along +Y,
as the ESP32 Series Datasheet v5.3's pin layout numbers them. The exposed
pad is lead 49 and is GND. The dot marks lead 1.

From Figure 6-2, the QFN48 (5x5 mm) package. Nominals: A 0.85, D and E
5.00, D2 and E2 3.70, e 0.35, b 0.18, L 0.35. The terminal thickness is
0.05, which is A1 maximum. The long edges hold 14 pads and the short ones
10, all on the one pitch.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.geom import box
from cad.ic import BLACK, DOT, TIN

SIZE = 5.0
HEIGHT = 0.85
PITCH = 0.35
TERMINAL = (0.18, 0.35)  # b, L, nominal
THICK = 0.05
EXPOSED = 3.70
EDGES = (14, 10, 14, 10)  # pads on -X, -Y, +X and +Y


def _terminals():
    """(lead, x, y, size x, size y) for leads 1 to 48."""
    wide, deep = TERMINAL
    mid = (SIZE - deep) / 2.0
    out = []
    for edge, count in enumerate(EDGES):
        for k in range(count):
            along = (k - (count - 1) / 2.0) * PITCH
            x, y = ((-mid, -along), (along, -mid), (mid, along), (-along, mid))[edge]
            sx, sy = (deep, wide) if edge % 2 == 0 else (wide, deep)
            out.append((len(out) + 1, x, y, sx, sy))
    return [*out, (len(out) + 1, 0.0, 0.0, EXPOSED, EXPOSED)]


def esp32_d0wd_v3_qfn48_shape():
    r = SIZE * 0.08
    children = [
        paint(box(0, 0, (THICK + HEIGHT) / 2.0, SIZE, SIZE, HEIGHT - THICK), "body", BLACK),
        paint(box(-SIZE / 2.0 + 2 * r, SIZE / 2.0 - 2 * r, HEIGHT + 0.02, r, r, 0.04), "dot", DOT),
    ]
    for lead, x, y, sx, sy in _terminals():
        children.append(paint(box(x, y, THICK / 2.0, sx, sy, THICK), f"lead-{lead}", TIN))
    return bd.Compound(children=children, label="esp32_d0wd_v3_qfn48")


def esp32_d0wd_v3_qfn48_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (x, y, 0.0), kind="pad") for lead, x, y, _, _ in _terminals()]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        esp32_d0wd_v3_qfn48_shape(),
        "esp32-d0wd-v3-qfn48",
        esp32_d0wd_v3_qfn48_anchors(),
        Path(sys.argv[1]),
    )
