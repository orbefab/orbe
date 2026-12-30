# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""5 kg parallel-beam aluminium load cell bar (HT Sensor TAL220), 80 x 12.7 x 12.7 mm.

Part frame: seated on z = 0, centred in X and Y, top at z = 12.7 mm.
The fixed end (2x M5 threaded holes) sits at +X, and the load end (2x M4 threaded holes) at -X.
Four coloured lead stubs exit the +X end along +X: lead 1 E+ (red), lead 2 E- (black),
lead 3 A+ (green), lead 4 A- (white). Dimensions from HT Sensor Technology TAL220 datasheet.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, mark, paint
from cad.color import nickel, plastic, tin
from cad.geom import box, cyl_z

LONG, WIDE, HIGH = 80.0, 12.7, 12.7
MID_Z = HIGH / 2.0

_ALUM = nickel("#C8CCCF")
_POTTING = plastic("#F3F2EE", roughness=0.45)
_MARK = plastic("#3A3D40")
_RED = plastic("#D12B2B", roughness=0.5)
_BLACK = plastic("#1A1A1A", roughness=0.5)
_GREEN = plastic("#2E9E4F", roughness=0.5)
_WHITE = plastic("#ECECE8", roughness=0.5)
_TIN = tin()

LEADS = (
    (1, "red", _RED, 3.81),
    (2, "black", _BLACK, 1.27),
    (4, "white", _WHITE, -1.27),
    (3, "green", _GREEN, -3.81),
)


def _bar():
    bar = box(0.0, 0.0, MID_Z, LONG, WIDE, HIGH)
    # 2x M4 holes on the -X (load) end: 5 mm and 20 mm from -40.
    for x in (-35.0, -20.0):
        bar -= cyl_z(x, 0.0, -0.2, HIGH + 0.2, 2.0)
    # 2x M5 holes on the +X (fixed) end: 5 mm and 20 mm from +40.
    for x in (20.0, 35.0):
        bar -= cyl_z(x, 0.0, -0.2, HIGH + 0.2, 2.5)
    # Central parallel-beam figure-8 cutout through Y.
    for x in (-4.0, 4.0):
        cut = bd.Pos(x, 0.0, MID_Z) * bd.Rot(90, 0, 0) * bd.Cylinder(3.8, WIDE + 0.6)
        bar -= cut
    bar -= box(0.0, 0.0, MID_Z, 8.0, WIDE + 0.6, 4.6)
    return paint(bar.clean(), "bar", _ALUM)


def _potting():
    # White silicone sealant over the strain gauges on the top face (bottom flush at z = 0).
    top_pad = box(0.0, 0.0, HIGH + 0.45, 22.0, WIDE - 0.8, 0.9)
    return paint(top_pad, "potting", _POTTING)


def _markings():
    ink = HIGH + 0.03
    faces = mark.lines(-27.5, 0.0, ink, "5KG", 2.2)
    return paint(bd.Compound(faces), "label", _MARK)


def _wires():
    children, anchors = [], []
    z = 3.2  # wire exit height on the +X end  # verify
    ins_len = 8.0  # short coloured lead stubs  # verify
    tip_len = 3.0
    for lead, name, color, y in LEADS:
        ins = bd.Pos(LONG / 2.0 + ins_len / 2.0, y, z) * bd.Rot(0, 90, 0) * bd.Cylinder(0.45, ins_len)
        tip = bd.Pos(LONG / 2.0 + ins_len + tip_len / 2.0, y, z) * bd.Rot(0, 90, 0) * bd.Cylinder(0.28, tip_len)
        children.append(paint(ins, f"wire-{name}", color))
        children.append(paint(tip, f"tip-{lead}", _TIN))
        end = (LONG / 2.0 + ins_len + tip_len, y, z)
        anchors.append(glb.Anchor(lead, f"tip-{lead}", end, axis=(1.0, 0.0, 0.0), also=(f"wire-{name}",)))
    return children, anchors


def load_cell_5kg_anchors():
    return _wires()[1]


def load_cell_5kg_shape():
    children = [_bar(), _potting(), _markings(), *_wires()[0]]
    return bd.Compound(children=children, label="load_cell_5kg")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(load_cell_5kg_shape(), "load-cell-5kg", load_cell_5kg_anchors(), Path(sys.argv[1]))
