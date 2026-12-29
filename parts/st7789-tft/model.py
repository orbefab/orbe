# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A 1.3 inch 240 x 240 IPS TFT panel with its ST7789V on the glass.

Part frame: the panel's underside is z = 0, centred on the origin. +Y is the
edge away from the tail, which is the top of the picture: the image's row 0
is toward +Y and column 0 toward -X, as the viewer maps the `glass` node's
top face. The tail leaves the -Y edge, flat on its pads at z = 0.

The active area is 23.4 x 23.4 mm, from the Waveshare 1.3inch LCD Module
wiki. No panel drawing was in hand, so the outline, the thickness and the
tail are this model's own (# verify). The real panel's FPC has 12 contacts
with the backlight on LEDA and LEDK. This part's tail carries the eight
pins its model reads, one pad each, lead 1 at the -X end.

The front has the glass's clear rim and the driver chip on the ledge at the tail's edge.

`glass` is the active area, its own node, so a viewer can draw the screen on
it. Its top is the panel's top, in a pocket cut from the body.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint, panel
from cad.color import copper, plastic
from cad.geom import box

PANEL = (26.16, 29.22, 1.56)  # verify
ACTIVE = (23.4, 23.4)  # Waveshare 1.3inch LCD Module wiki, display area
ACTIVE_FROM_TOP = 1.38  # verify, centres the active area across and leaves the tail side wider
GLASS_T = 0.05  # verify, the pocket that keeps the two tops apart
PITCH = 1.0  # verify
TAIL = 3.0  # verify
TAIL_T = 0.1  # verify
PAD = (0.6, 1.2)  # verify
PAD_T = 0.03  # verify, under the tail, so each pad's underside is its anchor
LEDGE = 3.0  # verify
DRIVER = (14.0, 1.0)  # verify
LEADS = tuple(range(1, 9))

_BODY = plastic("#2A2D33", roughness=0.15)
_GLASS = plastic("#050607", roughness=0.05)
_FPC = plastic("#C9822B")
_COPPER = copper()


def _glass_centre_y():
    return PANEL[1] / 2.0 - ACTIVE_FROM_TOP - ACTIVE[1] / 2.0


def _pad_xy(lead):
    return ((lead - 4.5) * PITCH, -PANEL[1] / 2.0 - TAIL + PAD[1] / 2.0)


def st7789_tft_shape():
    px, py, pz = PANEL
    ax, ay = ACTIVE
    gy = _glass_centre_y()
    pocket = box(0, gy, pz - GLASS_T / 2.0, ax, ay, GLASS_T)
    tail_w = len(LEADS) * PITCH + 0.6
    children = [
        paint(box(0, 0, pz / 2.0, px, py, pz) - pocket, "panel", _BODY),
        paint(box(0, gy, pz - GLASS_T / 2.0, ax, ay, GLASS_T), "glass", _GLASS),
        paint(box(0, -py / 2.0 - TAIL / 2.0, PAD_T + TAIL_T / 2.0, tail_w, TAIL, TAIL_T), "fpc", _FPC),
    ]
    for lead in LEADS:
        x, y = _pad_xy(lead)
        children.append(paint(box(x, y, PAD_T / 2.0, PAD[0], PAD[1], PAD_T), f"lead-{lead}", _COPPER))
    children += panel.front(PANEL, ACTIVE, gy, LEDGE, DRIVER, tail_w)
    return bd.Compound(children=children, label="st7789_tft")


def st7789_tft_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (*_pad_xy(lead), 0.0), kind="pad") for lead in LEADS]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(st7789_tft_shape(), "st7789-tft", st7789_tft_anchors(), Path(sys.argv[1]))
