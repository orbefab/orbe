# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Printed markings on a part.

`text` and `print_face` draw the bundled Liberation Sans outlines. `lines` draws a word as
single strokes, as a board's own silk screen is, at two triangles a stroke, so a board can
name every pin.
"""

import math
from io import BytesIO
from itertools import pairwise
from pathlib import Path

import build123d as bd
from OCP.Message import Message, Message_Gravity, Message_PrinterToReport, Message_Report

PRINT_T = 0.02
_FONTS = Path(__file__).resolve().parents[1] / "fonts"
_SANS = {
    True: _FONTS / "LiberationSans-Bold.ttf",
    False: _FONTS / "LiberationSans-Regular.ttf",
}
_report: Message_Report | None = None

# The strokes of each letter, as runs of points on a grid 4 wide and 6 high from the baseline.
_STROKES = {
    "A": "0,0 0,4 2,6 4,4 4,0|0,2 4,2",
    "B": "0,0 0,6 3,6 4,5 4,4 3,3 4,2 4,1 3,0 0,0|0,3 3,3",
    "C": "4,5 3,6 1,6 0,5 0,1 1,0 3,0 4,1",
    "D": "0,0 0,6 3,6 4,5 4,1 3,0 0,0",
    "E": "4,6 0,6 0,0 4,0|0,3 3,3",
    "F": "4,6 0,6 0,0|0,3 3,3",
    "G": "4,5 3,6 1,6 0,5 0,1 1,0 3,0 4,1 4,3 2,3",
    "H": "0,0 0,6|4,0 4,6|0,3 4,3",
    "I": "2,0 2,6",
    "J": "4,6 4,1 3,0 1,0 0,1",
    "K": "0,0 0,6|4,6 0,2|1,3 4,0",
    "L": "0,6 0,0 4,0",
    "M": "0,0 0,6 2,3 4,6 4,0",
    "N": "0,0 0,6 4,0 4,6",
    "O": "1,0 0,1 0,5 1,6 3,6 4,5 4,1 3,0 1,0",
    "P": "0,0 0,6 3,6 4,5 4,4 3,3 0,3",
    "R": "0,0 0,6 3,6 4,5 4,4 3,3 0,3|2,3 4,0",
    "S": "4,5 3,6 1,6 0,5 0,4 1,3 3,3 4,2 4,1 3,0 1,0 0,1",
    "T": "2,0 2,6|0,6 4,6",
    "U": "0,6 0,1 1,0 3,0 4,1 4,6",
    "V": "0,6 2,0 4,6",
    "W": "0,6 1,0 2,3 3,0 4,6",
    "X": "0,0 4,6|0,6 4,0",
    "Y": "0,6 2,3 4,6|2,3 2,0",
    "a": "3,4 1,4 0,3 0,1 1,0 2,0 3,1|3,4 3,0",
    "b": "0,6 0,0 2,0 3,1 3,3 2,4 0,4",
    "c": "3,3.5 2,4 1,4 0,3 0,1 1,0 2,0 3,0.5",
    "d": "3,6 3,0 1,0 0,1 0,3 1,4 3,4",
    "e": "0,2 3,2 3,3 2,4 1,4 0,3 0,1 1,0 3,0",
    "f": "1,0 1,5 2,6 3,6|0,4 2.5,4",
    "g": "3,4 1,4 0,3 0,1 1,0 3,0|3,4 3,-1 2,-2 0,-2",
    "h": "0,0 0,6|0,4 2,4 3,3 3,0",
    "i": "1,0 1,4|1,5.4 1,6",
    "j": "1,4 1,-1 0,-2|1,5.4 1,6",
    "0": "1,0 0,1 0,5 1,6 3,6 4,5 4,1 3,0 1,0",
    "1": "1,5 2,6 2,0",
    "2": "0,5 1,6 3,6 4,5 4,4 0,0 4,0",
    "3": "0,6 4,6 2,4 4,2 4,1 3,0 1,0 0,1",
    "4": "3,0 3,6 0,2 4,2",
    "5": "4,6 0,6 0,3 3,3 4,2 4,1 3,0 0,0",
    "6": "3,6 1,6 0,5 0,1 1,0 3,0 4,1 4,2 3,3 0,3",
    "7": "0,6 4,6 1,0",
    "8": "1,3 0,4 0,5 1,6 3,6 4,5 4,4 3,3 1,3 0,2 0,1 1,0 3,0 4,1 4,2 3,3",
    "9": "1,0 3,0 4,1 4,5 3,6 1,6 0,5 0,4 1,3 4,3",
    "@": "4,1 3,0 1,0 0,1 0,5 1,6 3,6 4,5 4,2 2,2 2,4 4,4",
    "+": "0,3 4,3|2,1 2,5",
    "-": "0,3 3,3",
    ".": "0,0 0,0.8",
    "~": "0,2.6 1,3.6 3,2.4 4,3.4",
    "(": "2,-1 0.6,1 0.6,5 2,7",
    ")": "0,-1 1.4,1 1.4,5 0,7",
    ">": "0,3 6,3|4,5 6,3 4,1",  # an arrow
    "<": "0,3 6,3|2,5 0,3 2,1",
    " ": "",
}
_GAP = 1.7  # between two letters, on the same grid
_WEIGHT = 0.15  # a stroke's width, of the letter's height


def _font_report() -> Message_Report:
    global _report
    if _report is None:
        _report = Message_Report()
        printer = Message_PrinterToReport()
        printer.SetReport(_report)
        Message.DefaultMessenger_s().AddPrinter(printer)
        _report.UpdateActiveInMessenger()
    _report.Clear()
    return _report


def _refuse_font_fallback(report: Message_Report) -> None:
    # OCCT substitutes another face and only warns, which would change the outlines.
    buf = BytesIO()
    report.Dump(buf, Message_Gravity.Message_Warning)
    lines = [line for line in buf.getvalue().decode().splitlines() if "unable to find font" in line]
    if lines:
        raise RuntimeError("\n".join(lines))


def _sketch(s, size, rotation, bold):
    path = _SANS[bold]
    if not path.is_file():
        raise FileNotFoundError(f"bundled font missing: {path}")
    report = _font_report()
    with bd.BuildSketch() as sketch:
        bd.Text(
            s,
            font_size=size,
            font_path=path,
            font_style=bd.FontStyle.BOLD if bold else bd.FontStyle.REGULAR,
            rotation=rotation,
        )
    _refuse_font_fallback(report)
    return sketch.sketch


def text(x, y, z, s, size, rotation=0.0, bold=True, thickness=PRINT_T):
    """Text centred on (x, y), standing `thickness` up from z."""
    return bd.Pos(x, y, z) * bd.extrude(_sketch(s, size, rotation, bold), amount=thickness)


def print_face(x, y, z, s, size, rotation=0.0, bold=True):
    """Text centred on (x, y), flat on z and facing +Z.

    It has no walls and no underside, so a legend of many letters writes about
    a fifth of the bytes the same letters extruded would.
    """
    return bd.Pos(x, y, z) * _sketch(s, size, rotation, bold)


def _bar(x0, y0, x1, y1, z, wide):
    """One flat stroke facing +Z, a little longer at each end so that corners close."""
    length = math.hypot(x1 - x0, y1 - y0)
    ux, uy = (x1 - x0) / length * wide, (y1 - y0) / length * wide
    x0, y0, x1, y1 = x0 - ux * 0.35, y0 - uy * 0.35, x1 + ux * 0.35, y1 + uy * 0.35
    nx, ny = -uy / 2.0, ux / 2.0
    corners = [(x0 - nx, y0 - ny), (x1 - nx, y1 - ny), (x1 + nx, y1 + ny), (x0 + nx, y0 + ny)]
    return bd.Face(bd.Wire.make_polygon([bd.Vector(x, y, z) for x, y in corners], close=True))


def _runs(word):
    """The word's strokes as runs of grid points, and its width on the grid."""
    at, runs = 0.0, []
    for letter in word:
        glyph = [[tuple(map(float, p.split(","))) for p in run.split()] for run in _STROKES[letter].split("|")]
        us = [u for run in glyph for u, _ in run] or [0.0, 2.0]
        runs += [[(u - min(us) + at, v) for u, v in run] for run in glyph]
        at += max(us) - min(us) + _GAP
    return runs, at - _GAP


def width(word, size):
    """How long `lines` draws `word`."""
    return _runs(word)[1] * size / 6.0


def track(points, z, wide):
    """A flat line `wide` through `points`, lying `PRINT_T` above `z`."""
    return [_bar(*p, *q, z + PRINT_T, wide) for p, q in pairwise(points)]


def lines(x, y, z, word, size, rotation=0.0, fit=None, start=0.5):
    """`word` in single strokes, its capitals `size` tall, as faces lying `PRINT_T` above `z`.

    The word is centred on (x, y), or begins there with `start` 0 and ends there with 1. One
    wider than `fit` is drawn narrower, as a board's maker does between two pins.
    """
    runs, wide = _runs(word)
    tall = size / 6.0
    along = tall if fit is None else min(tall, fit / max(wide, 1.0))
    c, s = (round(f(math.radians(rotation)), 9) for f in (math.cos, math.sin))
    faces = []
    for run in runs:
        flat = [((u - wide * start) * along, (v - 3.0) * tall) for u, v in run]
        at = [(x + u * c - v * s, y + u * s + v * c) for u, v in flat]
        faces += track(at, z, size * _WEIGHT)
    return faces
