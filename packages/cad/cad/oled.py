# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The board of an LCDWiki I2C OLED module, 0.96 and 1.3 inch: its holes, notch, print, pads and
the panel's flex soldered to the back.

Part frame as the two parts': the board's underside is at z = PLASTIC, centred on the origin, the
header along +Y. Print on the back is placed as someone looking at the back sees it, so its x is
the part frame's -x. The panel, the header and most parts on the back are their own models.
"""

from dataclasses import dataclass

import build123d as bd

from cad import board, mark, paint
from cad.chip import chip
from cad.color import plastic, tin
from cad.geom import box, cyl_z
from cad.header import PITCH, PLASTIC, SOLDER, solder

PCB_T = 1.6  # verify: standard FR-4
BOARD_Z = PLASTIC
TOP = BOARD_Z + PCB_T
HOLE_D = 2.0
RING_D = 3.5  # LCDWiki MC096GX size drawing, the holes' outer diameter
NAMES = ("GND", "VCC", "SCL", "SDA")
TAIL_W, TAIL_L = 30 * 0.7 + 0.6, 3.0  # the flex tail the panel parts draw below the glass

_BLUE = plastic("#1C55B0")
_COPPER_BLUE = plastic("#123F86")  # copper under the mask reads darker than the board
_WHITE = plastic("#F4F1E8")
_FLEX = plastic("#C9822B")
_FLEX_LINE = plastic("#8A5A16")
_FLEX_END = plastic("#141416")
_TAN = plastic("#C4A574")  # the same as capacitor-0603
_BLACK = plastic("#1D1D1F")


@dataclass(frozen=True)
class Back:
    """What the back of one board shows, in the coordinates someone sees from the back."""

    # (label, x) of each part in the row, left to right
    row: tuple[tuple[str, float], ...]
    row_y: float
    # (words, x, y, size, fit) read left to right from (x, y)
    words: tuple
    # the x of the two address choices and their y, and the regulator's place
    jumper: tuple[float, float]
    regulator: tuple[float, float]
    supply_cap: tuple[float, float]
    # where "U1" and "C6" start
    regulator_label: tuple[float, float]
    supply_cap_label: tuple[float, float]
    # the panel's lower edge on the front, in the part frame
    panel_edge: float
    # (kind, x) of the parts in the row that the circuit leaves out: "c", "r" or "d"
    extras: tuple[tuple[str, float], ...]
    # x of the row's parts that are resistors the circuit holds, with the code printed on them
    codes: tuple[tuple[float, float, str], ...]
    flex_wide: float
    flex_tip: float
    traces: tuple


def _flat_rect(x, y, z, sx, sy):
    return board.rect(x, y, z, sx, sy)


def shape(width, height, hole_in, notch, header_y, name_y, back):
    """The painted nodes of the board `width` by `height`, its holes `hole_in` from the edges."""
    pcb = box(0, 0, BOARD_Z + PCB_T / 2.0, width, height, PCB_T)
    notch_wide, notch_deep = notch
    pcb -= box(0, -height / 2.0 + notch_deep / 2.0, BOARD_Z + PCB_T / 2.0, notch_wide, notch_deep, PCB_T + 1.0)
    holes = [(sx * (width / 2.0 - hole_in), sy * (height / 2.0 - hole_in)) for sx in (-1, 1) for sy in (-1, 1)]
    for x, y in holes:
        pcb -= cyl_z(x, y, BOARD_Z - 0.4, TOP + 0.4, HOLE_D / 2.0)

    pins = [(k - 1.5) * PITCH for k in range(4)]
    pads, joints, words = [], [], []
    for x, y in holes:
        pads += board.ring(x, y, TOP + 0.03, HOLE_D / 2.0, RING_D / 2.0, 14)
    for x, name in zip(pins, NAMES, strict=True):
        pads += board.ring(x, header_y, TOP + 0.04, 0.5, 0.95, 12)
        joints += solder(x, header_y, TOP)
        words += mark.lines(x, name_y, TOP + 0.02, name, 1.15, fit=1.8)

    children = [
        paint(pcb, "pcb", _BLUE),
        paint(bd.Compound(words), "print", _WHITE),
        paint(bd.Compound(joints + pads), "solder", SOLDER),
    ]
    return children + _back(width, height, holes, header_y, notch_deep, back)


def _back(width, height, holes, header_y, notch_deep, back):
    words, copper, rings, flex, lines, fingers, codes = [], [], [], [], [], [], []
    for x, y in holes:
        rings += board.ring(-x, y, 0.03, HOLE_D / 2.0, RING_D / 2.0, 14)
    for text, x, y, size, fit in back.words:
        words += mark.lines(x, y, 0.04, text, size, fit=fit, start=0.0)
    for label, x in back.row:
        words += mark.lines(x, back.row_y + 2.6, 0.04, label, 0.8, 90.0)
        for dy in (-0.8, 0.8):
            rings.append(_flat_rect(x, back.row_y + dy, 0.03, 1.0, 0.55))
        for dx in (-0.6, 0.6):
            words += mark.track(((x + dx, back.row_y - 1.3), (x + dx, back.row_y + 1.3)), 0.02, 0.1)
    x, y = back.jumper
    for dx in (-1.5, 0.0, 1.5):
        rings.append(_flat_rect(x + dx, y, 0.03, 0.9, 0.85))
    for dy in (-0.62, 0.62):
        words += mark.track(((x - 2.1, y + dy), (x + 2.1, y + dy)), 0.02, 0.1)
    words += mark.lines(x - 2.5, y, 0.04, "0x78", 1.0, fit=3.0, start=1.0)
    words += mark.lines(x + 2.5, y, 0.04, "0x7A", 1.0, fit=3.0, start=0.0)
    x, y = back.regulator
    words += mark.lines(*back.regulator_label, 0.04, "U1", 0.9, start=0.0)
    for dx, dy in ((-0.95, -1.2), (0.95, -1.2), (0.0, 1.2)):
        rings.append(_flat_rect(x + dx, y + dy, 0.03, 0.6, 0.6))
    cx, cy = back.supply_cap
    words += mark.lines(*back.supply_cap_label, 0.04, "C6", 0.9, start=0.0)
    for dy in (-0.8, 0.8):
        rings.append(_flat_rect(cx, cy + dy, 0.03, 1.0, 0.55))
    for trace in back.traces:
        copper += mark.track(trace, 0.0, 0.28)
    # The pins' far side.
    for k in range(4):
        rings += board.ring((k - 1.5) * PITCH, header_y, 0.05, 0.5, 0.95, 12)
    # The codes stand on the resistors, so they lie at the resistors' height.
    for x, y, code in back.codes:
        codes += mark.strokes(x, y, 0.47, code, 0.45, 90.0, fit=0.9)

    # The panel's flex comes round the notch and fans out to its thirty pads.
    bottom = -height / 2.0 + notch_deep
    top = back.row_y - 3.3
    half, tip = back.flex_wide / 2.0, back.flex_tip / 2.0
    flex.append(
        board.face(
            ((-tip, bottom), (tip, bottom), (tip, bottom + 1.0), (half, top - 3.0), (half, top), (-half, top),
             (-half, top - 3.0), (-tip, bottom + 1.0)),
            0.04,
        )
    )  # fmt: skip
    for k in range(30):
        x = (k - 14.5) * 0.7
        fingers.append(_flat_rect(x, top - 0.4, 0.07, 0.35, 1.8))
        lines += mark.track(((x, top - 1.3), (x, top - 3.0), (x * tip / half * 0.9, bottom + 1.0)), 0.04, 0.16)

    turned = [
        paint(board.under(words, BOARD_Z), "back-print", _WHITE),
        paint(board.under(rings + fingers, BOARD_Z), "back-pads", tin()),
        paint(board.under(copper, BOARD_Z), "copper", _COPPER_BLUE),
        paint(board.under(flex, BOARD_Z), "flex", _FLEX),
        paint(board.under(lines, BOARD_Z), "flex-lines", _FLEX_LINE),
        paint(board.under(codes, BOARD_Z), "codes", _WHITE),
    ]
    # The fold, black, standing in the notch from under the panel to the back.
    turned.append(paint(box(0, bottom - 0.45, BOARD_Z + 0.75, back.flex_tip, 0.9, PCB_T + 0.3), "flex-fold", _FLEX_END))
    # On the front only a dark ribbon comes down from the panel, with the blue board beside it,
    # so the board covers the rest of the flat tail the panel draws.
    ribbon = back.panel_edge - bottom
    front = box(0, bottom + ribbon / 2.0, TOP + 0.16, back.flex_tip, ribbon, 0.04)
    turned.append(paint(front, "flex-front", _FLEX_END))
    side = (TAIL_W - back.flex_tip) / 2.0 + 0.1
    beside = [
        box(sx * (back.flex_tip + side) / 2.0, back.panel_edge - TAIL_L / 2.0, TOP + 0.16, side, TAIL_L + 0.1, 0.04)
        for sx in (-1, 1)
    ]
    rings_over, dark = [], []
    for x, y in holes:
        if y < 0 and abs(x) < (TAIL_W + RING_D) / 2.0:  # the narrow board's lower rings reach under the tail
            beside = [patch - cyl_z(x, y, BOARD_Z - 0.4, TOP + 0.4, HOLE_D / 2.0) for patch in beside]
            rings_over += board.ring(x, y, TOP + 0.2, HOLE_D / 2.0, RING_D / 2.0, 14)
            dark.append(board.disc(x, y, TOP + 0.19, HOLE_D / 2.0, 14))
    turned.append(paint(bd.Compound(beside), "beside-ribbon", _BLUE))
    if rings_over:
        turned.append(paint(bd.Compound(rings_over), "rings-over", SOLDER))
        turned.append(paint(bd.Compound(dark), "holes-over", _FLEX_END))
    for k, (kind, x) in enumerate(back.extras, start=1):
        at = bd.Pos(-x, back.row_y, BOARD_Z) * bd.Rot(180, 0, 0) * bd.Rot(0, 0, 90)
        body = _TAN if kind == "c" else _BLACK
        for piece in chip(1.6, 0.8, 0.45 if kind != "c" else 0.8, body):
            surface = body if piece.label == "body" else tin()
            turned.append(paint(at * piece, f"extra-{k}-{piece.label}", surface))
    return turned
