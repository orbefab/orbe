# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Yellow 1:48 TT DC geared motor with a 65 mm yellow-rim robot wheel.

Part frame: z = 0 is the table surface under the 65 mm rubber tire, so the axle
sits at z = 32.5 mm along Y at x = 0. The yellow gearbox body extends along -X
from the front snout toward the 130-size silver motor can at -X. The 65 mm
wheel is fitted on the +Y side of the white double-flat output shaft, and the
free shaft end protrudes on -Y. Two leadwires (lead 1 +, red; lead 2 -, black)
leave the motor's rear solder tabs and drop neatly to the table at -X, where
each ends in a tinned tip pointing -X.

Body envelope (70 x 22 x 18 mm), double-flat shaft (5.4 mm / 3.66 mm) and 65 mm
wheel (26 mm wide) from Adafruit product 3777 / DG01D drawings and seller photos
(`# verify` on minor styling details).
"""

import math
import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import copper, nickel, plastic, tin
from cad.geom import box, fillet_polyline

# Wheel and axle height
WHEEL_R = 32.5  # 65 mm outer diameter
WHEEL_W = 26.0
RIM_R = 25.0  # yellow rim outer radius  # verify
AXLE_Z = WHEEL_R

# Yellow gearbox housing (aligned along X, shaft at x = 0)
GB_W = 18.8  # along Y
GB_H = 22.5  # along Z
GB_X_FRONT = 12.0  # snout reaches +12 mm ahead of shaft  # verify
GB_X_BACK = -35.0  # back of yellow gearbox where 130 can mounts  # verify
GB_L = GB_X_FRONT - GB_X_BACK  # 47 mm
GB_XC = (GB_X_FRONT + GB_X_BACK) / 2.0

# 130-size DC motor can at rear of gearbox (-X)
CAN_L = 23.0  # total length ~70 mm (47 + 23)
CAN_H = 20.0
CAN_W = 15.2
CAN_X0 = GB_X_BACK - CAN_L
CAP_L = 3.5

# White double-flat output shaft along Y
SHAFT_R = 2.7  # 5.4 mm major diameter
SHAFT_FLAT = 3.66  # minor flat-to-flat thickness
SHAFT_OUT = 9.0  # protrusion on each side of gearbox  # verify

# Leadwires leaving rear cap down to z = 0.5 mm at -X
WIRE_D = 1.0  # verify
STRIP = 2.5
TIP_GAP = 2.54
RUN_X = CAN_X0 - 16.0

_YELLOW = plastic("#F0C219", roughness=0.4)
_RIM = plastic("#F5CA24", roughness=0.38)
_TIRE = plastic("#1C1D20", roughness=0.78)
_SHAFT = plastic("#EBECE8", roughness=0.45)
_CAN = nickel("#C2C6CC")
_CAP = plastic("#E4E2DC", roughness=0.5)
_TAB = copper("#C89B54")
_WIRES = (plastic("#C8231E"), plastic("#1A1A1A"))
_TIN = tin()


def _y_cyl(x, y0, y1, z, radius):
    return bd.Pos(x, (y0 + y1) / 2.0, z) * bd.Rot(90, 0, 0) * bd.Cylinder(radius, y1 - y0)


def _tip_y(lead):
    return -TIP_GAP / 2.0 if lead == 1 else TIP_GAP / 2.0


def _tip_x():
    return RUN_X - STRIP


def gear_motor_tt_anchors():
    return [
        glb.Anchor(lead, f"lead-{lead}", (_tip_x(), _tip_y(lead), WIRE_D / 2.0), axis=(-1.0, 0.0, 0.0))
        for lead in (1, 2)
    ]


def _gearbox():
    # Main yellow rectangular housing with rounded front snout and two M3 mounting holes
    main = box(GB_XC - 2.0, 0.0, AXLE_Z, GB_L - 4.0, GB_W, GB_H)
    snout = _y_cyl(GB_X_FRONT - 6.0, -GB_W / 2.0, GB_W / 2.0, AXLE_Z, GB_H / 2.0)
    # Raised axle boss rings on both sides
    boss = _y_cyl(0.0, -GB_W / 2.0 - 1.2, GB_W / 2.0 + 1.2, AXLE_Z, 5.2)
    # Rear collar holding the 130 motor can
    collar = box(GB_X_BACK - 1.5, 0.0, AXLE_Z, 3.0, GB_W - 1.5, GB_H - 1.0)
    body = (main + snout + boss + collar).clean()
    # Two Ø3.2 mm mounting holes through the gearbox along Y
    for hx, hz in ((-11.0, AXLE_Z + 8.5), (-11.0, AXLE_Z - 8.5)):
        body = body - _y_cyl(hx, -GB_W / 2.0 - 2.0, GB_W / 2.0 + 2.0, hz, 1.6)
    return paint(body, "gearbox", _YELLOW)


def _motor_can():
    # 130-size brushed motor can (flattened sides along Y) + white rear plastic end cap + brass tabs
    can_len = CAN_L - CAP_L
    can_xc = GB_X_BACK - can_len / 2.0
    cyl = bd.Pos(can_xc, 0.0, AXLE_Z) * bd.Rot(0, 90, 0) * bd.Cylinder(CAN_H / 2.0, can_len)
    flats = box(can_xc, 0.0, AXLE_Z, can_len + 1.0, CAN_W, CAN_H + 1.0)
    can = cyl.intersect(flats).solids()[0]

    cap_xc = CAN_X0 + CAP_L / 2.0
    cap_cyl = bd.Pos(cap_xc, 0.0, AXLE_Z) * bd.Rot(0, 90, 0) * bd.Cylinder(CAN_H / 2.0 - 0.3, CAP_L)
    cap = cap_cyl.intersect(box(cap_xc, 0.0, AXLE_Z, CAP_L + 1.0, CAN_W - 0.4, CAN_H + 1.0)).solids()[0]

    tabs = [box(CAN_X0 - 1.8, sy * 3.8, AXLE_Z, 3.6, 0.5, 2.6) for sy in (-1.0, 1.0)]
    return [
        paint(can, "can", _CAN),
        paint(cap, "cap", _CAP),
        paint(bd.Compound(tabs), "tabs", _TAB),
    ]


def _shaft():
    # White double-flat output shaft protruding out both sides of the gearbox
    y0 = -GB_W / 2.0 - SHAFT_OUT
    y1 = GB_W / 2.0 + SHAFT_OUT + 4.0
    cyl = _y_cyl(0.0, y0, y1, AXLE_Z, SHAFT_R)
    slab = box(0.0, (y0 + y1) / 2.0, AXLE_Z, SHAFT_FLAT, y1 - y0 + 1.0, SHAFT_R * 2.2)
    return paint(cyl.intersect(slab).solids()[0], "shaft", _SHAFT)


def _wheel():
    # 65 mm black rubber tire + yellow 5-spoke rim mounted on the +Y shaft
    y_in = GB_W / 2.0 + 3.0
    y_out = y_in + WHEEL_W
    yc = (y_in + y_out) / 2.0

    # Black rubber tire ring with 16 shallow tread lugs around the outside
    outer = _y_cyl(0.0, y_in, y_out, AXLE_Z, WHEEL_R - 0.7)
    inner = _y_cyl(0.0, y_in - 0.5, y_out + 0.5, AXLE_Z, RIM_R - 0.5)
    tire = outer - inner
    lugs = []
    for k in range(16):
        ang = k * 2.0 * math.pi / 16.0
        lx = (WHEEL_R - 0.75) * math.cos(ang)
        lz = AXLE_Z + (WHEEL_R - 0.75) * math.sin(ang)
        lug = bd.Pos(lx, yc, lz) * bd.Rot(0, -math.degrees(ang), 0) * box(0.0, 0.0, 0.0, 1.3, WHEEL_W - 1.2, 4.2)
        lugs.append(lug)
    tire_all = bd.Compound([tire, *lugs])

    # Yellow plastic rim: outer hoop, recessed center hub, and 5 radial spokes
    hoop = _y_cyl(0.0, y_in + 1.0, y_out - 1.0, AXLE_Z, RIM_R) - _y_cyl(0.0, y_in, y_out, AXLE_Z, RIM_R - 3.2)
    hub = _y_cyl(0.0, y_in + 2.0, y_out - 3.5, AXLE_Z, 7.2)
    spokes = []
    for k in range(5):
        ang = k * 2.0 * math.pi / 5.0
        rx = 14.0 * math.cos(ang)
        rz = AXLE_Z + 14.0 * math.sin(ang)
        spoke = bd.Pos(rx, yc - 0.5, rz) * bd.Rot(0, -math.degrees(ang), 0) * box(0.0, 0.0, 0.0, 18.0, 5.0, 4.6)
        spokes.append(spoke)
    rim = hoop + hub
    for s in spokes:
        rim = rim + s
    return [paint(tire_all, "tire", _TIRE), paint(rim.clean(), "rim", _RIM)]


def _wire(lead):
    y_exit = -3.8 if lead == 1 else 3.8
    y_tip = _tip_y(lead)
    low = WIRE_D / 2.0
    points = [
        (CAN_X0 - 2.5, y_exit, AXLE_Z),
        (CAN_X0 - 7.0, y_exit, AXLE_Z),
        (CAN_X0 - 11.0, y_tip, low),
        (RUN_X, y_tip, low),
    ]
    path = fillet_polyline(points, radius=2.5)
    plane = bd.Plane(origin=path @ 0, z_dir=path % 0)
    insulation = bd.sweep(plane * bd.Circle(WIRE_D / 2.0), path)
    tip = bd.Pos(RUN_X - STRIP / 2.0, y_tip, low) * bd.Rot(0, 90, 0) * bd.Cylinder(WIRE_D * 0.35, STRIP)
    return [
        paint(insulation, f"wire-{lead}", _WIRES[lead - 1]),
        paint(tip, f"lead-{lead}", _TIN),
    ]


def gear_motor_tt_shape():
    return bd.Compound(
        children=[
            _gearbox(),
            *_motor_can(),
            _shaft(),
            *_wheel(),
            *_wire(1),
            *_wire(2),
        ],
        label="gear_motor_tt",
    )


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        gear_motor_tt_shape(),
        "gear-motor-tt",
        gear_motor_tt_anchors(),
        Path(sys.argv[1]),
    )
