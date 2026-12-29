# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The MQ-2 gas sensor itself: a metal ring, a steel mesh cap and six pins.

Part frame: standing on z = 0, the board's top, centred on the origin, its pins down through the
board. Three pins are at -Y and three at +Y. Lead 1 (HP) and lead 2 (HN) are the heater's two, in
the middle of each side. Lead 3 (A) is the pair at -Y and lead 4 (B) the pair at +Y, each pair
joined inside, each anchored at one pin's tip. Sizes are read off photos of a module 20 mm wide
(`# verify`).
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, paint, tht
from cad.color import Finish, metal, plastic, srgb, tin
from cad.geom import cyl_z

RING = ((9.9, 0.0, 1.0), (9.5, 1.0, 5.0))  # radius, from, to  # verify
SEAT = 8.6  # radius of the dark gap inside the ring  # verify
MESH = (8.0, 6.0, 4.6, 14.6)  # radius below, radius on top, from, to  # verify
ROUND = 1.4  # verify
WIRE, UPRIGHTS, ROWS = 0.16, 36, 9  # the few wires drawn of a much finer mesh
PIN, BELOW = 1.0, 3.4  # verify
HEATER_Y = 4.9  # verify
SIDE = (3.3, 3.4)  # x, y of the four signal pins  # verify

_RING = metal("#C3C5C8")
_MESH = srgb("#8E9093", finish=Finish.METAL, roughness=0.65)
_WIRE = srgb("#B9BBBE", finish=Finish.METAL, roughness=0.5)
_DARK = plastic("#3A3B3D")
_TIN = tin()


def _strip(points):
    return bd.Face(bd.Wire.make_polygon([bd.Vector(*p) for p in points], close=True))


def _mesh():
    """The cap, and the wires that stand out of it: uprights, rings, and a grid on top."""
    low, high, z0, z1 = MESH
    cap = bd.Pos(0, 0, (z0 + z1) / 2.0) * bd.Cone(low, high, z1 - z0)
    cap = bd.fillet([e for e in cap.edges() if abs(e.center().Z - z1) < 0.01], ROUND)
    half = WIRE / 2.0

    def radius(z):
        return low + (high - low) * (z - z0) / (z1 - z0) + 0.1

    wires = []
    foot, head = z0, z1 - ROUND
    for k in range(UPRIGHTS):
        c, s = math.cos(2.0 * math.pi * k / UPRIGHTS), math.sin(2.0 * math.pi * k / UPRIGHTS)
        corners = ((foot, -half), (foot, half), (head, half), (head, -half))
        wires.append(_strip([(radius(z) * c - w * s, radius(z) * s + w * c, z) for z, w in corners]))
    for k in range(ROWS):
        z = z0 + 1.0 + k * (head - z0 - 1.0) / (ROWS - 1)
        turns = [2.0 * math.pi * n / UPRIGHTS for n in range(UPRIGHTS)]
        round_ = [(radius(z) * math.cos(t), radius(z) * math.sin(t)) for t in turns]
        for n in range(UPRIGHTS):
            one, two = round_[n - 1], round_[n]
            wires.append(_strip([(*one, z - half), (*two, z - half), (*two, z + half), (*one, z + half)]))
    reach = high - ROUND
    for k in range(-3, 4):
        at = k * reach / 3.5
        far = math.sqrt(reach**2 - at**2)
        wires.append(board.rect(at, 0, z1 + 0.02, WIRE, 2.0 * far))
        wires.append(board.rect(0, at, z1 + 0.02, 2.0 * far, WIRE))
    return [paint(cap, "mesh", _MESH), paint(bd.Compound(wires), "mesh-wires", _WIRE)]


def _ring():
    solid = None
    for r, z0, z1 in RING:
        piece = cyl_z(0, 0, z0, z1, r)
        solid = piece if solid is None else solid + piece
    solid -= cyl_z(0, 0, RING[1][2] - 0.8, RING[1][2] + 0.1, SEAT)
    return [
        paint(solid.clean(), "ring", _RING),
        paint(cyl_z(0, 0, RING[1][2] - 0.8, RING[1][2] - 0.6, SEAT - 0.05), "seat", _DARK),
    ]


def gas_sensor_mq2_element_anchors():
    x, y = SIDE
    ends = ((1, 0.0, -HEATER_Y, ()), (2, 0.0, HEATER_Y, ()), (3, -x, -y, ("pin-3b",)), (4, -x, y, ("pin-4b",)))
    return [glb.Anchor(lead, f"pin-{lead}", (px, py, -BELOW), also=also) for lead, px, py, also in ends]


def gas_sensor_mq2_element_shape():
    x, y = SIDE
    children = [*_ring(), *_mesh()]
    pins = (("pin-1", 0.0, -HEATER_Y), ("pin-2", 0.0, HEATER_Y), ("pin-3", -x, -y), ("pin-4", -x, y))
    twins = (("pin-3b", x, -y), ("pin-4b", x, y))
    children += [paint(tht.round_lead(px, py, -BELOW, 0.0, PIN), name, _TIN) for name, px, py in (*pins, *twins)]
    return bd.Compound(children=children, label="gas_sensor_mq2_element")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        gas_sensor_mq2_element_shape(), "gas-sensor-mq2-element", gas_sensor_mq2_element_anchors(), Path(sys.argv[1])
    )
