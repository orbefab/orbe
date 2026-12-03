# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-521 MPU-6050 module: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline
is 21 x 16 mm, from the ProtoSupplies listing, centred on the origin, with
the 8-pin header along the -Y edge (pin 1 VCC at -X to pin 8 INT at +X) and
two mounting holes at the +Y corners, as the board photos show. The
MPU-6050, regulator, resistors, capacitors, LED and header are their own
models.

PCB thickness (1.6 mm), hole diameter (3.0 mm) and hole centres are not
dimensioned by the sources and follow the board photos.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import gold, plastic
from cad.geom import box, cyl_z, fuse
from cad.header import PLASTIC

BOARD_W = 21.0  # ProtoSupplies listing, 21 x 16 mm
BOARD_H = 16.0
PCB_T = 1.6  # verify: standard FR-4, not stated
BOARD_Z = PLASTIC
HOLE_D = 3.0  # verify: from the photos
RING_OD = 3.8
RING_T = 0.04
HOLES = ((-8.0, 5.5), (8.0, 5.5))  # verify: from the photos

_BLUE = plastic("#1F4E9A")
_GOLD = gold()


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_W, BOARD_H, thick)
    rings = []
    for x, y in HOLES:
        pcb -= cyl_z(x, y, z0 - 0.4, z0 + thick + 0.4, HOLE_D / 2.0)
        ring = cyl_z(x, y, z0 + thick, z0 + thick + RING_T, RING_OD / 2.0)
        ring -= cyl_z(x, y, z0 + thick - 0.1, z0 + thick + RING_T + 0.1, HOLE_D / 2.0)
        rings.append(ring)
    return [paint(pcb, "pcb", _BLUE), paint(fuse(rings), "mounting-rings", _GOLD)]


def gy_521_shape():
    return bd.Compound(children=_board(), label="gy_521")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_521_shape(), "gy-521", None, Path(sys.argv[1]))
