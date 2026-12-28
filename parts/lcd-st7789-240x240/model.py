# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The Waveshare 1.3inch LCD Module, a 240 x 240 ST7789 module: the bare board.

Part frame: the header plastic's underside is z = 0, so the board's
underside is at z = PLASTIC and its top at PLASTIC + PCB_T. The outline is
the wiki's 45 x 31 mm, here 31 mm across and 45 mm down, centred on the
origin, the header edge at -Y. The panel and the header are their own models.

The wiki gives no hole positions or sizes, so the four holes are this
model's own (# verify).

The print, the flex with its slot and the places of the parts on the back
are read off Waveshare's photos of the module, front and back. It prints the
pin names on the back only, once by the header's holes and once by the PH2.0
connector, which is not drawn. Its logo is left out.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import plastic, tin
from cad.geom import box, cyl_z
from cad.header import PITCH, PLASTIC, SOLDER, solder

BOARD_W = 31.0  # Waveshare 1.3inch LCD Module wiki, dimension 45 x 31 mm
BOARD_H = 45.0
PCB_T = 1.6  # verify
BOARD_Z = PLASTIC
HOLE_D = 2.0  # verify
HOLE_IN = 2.0  # verify
HOLES = tuple((sx * (BOARD_W / 2.0 - HOLE_IN), sy * (BOARD_H / 2.0 - HOLE_IN)) for sx in (-1, 1) for sy in (-1, 1))

TOP = BOARD_Z + PCB_T
HEADER_Y = -21.2  # part.jsonc places the header here
PINS = tuple((k - 3.5) * PITCH for k in range(8))  # pin 1, VCC, at -X
NAMES = ("VCC", "GND", "DIN", "CLK", "CS", "DC", "RST", "BL")
PANEL_EDGE = -10.6  # the panel's lower edge, as part.jsonc places it
SLOT_Y = -14.4  # verify: the slot the panel's flex passes through, from the photos
SLOT = (19.0, 1.4)  # verify
CONNECTOR_NAME_V = 10.3  # verify: where the names by the connector begin

_BLUE = plastic("#1D4E9E")
_COPPER_BLUE = plastic("#163F80")
_WHITE = plastic("#F4F1E8")
_FLEX = plastic("#C9822B")
_RIBBON = plastic("#141416")


def _board():
    z0, thick = BOARD_Z, PCB_T
    pcb = box(0, 0, z0 + thick / 2.0, BOARD_W, BOARD_H, thick)
    pcb -= box(0, SLOT_Y, z0 + thick / 2.0, SLOT[0], SLOT[1], thick + 1.0)
    for x, y in HOLES:
        pcb -= cyl_z(x, y, z0 - 0.4, z0 + thick + 0.4, HOLE_D / 2.0)
    return paint(pcb, "pcb", _BLUE)


def _front():
    pads, joints = [], []
    for x, y in HOLES:
        pads += board.ring(x, y, TOP + 0.03, HOLE_D / 2.0, 1.9, 14)
    for x in PINS:
        pads += board.ring(x, HEADER_Y, TOP + 0.04, 0.5, 0.95, 12)
        joints += solder(x, HEADER_Y, TOP)
    title = mark.lines(0.0, 20.6, TOP + 0.02, "1.3inch LCD Module", 1.5, 180.0, fit=19.0)
    # The flex leaves the panel as a dark ribbon, over the tail the panel draws, into the slot.
    ribbon = PANEL_EDGE - SLOT_Y
    return [
        paint(bd.Compound(title), "title", _WHITE),
        paint(bd.Compound(joints + pads), "solder", SOLDER),
        paint(box(0, SLOT_Y + ribbon / 2.0, TOP + 0.16, SLOT[0] - 0.6, ribbon, 0.04), "flex-front", _RIBBON),
        paint(box(0, SLOT_Y, BOARD_Z + PCB_T / 2.0, SLOT[0] - 0.6, 0.5, PCB_T + 0.3), "flex-fold", _RIBBON),
    ]


def _back():
    """Drawn as someone sees the back with the header at the bottom, so x here is the part's -x."""
    words, pads, fingers, copper = [], [], [], []
    for x, y in HOLES:
        pads += board.ring(-x, y, 0.03, HOLE_D / 2.0, 1.9, 14)
    for x, name in zip(PINS, NAMES, strict=True):
        pads += board.ring(-x, HEADER_Y, 0.03, 0.5, 0.95, 12)
        words += mark.lines(-x, -19.6, 0.04, name, 1.0, 270.0, fit=2.6, start=1.0)
    for k, name in enumerate(NAMES):
        words += mark.lines(6.9 - 2.0 * k, CONNECTOR_NAME_V, 0.04, name, 1.0, 270.0, fit=2.6, start=0.0)
    for text, u, size, long in (
        ("1.3inch LCD Module", 11.3, 1.4, 17.5),
        ("ST7789 Controller", 9.4, 1.0, 12.0),
        ("240x240 Pixel", 7.6, 1.0, 9.0),
    ):
        words += mark.lines(u, 6.2, 0.04, text, size, 270.0, fit=long, start=0.0)
    for k in range(12):
        fingers.append(board.rect((k - 5.5) * 1.0, -6.1, 0.07, 0.5, 1.6))
    flex = [board.face(((-6.0, SLOT_Y), (6.0, SLOT_Y), (7.2, -12.0), (6.4, -5.6), (-6.4, -5.6), (-7.2, -12.0)), 0.05)]
    for k, name in enumerate(NAMES):
        x = -PINS[k]
        u = 6.9 - 2.0 * k
        copper += mark.track(((x, HEADER_Y + 1.0), (x, -19.9)), 0.0, 0.3)
        copper += mark.track(((u, CONNECTOR_NAME_V - 3.4), (u, 2.0 - abs(u) * 0.4), (u * 0.8, -5.4)), 0.0, 0.2)
    turned = [
        paint(board.under(words, BOARD_Z), "back-print", _WHITE),
        paint(board.under(pads + fingers, BOARD_Z), "back-pads", tin()),
        paint(board.under(flex, BOARD_Z), "flex", _FLEX),
        paint(board.under(copper, BOARD_Z), "copper", _COPPER_BLUE),
    ]
    return turned


def lcd_st7789_240x240_shape():
    return bd.Compound(children=[_board(), *_front(), *_back()], label="lcd_st7789_240x240")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(lcd_st7789_240x240_shape(), "lcd-st7789-240x240", None, Path(sys.argv[1]))
