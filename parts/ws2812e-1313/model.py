# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Worldsemi WS2812E-1313 addressable RGB LED in a 1.3 x 1.3 mm package, one pixel.

Part frame: on its pads at z = 0, centred on the origin, lens up +Z.
From Worldsemi WS2812E-1313 V1.1 p2 Mechanical Dimensions: body 1.30 x 1.30,
0.65 tall; four pads 0.40 square, 0.40 apart, so their centres sit 0.40
either side of the middle. The PIN Configuration's top view puts VDD (1) at
-X +Y and DIN (4) at +X +Y. DOUT (2) at -X -Y and GND (3) at +X -Y follow
the same counter-clockwise order (# verify: that figure is cut off below
its top row). The window's driver and emitters are placed from the p2 drawing by eye (`# verify`);
no corner is cut, as the drawing shows.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.chip import DIE, pixel_dies
from cad.color import plastic, tin
from cad.geom import box

BODY = (1.30, 1.30, 0.61)  # above the pads, 0.65 in all
PAD_T = 0.04
PAD = 0.40
LENS = 1.0  # the clear top over the dies, verify
PADS = (
    (1, -0.40, 0.40),  # VDD
    (2, -0.40, -0.40),  # DOUT
    (3, 0.40, -0.40),  # GND
    (4, 0.40, 0.40),  # DIN
)

_WHITE = plastic("#ECEAE4")
_LENS = plastic("#D8D4C8")
_TIN = tin()


def ws2812e_1313_shape():
    bx, by, bh = BODY
    top = PAD_T + bh
    lens = box(0, 0, top - 0.05, LENS, LENS, 0.1)
    body = box(0, 0, PAD_T + bh / 2.0, bx, by, bh) - lens
    dies = pixel_dies(top + 0.01, (-0.2, 0.0, 0.24, 0.24), ((0.16, -0.22), (0.16, 0.0), (0.16, 0.22)), 0.07)
    children = [
        paint(body, "body", _WHITE),
        paint(box(0, 0, top - 0.05, LENS, LENS, 0.1), "lens", _LENS),
        paint(dies, "chip", DIE),
    ]
    for lead, x, y in PADS:
        children.append(paint(box(x, y, PAD_T / 2.0, PAD, PAD, PAD_T), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="ws2812e_1313")


def ws2812e_1313_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (x, y, 0.0), kind="pad") for lead, x, y in PADS]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ws2812e_1313_shape(), "ws2812e-1313", ws2812e_1313_anchors(), Path(sys.argv[1]))
