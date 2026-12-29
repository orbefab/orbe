# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The small electret microphone of the KY-038, lying face up in the notch at the board's end.

Part frame: z = 0 is the board's underside, and the origin is midway between its two pads. The can sits
toward -X. Lead 1 (SIG) is the pad at -Y and lead 2 (GND) the one at +Y, 2.54 apart, each anchored
at its leg's end in the board. Joy-IT's photo of the KY-038 gives the can's size and place
(`# verify`). Leads 3 to 7 are points inside the simulated microphone. Their anchors lie hidden in
the can.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import metal, plastic, tin
from cad.geom import box, cyl_z

CAN = (6.0, 2.7)  # across, tall  # verify
CAN_X, CAN_Z = -4.2, 1.0  # its middle, its underside  # verify
LEG, LEG_Z = 0.45, 1.9
INSIDE = ((3, "feed", -1.6), (4, "wave", -0.8), (5, "charge", 0.0), (6, "empty", 0.8), (7, "third", 1.6))

_CAN = metal("#C9CCD1")
_FELT = plastic("#1B1B1D", roughness=0.9)
_TIN = tin()


def _y(lead):
    return -1.27 if lead == 1 else 1.27


def _inside(y):
    return (CAN_X, y, CAN_Z + 1.0)


def sound_sensor_ky038_mic_anchors():
    legs = [glb.Anchor(lead, f"lead-{lead}", (0.0, _y(lead), 0.0), kind="pad") for lead in (1, 2)]
    return legs + [glb.Anchor(n, name, _inside(y), axis=(0.0, 0.0, 1.0), kind="pad") for n, name, y in INSIDE]


def sound_sensor_ky038_mic_shape():
    across, tall = CAN
    top = CAN_Z + tall
    can = cyl_z(CAN_X, 0, CAN_Z, top, across / 2.0) - cyl_z(CAN_X, 0, top - 0.15, top + 0.1, across / 2.0 - 0.45)
    children = [
        paint(can, "can", _CAN),
        paint(cyl_z(CAN_X, 0, top - 0.16, top - 0.02, across / 2.0 - 0.46), "felt", _FELT),
    ]
    for lead in (1, 2):
        y = _y(lead)
        run = box(CAN_X / 2.0 + 0.7, y, LEG_Z, -CAN_X - 1.4 + LEG, LEG, LEG)
        leg = box(0, y, LEG_Z / 2.0, LEG, LEG, LEG_Z)
        children.append(paint((run + leg).clean(), f"lead-{lead}", _TIN))
    for _, name, y in INSIDE:
        x, y, z = _inside(y)
        children.append(paint(box(x, y, z - 0.1, 0.2, 0.2, 0.2), name, _TIN))
    return bd.Compound(children=children, label="sound_sensor_ky038_mic")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        sound_sensor_ky038_mic_shape(), "sound-sensor-ky038-mic", sound_sensor_ky038_mic_anchors(), Path(sys.argv[1])
    )
