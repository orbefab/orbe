# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The two infrared eyes of the FC-51: a clear LED that shines and a black receiver beside it.

Part frame: z = 0 is the board's underside, and x = 0 the line through the four pads. Both 5 mm bodies
lie past the board's end, their domes toward -X, the black one at +Y. Leads 1 and 2 are the LED's
anode and cathode, 3 and 4 the receiver's collector and emitter, each anchored at its leg's end in
the board. The places are read off SunFounder's photo (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint, tht
from cad.color import plastic, tin

CLEAR_Y, BLACK_Y = -2.9, 3.6  # verify
FLANGE_X, AXIS_Z = -2.7, 2.9  # verify

_CLEAR = plastic("#DCE6EC", alpha=0.5, roughness=0.2)
_BLACK = plastic("#121214", roughness=0.18)
_TIN = tin()


def ir_obstacle_fc51_eyes_anchors():
    ends = [(y + side * tht.BREADBOARD_PITCH / 2.0) for y in (CLEAR_Y, BLACK_Y) for side in (-1, 1)]
    return [glb.Anchor(lead, f"lead-{lead}", (0.0, y, 0.0), kind="pad") for lead, y in enumerate(ends, 1)]


def ir_obstacle_fc51_eyes_shape():
    children, legs = [], []
    for name, y, color in (("led", CLEAR_Y, _CLEAR), ("receiver", BLACK_Y, _BLACK)):
        body, pair = tht.lying_led(FLANGE_X, y, AXIS_Z, 0.0)
        children.append(paint(body, name, color))
        legs += pair
    children += [paint(leg, f"lead-{lead}", _TIN) for lead, leg in enumerate(legs, 1)]
    return bd.Compound(children=children, label="ir_obstacle_fc51_eyes")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        ir_obstacle_fc51_eyes_shape(), "ir-obstacle-fc51-eyes", ir_obstacle_fc51_eyes_anchors(), Path(sys.argv[1])
    )
