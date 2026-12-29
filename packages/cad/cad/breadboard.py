# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Solderless breadboards: the body with its holes, rail stripes and print.

Frame: the breadboard's underside on z = 0 and its top at z = height,
centred on the origin in X and Y, columns along X. Columns count from 1 at
-X. Rows a–e sit on the -Y side of the centre channel, f–j on +Y, e and f
7.62 apart. Each side has two power rails. From -Y to +Y they read as the
BB830 datasheet (Rev 7) draws them, turned half a turn so that row a is at
-Y and column 1 at -X: W (+, outer, beside a), X (−, inner), a–j, Y (+,
inner) and Z (−, outer, beside j). Each rail's line runs on the side away
from its partner rail, red for + and blue for −. A rail hole lines up with a
column and takes its number, so X20 sits beside a20; every sixth column has
no rail hole.

Every hole is a socket, lead n, with no node of its own, its anchor at the
hole's mouth on the top face, axis +Z (out of the hole). So the merge keeps no
node for a hole, and a breadboard is one mesh per material, six draw calls
however many holes it has. The asset step checks that each socket has a vertex
of the model within 1 mm of its mouth. A hole is drawn flat, a bevel round a
dark square, which is a quarter of the bytes of a sunk one.
Leads are numbered:

- terminal hole at row r and column c: n = (index of r in a–j) × columns + c,
  so a1 is 1, a2 is 2 and j<columns> is 10 × columns;
- then the rails W, X, Y and Z, each from -X: rail k (0 to 3), its hole i
  from -X (1-based) is 10 × columns + k × rail holes + i.
"""

import build123d as bd

from cad import glb, mark, paint
from cad.color import plastic

PITCH = 2.54
ROWS = "abcdefghij"
CHANNEL = 7.62  # e to f
# The datasheet gives no rail-to-row dimension, so these are whole pitches: the inner rail 3
# from row a or j, the outer 4. The Blocks rely on it: a 10.16 mm resistor from row b lands in X.
RAIL_INNER = 21.59  # verify
RAIL_OUTER = 24.13  # verify
# name, side (-Y or +Y), |y|, polarity
RAILS = (("W", -1, RAIL_OUTER, "+"), ("X", -1, RAIL_INNER, "-"), ("Y", 1, RAIL_INNER, "+"), ("Z", 1, RAIL_OUTER, "-"))
HOLE = 1.0  # square opening  # verify
BEVEL = 1.6  # square, the chamfer round the opening  # verify
GROOVE = (2.6, 1.5)  # centre channel wide, deep  # verify
SEAM = (18.3, 0.22)  # |y| and width of the line where a rail strip clips onto the middle  # verify
STRIPE = 0.6  # wide
NUMBER_SIZE = 2.2  # the column numbers, turned to read along the board's short side
NUMBER_LONG = 3.2  # how long a number may be, between its holes and the seam
NUMBER_OFF = 2.6  # from row a or j to a number's middle
LETTER_SIZE = 1.9  # the most that stays on the board and clear of the end holes
SIGN_SIZE = 2.0

_WHITE = plastic("#F2F1EC")
_RED = plastic("#D0342A")
_BLUE = plastic("#2F5FD0")
_PRINT = plastic("#3A3A3A")
_BEVEL = plastic("#C4C2BA")
_HOLE = plastic("#55534E")


def terminal_xy(columns, column, row):
    """Centre of the terminal-strip hole at `column` (1-based) and `row` (a–j)."""
    x = (column - (columns + 1) / 2.0) * PITCH
    k = ROWS.index(row)
    y = (k - 4) * PITCH - CHANNEL / 2.0 if k < 5 else (k - 5) * PITCH + CHANNEL / 2.0
    return x, y


def rail_columns(columns, groups):
    """The column each rail hole lines up with: groups of five with one empty
    column between, centred on the board, on the columns' grid."""
    span = groups * 6 - 1
    start = (columns - span) // 2 + 1
    return [start + g * 6 + k for g in range(groups) for k in range(5)]


def holes(columns, rail_groups):
    """(lead, name, x, y) of every hole, in lead order (see the module docstring)."""
    out = [
        (k * columns + c, f"{r}{c}", *terminal_xy(columns, c, r))
        for k, r in enumerate(ROWS)
        for c in range(1, columns + 1)
    ]
    rail = rail_columns(columns, rail_groups)
    for k, (row, side, y, _) in enumerate(RAILS):
        for i, c in enumerate(rail):
            x, _ = terminal_xy(columns, c, "a")
            out.append((10 * columns + k * len(rail) + i + 1, f"{row}{c}", x, side * y))
    return out


def anchors(columns, rail_groups, height):
    return [
        glb.Anchor(lead, None, (x, y, height), axis=(0.0, 0.0, 1.0), kind="socket")
        for lead, _, x, y in holes(columns, rail_groups)
    ]


def _face(*points):
    return bd.Face(bd.Wire.make_polygon([bd.Vector(*p) for p in points], close=True))


def _square(x, y, z, sx, sy):
    """The corners of a rectangle centred on (x, y), counter-clockwise from the top."""
    hx, hy = sx / 2.0, sy / 2.0
    return [(x - hx, y - hy, z), (x + hx, y - hy, z), (x + hx, y + hy, z), (x - hx, y + hy, z)]


def _walls(top, bottom):
    """The walls between two loops of corners, facing out where `top` is over `bottom`."""
    return [_face(bottom[k - 1], bottom[k], top[k], top[k - 1]) for k in range(len(top))]


def body(length, width, height):
    """The faces of the plastic: the top either side of the centre channel and past its ends, the
    channel, the sides and the underside."""
    gw, gd = GROOVE
    above, bottom = _square(0, 0, height, length, width), _square(0, 0, 0.0, length, width)
    mouth, floor = (_square(0, 0, z, length - 6.0, gw) for z in (height, height - gd))
    side, end = width / 2.0 - gw / 2.0, (length - (length - 6.0)) / 2.0
    top = [_face(*_square(0, s * (gw + side) / 2.0, height, length, side)) for s in (-1, 1)]
    top += [_face(*_square(s * (length - end) / 2.0, 0, height, end, gw)) for s in (-1, 1)]
    return [*top, _face(*reversed(bottom)), _face(*floor), *_walls(above, bottom), *_walls(floor, mouth)]


def holes_drawn(columns, rail_groups, height):
    """(bevels, openings): each hole's chamfer and the dark square on it."""
    spots = [(x, y) for _, _, x, y in holes(columns, rail_groups)]
    return (
        [_face(*_square(x, y, height + mark.PRINT_T, BEVEL, BEVEL)) for x, y in spots],
        [_face(*_square(x, y, height + 2 * mark.PRINT_T, HOLE, HOLE)) for x, y in spots],
    )


def shape(columns, rail_groups, size, label):
    """The painted breadboard: white body, red and blue rails, grey print. Column 1 and each
    fifth column are numbered."""
    length, width, height = size
    shell = body(length, width, height)
    bevels, openings = holes_drawn(columns, rail_groups, height)
    ink = {"+": [], "-": []}
    rail = rail_columns(columns, rail_groups)
    first, _ = terminal_xy(columns, rail[0], "a")
    last, _ = terminal_xy(columns, rail[-1], "a")
    middle = (first + last) / 2.0
    span = last - first + 4.0
    for _, side, y, polarity in RAILS:
        away = 1.9 if y == RAIL_OUTER else -1.9
        ink[polarity].append(_face(*_square(middle, side * (y + away), height + mark.PRINT_T, span, STRIPE)))
        for end in (-1, 1):
            x = middle + end * (span / 2.0 + 1.6)
            ink[polarity] += mark.lines(x, side * y, height, polarity, SIGN_SIZE)
    y, wide = SEAM
    seams = [_face(*_square(0, side * y, height + mark.PRINT_T, length, wide)) for side in (-1, 1)]
    print_ = []
    # g and j hang below their line, toward +X, so the two ends stand differently off their holes.
    end_column = (columns - 1) / 2.0 * PITCH
    ends = ((-1, end_column + 2.62), (1, min(end_column + 2.6, length / 2.0 - 1.8)))
    for r in ROWS:
        _, y = terminal_xy(columns, 1, r)
        for end, x in ends:
            print_ += mark.lines(end * x, y, height, r, LETTER_SIZE, rotation=90)
    for c in [1, *range(5, columns + 1, 5)]:
        for side, r in ((-1, "a"), (1, "j")):
            x, y = terminal_xy(columns, c, r)
            print_ += mark.lines(x, y + side * NUMBER_OFF, height, str(c), NUMBER_SIZE, rotation=90, fit=NUMBER_LONG)
    painted = (
        (shell, "body", _WHITE),
        ([*bevels, *seams], "bevels", _BEVEL),
        (openings, "holes", _HOLE),
        (ink["+"], "plus", _RED),
        (ink["-"], "minus", _BLUE),
        (print_, "print", _PRINT),
    )
    return bd.Compound(children=[paint(bd.Compound(faces), name, color) for faces, name, color in painted], label=label)
