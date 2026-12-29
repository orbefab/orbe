# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Songle SRD-05VDC-SL-C. The body is the sheet's outline, drawn at 19 x 15.5 x 15.3 mm.

Part frame: the seating face is z = 0, the body standing on it, length along X.
The sheet draws the leads from below (Songle's newer SRD sheet labels the same
drawing a bottom view), so this frame, read from above, mirrors it. COM (lead 1)
stands alone at -X. The coil leads are 2 mm toward +X, at -6 and +6 mm (leads 2
and 5). NO and NC are 12.2 mm further, at -6 and +6 mm (leads 3 and 4). Lead 4
meets lead 1 with the coil off, so it is NC. The pins are a PCB footprint, so
their anchors point up and the part does not seat in a breadboard.

The print on the top is what photos of the KY-019 module show on its relay:
Songle's name, the contact ratings and the part number, along the length. The
CQC ring and the two dimples are placed by eye (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import plastic, tin
from cad.geom import box

BODY_L = 19.0
BODY_W = 15.5
BODY_H = 15.3  # sheet maximum
PIN = 0.6
PIN_BELOW = 3.0

_BLUE = plastic("#2562AE")
_DIMPLE = plastic("#1B4B87")
_WHITE = plastic("#E6E8EA")
_TIN = tin()
UP = (0.0, 0.0, 1.0)

# COM is 1.4 mm inside the -X end of the 19 mm body. The sheet's rows then follow.
_COM_X = -BODY_L / 2.0 + 1.4
_COIL_X = _COM_X + 2.0
_CONTACT_X = _COIL_X + 12.2
_PINS = (
    (1, _COM_X, 0.0),
    (2, _COIL_X, -6.0),
    (3, _CONTACT_X, -6.0),
    (4, _CONTACT_X, 6.0),
    (5, _COIL_X, 6.0),
)


def relay_srd_05vdc_sl_c_anchors():
    return [glb.Anchor(lead, f"pin-{lead}", (x, y, 0.0), axis=UP) for lead, x, y in _PINS]


def _print():
    z = BODY_H
    faces = []
    for y, word, size, fit in (
        (4.6, "SONGLE", 2.1, 10.0),
        (1.5, "10A 250VAC 10A 125VAC", 1.1, 17.0),
        (-0.5, "10A 30VDC  10A 28VDC", 1.1, 17.0),
        (-3.8, "SRD-05VDC-SL-C", 1.7, 17.0),
    ):
        faces += mark.strokes(1.0 if word == "SONGLE" else 0.0, y, z, word, size, fit=fit)
    # Songle's mark, three slanted bars, and the CQC ring.
    for k in range(3):
        faces += mark.track([(-7.4, 3.6 + k * 0.8), (-5.4, 4.2 + k * 0.8)], z, 0.42)
    faces += board.ring(7.6, 4.6, z + mark.PRINT_T, 1.25, 1.5, 16)
    cqc = mark.print_face(7.6, 4.6, z + mark.PRINT_T, "CQC", 0.9)
    return paint(bd.Compound([*faces, cqc]), "print", _WHITE)


def relay_srd_05vdc_sl_c_shape():
    top = BODY_H + mark.PRINT_T
    dimples = [board.disc(x, y, top, 0.8, 12) for x, y in ((-8.0, -6.3), (-3.6, 2.9))]
    children = [
        paint(box(0, 0, BODY_H / 2.0, BODY_L, BODY_W, BODY_H), "body", _BLUE),
        paint(bd.Compound(dimples), "dimples", _DIMPLE),
        _print(),
    ]
    for lead, x, y in _PINS:
        children.append(paint(box(x, y, -PIN_BELOW / 2.0, PIN, PIN, PIN_BELOW), f"pin-{lead}", _TIN))
    return bd.Compound(children=children, label="relay_srd_05vdc_sl_c")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        relay_srd_05vdc_sl_c_shape(),
        "relay-srd-05vdc-sl-c",
        relay_srd_05vdc_sl_c_anchors(),
        Path(sys.argv[1]),
    )
