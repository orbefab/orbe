# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Capacitive soil moisture sensor v1.2: the black blade, its connector and its cable.

Part frame: the blade lies flat with its printed side up and its underside on z = 0. The blade
is centred on the origin with its point at -X and the electronics at +X, 98 x 23 mm as DFRobot's
SEN0193 page gives it. The white 3-pin connector faces +X. Its cable ends in a black female
connector whose three sockets face +X: lead 1 (GND, black) at +Y, lead 2 (VCC, red) in the middle
and lead 3 (AOUT, yellow) at -Y, the order printed on the board. Each anchor is a socket's mouth,
where a jumper's pin goes in.

Places and names follow figures 3 and 5b of Placidi et al., Sensors 2020, 20, 3585, two photos of
the v1.2 board, and are read off them (`# verify`). U1, U2, T4, R1, R4, C4 and C5 are their
own models. The other small parts are drawn here. The real cable is about 20 cm long, and
the drawn one is short so the sensor sits next to a breadboard.
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, mark, paint
from cad.color import Finish, metal, plastic, srgb, tin
from cad.geom import box, fillet_polyline, fuse

LONG, WIDE = 98.0, 23.0  # DFRobot SEN0193
PCB_T = 1.2  # verify
POINT = 11.0  # how far the point runs back to the full width  # verify
NOTCH = (27.4, 2.4, 1.6)  # centre, half width at the edge, deep  # verify
TOP = PCB_T
INK = TOP + 0.03  # the print lies over the copper's ridges

LOOP_X = -LONG / 2.0 + 7.0  # where the outer loop turns  # verify

PITCH = 2.54
PLUG_Y = 1.5  # verify
JACK = (7.6, 7.9, 4.8)  # JST PH, side entry, 3 pins: deep, wide, tall  # verify
JACK_X = 48.6
MATE = (5.0, 7.0, 3.6)  # the cable's white plug, seen out of the jack  # verify
FEMALE = (14.0, 7.7, 2.5)  # long, wide, tall  # verify
SOCKET = (1.0, 6.0)  # square opening, deep
WIRE_D = 1.2
BACK_X = 72.0
MOUTH_X = BACK_X + FEMALE[0]
SOCKET_Z = FEMALE[2] / 2.0

# C1, C2, C3, C6 and R2, R3: their centres, as 0603 chips lying along X.
CAPS = ((27.2, 7.5), (27.2, 5.3), (28.5, -5.0), (36.5, 6.6))
RESISTORS = ((33.2, -4.4), (37.8, -4.4))

NAMES = (
    ("GND", 41.9, 4.0),
    ("VCC", 41.9, 1.5),
    ("AOUT", 41.6, -1.0),
)
CODES = (
    ("C1", 24.2, 7.5),
    ("C2", 24.2, 5.3),
    ("R1", 24.8, 2.3),
    ("T4", 24.8, 0.2),
    ("C3", 25.4, -5.0),
    ("R2", 30.7, -2.7),
    ("R3", 41.4, -4.4),
    ("C4", 30.8, -7.3),
    ("R4", 41.4, -7.2),
    ("C5", 40.9, 9.2),
    ("C6", 40.9, 6.8),
    ("U2", 31.4, 10.4),
)

_MASK = plastic("#15161A", roughness=0.35)
_COPPER = plastic("#2A2C33", roughness=0.3)  # copper under the black paint
_WHITE = plastic("#D8D9D6")
_SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.6)
_JACK = plastic("#EFEDE4")
_BLACK = plastic("#1A1A1A")
_CAP = plastic("#8C6A48")
_TIN = tin()
_GOLD = metal("#B9A15A")
_WIRES = (plastic("#17181A"), plastic("#C8231E"), plastic("#E9B81E"))


def _outline():
    x0, x1, y = -LONG / 2.0, LONG / 2.0, WIDE / 2.0
    at, half, deep = NOTCH
    upper = [
        (x0, 0.0),
        (x0 + POINT, y),
        (at - half, y),
        (at - half + deep, y - deep),
        (at + half - deep, y - deep),
        (at + half, y),
        (x1, y),
    ]
    return upper + [(px, -py) for px, py in reversed(upper[1:])]


def _blade():
    wire = bd.Wire.make_polygon([bd.Vector(x, y, 0) for x, y in _outline()], close=True)
    return bd.extrude(bd.Face(wire), amount=PCB_T, dir=(0, 0, 1))


def _loop(inset, end):
    """One U of the sensing copper: along an edge from `end`, round the point's end and back."""
    y = WIDE / 2.0 - inset
    x = LOOP_X + y
    bow = [math.radians(90.0 + 15.0 * k) for k in range(13)]
    return [(end, y), *((x + y * math.cos(a), y * math.sin(a)) for a in bow), (end, -y)]


def _copper():
    faces = []
    for inset, end, wide in ((1.3, 24.0, 0.45), (5.0, 24.0, 0.45), (6.2, 22.0, 0.45)):
        faces += mark.track(_loop(inset, end), TOP, wide)
    # The lines from the parts to the connector and the ground plane's edge.
    for run in (
        ((33.0, 8.0), (34.5, 8.0)),
        ((38.0, 4.6), (39.5, 3.0), (39.5, 1.5)),
        ((30.0, 2.3), (31.6, 2.3), (32.2, 3.4)),
        ((44.0, -5.0), (44.0, -8.5), (30.0, -9.4)),
    ):
        faces += mark.track(run, TOP, 0.3)
    return paint(bd.Compound(faces), "copper", _COPPER)


def _print():
    faces = []
    for word, x, y in (("Capacitive", -28.5, 3.6), ("Soil", -3.0, 3.6), ("Moisture", -29.5, -2.8)):
        faces += mark.lines(x, y, INK, word, 3.3)
    faces += mark.lines(-6.5, -2.8, INK, "Sensor", 3.3)
    faces += mark.lines(11.2, -2.8, INK, "v1.2", 3.3)
    for word, x, y in NAMES:
        faces += mark.lines(x, y, INK, word, 1.1)
    for word, x, y in CODES:
        faces += mark.lines(x, y, INK, word, 1.1)
    return paint(bd.Compound(faces), "print", _WHITE)


def _small_parts():
    children = []
    z = TOP
    caps = [box(x, y, z + 0.4, 1.0, 0.8, 0.8) for x, y in CAPS]
    children.append(paint(fuse(caps), "caps", _CAP))
    chips = [box(x, y, z + 0.23, 1.0, 0.8, 0.45) for x, y in RESISTORS]
    children.append(paint(fuse(chips), "resistors", _BLACK))
    ends = [box(x + s * 0.65, y, z + 0.4, 0.32, 0.8, 0.82) for x, y in CAPS for s in (-1, 1)]
    ends += [box(x + s * 0.65, y, z + 0.24, 0.32, 0.8, 0.48) for x, y in RESISTORS for s in (-1, 1)]
    ends += [box(x + s * 1.1, y, z + 0.05, 0.6, 1.0, 0.1) for x, y in (*CAPS, *RESISTORS) for s in (-1, 1)]
    children.append(paint(bd.Compound(ends), "ends", _SOLDER))
    return children


def _jack():
    deep, wide, tall = JACK
    shell = box(JACK_X, PLUG_Y, TOP + tall / 2.0, deep, wide, tall)
    shell -= box(JACK_X + 1.0, PLUG_Y, TOP + tall / 2.0, deep, wide - 1.6, tall - 1.6)
    shell -= box(JACK_X + 2.4, PLUG_Y, TOP + tall, deep, 3.0, 2.0)
    long, broad, high = MATE
    x = JACK_X + deep / 2.0
    plug = box(x - 0.5, PLUG_Y, TOP + tall / 2.0, long, broad - 0.9, high - 0.5)
    pins = [box(JACK_X - deep / 2.0 - 0.5, PLUG_Y + (2 - n) * 2.0, TOP + 0.3, 1.2, 0.5, 0.5) for n in (1, 2, 3)]
    return [paint(shell, "jack", _JACK), paint(plug, "plug", _JACK), paint(fuse(pins), "jack-pins", _TIN)]


def _lead_y(lead):
    return PLUG_Y + (2 - lead) * PITCH


def _wire(lead):
    x = JACK_X + JACK[0] / 2.0 + MATE[0] / 2.0 - 0.6
    y0, y1 = PLUG_Y + (2 - lead) * 2.0, _lead_y(lead)
    low, high = SOCKET_Z, TOP + JACK[2] / 2.0
    path = fillet_polyline([(x, y0, high), (x + 3.0, y0, high), (BACK_X - 4.0, y1, low), (BACK_X + 0.5, y1, low)], 1.5)
    return bd.sweep(bd.Plane(origin=path @ 0, z_dir=path % 0) * bd.RegularPolygon(WIRE_D / 2.0, 8), path)


def _female():
    long, wide, tall = FEMALE
    opening, deep = SOCKET
    housing = box(BACK_X + long / 2.0, PLUG_Y, tall / 2.0, long, wide, tall)
    for lead in (1, 2, 3):
        housing -= box(MOUTH_X - deep / 2.0 + 0.1, _lead_y(lead), SOCKET_Z, deep + 0.2, opening, opening)
    springs = [box(BACK_X + long * 0.45, _lead_y(lead), tall + 0.01, 3.4, 1.1, 0.04) for lead in (1, 2, 3)]
    return [paint(housing, "female", _BLACK), paint(fuse(springs), "springs", _GOLD)]


def soil_moisture_capacitive_anchors():
    return [
        glb.Anchor(lead, None, (MOUTH_X, _lead_y(lead), SOCKET_Z), axis=(1.0, 0.0, 0.0), kind="socket")
        for lead in (1, 2, 3)
    ]


def soil_moisture_capacitive_shape():
    children = [paint(_blade(), "blade", _MASK), _copper(), _print(), *_small_parts(), *_jack(), *_female()]
    for lead in (1, 2, 3):
        children.append(paint(_wire(lead), f"wire-{lead}", _WIRES[lead - 1]))
    return bd.Compound(children=children, label="soil_moisture_capacitive")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        soil_moisture_capacitive_shape(),
        "soil-moisture-capacitive",
        soil_moisture_capacitive_anchors(),
        Path(sys.argv[1]),
    )
