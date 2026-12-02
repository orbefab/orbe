# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Maxim DS18B20 1-Wire digital thermometer in TO-92, leads formed for a breadboard.

Part frame: the seating plane on z = 0, the body stood off it and up +Z,
its flat face toward -Y with the marking. The leads leave the body on 1.27
and splay to 2.54 along X, seen from the flat face from -X: GND, DQ, VDD.

From the Maxim DS18B20 datasheet, REV 042208, p. 1 pin configurations
(TO-92, bottom view) and p. 2 pin description: pins 1 GND, 2 DQ, 3 VDD from
the left seen from the flat face with the leads pointing down: leads 1 to 3,
`lead-1` to `lead-3`, from -X. The body is the standard TO-92 outline of the
`tht.to92` helper.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint, tht
from cad.color import plastic, tin
from cad.mark import text

PINS = ("GND", "DQ", "VDD")  # from -X, seen from the flat face
MARK = ("DALLAS", "18B20")
FORMED = tht.BREADBOARD_PITCH

_BODY = plastic("#1B1B1D")
_PRINT = plastic("#E8E8E8")
_TIN = tin()


def to92_ds18b20_anchors():
    """Each lead's tip. A formed lead's box centre is not the tip."""
    tips = tht.to92_tips(PINS, formed=FORMED)
    return [glb.Anchor(n, f"lead-{n}", tips[name]) for n, name in enumerate(PINS, 1)]


def to92_ds18b20_shape():
    body, leads = tht.to92(PINS, formed=FORMED, standoff=FORMED)
    children = [paint(body, "body", _BODY)]
    children += [paint(lead, f"lead-{n}", _TIN) for n, lead in enumerate(leads.values(), 1)]
    y_flat = body.bounding_box().min.Y
    z0 = body.bounding_box().min.Z
    face = bd.Pos(0, y_flat, 0) * bd.Rot(90, 0, 0)
    for k, line in enumerate(MARK):
        children.append(paint(face * text(0, z0 + 3.4 - k * 1.2, 0, line, 0.7), f"mark{k + 1}", _PRINT))
    return bd.Compound(children=children, label="to92_ds18b20")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(to92_ds18b20_shape(), "ds18b20", to92_ds18b20_anchors(), Path(sys.argv[1]))
