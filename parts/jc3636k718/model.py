# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Guition JC3636K718, the round knob display, as its housing.

Part frame: the device stands on its base at z = 0, centred on the origin,
the screen up +Z. The instructions give the module as 66 x 66 x 26 mm: a
round housing 66 across and 26 tall. The base, the knob ring, the deck the
parts sit on and the heights are this model's own (# verify): the base is a
66 mm disc 14 tall, the ring LEDs sit on its top rim, the knob ring rises
from 14 to 26 around the screen, and the main board is a 51 mm disc whose
top is at 20.6, where the board's parts are placed.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic
from cad.geom import cyl_z

HOUSING_D = 66.0  # instructions, module size 66 x 66 x 26
HEIGHT = 26.0  # instructions
BASE_H = 14.0  # verify
RING_OUT = 29.0  # verify
RING_IN = 26.0  # verify
PCB_R = 25.5  # verify
PCB_Z = (19.0, 20.6)  # verify
_BASE = plastic("#25272B")
_RING = plastic("#4A4E55")
_PCB = plastic("#1A1A1A")


def jc3636k718_shape():
    base = cyl_z(0, 0, 0, BASE_H, HOUSING_D / 2.0)
    ring = cyl_z(0, 0, BASE_H, HEIGHT, RING_OUT) - cyl_z(0, 0, BASE_H, HEIGHT, RING_IN)
    pcb = cyl_z(0, 0, PCB_Z[0], PCB_Z[1], PCB_R)
    children = [
        paint(base, "base", _BASE),
        paint(ring, "ring", _RING),
        paint(pcb, "pcb", _PCB),
    ]
    return bd.Compound(children=children, label="jc3636k718")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(jc3636k718_shape(), "jc3636k718", None, Path(sys.argv[1]))
