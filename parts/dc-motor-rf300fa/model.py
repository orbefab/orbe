# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Mabuchi RF-300FA-12350 brushed DC motor, lying on its can, with its two leadwires.

Part frame: the can rests on the table at z = 0 with its axis along X at
y = 0. The output shaft points +X and the can's front face is at x = 0. The
two leadwires leave the rear end cap at the top, bend back over it and run
along the table toward -X, where each ends in a tinned tip pointing -X: lead 1
(+, red) at -Y and lead 2 (-, black) at +Y. Each anchor is a tip's end, where a
clip or a jumper takes the wire.

Mabuchi's RF-300FA drawing gives the can as 24.4 across and 12.3 long, the
front boss 6.45 across and at most 1.0 proud, the rear boss 6.1 across and
reaching 12.8 from the front face, the shaft 2.0 across and 7.0 out of the
front face, and the leadwires 70.0 long with 2.5 stripped, 1.9 apart where
they leave the can. The end cap's depth, the wire's diameter and where the
wires leave the cap are a kit motor's shape (`# verify`). The drawn leads are
short so the motor sits next to a breadboard.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import nickel, plastic, steel, tin
from cad.geom import fillet_polyline

CAN_D = 24.4
CAN_L = 12.3
FRONT_BOSS = (6.45, 0.6)  # across, proud of the face (1.0 at most)  # verify the depth
REAR_BOSS = (6.1, 0.5)  # across, to 12.8 from the front face
SHAFT_D = 2.0
SHAFT_OUT = 7.0
CAP_L = 3.0  # the plastic end cap's depth  # verify
WIRE_D = 1.0  # verify
STRIP = 2.5
EXIT_GAP = 1.9
EXIT_X = -CAN_L + 1.6  # where the wires leave the cap  # verify
TIP_GAP = 2.54
RUN_X = -36.0  # where the insulation ends

AXIS_Z = CAN_D / 2.0

_CAN = nickel("#C3C7CD")
_CAP = plastic("#26272B", roughness=0.45)
_SHAFT = steel("#B9BDC3")
_WIRES = (plastic("#C8231E"), plastic("#1A1A1A"))
_TIN = tin()


def _x_cyl(x0, x1, radius):
    return bd.Pos((x0 + x1) / 2.0, 0, AXIS_Z) * bd.Rot(0, 90, 0) * bd.Cylinder(radius, x1 - x0)


def _tip_y(lead):
    return -TIP_GAP / 2.0 if lead == 1 else TIP_GAP / 2.0


def _tip_x():
    return RUN_X - STRIP


def dc_motor_rf300fa_anchors():
    return [
        glb.Anchor(lead, f"lead-{lead}", (_tip_x(), _tip_y(lead), WIRE_D / 2.0), axis=(-1.0, 0.0, 0.0))
        for lead in (1, 2)
    ]


def _can():
    can = _x_cyl(-CAN_L + CAP_L, 0.0, CAN_D / 2.0)
    boss_d, boss_l = FRONT_BOSS
    return can + _x_cyl(-0.01, boss_l, boss_d / 2.0)


def _cap():
    rear_d, rear_l = REAR_BOSS
    cap = _x_cyl(-CAN_L, -CAN_L + CAP_L + 0.01, CAN_D / 2.0 - 0.2)
    return cap + _x_cyl(-CAN_L - rear_l, -CAN_L + 0.01, rear_d / 2.0)


def _shaft():
    return _x_cyl(FRONT_BOSS[1] - 0.01, SHAFT_OUT, SHAFT_D / 2.0)


def _wire(lead):
    y_exit = -EXIT_GAP / 2.0 if lead == 1 else EXIT_GAP / 2.0
    y_tip = _tip_y(lead)
    top = CAN_D - 0.4
    low = WIRE_D / 2.0
    points = [
        (EXIT_X, y_exit, top),
        (EXIT_X, y_exit, CAN_D + 2.0),
        (-CAN_L - 4.0, y_exit, CAN_D + 2.0),
        (-CAN_L - 9.0, y_tip, low),
        (RUN_X, y_tip, low),
    ]
    path = fillet_polyline(points, radius=1.5)
    plane = bd.Plane(origin=path @ 0, z_dir=path % 0)
    return bd.sweep(plane * bd.Circle(WIRE_D / 2.0), path)


def _tip(lead):
    y = _tip_y(lead)
    at = bd.Pos(RUN_X - STRIP / 2.0 + 0.01, y, WIRE_D / 2.0) * bd.Rot(0, 90, 0)
    return at * bd.Cylinder(WIRE_D * 0.4, STRIP + 0.02)


def dc_motor_rf300fa_shape():
    children = [
        paint(_can(), "can", _CAN),
        paint(_cap(), "cap", _CAP),
        paint(_shaft(), "shaft", _SHAFT),
    ]
    for lead in (1, 2):
        children.append(paint(_wire(lead), f"wire-{lead}", _WIRES[lead - 1]))
        children.append(paint(_tip(lead), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="dc_motor_rf300fa")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(dc_motor_rf300fa_shape(), "dc-motor-rf300fa", dc_motor_rf300fa_anchors(), Path(sys.argv[1]))
