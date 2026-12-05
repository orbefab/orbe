# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Guition JC3636K718, the round knob display, as its finished housing.

Part frame: the device stands on its base at z = 0, centred on the origin,
the screen up +Z, the base's ports toward -Y. The instructions give the
module as 66 x 66 x 26 mm: a round housing 66 across and 26 tall. From the
bottom up:

- the base, a black disc 12 tall (# verify). Its ports face -Y. Seen from
  -Y, left to right: the audio jack, the BOOT slot, USB-C in the middle with
  a row of 7 speaker holes under it, the microphone hole, and the slide
  switch. Their places and sizes are this model's own (# verify).
- the light band, a milky ring 2 tall and 0.45 thick (# verify), flush with
  the wall, over the 12 ring LEDs. The LEDs sit just behind it, tilted 35
  degrees up from facing straight out, so the viewer shows each one's glow
  through it from the side and from above. On the real base they sit on the
  base board under a light guide.
- the turning ring, 12 tall (# verify), its wall cut in 22 ridges that
  slope down to the right at about 40 degrees (# verify). Its flat top is a
  metal rim about 5 wide around the 55.0 mm cover glass, the LCD module's
  cover glass diameter. The glass sits 0.74 below the rim.

Inside, the main board is a 51 mm disc whose top is at 20.6 and the base
board's top is at 14, where the board's parts are placed (# verify).
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import Finish, nickel, plastic, srgb
from cad.geom import box, cyl_z, fuse

HOUSING_D = 66.0  # instructions, module size 66 x 66 x 26
HEIGHT = 26.0  # instructions
R = HOUSING_D / 2.0
BASE_H = 12.0  # verify
BAND_H = 2.0  # verify
RING_Z = BASE_H + BAND_H
GLASS_D = 55.0  # LCD module drawing, cover glass
LCD_D = 49.6  # the ST77916 part's outline
GLASS_TOP = 25.26  # the ST77916 part's glass: placed at 22.9, 2.36 tall
GLASS_T = 1.0  # verify
RIM_CHAMFER = 0.4  # verify
EDGE_CHAMFER = 1.0  # verify
RIDGES = 22  # verify
RIDGE_DEPTH = 0.9  # verify
RIDGE_DROP = 2.5  # degrees of each ridge's steep face, verify
RIDGE_SLOPE = 40.0  # degrees from horizontal, verify
BAND_OUT = R - 0.1  # flush with the wall, verify
BAND_IN = 32.45  # verify
CORE_R = 31.5  # the LEDs' pads sit on it, verify
PCB_R = 25.5  # verify
PCB_Z = (19.0, 20.6)  # verify

# Ports on the base's wall: the angle from -Y toward +X in degrees, the
# height of the centre, and the size (# verify all).
JACK = (-74.0, 8.1, 3.6)  # angle, z, diameter
BOOT = (-29.0, 7.4, 2.8, 1.1)  # angle, z, width, height
USB = (0.0, 7.0, 9.0, 3.3)  # USB-C receptacle opening 8.94 x 3.26
SPEAKER = (3.6, 2.5, 1.2, 7)  # z, pitch along the wall, diameter, count
MIC = (42.0, 7.9, 1.0)
SWITCH = (76.0, 8.5, 4.0, 1.6)  # angle, z, slot width, slot height

_BASE = plastic("#1C1D20")
_BAND = plastic("#F2EFE6", alpha=0.3, roughness=0.6)
_CORE = plastic("#ECEAE4")
_RING = srgb("#55585E", finish=Finish.METAL, roughness=0.6)
_GLASS = plastic("#0B0B0C")  # the ST77916 part's mask, so the border reads as one
_PCB = plastic("#1A1A1A")
_TONGUE = plastic("#0A0A0B")
_NICKEL = nickel("#C9CCD1")


def _y_cyl(x, z, y0, y1, radius):
    """A cylinder along Y from y0 to y1."""
    return bd.Pos(x, (y0 + y1) / 2.0, z) * bd.Rot(90, 0, 0) * bd.Cylinder(radius, y1 - y0)


def _y_slot(x, z, y0, y1, width, height):
    """A stadium along Y from y0 to y1, `width` along X and `height` along Z."""
    r = height / 2.0
    half = (width - height) / 2.0
    return fuse(
        [
            box(x, (y0 + y1) / 2.0, z, width - height, y1 - y0, height),
            _y_cyl(x - half, z, y0, y1, r),
            _y_cyl(x + half, z, y0, y1, r),
        ]
    )


def _at(angle, shape):
    """`shape`, drawn on the -Y side of the wall, turned to `angle` from -Y toward +X."""
    return bd.Rot(0, 0, angle) * shape


def _base():
    base = cyl_z(0, 0, 0, BASE_H, R)
    base = bd.fillet(base.edges().group_by(bd.Axis.Z)[0], 0.8)
    out, cuts, adds = -R - 1.0, [], []

    angle, z, d = JACK
    cuts.append(_at(angle, _y_cyl(0, z, out, -R + 5.0, d / 2.0)))
    angle, z, w, h = BOOT
    cuts.append(_at(angle, _y_slot(0, z, out, -R + 2.0, w, h)))
    angle, z, d = MIC
    cuts.append(_at(angle, _y_cyl(0, z, out, -R + 2.0, d / 2.0)))

    z, pitch, d, count = SPEAKER
    step = math.degrees(pitch / R)
    for n in range(count):
        cuts.append(_at((n - (count - 1) / 2.0) * step, _y_cyl(0, z, out, -R + 1.5, d / 2.0)))

    angle, z, w, h = USB
    depth = -R + 3.5
    cuts.append(_at(angle, _y_slot(0, z, out, depth, w, h)))
    shell = _y_slot(0, z, -R + 0.5, depth, w, h) - _y_slot(0, z, -R, depth - 0.3, w - 0.6, h - 0.6)
    tongue = box(0, (-R + 1.6 + depth) / 2.0, z, 6.6, depth - (-R + 1.6), 0.7)
    adds.append(("usb", _at(angle, shell), _NICKEL))
    adds.append(("usb-tongue", _at(angle, tongue), _TONGUE))

    angle, z, w, h = SWITCH
    cuts.append(_at(angle, box(0, -R + 0.5, z, w, 3.0, h)))
    adds.append(("switch", _at(angle, box(0.6, -R + 0.1, z, 1.4, 1.8, 1.0)), _NICKEL))

    for cut in cuts:
        base = base - cut
    return base, adds


def _ridge_section(z, turn):
    """The ring's outline at height `z`: a sawtooth of RIDGES ramps, turned by `turn` degrees."""
    points = []
    pitch = 360.0 / RIDGES
    for n in range(RIDGES):
        for angle, radius in ((n * pitch, R - RIDGE_DEPTH), ((n + 1) * pitch - RIDGE_DROP, R)):
            a = math.radians(angle + turn)
            points.append(bd.Vector(radius * math.cos(a), radius * math.sin(a), z))
    return bd.Wire.make_polygon(points, close=True)


def _ring():
    height = HEIGHT - RING_Z
    # A ridge climbing at RIDGE_SLOPE runs height / tan(slope) around the wall. Seen from
    # outside it slopes down to the right, so it turns clockwise as it rises.
    twist = -math.degrees(height / math.tan(math.radians(RIDGE_SLOPE)) / R)
    section = bd.Face(_ridge_section(RING_Z, 0.0))
    ridged = bd.Solid.extrude_linear_with_rotation(section, (0, 0, RING_Z), (0, 0, height), twist)
    # The outer top edge is chamfered, so the ridges end on a cone below the flat rim.
    cone_at = bd.Plane.XY.offset(HEIGHT - EDGE_CHAMFER - 1.0)
    cone = bd.Solid.make_cone(R + 1.0, R - EDGE_CHAMFER, EDGE_CHAMFER + 1.0, cone_at)
    envelope = cyl_z(0, 0, RING_Z, HEIGHT - EDGE_CHAMFER, R + 1.0) + cone
    ring = ridged & envelope
    opening = GLASS_D / 2.0
    ring = ring - cyl_z(0, 0, RING_Z - 1.0, HEIGHT + 1.0, opening)
    lip_at = bd.Plane.XY.offset(HEIGHT - RIM_CHAMFER)
    lip = bd.Solid.make_cone(opening, opening + RIM_CHAMFER + 1.0, RIM_CHAMFER + 1.0, lip_at)
    return ring - lip


def jc3636k718_shape():
    base, adds = _base()
    band = cyl_z(0, 0, BASE_H, RING_Z, BAND_OUT) - cyl_z(0, 0, BASE_H, RING_Z, BAND_IN)
    core = cyl_z(0, 0, BASE_H, RING_Z, CORE_R)
    glass = cyl_z(0, 0, GLASS_TOP - GLASS_T, GLASS_TOP, GLASS_D / 2.0) - cyl_z(
        0, 0, GLASS_TOP - GLASS_T - 1.0, GLASS_TOP + 1.0, LCD_D / 2.0
    )
    pcb = cyl_z(0, 0, PCB_Z[0], PCB_Z[1], PCB_R)
    children = [
        paint(base, "base", _BASE),
        paint(band, "band", _BAND),
        paint(core, "core", _CORE),
        paint(_ring(), "ring", _RING),
        paint(glass, "cover-glass", _GLASS),
        paint(pcb, "pcb", _PCB),
    ]
    children += [paint(shape, name, surface) for name, shape, surface in adds]
    return bd.Compound(children=children, label="jc3636k718")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(jc3636k718_shape(), "jc3636k718", None, Path(sys.argv[1]))
