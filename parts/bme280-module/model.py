# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""BME280 4-pin I2C module: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline is
13 x 10.5 mm, from the ProtoSupplies listing, centred on the origin, with the
4-pin header along the -Y edge (pin 1 VIN at -X to pin 4 SDA at +X). The
BME280, regulator, transistors, resistors, capacitors and header are their own
models.

PCB thickness (1.6 mm) is not stated by the sources. The board has no
mounting holes here, since no source dimensions them.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import box
from cad.header import PLASTIC

BOARD_W = 13.0  # ProtoSupplies listing, 13 x 10.5 mm
BOARD_H = 10.5  # ProtoSupplies listing
PCB_T = 1.6  # verify: standard FR-4, not stated
BOARD_Z = PLASTIC

_PURPLE = plastic("#5A1E61")


def _board():
    pcb = box(0, 0, BOARD_Z + PCB_T / 2.0, BOARD_W, BOARD_H, PCB_T)
    return [paint(pcb, "pcb", _PURPLE)]


def bme280_module_shape():
    return bd.Compound(children=_board(), label="bme280_module")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(bme280_module_shape(), "bme280-module", None, Path(sys.argv[1]))
