# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Printed markings on a part.

`text` and `print_face` draw the bundled Liberation Sans outlines. `lines` draws a word as
single strokes, as a board's own silk screen is, at two triangles a stroke, so a board can
name every pin. `glb.write` refuses two of its words that touch, which `touching` finds.
"""

import math
from dataclasses import dataclass
from io import BytesIO
from itertools import combinations, pairwise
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
    "Q": "1,0 0,1 0,5 1,6 3,6 4,5 4,1 3,0 1,0|2,2 4,0",
    "R": "0,0 0,6 3,6 4,5 4,4 3,3 0,3|2,3 4,0",
    "S": "4,5 3,6 1,6 0,5 0,4 1,3 3,3 4,2 4,1 3,0 1,0 0,1",
    "T": "2,0 2,6|0,6 4,6",
    "U": "0,6 0,1 1,0 3,0 4,1 4,6",
    "V": "0,6 2,0 4,6",
    "W": "0,6 1,0 2,3 3,0 4,6",
    "X": "0,0 4,6|0,6 4,0",
    "Y": "0,6 2,3 4,6|2,3 2,0",
    "Z": "0,6 4,6 0,0 4,0",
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
    "l": "0,6 0,1 1,0",
    "n": "0,0 0,4|0,3 1,4 2,4 3,3 3,0",
    "o": "1,0 0,1 0,3 1,4 2,4 3,3 3,1 2,0 1,0",
    "p": "0,-2 0,4 2,4 3,3 3,1 2,0 0,0",
    "r": "0,0 0,4|0,3 1,4 2.5,4",
    "s": "3,3.5 2,4 1,4 0,3 1,2 2,2 3,1 2,0 1,0 0,0.5",
    "t": "1,5.5 1,1 2,0 3,0|0,4 2.5,4",
    "u": "0,4 0,1 1,0 2,0 3,1|3,4 3,0",
    "v": "0,4 1.5,0 3,4",
    "w": "0,4 1,0 2,2.5 3,0 4,4",
    "x": "0,0 3,4|0,4 3,0",
    "y": "0,4 1.5,0|3,4 0.5,-2",
    "z": "0,4 3,4 0,0 3,0",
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
    "_": "0,0 4,0",
    ".": "0,0 0,0.8",
    ":": "0,1 0,1.8|0,3.6 0,4.4",
    "~": "0,2.6 1,3.6 3,2.4 4,3.4",
    "/": "0,0 3,6",
    "(": "2,-1 0.6,1 0.6,5 2,7",
    ")": "0,-1 1.4,1 1.4,5 0,7",
    ">": "0,3 6,3|4,5 6,3 4,1",  # an arrow
    "<": "0,3 6,3|2,5 0,3 2,1",
    '"': "0,6 0,4.5|1.4,6 1.4,4.5",
    " ": "",
}
_GAP = 1.7  # between two letters, on the same grid
_WEIGHT = 0.15  # a stroke's width, of the letter's height
# The least gap between two words, of the smaller one's height. On one line a smaller gap reads as
# one word. On two lines it only has to be seen.
CLEAR = 0.4
CLEAR_LINES = 0.2


@dataclass(frozen=True)
class Word:
    """A word `lines` drew, with the corners of the box round its strokes."""

    text: str
    size: float
    box: tuple[tuple[float, float, float], ...]


# Each word by the first of its strokes, so the finished shape says where the word ended up.
_words: list[tuple[object, Word]] = []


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


def strokes(x, y, z, word, size, rotation=0.0, fit=None, start=0.5):
    """What `lines` draws, for print that isn't a board's name, such as a chip's number."""
    return _drawn(x, y, z, word, size, rotation, fit, start)[0]


def lines(x, y, z, word, size, rotation=0.0, fit=None, start=0.5):
    """`word` in single strokes, its capitals `size` tall, as faces lying `PRINT_T` above `z`.

    The word is centred on (x, y), or begins there with `start` 0 and ends there with 1. One
    wider than `fit` is drawn narrower, as a board's maker does between two pins.
    """
    faces, box = _drawn(x, y, z, word, size, rotation, fit, start)
    if faces:
        _words.append((faces[0].wrapped.TShape(), Word(word, size, box)))
    return faces


def _drawn(x, y, z, word, size, rotation, fit, start):
    runs, wide = _runs(word)
    tall = size / 6.0
    along = tall if fit is None else min(tall, fit / max(wide, 1.0))
    c, s = (round(f(math.radians(rotation)), 9) for f in (math.cos, math.sin))

    def place(u, v):
        return x + u * c - v * s, y + u * s + v * c

    faces, flat = [], []
    for run in runs:
        points = [((u - wide * start) * along, (v - 3.0) * tall) for u, v in run]
        flat += points
        faces += track([place(*p) for p in points], z, size * _WEIGHT)
    if not flat:
        return faces, ()
    half = size * _WEIGHT / 2.0
    (u0, u1), (v0, v1) = ((min(axis) - half, max(axis) + half) for axis in zip(*flat, strict=True))
    return faces, tuple((*place(*p), z + PRINT_T) for p in ((u0, v0), (u1, v0), (u1, v1), (u0, v1)))


def _placed(shape):
    """Each word of `lines` in `shape`, its box where the shape has it."""
    from OCP.gp import gp_Pnt
    from OCP.TopAbs import TopAbs_FACE
    from OCP.TopExp import TopExp_Explorer

    drawn = {}
    for face, word in _words:
        drawn.setdefault(hash(face), []).append((face, word))
    found = []
    faces = TopExp_Explorer(shape.wrapped, TopAbs_FACE)
    while faces.More():
        at = faces.Current()
        faces.Next()
        for face, word in drawn.get(hash(at.TShape()), ()):
            if face == at.TShape():
                turn = at.Location().Transformation()
                corners = (gp_Pnt(*corner).Transformed(turn) for corner in word.box)
                found.append(Word(word.text, word.size, tuple((p.X(), p.Y(), p.Z()) for p in corners)))
    return found


def _gap(one, other):
    """The least distance between the boxes of two words, and the least they need, or None when they
    don't lie on one surface."""
    a, b, _, d = (bd.Vector(*corner) for corner in one.box)
    right, up = (b - a).normalized(), (d - a).normalized()
    out = right.cross(up)
    seen = [bd.Vector(*corner) - a for corner in other.box]
    if any(abs(corner.dot(out)) > 0.1 for corner in seen):
        return None
    boxes = [
        [(p.dot(right), p.dot(up)) for p in (bd.Vector(*corner) - a for corner in one.box)],
        [(p.dot(right), p.dot(up)) for p in seen],
    ]
    # Two boxes are apart where a line along a side of one leaves them on its two sides. The
    # distance is a corner's to a side of the other.
    least, apart = math.inf, False
    for first, second in (boxes, boxes[::-1]):
        middle = [sum(axis) / 4.0 for axis in zip(*first, strict=True)]
        for (px, py), (qx, qy) in pairwise([*first, first[0]]):
            ux, uy = qx - px, qy - py
            length = math.hypot(ux, uy)
            side = math.copysign(1.0, ux * (middle[1] - py) - uy * (middle[0] - px))
            if all(side * (ux * (y - py) - uy * (x - px)) <= 0.0 for x, y in second):
                apart = True
            for x, y in second:
                along = min(max(((x - px) * ux + (y - py) * uy) / length**2, 0.0), 1.0)
                least = min(least, math.hypot(x - px - along * ux, y - py - along * uy))
    ups = [[v for _, v in box] for box in boxes]
    one_line = max(map(min, ups)) < min(map(max, ups))
    need = (CLEAR if one_line else CLEAR_LINES) * min(one.size, other.size)
    return (least if apart else 0.0), need


def touching(shape):
    """Each pair of words of `lines` in `shape` that is too close, with its gap and the gap it needs."""
    pairs = ((one, other, _gap(one, other)) for one, other in combinations(_placed(shape), 2))
    return [(one, other, *gap) for one, other, gap in pairs if gap is not None and gap[0] < gap[1]]
