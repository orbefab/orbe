# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Classic red 43 x 43 mm L298N dual H-bridge motor driver module: PCB and heatsink.

Part frame: z = 0 is the table under the through-hole tails; the 1.6 mm red PCB
sits from z = 2.54 to z = 4.14, centred on the origin. The black anodized finned
heatsink stands behind the L298N near +Y. Power screw terminal (+12V, GND, +5V)
sits at front-left (-Y), 6-pin control header (ENA, IN1..IN4, ENB) at front-right
(-Y), and motor terminals OUT1/OUT2 and OUT3/OUT4 at -X and +X.

Outline (43 x 43 mm), 4 corner mounting holes (37 x 37 mm pitch), silkscreen and
heatsink dimensions read from seller photos (ProtoSupplies, HandsOn Tech, SunFounder)
(`# verify`). All electronic parts are their own models.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import Finish, gold, nickel, plastic, srgb
from cad.geom import box, cyl_z

BOARD = 43.0
PCB_T = 1.6
BOARD_Z = 2.54
TOP = BOARD_Z + PCB_T
HOLE_XY = 18.5  # 37 mm spacing between mounting holes  # verify
HOLE_R = 1.6

# Black extruded aluminum heatsink behind the L298N at y = 9.5  # verify
HS_W = 23.0
HS_D = 12.0
HS_H = 22.0
HS_Y = 17.5

_PCB = plastic("#B81D18", roughness=0.38)
_COPPER = plastic("#9E1814", roughness=0.35)
_WHITE = plastic("#ECEEEB")
_HS = srgb("#1B1D21", finish=Finish.METAL, roughness=0.45)
_BOLT = nickel("#C4C9D0")
_GOLD = gold()
_SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.6)


def _holes():
    return [(sx * HOLE_XY, sy * HOLE_XY) for sx in (-1.0, 1.0) for sy in (-1.0, 1.0)]


def _board():
    pcb = box(0.0, 0.0, BOARD_Z + PCB_T / 2.0, BOARD, BOARD, PCB_T)
    for x, y in _holes():
        pcb = pcb - cyl_z(x, y, BOARD_Z - 0.2, TOP + 0.2, HOLE_R)
    return paint(pcb, "pcb", _PCB)


def _heatsink():
    # Base wall pressing against L298N tab (at y ~ 12.7), plus 6 vertical fins toward +Y
    wall_y = HS_Y - HS_D / 2.0 + 1.5
    base = box(0.0, wall_y, TOP + HS_H / 2.0, HS_W, 3.0, HS_H)
    fins = []
    fin_w = 1.6
    fin_d = HS_D - 3.0
    fin_y = wall_y + 1.5 + fin_d / 2.0
    for k in range(6):
        fx = -HS_W / 2.0 + fin_w / 2.0 + k * (HS_W - fin_w) / 5.0
        fins.append(box(fx, fin_y, TOP + HS_H / 2.0, fin_w, fin_d, HS_H))
    hs = base
    for f in fins:
        hs = hs + f
    # M3 screw head on front of tab / heatsink
    bolt = bd.Pos(0.0, wall_y - 1.9, TOP + 18.5) * bd.Rot(90, 0, 0) * bd.Cylinder(2.5, 1.6)
    return [paint(hs.clean(), "heatsink", _HS), paint(bolt, "bolt", _BOLT)]


def _copper():
    # High-current trace reliefs visible under the red soldermask
    runs = (
        ((-13.0, -17.7), (-16.0, -7.5), (-16.0, 0.0), (-5.0, 9.5)),
        ((-8.0, -17.7), (-7.5, -5.0), (0.0, 9.5)),
        ((-3.0, -17.7), (-3.0, -12.7), (2.15, -12.7), (14.85, -12.7)),
        ((-17.7, 12.0), (-10.5, 3.8), (-7.6, 9.5)),
        ((-17.7, 7.0), (-4.5, 3.8), (-6.3, 9.5)),
        ((17.7, 7.0), (4.5, 3.8), (6.3, 9.5)),
        ((17.7, 12.0), (10.5, 3.8), (7.6, 9.5)),
    )
    faces = []
    for run in runs:
        faces += mark.track(run, TOP + 0.005, 0.8)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _gold_rings():
    faces = []
    for x, y in _holes():
        faces += board.ring(x, y, TOP + 0.02, HOLE_R, HOLE_R + 0.55, 16)
        under = board.ring(-x, y, 0.02, HOLE_R, HOLE_R + 0.55, 16)
        faces += list(board.under(under, BOARD_Z).faces())
    return paint(bd.Compound(faces), "rings", _GOLD)


def _print():
    z = TOP + 0.015
    faces = []
    # Power terminal labels along -Y edge (t_pwr at x=-8.0, rotated 180 -> +12V at -13.0, GND at -8.0, +5V at -3.0)
    for x, name in ((-13.0, "+12V"), (-8.0, "GND"), (-3.0, "+5V")):
        faces += mark.lines(x, -12.4, z, name, 1.15)
    # Control header labels printed vertically below each pin (hdr at x=8.5, y=-16.5, pitch 2.54)
    for idx, name in enumerate(("ENA", "IN1", "IN2", "IN3", "IN4", "ENB")):
        x = 8.5 + (idx - 2.5) * 2.54
        faces += mark.lines(x, -19.6, z, name, 1.05, 90.0)
    # Motor output labels clearly outside the terminals
    faces += mark.lines(-15.5, 15.6, z, "OUT1", 1.25)
    faces += mark.lines(-16.5, 3.2, z, "OUT2", 1.25)
    faces += mark.lines(16.5, 3.2, z, "OUT3", 1.25)
    faces += mark.lines(15.5, 15.6, z, "OUT4", 1.25)
    # Jumper, LED and board title labels
    faces += mark.lines(1.4, -7.0, z, "5V-EN", 1.05, 90.0)
    faces += mark.lines(7.5, -1.2, z, "PWR", 1.05)
    faces += [mark.print_face(9.0, -7.5, z + mark.PRINT_T, "L298N", 2.0)]
    return paint(bd.Compound(faces), "print", _WHITE)


def _solder():
    """Through-hole solder pads on the underside for terminals, header, jumpers and L298N."""
    pins = (
        [(-13.0, -17.7), (-8.0, -17.7), (-3.0, -17.7)]
        + [(-17.7, 7.0), (-17.7, 12.0), (17.7, 7.0), (17.7, 12.0)]
        + [(8.5 + (idx - 2.5) * 2.54, -16.5) for idx in range(6)]
        + [(2.15, -14.0), (2.15, -11.4), (14.85, -14.0), (14.85, -11.4)]
        + [(-1.5, -8.8), (-1.5, -6.2)]
        + [((lead - 8.0) * 1.27, 9.5 + (-2.54 if lead % 2 == 1 else 2.54)) for lead in range(1, 16)]
    )
    pads = [board.disc(-x, y, 0.01, 0.85, 10) for x, y in pins]
    return paint(board.under(pads, BOARD_Z), "joints", _SOLDER)


def l298n_module_shape():
    return bd.Compound(
        children=[_board(), *_heatsink(), _copper(), _gold_rings(), _print(), _solder()],
        label="l298n_module",
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        l298n_module_shape(),
        "l298n-module",
        None,
        Path(sys.argv[1]),
    )
