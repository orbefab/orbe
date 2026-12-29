# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""32 x 32 x 8 mm 8 x 8 red LED dot matrix package (BL-M12A881 / 1088AS).

Part frame: underside is z = 0, centred on the origin, top face at z = 8.0 mm.
From Betlux BL-M12A881 Rev V.2 p. 4: 32.00 x 32.00 x 8.00 mm body, 8 x 8 array
of 3.0 mm diameter round LED dots on a 4.00 mm pitch.

`glass` is the 64 dots, flat on the black face, centred at x = -14 + 4 * col,
y = 14 - 4 * row (row 0 = DIG0 at +Y, col 0 = DP at -X). The viewer maps the
8 x 8 image across the node's bounds, so each dot takes its own pixel. Over each
lies a thin milky disc, the lens: pale while off, and the dot's light comes
through it.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, paint
from cad.color import copper, plastic
from cad.geom import box

SIZE = 32.0
HEIGHT = 8.0
PITCH = 4.0
DOT_D = 3.0
FACE_T = 0.15
SIDES = 16  # of a dot
PAD = (0.8, 1.2)
PAD_T = 0.03
LEADS = tuple(range(1, 8))

_HOUSING = plastic("#D8D8D2", roughness=0.55)
_FACE = plastic("#16171A", roughness=0.45)
_GLASS = plastic("#242222", roughness=0.35)
_LENS = plastic("#FFD2CC", 0.22, roughness=0.3)
_COPPER = copper()


def _pad_xy(lead: int) -> tuple[float, float]:
    return ((lead - 4) * 2.54, 0.0)


def _dots(z: float) -> bd.Compound:
    spots = [(-14.0 + col * PITCH, 14.0 - row * PITCH) for row in range(8) for col in range(8)]
    return bd.Compound([board.disc(x, y, z, DOT_D / 2.0, SIDES) for x, y in spots])


def max7219_8x8_shape() -> bd.Compound:
    body_h = HEIGHT - FACE_T - PAD_T
    children = [
        paint(box(0, 0, PAD_T + body_h / 2.0, SIZE, SIZE, body_h), "housing", _HOUSING),
        paint(box(0, 0, HEIGHT - FACE_T / 2.0, SIZE, SIZE, FACE_T), "faceplate", _FACE),
        paint(_dots(HEIGHT + 0.02), "glass", _GLASS),
        paint(_dots(HEIGHT + 0.06), "lens", _LENS),
    ]
    for lead in LEADS:
        x, y = _pad_xy(lead)
        children.append(paint(box(x, y, PAD_T / 2.0, PAD[0], PAD[1], PAD_T), f"lead-{lead}", _COPPER))
    return bd.Compound(children=children, label="max7219_8x8")


def max7219_8x8_anchors() -> list[glb.Anchor]:
    return [glb.Anchor(lead, f"lead-{lead}", (*_pad_xy(lead), 0.0), kind="pad") for lead in LEADS]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        max7219_8x8_shape(),
        "max7219-8x8",
        max7219_8x8_anchors(),
        Path(sys.argv[1]),
    )
