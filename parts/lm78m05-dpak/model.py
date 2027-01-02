# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""78M05 5 V linear regulator in a TO-252 (DPAK) surface-mount package.

Part frame: z = 0 is the PCB mounting plane, body centred near the origin,
the heatsink tab at +Y (lead 2, GND) and the two gull-wing leads (1 IN at -X,
3 OUT at +X) extending toward -Y. Sizes from ST DS0425 DPAK mechanical outline.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic, paint
from cad.color import nickel, plastic, tin
from cad.geom import box

BODY_W = 6.5  # along X
BODY_L = 6.1  # along Y
BODY_H = 2.3  # along Z
TAB_W = 5.3
TAB_L = 1.1  # proud of +Y body edge
TAB_H = 0.5
LEAD_PITCH = 2.28  # 2 * 2.28 = 4.56 mm between IN and OUT
LEAD_W = 0.76
LEAD_L = 2.6
LEAD_H = 0.5

_BODY = plastic("#1F2024", roughness=0.45)
_TAB = nickel("#BFC4CC")
_TIN = tin()


def lm78m05_dpak_anchors():
    return [
        glb.Anchor(1, "leads", (-LEAD_PITCH, -BODY_L / 2.0 - LEAD_L, 0.0), axis=(0.0, 0.0, -1.0), kind="pad"),
        glb.Anchor(2, "tab", (0.0, BODY_L / 2.0 + TAB_L / 2.0 - 0.4, 0.0), axis=(0.0, 0.0, -1.0), kind="pad"),
        glb.Anchor(3, "leads", (LEAD_PITCH, -BODY_L / 2.0 - LEAD_L, 0.0), axis=(0.0, 0.0, -1.0), kind="pad"),
    ]


def lm78m05_dpak_shape():
    body = box(0.0, 0.0, BODY_H / 2.0, BODY_W, BODY_L, BODY_H)
    tab = box(0.0, BODY_L / 2.0 + TAB_L / 2.0 - 0.4, TAB_H / 2.0, TAB_W, TAB_L + 0.8, TAB_H)
    leads = [
        box(x, -BODY_L / 2.0 - LEAD_L / 2.0 + 0.3, LEAD_H / 2.0, LEAD_W, LEAD_L + 0.6, LEAD_H)
        for x in (-LEAD_PITCH, LEAD_PITCH)
    ]
    # Short center stub lead cut back on DPAK
    leads.append(box(0.0, -BODY_L / 2.0 - 0.35, LEAD_H / 2.0, 0.85, 0.9, LEAD_H))
    label = ic.label(("78M05",), 0.0, 0.0, BODY_H, BODY_W - 0.8, BODY_L - 0.8)
    children = [
        paint(body, "body", _BODY),
        paint(tab, "tab", _TAB),
        paint(bd.Compound(leads), "leads", _TIN),
        label,
    ]
    return bd.Compound(children=children, label="lm78m05_dpak")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        lm78m05_dpak_shape(),
        "lm78m05-dpak",
        lm78m05_dpak_anchors(),
        Path(sys.argv[1]),
    )
