# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""38 kHz infrared receiver package (TL1838 / VS1838B, HK Shan Hai TL1838 datasheet p. 1).

Part frame: z = 0 is the underside seating plane, body rising to z = 7.3 mm, IR lens dome and
X-cutout EMI cage facing +Y. Looking at the front (+Y side), leads left to right are:
lead 1 = OUT (-2.54 mm), lead 2 = GND (0.0 mm), lead 3 = VCC (+2.54 mm), extending to z = -1.8 mm.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, steel, tin
from cad.geom import box, fuse


def _cyl_y(cx: float, y0: float, y1: float, cz: float, radius: float):
    length = y1 - y0
    return bd.Pos(cx, y0 + length / 2.0, cz) * bd.Rot(90.0, 0.0, 0.0) * bd.Cylinder(radius, length)


BODY_W = 6.4
BODY_D = 3.3
BODY_H = 7.3
DOME_R = 2.15
DOME_PROTRUSION = 2.1  # total depth 3.3 + 2.1 = 5.4 mm (TL1838 p. 1)
PITCH = 2.54
LEAD_W = 0.55
LEAD_T = 0.33
LEAD_DOWN = 1.8  # trimmed for PCB mounting on KY-022

_EPOXY = plastic("#121316", roughness=0.22)
_CAGE = steel("#C8CDD4")
_TIN = tin()


def _epoxy():
    body = box(0.0, 0.0, BODY_H / 2.0 + 0.15, BODY_W - 0.3, BODY_D, BODY_H - 0.3)
    dome = bd.Pos(0.0, BODY_D / 2.0, BODY_H / 2.0 + 0.15) * bd.Sphere(DOME_R)
    # Trim dome behind the body's front face so it sits cleanly on +Y.
    clip = box(0.0, BODY_D / 2.0 + DOME_PROTRUSION / 2.0, BODY_H / 2.0 + 0.15, BODY_W, DOME_PROTRUSION + 0.4, BODY_H)
    return fuse([body, dome & clip]).clean()


def _cage():
    t = 0.22
    z0 = 0.15
    zc = z0 + BODY_H / 2.0
    front_y = BODY_D / 2.0 + 0.06
    parts = [
        # Back plate, top plate, left/right side wraps
        box(0.0, -BODY_D / 2.0 - t / 2.0, zc, BODY_W, t, BODY_H),
        box(0.0, 0.0, z0 + BODY_H + t / 2.0, BODY_W, BODY_D + 2 * t, t),
        box(-BODY_W / 2.0 + t / 2.0, 0.0, zc, t, BODY_D + 2 * t, BODY_H),
        box(BODY_W / 2.0 - t / 2.0, 0.0, zc, t, BODY_D + 2 * t, BODY_H),
        # Front bezel ring (four border bars around the circular lens window)
        box(0.0, front_y, z0 + 0.45, BODY_W, t, 0.9),
        box(0.0, front_y, z0 + BODY_H - 0.45, BODY_W, t, 0.9),
        box(-BODY_W / 2.0 + 0.45, front_y, zc, 0.9, t, BODY_H),
        box(BODY_W / 2.0 - 0.45, front_y, zc, 0.9, t, BODY_H),
    ]
    # Iconic X-shaped EMI shield bars crossing the front of the dome
    diag_y = BODY_D / 2.0 + DOME_PROTRUSION + 0.05
    for angle in (45.0, -45.0):
        bar = bd.Pos(0.0, diag_y, zc) * bd.Rot(0.0, angle, 0.0) * bd.Box(5.6, 0.2, 0.55)
        parts.append(bar)
    # Tiny lip connecting the X-cross to the bezel sides
    for sx in (-1.0, 1.0):
        for sz in (-1.0, 1.0):
            parts.append(_cyl_y(sx * 2.0, BODY_D / 2.0, diag_y, zc + sz * 2.0, 0.28))
    return fuse(parts).clean()


def _leads():
    children = []
    for lead, x in ((1, -PITCH), (2, 0.0), (3, PITCH)):
        leg = box(x, 0.0, (0.3 - LEAD_DOWN) / 2.0, LEAD_W, LEAD_T, LEAD_DOWN + 0.3)
        children.append(paint(leg, f"lead-{lead}", _TIN))
    return children


def ir_receiver_1838_anchors():
    return [
        glb.Anchor(1, "lead-1", (-PITCH, 0.0, -LEAD_DOWN)),
        glb.Anchor(2, "lead-2", (0.0, 0.0, -LEAD_DOWN)),
        glb.Anchor(3, "lead-3", (PITCH, 0.0, -LEAD_DOWN)),
    ]


def ir_receiver_1838_shape():
    children = [
        paint(_epoxy(), "epoxy", _EPOXY),
        paint(_cage(), "cage", _CAGE),
        *_leads(),
    ]
    return bd.Compound(children=children, label="ir_receiver_1838")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        ir_receiver_1838_shape(),
        "ir-receiver-1838",
        ir_receiver_1838_anchors(),
        Path(sys.argv[1]),
    )
