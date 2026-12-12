# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A servo for the scene's tests, whose `horn` node sits on the top of the horn.

The part frame is servo-sg90's. The case stands on its underside at z = 0, the shaft is on the
Z axis, and the top of the horn is 31 mm up. The horn is drawn about its own origin and its
compound carries the 31 mm as its location, so the `horn` node of the GLB sits where a part
mounted on the horn sits. The three leads are socket mouths at the connector's -X face.

Build it from the repo root, with the CAD environment and the asset step's Node packages.

    packages/cad/.venv/bin/python packages/scene/tests/fixtures/mechanics/parts/test-servo/model.py <raw>/test-servo
    node packages/asset-step/asset-step.mjs --raw <raw> --parts packages/scene/tests/fixtures/mechanics/parts test-servo
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box, cyl_z

HORN_TOP = 31.0
CASE = (22.2, 11.8, 22.7)  # long, wide, tall
SHAFT_FROM_END = 5.9
HUB = (7.0, 3.5)  # diameter, tall, below the top of the horn
ARM = (4.0, 15.0, 1.5)  # wide, reach along +Y, thick
CONNECTOR = (14.0, 7.9, 2.8)  # long, wide, tall
SOCKET = (1.0, 6.0)  # square opening, deep
PITCH = 2.54

_CASE = plastic("#2D62C8")
_HORN = plastic("#F4F4F2")
_BLACK = plastic("#1A1A1A")

END_X = -SHAFT_FROM_END
MID_X = END_X + CASE[0] / 2.0
BACK_X = END_X - 4.0
MOUTH_X = BACK_X - CONNECTOR[0]
SOCKET_Z = CONNECTOR[2] / 2.0


def _lead_y(lead):
    return (lead - 2) * PITCH


def servo_anchors():
    return [
        glb.Anchor(lead, None, (MOUTH_X, _lead_y(lead), SOCKET_Z), axis=(-1.0, 0.0, 0.0), kind="socket")
        for lead in (1, 2, 3)
    ]


def _horn():
    """The hub and the arm, below the horn's own origin, with the arm along +Y."""
    hub_d, hub_h = HUB
    wide, reach, thick = ARM
    return cyl_z(0, 0, -hub_h, 0, hub_d / 2.0) + box(0, reach / 2.0, -thick / 2.0, wide, reach, thick)


def _connector():
    long, wide, tall = CONNECTOR
    opening, deep = SOCKET
    housing = box(BACK_X - long / 2.0, 0, tall / 2.0, long, wide, tall)
    for lead in (1, 2, 3):
        housing = housing - box(MOUTH_X + deep / 2.0 - 0.1, _lead_y(lead), SOCKET_Z, deep + 0.2, opening, opening)
    return housing


def servo_shape():
    long, wide, tall = CASE
    case = box(MID_X, 0, tall / 2.0, long, wide, tall) + cyl_z(0, 0, tall - 0.01, HORN_TOP - HUB[1], 2.4)
    horn = bd.Compound(children=[paint(_horn(), "arm", _HORN)], label="horn")
    horn.location = bd.Location((0, 0, HORN_TOP))
    children = [paint(case, "case", _CASE), horn, paint(_connector(), "connector", _BLACK)]
    return bd.Compound(children=children, label="test-servo")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(servo_shape(), "test-servo", servo_anchors(), Path(sys.argv[1]))
