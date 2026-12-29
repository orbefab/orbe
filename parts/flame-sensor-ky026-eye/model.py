# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The black 5 mm infrared receiver of the KY-026, its legs bent so it looks out past the board.

Part frame: z = 0 is the board's underside, and the origin is midway between its two pads. The dome
points to -X, past the board's end. Lead 1 (SIG) is the pad at -Y and lead 2 (GND) the one at +Y,
2.54 apart, each anchored at its leg's end, a pad since it is soldered in there. Joy-IT's photo of the KY-026 gives the
place (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint, tht
from cad.color import plastic, tin

FLANGE_X = -2.4  # verify
AXIS_Z = 2.9  # verify

_BODY = plastic("#121214", roughness=0.18)
_TIN = tin()


def _y(lead):
    return -1.27 if lead == 1 else 1.27


def flame_sensor_ky026_eye_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (0.0, _y(lead), 0.0), kind="pad") for lead in (1, 2)]


def flame_sensor_ky026_eye_shape():
    body, legs = tht.lying_led(FLANGE_X, 0, AXIS_Z, 0.0)
    children = [paint(body, "body", _BODY)]
    children += [paint(leg, f"lead-{lead}", _TIN) for lead, leg in enumerate(legs, 1)]
    return bd.Compound(children=children, label="flame_sensor_ky026_eye")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        flame_sensor_ky026_eye_shape(), "flame-sensor-ky026-eye", flame_sensor_ky026_eye_anchors(), Path(sys.argv[1])
    )
