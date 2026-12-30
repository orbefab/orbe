# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""KY-022 38 kHz infrared receiver breakout board (black 18.5 x 15.0 mm PCB).

Part frame: board lies flat with underside at z = 0, top at z = 1.6 mm, parts facing +Z.
3-pin right-angle header exits +X: lead 1 = S (+2.54 mm), lead 2 = VCC / + (0.0 mm),
lead 3 = GND / - (-2.54 mm). The 1838 receiver sits at (-3.0, 0.0, 1.6) facing -X, with
R1 (102) and the red indicator LED beside it. Outline and placement estimated from KY-022
photos (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, header, mark, paint
from cad.color import plastic
from cad.geom import box, cyl_z
from cad.header import SOLDER

LONG, WIDE, TOP = 18.5, 15.0, 1.6  # verify
HEADER_X, TIP_X, BEHIND = 7.8, 15.0, 1.9  # verify
LEG_X = HEADER_X - BEHIND
RX_X = -3.0  # verify
HOLES = ((-6.8, 5.2), (-6.8, -5.2))  # verify
HOLE_R = 1.1  # verify
PIN_YS = (header.PITCH, 0.0, -header.PITCH)  # lead 1=S, 2=+, 3=-

_PCB = plastic("#181B20", roughness=0.45)
_COPPER = plastic("#242830", roughness=0.35)
_WHITE = plastic("#F2F0EC")


def _pcb():
    solid = box(0.0, 0.0, TOP / 2.0, LONG, WIDE, TOP)
    for x, y in HOLES:
        solid -= cyl_z(x, y, -0.2, TOP + 0.2, HOLE_R)
    for y in PIN_YS:
        solid -= cyl_z(LEG_X, y, -0.2, TOP + 0.2, 0.45)
        solid -= cyl_z(RX_X, y, -0.2, TOP + 0.2, 0.45)
    return paint(solid, "pcb", _PCB)


def _copper():
    faces = []
    for run in (
        ((RX_X, -header.PITCH), (0.0, -header.PITCH), (2.2, -3.6)),
        ((2.2, -3.6), (4.4, 2.54), (LEG_X, 2.54)),
        ((RX_X, 0.0), (1.0, 0.0), (3.8, -2.54), (LEG_X, -2.54)),
        ((RX_X, header.PITCH), (2.2, 3.6), (4.4, 0.0), (LEG_X, 0.0)),
    ):  # verify
        faces += mark.track(run, TOP + 0.01, 0.35)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _pads():
    faces = []
    for x, y in HOLES:
        faces += board.ring(x, y, TOP + 0.02, HOLE_R, HOLE_R + 0.45, 16)
    for y in PIN_YS:
        faces += header.solder(RX_X, y, TOP)
    return paint(bd.Compound(faces), "pads", SOLDER)


def _underside():
    pads = []
    for x, y in HOLES:
        pads += board.ring(-x, y, 0.01, HOLE_R, HOLE_R + 0.45, 16)
    for y in PIN_YS:
        pads += board.ring(-LEG_X, y, 0.01, 0.45, 0.9, 10)
        pads += board.ring(-RX_X, y, 0.01, 0.45, 0.9, 10)
    return paint(board.under(pads, 0.0), "back-pads", SOLDER)


def _silk():
    ink = TOP + 0.03
    faces = []
    # Pin labels right beside the 3-pin header, readable from above.
    for label, y in (("S", header.PITCH), ("+", 0.0), ("-", -header.PITCH)):
        faces += mark.lines(4.2, y, ink, label, 1.35)
    faces += mark.lines(2.2, 5.5, ink, "R1", 1.0)
    faces += mark.lines(2.2, -5.5, ink, "L1", 1.0)
    faces += mark.lines(-6.5, 0.0, ink, "KY-022", 1.05, 90.0)
    return paint(bd.Compound(faces), "silk", _WHITE)


def _header():
    return header.angled(3, HEADER_X, TIP_X, TOP, behind=BEHIND)


def ir_receiver_ky022_anchors():
    return _header()[1]


def ir_receiver_ky022_shape():
    hdr, _ = _header()
    return bd.Compound(
        children=[_pcb(), _copper(), _pads(), _underside(), _silk(), *hdr],
        label="ir_receiver_ky022",
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        ir_receiver_ky022_shape(),
        "ir-receiver-ky022",
        ir_receiver_ky022_anchors(),
        Path(sys.argv[1]),
    )
