# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""KY-023 2-axis thumb joystick breakout module (Joy-IT COM-KY023JM).

Part frame: PCB lies flat on z = 0, centred on X = 0, Y = 0. Dimensions from
Joy-IT COM-KY023JM datasheet (34 x 39 x 26 mm overall including header pins and
thumbstick cap): PCB 34.0 x 26.0 x 1.6 mm with four 3.0 mm corner mounting holes,
metal gimbal housing (16 x 16 x 11.5 mm), and a 1x5 right-angle
2.54 mm header at the -X edge pointing along -X:
lead 1 (GND), lead 2 (VCC / +5V), lead 3 (VRX), lead 4 (VRY), lead 5 (SW).
The holes and the stick are where the Aus Electronics Direct drawing TA0051, page 3,
puts them: neither is centred on the board.

The names beside the header are what the board prints: GND and VCC are read off Joy-IT's photo,
and VRX, VRY and SW, which its stick hides, off SunFounder's top view of the common KY-023, which
prints +5V for VCC. "KY023" along the far edge is Joy-IT's. Joy-IT numbers the pins from SW, while
the lead numbers here count from GND, the same pins in the same places.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import plastic, steel, tin
from cad.geom import box, cyl_z, fuse
from cad.header import SOLDER, solder

PCB_L = 34.0
PCB_W = 26.0
PCB_T = 1.6
HOLES = tuple((x, y) for x in (-11.9, 14.3) for y in (-9.75, 10.15))
HOLE_R = 1.5

STICK = (0.1, 1.05)
GIMBAL_W = 16.0
GIMBAL_H = 11.5

PITCH = 2.54
PIN_W = 0.64
HDR_X_OUTER = -PCB_L / 2.0  # -17.0 mm
HDR_W = 2.54
PIN_Z = PCB_T + HDR_W / 2.0  # 2.87 mm
PIN_TIP_X = HDR_X_OUTER - 5.5  # -22.5 mm (~39.5 mm total length matching 39 mm)
PIN_BEND_X = HDR_X_OUTER + HDR_W + 0.8  # -13.66 mm

_PCB = plastic("#181A1E")
_METAL = steel("#B8BDC4")
_HOUSING = plastic("#1A1A1A")
_TIN = tin()
_WHITE = plastic("#F4F1E8")

NAMES = ("GND", "VCC", "VRX", "VRY", "SW")
NAME_X = -13.0  # each name starts beside the header, clear of where its pin goes down
# Where the legs of the two pots and the switch come through the board.
LEGS = (
    *((STICK[0] + dx, 10.45) for dx in (-2.54, 0.0, 2.54)),
    *((9.5, STICK[1] + dy) for dy in (-2.54, 0.0, 2.54)),
    (-1.9, -6.45),
    (2.1, -6.45),
)


def _pin_y(lead):
    # Lead 1 (+Y) = GND, 2 = VCC, 3 = VRX, 4 = VRY, 5 (-Y) = SW
    return (3.0 - lead) * PITCH


def joystick_ky023_anchors():
    return [
        glb.Anchor(
            lead,
            f"pin-{lead}",
            (PIN_TIP_X, _pin_y(lead), PIN_Z),
            axis=(-1.0, 0.0, 0.0),
            also=(f"housing-{lead}",),
        )
        for lead in range(1, 6)
    ]


def _pcb():
    pcb = box(0, 0, PCB_T / 2.0, PCB_L, PCB_W, PCB_T)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, -0.2, PCB_T + 0.2, HOLE_R)
    return pcb


def _mounting_rings():
    rings = []
    for x, y in HOLES:
        ring = cyl_z(x, y, PCB_T - 0.02, PCB_T + 0.04, HOLE_R + 0.9) - cyl_z(x, y, PCB_T - 0.1, PCB_T + 0.2, HOLE_R)
        rings.append(ring)
    return fuse(rings).clean()


def _print():
    z = PCB_T + 0.02
    words = []
    for lead, name in enumerate(NAMES, start=1):
        words += mark.lines(NAME_X, _pin_y(lead), z, name, 1.3, fit=3.2, start=0.0)
    words += mark.lines(15.5, 0.0, z, "KY023", 1.5, 270.0, fit=7.0)
    return bd.Compound(words)


def _joints():
    """The pad and solder round each leg of the pots and the switch."""
    cones = [face for x, y in LEGS for face in solder(x, y, PCB_T)]
    return bd.Compound(cones + [board.disc(x, y, PCB_T + 0.01, 0.85, 10) for x, y in LEGS])


def _gimbal():
    # Hollow metal gimbal cage sitting on the PCB top (z = PCB_T..PCB_T + GIMBAL_H).
    outer = box(*STICK, PCB_T + GIMBAL_H / 2.0, GIMBAL_W, GIMBAL_W, GIMBAL_H)
    inner = box(*STICK, PCB_T + GIMBAL_H / 2.0 + 1.0, GIMBAL_W - 2.4, GIMBAL_W - 2.4, GIMBAL_H)
    return outer - inner


def _ra_pin(y):
    back = PIN_BEND_X + PIN_W / 2.0
    horiz = box((PIN_TIP_X + back) / 2.0, y, PIN_Z, back - PIN_TIP_X, PIN_W, PIN_W)
    vert = box(PIN_BEND_X, y, PIN_Z / 2.0, PIN_W, PIN_W, PIN_Z)
    return fuse([horiz, vert]).clean()


def joystick_ky023_shape():
    children = [
        paint(_pcb(), "pcb", _PCB),
        paint(_mounting_rings(), "pads", _TIN),
        paint(_print(), "print", _WHITE),
        paint(_joints(), "solder", SOLDER),
        paint(_gimbal(), "gimbal", _METAL),
    ]
    for lead in range(1, 6):
        y = _pin_y(lead)
        children.append(
            paint(box(HDR_X_OUTER + HDR_W / 2.0, y, PIN_Z, HDR_W, PITCH, HDR_W), f"housing-{lead}", _HOUSING)
        )
        children.append(paint(_ra_pin(y), f"pin-{lead}", _TIN))
    return bd.Compound(children=children, label="joystick_ky023")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(joystick_ky023_shape(), "joystick-ky023", joystick_ky023_anchors(), Path(sys.argv[1]))
