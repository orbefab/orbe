# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""SG Micro SGM6029C, WLCSP-0.74x1.09-6B.

Part frame: on its balls at z = 0, centred on the origin. Balls A1, B1 and C1
are at -X from +Y to -Y and are leads 1 to 3. A2, B2 and C2 are at +X and are
leads 4 to 6. A dot marks A1.

Sizes are outline TX00255.002 of the SGM6029 sheet, nominal: D 0.745, E 1.095,
A 0.400, A1 0.151, balls 0.217 on a 0.35 pitch.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, tin
from cad.geom import box, cyl_z

D, E, A = 0.745, 1.095, 0.400
A1 = 0.151
BALL = 0.217
PITCH = 0.35

_BLACK = plastic("#26272B")
_WHITE = plastic("#D8D8D4")
_TIN = tin()


def _ball_xy(lead):
    n = lead - 1
    return PITCH / 2.0 * (1 if n >= 3 else -1), PITCH * (1 - n % 3)


def sgm6029c_wlcsp6_shape():
    children = [
        paint(box(0, 0, (A1 + A) / 2.0, D, E, A - A1), "body", _BLACK),
        paint(cyl_z(-0.22, 0.40, A - 0.005, A + 0.01, 0.06), "mark", _WHITE),
    ]
    for lead in range(1, 7):
        children.append(paint(cyl_z(*_ball_xy(lead), 0.0, A1, BALL / 2.0), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="sgm6029c_wlcsp6")


def sgm6029c_wlcsp6_anchors():
    return [glb.Anchor(n, f"lead-{n}", (*_ball_xy(n), 0.0), kind="pad") for n in range(1, 7)]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(sgm6029c_wlcsp6_shape(), "sgm6029c-wlcsp6", sgm6029c_wlcsp6_anchors(), Path(sys.argv[1]))
