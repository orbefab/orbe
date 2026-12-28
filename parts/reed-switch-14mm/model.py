# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A 14 mm glass reed switch, its leads bent for a breadboard.

Part frame: the glass lies on z = 0 along X, centred on the origin, lead 1 at -X and lead 2 at +X,
each anchored at its tip. The MKA-14103 sheet, page 1, gives the glass, 14.2 long and 2.3 across
at most, the leads, 0.55 across at most, and 44.7 from tip to tip before bending. The leads bend
down 20.32 apart (0.8 inch), 3 clear of the glass. Inside, two flat blades overlap by 1.5 with a
gap between them (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint, tht
from cad.color import plastic, tin
from cad.geom import box

GLASS_L, GLASS_D = 14.2, 2.3
LEAD_D = 0.55
PITCH = 20.32
BELOW = 8.0
END = 2.2  # the solid glass seal at each end  # verify
OVERLAP, GAP = 1.5, 0.25  # verify
BLADE = (1.3, 0.2)  # wide, thick  # verify
INNER = 5.2  # how far from the middle a lead meets its blade
AXIS_Z = GLASS_D / 2.0

_GLASS = plastic("#BFD9C6", alpha=0.32, roughness=0.1)
_SEAL = plastic("#7FA68B", alpha=0.75, roughness=0.15)
_TIN = tin()


def _tube(x, long, radius):
    return bd.Pos(x, 0, AXIS_Z) * bd.Rot(0, 90, 0) * bd.Cylinder(radius, long)


def reed_switch_14mm_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (side * PITCH / 2.0, 0.0, -BELOW)) for lead, side in ((1, -1), (2, 1))]


def _seal(side):
    end = _tube(side * (GLASS_L - END) / 2.0, END, GLASS_D / 2.0)
    outer = end.faces().sort_by(bd.Axis.X)[0 if side < 0 else -1]
    return bd.fillet(outer.edges(), 0.8)


def reed_switch_14mm_shape():
    seals = [_seal(side) for side in (-1, 1)]
    glass = _tube(0, GLASS_L - 2 * END, GLASS_D / 2.0)
    children = []
    leads = tht.axial_leads(2 * INNER, GLASS_D, LEAD_D, pitch=PITCH, below=BELOW)
    for (lead, side), wire in zip(((1, -1), (2, 1)), leads, strict=True):
        x0, x1 = side * GLASS_L / 2.0 - side * 1.5, -side * OVERLAP / 2.0
        z = AXIS_Z + side * (GAP + BLADE[1]) / 2.0
        blade = box((x0 + x1) / 2.0, 0, z, abs(x1 - x0), *BLADE)
        children += [paint(wire, f"lead-{lead}", _TIN), paint(blade, f"blade-{lead}", _TIN)]
    children += [paint(bd.Compound(seals), "seals", _SEAL), paint(glass, "glass", _GLASS)]
    return bd.Compound(children=children, label="reed_switch_14mm")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(reed_switch_14mm_shape(), "reed-switch-14mm", reed_switch_14mm_anchors(), Path(sys.argv[1]))
