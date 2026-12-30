# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Two-pin 2.54 mm jumper header with a black plastic shunt cap sitting on top.

Part frame: z = 0 is the underside of the header's plastic base, centred on the
origin with lead 1 at -X and lead 2 at +X, 2.54 mm apart.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, header, paint
from cad.color import plastic, tin
from cad.geom import box

PITCH = header.PITCH
BASE_H = header.PLASTIC
CAP_H = 6.0  # standard 2.54 mm shunt cap height  # verify
CAP_L = 5.0  # along X  # verify
CAP_W = 2.5  # along Y  # verify
PIN_H = BASE_H + 5.8  # verify

_BASE = plastic("#1A1A1A")
_CAP = plastic("#2A2D33", roughness=0.4)
_TIN = tin()


def _x(lead):
    return (lead - 1.5) * PITCH


def pin_jumper_anchors():
    return [glb.Anchor(lead, "pins", (_x(lead), 0.0, 0.0), axis=(0.0, 0.0, -1.0)) for lead in (1, 2)]


def pin_jumper_shape():
    base = box(0.0, 0.0, BASE_H / 2.0, 2 * PITCH, PITCH, BASE_H)
    cap = box(0.0, 0.0, BASE_H + CAP_H / 2.0, CAP_L, CAP_W, CAP_H)
    pins = [box(_x(lead), 0.0, PIN_H / 2.0, header.PIN, header.PIN, PIN_H) for lead in (1, 2)]
    children = [
        paint(base, "base", _BASE),
        paint(cap, "cap", _CAP),
        paint(bd.Compound(pins), "pins", _TIN),
    ]
    return bd.Compound(children=children, label="pin_jumper")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        pin_jumper_shape(),
        "pin-jumper",
        pin_jumper_anchors(),
        Path(sys.argv[1]),
    )
