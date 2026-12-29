# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The common blue 16x2 character LCD with an FC-113 style PCF8574 I2C backpack:
the backpack board, SOIC-16 PCF8574 IC, backlight jumper block, A0-A2 solder
pads, and 16-pin riser header.

Part frame: z = 0 is the bench plane (underside of the backpack components),
centred on the 1602A panel in X and Y with the glass facing +Z and text top
toward +Y. The backpack PCB sits at z = 5.0 mm (top at z = 6.6 mm) under the
16-pin row along the top edge, and its 4-pin right-angle header sticks out
parallel to the PCB along -X for female jumper wires. The 1602A panel mounts
above the backpack at z = 10.5 mm.

The backpack's print is on its components' side, underneath, as photos of the FC-113 show it:
GND, VCC, SDA and SCL beside the header's pins, A0 to A2 under their pads, LED at the jumper,
POWER, FC-113 and 16 at the end of the pin row.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import copper, plastic, tin
from cad.geom import box

BACKPACK_W = 42.0
BACKPACK_H = 19.0
PCB_T = 1.6
BACKPACK_X = -13.5
BACKPACK_Y = 7.5
BACKPACK_Z = 5.0
PANEL_Z = 10.5

PIN_NAMES = ("GND", "VCC", "SDA", "SCL")  # leads 1 to 4, from +Y
PIN_Y = tuple(6.5 + (2.5 - lead) * 2.54 for lead in range(1, 5))  # as part.jsonc places them
NAME_X = -27.5  # between the header and the contrast trimmer

_WHITE = plastic("#E6E8EA")
_CERAMIC = plastic("#B58A5A")
_BLACK_PCB = plastic("#16181C")
_IC = plastic("#1F2126")
_PLASTIC = plastic("#1A1A1A")
_TIN = tin()
_COPPER = copper()


def _backpack():
    z0 = BACKPACK_Z
    z_top = z0 + PCB_T
    children = [
        # Black FC-113 backpack PCB under the 1602A top edge.
        paint(box(BACKPACK_X, BACKPACK_Y, z0 + PCB_T / 2.0, BACKPACK_W, BACKPACK_H, PCB_T), "backpack", _BLACK_PCB),
        # PCF8574T SOIC-16 package on the underside of the backpack.
        paint(box(-12.5, 6.5, z0 - 1.15, 10.3, 7.5, 2.3), "pcf8574", _IC),
        # 2-pin backlight jumper block + shunt on the right end, resting on z = 0.
        paint(box(5.0, 6.5, z0 / 2.0, 2.6, 5.2, z0), "backlight-jumper", _PLASTIC),
        # A0, A1, A2 address solder jumper pads on the underside.
        paint(box(-22.5, 1.0, z0 - 0.05, 5.5, 1.8, 0.1), "addr-pads", _COPPER),
        # 16-pin black riser strip linking the backpack up to the 1602A panel.
        paint(box(-12.95, 15.5, (z_top + PANEL_Z) / 2.0, 40.64, 2.54, PANEL_Z - z_top), "riser", _PLASTIC),
    ]
    # SOIC-16 gull-wing lead rows (visual detail).
    for k in range(8):
        lx = -12.5 + (k - 3.5) * 1.27
        for sy in (-1, 1):
            lead = box(lx, 6.5 + sy * 4.5, z0 - 0.25, 0.45, 1.5, 0.5)
            children.append(paint(lead, f"ic-pin-{k}-{sy}", _TIN))
    words = []
    for y, name in zip(PIN_Y, PIN_NAMES, strict=True):
        words += mark.lines(-NAME_X, y, 0.0, name, 1.1, fit=2.2)
    words += mark.lines(22.5, -0.9, 0.0, "A0 A1 A2", 1.0, fit=6.0)
    words += mark.lines(5.0, 12.0, 0.0, "LED", 1.2)
    words += mark.lines(9.5, 0.2, 0.0, "POWER", 1.2)
    words += mark.lines(16.0, -0.9, 0.0, "FC-113", 1.0)
    words += mark.lines(-4.5, 13.0, 0.0, "16", 1.4)
    children.append(paint(board.under(words, z0), "back-print", _WHITE))
    small = [box(x, y, z0 - 0.3, 1.6, 0.8, 0.6) for x in (-4.0, -1.0) for y in (3.2, 5.4, 7.6, 9.8)]
    children.append(paint(bd.Compound(small), "ceramics", _CERAMIC))
    return bd.Compound(children=children, label="lcd1602_i2c")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(_backpack(), "lcd1602-i2c", None, Path(sys.argv[1]))
