# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""2.54 mm pin headers and socket strips.

A length is a parameter, so a 1×6 and a 1×15 are one shape. Every part
sits with its plastic underside on z = 0, centred on the origin, contacts
along X and lead 1 at -X, except the 2×3 block, whose pins stand up from
the top of one housing, and `angled`, a row at a module's edge.
"""

import math

import build123d as bd

from cad import glb, paint
from cad.color import Finish, gold, plastic, srgb, tin
from cad.geom import box
from cad.tht import socket_liner

PITCH = 2.54
PIN = 0.64
PLASTIC = 2.54  # verify
PIN_BELOW = 8.0  # verify, tip below the plastic's underside
PIN_ABOVE = 3.0  # verify, the tail above the plastic, through a 1.6 board
ICSP_PIN_ABOVE = 3.2  # verify
BEND = 1.4  # how far above its plastic a bent pin turns  # verify

STRIP_HEIGHT = 8.5
STRIP_SOCKET = (1.0, 6.0)  # square opening, deep  # verify
STRIP_WALL = 0.1
STRIP_TAIL = (0.64, 3.0)  # square, below z = 0  # verify

SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.6)  # duller than a tinned pin
SOLDER_CONE = (0.72, 0.42, 0.45)  # radius at the board, at the pin, height  # verify

_BLACK = plastic("#1A1A1A")
_TIN = tin()
_GOLD = gold()


def _x(lead, count):
    return (lead - 1 - (count - 1) / 2.0) * PITCH


def row_shape(count):
    """One square plastic bar. Each pin owns the segment it stands in, and
    the segments meet, so a hover on one pin is not claimed by another.
    Each pin runs `PIN_BELOW` under the plastic and stands `PIN_ABOVE`
    proud of its top."""
    top = PLASTIC + PIN_ABOVE
    children = []
    for lead in range(1, count + 1):
        x = _x(lead, count)
        children.append(paint(box(x, 0, PLASTIC / 2.0, PITCH, PITCH, PLASTIC), f"housing-{lead}", _BLACK))
        children.append(paint(box(x, 0, (top - PIN_BELOW) / 2.0, PIN, PIN, top + PIN_BELOW), f"pin-{lead}", _TIN))
    return bd.Compound(children=children, label=f"pin_header_1x{count}")


def row_anchors(count):
    return [
        glb.Anchor(lead, f"pin-{lead}", (_x(lead, count), 0.0, -PIN_BELOW), also=(f"housing-{lead}",))
        for lead in range(1, count + 1)
    ]


def angled(count, x, tip, z, y=0.0, first=1, behind=None):
    """A right-angle row at a module's +X edge, its pins along Y and pointing +X, on a board whose
    top is at `z`: (children, anchors). The plastic is centred on `x` and the pins end at `tip`.
    With `behind` the plastic lies down and each leg enters the board that far behind it, its solder
    in sight. Without, the plastic stands on the board and the pins bend over above it. Lead 1 is
    at +Y, or at -Y with `first` -1."""
    children, anchors, joints = [], [], []
    axis = z + (PITCH + BEND if behind is None else PITCH / 2.0)
    start = x - (behind or 0.0)
    for lead in range(1, count + 1):
        at = y + first * ((count + 1) / 2.0 - lead) * PITCH
        run = box((start + tip) / 2.0, at, axis, tip - start + PIN, PIN, PIN)
        leg = box(start, at, (axis + z) / 2.0, PIN, PIN, axis - z)
        children.append(paint(box(x, at, z + PITCH / 2.0, PITCH, PITCH, PITCH), f"housing-{lead}", _BLACK))
        children.append(paint((run + leg).clean(), f"pin-{lead}", _TIN))
        end = (tip + PIN / 2.0, at, axis)
        anchors.append(glb.Anchor(lead, f"pin-{lead}", end, axis=(1.0, 0.0, 0.0), also=(f"housing-{lead}",)))
        if behind is not None:
            joints += solder(start, at, z)
    if joints:
        children.append(paint(bd.Compound(joints), "header-solder", SOLDER))
    return children, anchors


def solder(x, y, z):
    """The cone of solder round a pin at (x, y), on the board's top at `z`. It has eight sides
    and no underside, since the board hides it."""
    base, tip, height = SOLDER_CONE
    turns = [math.radians(22.5 + 45.0 * k) for k in range(8)]
    low, high = (
        [bd.Vector(x + r * math.cos(t), y + r * math.sin(t), at) for t in turns]
        for r, at in ((base, z), (tip, z + height))
    )
    sides = [[low[k - 1], low[k], high[k], high[k - 1]] for k in range(8)]
    return [bd.Face(bd.Wire.make_polygon(points, close=True)) for points in [*sides, high]]


def _icsp_xy(lead):
    """Leads 1 and 2 across the +Y row (1 at -X), then 3 and 4, then 5 and 6 at -Y."""
    col, row = (lead - 1) % 2, (lead - 1) // 2
    return (col - 0.5) * PITCH, (1 - row) * PITCH


def block_2x3_shape():
    """One block. Pins stand `ICSP_PIN_ABOVE` above its top."""
    children = [paint(box(0, 0, PLASTIC / 2.0, 2 * PITCH, 3 * PITCH, PLASTIC), "housing", _BLACK)]
    for lead in range(1, 7):
        children.append(
            paint(
                box(*_icsp_xy(lead), PLASTIC + ICSP_PIN_ABOVE / 2.0, PIN, PIN, ICSP_PIN_ABOVE),
                f"pin-{lead}",
                _TIN,
            )
        )
    return bd.Compound(children=children, label="pin_header_2x3")


def block_2x3_anchors():
    return [
        glb.Anchor(
            lead,
            f"pin-{lead}",
            (*_icsp_xy(lead), PLASTIC + ICSP_PIN_ABOVE),
            axis=(0.0, 0.0, 1.0),
        )
        for lead in range(1, 7)
    ]


def socket_strip_shape(count):
    """A housing `STRIP_HEIGHT` tall. Each contact is a liner `socket-<n>`
    and a tail `tail-<n>` through the board."""
    opening, deep = STRIP_SOCKET
    tail, below = STRIP_TAIL
    hole = opening + 2.0 * STRIP_WALL
    housing = box(0, 0, STRIP_HEIGHT / 2.0, count * PITCH, PITCH, STRIP_HEIGHT)
    housing = housing.cut(
        *[box(_x(n, count), 0, STRIP_HEIGHT - deep / 2.0, hole, hole, deep) for n in range(1, count + 1)]
    )
    children = [paint(housing, "housing", _BLACK)]
    for n in range(1, count + 1):
        x = _x(n, count)
        children.append(paint(socket_liner(x, 0, STRIP_HEIGHT, opening, deep, STRIP_WALL), f"socket-{n}", _GOLD))
        children.append(paint(box(x, 0, -below / 2.0, tail, tail, below), f"tail-{n}", _TIN))
    return bd.Compound(children=children, label=f"socket_strip_1x{count}")


def socket_strip_anchors(count):
    return [
        glb.Anchor(
            n,
            f"socket-{n}",
            (_x(n, count), 0.0, STRIP_HEIGHT),
            axis=(0.0, 0.0, 1.0),
            kind="socket",
            also=(f"tail-{n}",),
        )
        for n in range(1, count + 1)
    ]
