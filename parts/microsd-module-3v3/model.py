# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Small 3.3 V microSD module: its bare board.

Part frame: z = 0 is the underside of the header's plastic, so the board's underside is at 2.54,
centred on the origin. The header is along the -Y edge, lead 1 (3V3) at -X to lead 6 (GND) at +X,
and the card goes in from +Y. The outline is ProtoSupplies' 20 x 18 mm. The places come from a photo
and are not dimensioned. The header, the socket with its card and the four pull-ups are their own
models. The two capacitors are drawn here.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.chip import chip
from cad.color import plastic, tin
from cad.geom import box, cyl_z
from cad.mark import print_face

PCB_W = 18.0  # ProtoSupplies
PCB_L = 20.0  # ProtoSupplies
PCB_Z = 2.54
PCB_T = 1.6  # verify, standard FR-4
TOP = PCB_Z + PCB_T
HOLES = ((-7.5, -5.6), (7.5, -5.6))  # verify
HOLE_R = 1.25  # verify

NAMES = ("3V3", "CS", "MOSI", "CLK", "MISO", "GND")  # lead 1 to 6
PITCH = 2.54
HDR_Y = -8.7  # verify, as the part's layout has it
CAPS = ((-4.2, -5.3), (-2.7, -5.3))  # verify

_PCB = plastic("#0B4F8F")
_INK = plastic("#F2F2EE")
_CAP = plastic("#B08D5B")
_TIN = tin()


def _pin_x(lead):
    return (lead - 3.5) * PITCH


def _pcb():
    pcb = box(0, 0, PCB_Z + PCB_T / 2.0, PCB_W, PCB_L, PCB_T)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, PCB_Z - 0.2, TOP + 0.2, HOLE_R)
    for lead in range(1, 7):
        pcb -= cyl_z(_pin_x(lead), HDR_Y, PCB_Z - 0.2, TOP + 0.2, 0.5)
    return pcb


def _capacitor(n, at):
    out = []
    for solid in chip(1.6, 0.8, 0.8, _CAP):
        moved = bd.Pos(*at, TOP) * bd.Rot(0, 0, 90) * solid
        out.append(paint(moved, f"c{n}-{solid.label}", _CAP if solid.label == "body" else _TIN))
    return out


def microsd_module_3v3_shape():
    children = [paint(_pcb(), "pcb", _PCB)]
    for n, at in enumerate(CAPS, start=1):
        children += _capacitor(n, at)
    for lead, name in enumerate(NAMES, start=1):
        children.append(paint(print_face(_pin_x(lead), -7.2, TOP + 0.02, name, 0.75), f"name-{lead}", _INK))
    return bd.Compound(children=children, label="microsd_module_3v3")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(microsd_module_3v3_shape(), "microsd-module-3v3", None, Path(sys.argv[1]))
