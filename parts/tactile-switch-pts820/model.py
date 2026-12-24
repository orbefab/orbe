# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""C&K PTS820 J20 SMT tact switch, 3.9 x 2.9 x 2.0.

Part frame: on its pads, the can on z = 0, centred on the origin, the
button up +Z. One terminal stands at each end of the long side: lead 1 at
-X and lead 2 at +X. Pressing the button joins them. The button is its own
node, `button`.

From page B-28: the can is 3.9 by 2.9 and 1.5 high, 4.4 over the terminals,
which are 1.0 wide. The button is 2 mm across and its top is at 2.0.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, steel, tin
from cad.geom import box, cyl_z, fuse

CAN = (3.9, 2.9, 1.5)  # x, y, height
OVER_TERMINALS = 4.4
TERMINAL = (0.85, 1.0, 0.15)  # x, y, thickness  # verify the x and the thickness
TERMINAL_TOP = 0.5
BUTTON_D = 2.0
BUTTON_TOP = 2.0
TRAVEL = 0.2
POCKET = 0.3  # verify, the clearance under the button

_CAN = steel("#C9CBCF")
_BUTTON = plastic("#232428")
_TIN = tin()

_FOOT_X = (OVER_TERMINALS - TERMINAL[0]) / 2.0


def tactile_switch_pts820_shape():
    cx, cy, ch = CAN
    fx, fy, ft = TERMINAL
    floor = ch - POCKET
    can = box(0, 0, (ft + ch) / 2.0, cx, cy, ch - ft)
    can = bd.chamfer(can.edges().filter_by(bd.Axis.Z), 0.25)
    can = can - cyl_z(0, 0, floor, ch + 1.0, BUTTON_D / 2.0 + 0.08)
    button = cyl_z(0, 0, floor + TRAVEL, BUTTON_TOP, BUTTON_D / 2.0)
    button = bd.chamfer(button.edges().group_by(bd.Axis.Z)[-1], 0.15)
    children = [paint(can, "body", _CAN), paint(button, "button", _BUTTON)]
    for lead, sign in ((1, -1.0), (2, 1.0)):
        end = sign * (OVER_TERMINALS - ft) / 2.0
        terminal = fuse(
            [
                box(sign * _FOOT_X, 0, ft / 2.0, fx, fy, ft),
                box(end, 0, TERMINAL_TOP / 2.0, ft, fy, TERMINAL_TOP),
            ]
        )
        children.append(paint(terminal, f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="tactile_switch_pts820")


def tactile_switch_pts820_anchors():
    return [
        glb.Anchor(lead, f"lead-{lead}", (sign * _FOOT_X, 0.0, 0.0), kind="pad") for lead, sign in ((1, -1.0), (2, 1.0))
    ]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        tactile_switch_pts820_shape(),
        "tactile-switch-pts820",
        tactile_switch_pts820_anchors(),
        Path(sys.argv[1]),
    )
