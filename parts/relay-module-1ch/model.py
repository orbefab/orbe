# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Keyes KY-019 style 1-channel relay module: the board.

Part frame: the board's underside is at z = 2.54, where the leads under it hold
it off the table, and its top is at z = 4.14. The outline is 34 x 29.6 mm with
a mounting hole in each corner. The header stands near the -Y edge with its pins
pointing up, and the screw terminal sits on the +Y edge with its wire entries
facing out. The header, the terminal, the relay, the transistor, the resistors,
the diode and the LED are their own models.

The black mask and the print follow arduinomodules.info's photo of the KY-019
and HobbyElectronica's: S, + and - between the header and its edge, ON_Led by
the LED and Keyes_SR1y up the right side. NO and NC are from the Keyes sheet's
photo and AZ-Delivery's drawing. They print no COM. The terminal stands on the
board's edge here, so NO and NC sit beside its ends.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import Finish, plastic, srgb
from cad.geom import box, cyl_z

BOARD_L = 34.0
BOARD_W = 29.6
PCB_T = 1.6
BOARD_Z = 2.54
# The header's edge. part.jsonc places the header 4.1 in from it, at y = -10.
EDGE_Y = -14.1
BOARD_Y = EDGE_Y + BOARD_W / 2.0
HOLE = (3.0, 2.8)  # diameter, centre in from each edge  # verify

HEADER_Y, TERMINAL_Y = -10.0, 11.7  # as part.jsonc places them
PITCH = 2.54

_MASK = plastic("#17181B")
_WHITE = plastic("#E6E8EA")
_SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.6)


def _holes():
    _, inset = HOLE
    return [
        (sx * (BOARD_L / 2.0 - inset), BOARD_Y + sy * (BOARD_W / 2.0 - inset))
        for sx in (-1.0, 1.0)
        for sy in (-1.0, 1.0)
    ]


def _board():
    z = BOARD_Z + PCB_T / 2.0
    pcb = box(0, BOARD_Y, z, BOARD_L, BOARD_W, PCB_T)
    d, _ = HOLE
    for x, y in _holes():
        pcb = pcb - cyl_z(x, y, BOARD_Z - 0.1, BOARD_Z + PCB_T + 0.1, d / 2.0)
    return [paint(pcb, "pcb", _MASK)]


def _print():
    top = BOARD_Z + PCB_T
    faces = []
    for x, name in zip((-PITCH, 0.0, PITCH), ("S", "+", "-"), strict=True):
        faces += mark.lines(x, -12.6, top, name, 1.6)
    faces += mark.lines(-4.4, 9.6, top, "NC", 1.6)
    faces += mark.lines(14.8, 9.4, top, "NO", 1.6)
    faces += mark.lines(-6.9, -5.4, top, "R1", 1.1)
    faces += mark.lines(-10.0, 5.2, top, "D1", 1.1)
    for x, y in _holes():
        faces += board.ring(x, y, top + mark.PRINT_T, 1.75, 2.0, 16)
    words = [
        mark.print_face(-8.6, -12.0, top + mark.PRINT_T, "ON_Led", 1.7),
        mark.print_face(-6.9, -2.6, top + mark.PRINT_T, "Q1", 1.5),
        mark.print_face(15.7, -2.0, top + mark.PRINT_T, "Keyes_SR1y", 1.9, 90.0),
    ]
    return paint(bd.Compound([*faces, *words]), "print", _WHITE)


def _solder():
    """The joints under the board, at the header's pins and the terminal's."""
    pins = [(x, HEADER_Y) for x in (-PITCH, 0.0, PITCH)] + [(x, TERMINAL_Y) for x in (0.0, 5.0, 10.0)]
    pads = [board.disc(-x, y, 0.01, 0.95, 10) for x, y in pins]
    return paint(board.under(pads, BOARD_Z), "joints", _SOLDER)


def relay_module_1ch_shape():
    return bd.Compound(children=[*_board(), _print(), _solder()], label="relay_module_1ch")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        relay_module_1ch_shape(),
        "relay-module-1ch",
        None,
        Path(sys.argv[1]),
    )
