# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""HC-SR04 ultrasonic distance sensor module, four-pin 2.54 mm header at the bottom.

Part frame: the 4-pin header plastic's underside (the seating plane) sits on z = 0,
the blue PCB stands vertically up +Z from z = 2.54 mm, centred on the Z axis, and
the two ultrasonic transducers face -Y. Seen from the transducer face (-Y looking
+Y), lead 1 (VCC) is at -X and lead 4 (GND) is at +X on 2.54 mm pitch: VCC, TRIG,
ECHO, GND (`lead-1` to `lead-4`), matching the ElecFreaks datasheet p. 2 photo and
Cytron User's Manual V1.0 §3.0 p. 5.

Envelope dimensions follow ElecFreaks p. 1 and Cytron V1.0 §1.0 p. 3 (45 x 20 x 15 mm):
PCB 45.0 mm wide x 20.0 mm tall x 1.6 mm thick, two 16.0 mm diameter transducer cans
spaced 26.0 mm centre-to-centre projecting 12.0 mm forward from the PCB, a 4.000 MHz
crystal at top centre, four corner mounting holes (40.0 x 16.0 mm pitch), and three
SOIC packages on the back (+Y face).
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, header, paint
from cad.color import gold, metal, plastic, tin
from cad.geom import box, fuse
from cad.mark import print_face

PCB_W = 45.0  # ElecFreaks p. 1, Cytron V1.0 p. 3
PCB_H = 20.0  # ElecFreaks p. 1, Cytron V1.0 p. 3
PCB_T = 1.6  # standard FR-4  # verify
BOARD_Z = header.PLASTIC  # 2.54 mm header plastic sits on z = 0

HOLE_D = 1.8  # verify, corner mounting holes
HOLE_RING_OD = 2.6  # verify
HOLE_RING_T = 0.04
HOLE_X = 20.0  # Cytron V1.0 p. 5 mechanical drawing (40 mm span)
HOLE_Z_OFF = 2.0  # verify

CAN_R = 8.0  # 16 mm diameter standard 40 kHz transducer  # verify
CAN_INNER_R = 7.0  # verify
CAN_DEPTH = 12.0  # 12.0 + 1.6 PCB + 1.4 rear ICs = 15.0 mm total depth  # verify
CAN_RECESS = 1.0  # verify
CAN_X = 13.0  # 26 mm centre-to-centre spacing  # verify
CAN_Z = BOARD_Z + PCB_H / 2.0
GRILLE = (2.0, 0.35, 0.6)  # pitch, wire, behind the can's mouth  # verify

XTAL_L = 10.5  # HC-49/US 4.000 MHz crystal  # verify
XTAL_H = 3.6  # verify
XTAL_D = 3.2  # verify
XTAL_Z = BOARD_Z + PCB_H - 2.6  # verify

PIN_BELOW = header.PIN_BELOW  # 8.0 mm below seating plane
PIN_PAD_TOP = BOARD_Z + 1.8  # solder tail reaching bottom PCB pads  # verify

_PCB = plastic("#164A8A")
_BLACK = plastic("#1A1A1A")
_MESH = plastic("#23262B", roughness=0.75)
_SILK = plastic("#F0F0EC")
_ALU = metal("#CFD3D8")
_WIRE = plastic("#6E747C", roughness=0.4)
_TIN = tin()
_GOLD = gold()


def _x(lead: int) -> float:
    return (lead - 2.5) * header.PITCH


def _cyl_y(cx: float, cy0: float, cy1: float, cz: float, radius: float):
    """Cylinder along the Y axis from cy0 to cy1 (cy0 < cy1)."""
    length = cy1 - cy0
    return bd.Pos(cx, (cy0 + cy1) / 2.0, cz) * bd.Rot(90, 0, 0) * bd.Cylinder(radius, length)


def _pcb():
    z0, z1 = BOARD_Z, BOARD_Z + PCB_H
    pcb = box(0, 0, z0 + PCB_H / 2.0, PCB_W, PCB_T, PCB_H)
    rings = []
    for sx in (-1.0, 1.0):
        for sz in (z0 + HOLE_Z_OFF, z1 - HOLE_Z_OFF):
            x = sx * HOLE_X
            pcb -= _cyl_y(x, -PCB_T, PCB_T, sz, HOLE_D / 2.0)
            y_front = -PCB_T / 2.0
            ring = _cyl_y(x, y_front - HOLE_RING_T, y_front, sz, HOLE_RING_OD / 2.0)
            ring -= _cyl_y(x, y_front - HOLE_RING_T - 0.1, y_front + 0.1, sz, HOLE_D / 2.0)
            rings.append(ring)
    return [paint(pcb.clean(), "pcb", _PCB), paint(fuse(rings), "mounting-rings", _GOLD)]


def _grille(cx, y):
    """The wires across one can's mouth, crossing at 45 degrees, as flat strips facing -Y."""
    pitch, wire, _ = GRILLE
    reach = int(CAN_INNER_R / pitch)
    strips = []
    for turn, deep in ((45.0, 0.0), (-45.0, 0.05)):
        c, s = math.cos(math.radians(turn)), math.sin(math.radians(turn))
        for k in range(-reach, reach + 1):
            off = k * pitch
            half = math.sqrt(CAN_INNER_R**2 - off**2)
            ends = ((-half, -wire / 2.0), (half, -wire / 2.0), (half, wire / 2.0), (-half, wire / 2.0))
            points = [bd.Vector(cx + u * c - (off + v) * s, y + deep, CAN_Z + u * s + (off + v) * c) for u, v in ends]
            strips.append(bd.Face(bd.Wire.make_polygon(points, close=True)))
    return strips


def _transducers():
    y_pcb = -PCB_T / 2.0
    y_tip = y_pcb - CAN_DEPTH
    shells = []
    meshes = []
    wires = []
    for sx in (-1.0, 1.0):
        cx = sx * CAN_X
        outer = _cyl_y(cx, y_tip, y_pcb, CAN_Z, CAN_R)
        recess = _cyl_y(cx, y_tip - 0.1, y_tip + CAN_RECESS, CAN_Z, CAN_INNER_R)
        shells.append((outer - recess).clean())
        meshes.append(_cyl_y(cx, y_tip + CAN_RECESS - 0.15, y_tip + CAN_RECESS + 0.05, CAN_Z, CAN_INNER_R))
        wires += _grille(cx, y_tip + GRILLE[2])
    return [
        paint(fuse(shells), "transducers", _ALU),
        paint(fuse(meshes), "meshes", _MESH),
        paint(bd.Compound(wires), "grilles", _WIRE),
    ]


def _crystal():
    y_pcb = -PCB_T / 2.0
    r = XTAL_H / 2.0
    straight = XTAL_L - XTAL_H
    body = (
        box(0, y_pcb - XTAL_D / 2.0, XTAL_Z, straight, XTAL_D, XTAL_H)
        + _cyl_y(-straight / 2.0, y_pcb - XTAL_D, y_pcb, XTAL_Z, r)
        + _cyl_y(straight / 2.0, y_pcb - XTAL_D, y_pcb, XTAL_Z, r)
    )
    return [paint(body.clean(), "crystal", _ALU)]


def _rear_ics():
    y_back = PCB_T / 2.0
    # Three SOIC-14/16 packages on the rear (+Y) face of the PCB, matching Cytron V1.0 p. 5.
    ic_depth = 1.4  # verify
    ics = [
        box(-13.0, y_back + ic_depth / 2.0, CAN_Z, 8.7, ic_depth, 3.9),
        box(0.0, y_back + ic_depth / 2.0, CAN_Z, 9.9, ic_depth, 3.9),
        box(13.0, y_back + ic_depth / 2.0, CAN_Z, 8.7, ic_depth, 3.9),
    ]
    return [paint(fuse(ics), "rear-ics", _BLACK)]


def _header():
    children = []
    for lead in range(1, 5):
        x = _x(lead)
        children.append(
            paint(
                box(x, 0, header.PLASTIC / 2.0, header.PITCH, header.PITCH, header.PLASTIC),
                f"housing-{lead}",
                _BLACK,
            )
        )
        pin_h = PIN_PAD_TOP + PIN_BELOW
        pin_cz = (PIN_PAD_TOP - PIN_BELOW) / 2.0
        children.append(paint(box(x, 0, pin_cz, header.PIN, header.PIN, pin_h), f"lead-{lead}", _TIN))
    return children


def _markings():
    # Front PCB face sits at y = -PCB_T / 2.0, facing -Y.
    # Rotate +Z plane by +90 deg about X so local +Z points to -Y and local +Y points to +Z.
    face = bd.Pos(0, -PCB_T / 2.0 - 0.02, 0) * bd.Rot(90, 0, 0)
    children = [
        paint(face * print_face(0.0, BOARD_Z + 11.4, 0.0, "HC-SR04", 2.0), "mark-title", _SILK),
        paint(face * print_face(-17.8, BOARD_Z + 1.5, 0.0, "T", 1.8), "mark-t", _SILK),
        paint(face * print_face(17.8, BOARD_Z + 1.5, 0.0, "R", 1.8), "mark-r", _SILK),
    ]
    for lead, label in enumerate(("VCC", "Trig", "Echo", "GND"), 1):
        children.append(
            paint(
                face * print_face(_x(lead), BOARD_Z + 5.2, 0.0, label, 1.3, rotation=90.0),
                f"mark-pin-{lead}",
                _SILK,
            )
        )
    return children


def hc_sr04_anchors():
    return [
        glb.Anchor(lead, f"lead-{lead}", (_x(lead), 0.0, -PIN_BELOW), also=(f"housing-{lead}",)) for lead in range(1, 5)
    ]


def hc_sr04_shape():
    children = []
    children.extend(_pcb())
    children.extend(_transducers())
    children.extend(_crystal())
    children.extend(_rear_ics())
    children.extend(_header())
    children.extend(_markings())
    return bd.Compound(children=children, label="hc_sr04")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(hc_sr04_shape(), "hc-sr04", hc_sr04_anchors(), Path(sys.argv[1]))
