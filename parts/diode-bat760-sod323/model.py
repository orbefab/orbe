# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Diodes Incorporated BAT760, SOD-323.

Part frame: on its pads, body underside on z = 0, length along X, centred
on the origin. Lead 1 (the cathode, the banded end) is at -X and lead 2
(the anode) at +X. The sheet's SOD323 body is 1.70 long, 1.30 wide and 1.05
high. The leads are 0.30 wide and 2.50 over their tips.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, tin
from cad.geom import box, formed_foot

BODY = (1.70, 1.30, 1.05)  # E, D, A2
OVERALL = 2.50  # He
LEAD = (0.35, 0.30, 0.11)  # length, width, thickness  # verify the length
BAND = 0.28  # verify
PRINT_T = 0.01

_BLACK = plastic("#1A1A1A")
_BAND = plastic("#C9CBCD")
_TIN = tin()

_FOOT_X = (OVERALL - LEAD[0]) / 2.0


def diode_bat760_sod323_shape():
    length, width, height = BODY
    children = [
        paint(box(0, 0, height / 2.0, length, width, height), "body", _BLACK),
        paint(
            box(-length / 2.0 + 0.12 + BAND / 2.0, 0, height + PRINT_T / 2.0, BAND, width, PRINT_T),
            "band",
            _BAND,
        ),
    ]
    for lead, sign in ((1, -1.0), (2, 1.0)):
        foot = formed_foot(sign * _FOOT_X, 0, LEAD[2] / 2.0, *LEAD, axis="x", sign=-sign, rise=0.4, tuck=0.25)
        children.append(paint(foot, f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="diode_bat760_sod323")


def diode_bat760_sod323_anchors():
    return [
        glb.Anchor(lead, f"lead-{lead}", (sign * _FOOT_X, 0.0, 0.0), kind="pad") for lead, sign in ((1, -1.0), (2, 1.0))
    ]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        diode_bat760_sod323_shape(),
        "diode-bat760-sod323",
        diode_bat760_sod323_anchors(),
        Path(sys.argv[1]),
    )
