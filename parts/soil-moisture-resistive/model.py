# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The LM393 board of the resistive soil moisture sensor, its header and the wires to the fork.

Part frame: the board lies flat, its parts up and its underside on z = 0, centred on the origin,
32 x 14 mm as Components101 states. The 4-pin right-angle header is on +X, lead 1 (AO) at +Y, then
DO, GND and VCC, each anchored at its pin's tip. The 2-pin header to the fork is on -X. The fork,
the trimmer, the LM393, the LEDs, C1, C2, R1, R3 and R4 are their own models. R5, the fork's feed,
is part of the fork's model and only drawn here. Places follow the Components101 photo (`# verify`).

The pin names follow ElectroPeak's photos of both sides of the blue board: AO, DO, GND and VCC
between the header and the LEDs, and the same names with MH-Sensor-Series underneath.
The real cable to the fork is about 20 cm long, and the drawn one is short.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import Finish, plastic, srgb, tin
from cad.geom import box, cyl_z, fuse

LONG, WIDE, THICK = 32.0, 14.0, 1.6
BACK = 0.04  # the board's underside, so the print under it stays above the seating plane
TOP = THICK
HOLE = (8.8, 0.3, 1.6)  # x, y, radius  # verify
VIAS = ((-14.3, 5.6), (-14.3, -5.6))  # verify
PITCH = 2.54
PIN_W = 0.64
PIN_Z = TOP + PITCH / 2.0
HEADER_X, TIP_X = 14.6, 22.1  # verify
FORK_X, FORK_TIP_X, FORK_Y = -14.4, -22.0, -0.95  # verify
PLUG = 14.0  # a jumper's end
PLUG_X = FORK_X - PITCH / 2.0 - 0.3 - PLUG / 2.0
FORK_PLUG_X = -84.0 + 29.7 + 0.3 + PLUG / 2.0  # on the fork, which the layout puts at x = -84
WIRE_D = 1.2
R5_AT = (-9.2, -1.6)
FRAMES = ((-9.2, 4.7, 0), (-9.2, 1.5, 0), (-9.2, -1.6, 0), (-9.2, -4.8, 0))
FRAMES += ((4.6, 4.1, 1), (4.6, -4.1, 1), (9.3, 5.2, 0), (9.3, -5.0, 0))
NAMES = ("AO", "DO", "GND", "VCC")  # leads 1 to 4
NAME_X = 12.1  # between the header and the LEDs

_PCB = plastic("#173E8C", roughness=0.4)
_WHITE = plastic("#E6E8EA")
_HOUSING = plastic("#1A1A1A")
_SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.6)
_TIN = tin()
_WIRES = (plastic("#C8231E"), plastic("#17181A"))


def _pin_y(lead):
    return (2.5 - lead) * PITCH


def _fork_y(k):
    return FORK_Y + (PITCH / 2.0 if k == 0 else -PITCH / 2.0)


def _board():
    x, y, r = HOLE
    pcb = box(0, 0, (THICK + BACK) / 2.0, LONG, WIDE, THICK - BACK) - cyl_z(x, y, -0.2, THICK + 0.2, r)
    ring = cyl_z(x, y, TOP - 0.02, TOP + 0.03, r + 0.45) - cyl_z(x, y, TOP - 0.1, TOP + 0.2, r)
    vias = [cyl_z(vx, vy, TOP - 0.02, TOP + 0.03, 0.75) for vx, vy in VIAS]
    return [paint(pcb, "pcb", _PCB), paint(fuse([ring, *vias]), "pads", _SOLDER)]


def _print():
    faces = []
    for x, y, turned in FRAMES:
        a, b = (0.95, 1.6) if turned else (1.6, 0.95)
        faces += mark.track([(x - a, y - b), (x + a, y - b), (x + a, y + b), (x - a, y + b), (x - a, y - b)], TOP, 0.16)
    faces += mark.lines(9.3, 3.1, TOP, "PWR", 1.2)
    faces += mark.lines(9.3, -2.9, TOP, "OUT", 1.2)
    faces += mark.lines(-14.4, 3.2, TOP, "+", 1.4)
    faces += mark.lines(-14.4, -4.3, TOP, "-", 1.4)
    for lead, name in enumerate(NAMES, start=1):
        faces += mark.lines(NAME_X, _pin_y(lead), TOP, name, 1.1, 90.0, fit=1.85)
    return paint(bd.Compound(faces), "print", _WHITE)


def _underside():
    """The back, drawn as someone sees it with the board turned over left to right."""
    names = []
    for lead, name in enumerate(NAMES, start=1):
        names += mark.lines(-NAME_X + 0.2, _pin_y(lead), 0.0, name, 1.1, -90.0, fit=1.85)
    names += mark.lines(1.0, 2.6, 0.0, "MH-Sensor-Series", 1.5, fit=15.0)
    legs = [(-(HEADER_X - 0.6), _pin_y(lead)) for lead in (1, 2, 3, 4)]
    legs += [(-(FORK_X + 0.6), _fork_y(k)) for k in (0, 1)]
    pads = [board.disc(x, y, 0.01, 0.85, 10) for x, y in [*legs, *((-vx, vy) for vx, vy in VIAS)]]
    x, y, r = HOLE
    pads += board.ring(-x, y, 0.01, r, r + 0.45, 12)
    return [
        paint(board.under(names, BACK), "back-print", _WHITE),
        paint(board.under(pads, BACK), "back-pads", _SOLDER),
    ]


def _r5():
    x, y = R5_AT
    ends = [box(x + s * 0.65, y, TOP + 0.24, 0.32, 0.8, 0.48) for s in (-1, 1)]
    return [
        paint(box(x, y, TOP + 0.23, 1.0, 0.8, 0.45), "r5", _HOUSING),
        paint(bd.Compound(ends), "r5-ends", _SOLDER),
    ]


def _bent_pin(x, tip, y):
    run = box((x + tip) / 2.0, y, PIN_Z, abs(tip - x) + PIN_W, PIN_W, PIN_W)
    return fuse([run, box(x, y, PIN_Z / 2.0, PIN_W, PIN_W, PIN_Z)]).clean()


def _cable():
    """Two wires between the plugs on the board's pins and on the fork's."""
    y = [_fork_y(k) for k in (0, 1)]
    plugs = [box(x, FORK_Y, PIN_Z, PLUG, 2 * PITCH - 0.1, PITCH - 0.05) for x in (PLUG_X, FORK_PLUG_X)]
    start, end = PLUG_X - PLUG / 2.0, FORK_PLUG_X + PLUG / 2.0
    wires = []
    for k in (0, 1):
        path = bd.Line((start, y[k], PIN_Z), (end, y[k], PIN_Z))
        turn = bd.Plane(origin=path @ 0, z_dir=path % 0) * bd.RegularPolygon(WIRE_D / 2.0, 8)
        wires.append(paint(bd.sweep(turn, path), f"fork-wire-{k + 1}", _WIRES[k]))
    return [paint(fuse(plugs), "fork-plugs", _HOUSING), *wires]


def soil_moisture_resistive_anchors():
    return [
        glb.Anchor(lead, f"pin-{lead}", (TIP_X, _pin_y(lead), PIN_Z), axis=(1.0, 0.0, 0.0), also=(f"housing-{lead}",))
        for lead in (1, 2, 3, 4)
    ]


def soil_moisture_resistive_shape():
    children = [*_board(), _print(), *_underside(), *_r5()]
    for lead in (1, 2, 3, 4):
        y = _pin_y(lead)
        children.append(paint(box(HEADER_X, y, PIN_Z, PITCH, PITCH, PITCH), f"housing-{lead}", _HOUSING))
        children.append(paint(_bent_pin(HEADER_X - 0.6, TIP_X - PIN_W / 2.0, y), f"pin-{lead}", _TIN))
    children.append(paint(box(FORK_X, FORK_Y, PIN_Z, PITCH, 2 * PITCH, PITCH), "fork-housing", _HOUSING))
    pins = [_bent_pin(FORK_X + 0.6, FORK_TIP_X, _fork_y(k)) for k in (0, 1)]
    children.append(paint(fuse(pins), "fork-pins", _TIN))
    children += _cable()
    return bd.Compound(children=children, label="soil_moisture_resistive")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        soil_moisture_resistive_shape(), "soil-moisture-resistive", soil_moisture_resistive_anchors(), Path(sys.argv[1])
    )
