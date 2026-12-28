# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A bare board's flat work that isn't words: pads and rings, white boxes and print underneath.

Each is a face or two facing +Z, with no walls and no underside, so it costs a few triangles.
"""

import math

import build123d as bd


def face(points, z):
    """One flat face through `points`, given counter-clockwise, at height `z`."""
    return bd.Face(bd.Wire.make_polygon([bd.Vector(x, y, z) for x, y in points], close=True))


def rect(x, y, z, long, wide, rotation=0.0):
    """A rectangle centred on (x, y), `long` along X before it turns by `rotation` degrees."""
    c, s = math.cos(math.radians(rotation)), math.sin(math.radians(rotation))
    corners = ((-long, -wide), (long, -wide), (long, wide), (-long, wide))
    return face([(x + (u * c - v * s) / 2.0, y + (u * s + v * c) / 2.0) for u, v in corners], z)


def _circle(x, y, r, sides):
    turns = (math.tau * (k + 0.5) / sides for k in range(sides))
    return [(x + r * math.cos(t), y + r * math.sin(t)) for t in turns]


def disc(x, y, z, r, sides=8):
    """A round dot of radius `r`."""
    return face(_circle(x, y, r, sides), z)


def ring(x, y, z, inner, outer, sides=10):
    """A flat ring, as a pad round its hole, from radius `inner` to `outer`."""
    a, b = _circle(x, y, outer, sides), _circle(x, y, inner, sides)
    return [face([a[k - 1], a[k], b[k], b[k - 1]], z) for k in range(sides)]


def under(faces, z):
    """`faces`, drawn as someone sees the underside with +X to the right and their surface at 0,
    turned to lie under a board's underside at height `z`. The board turns over left to right,
    so a face drawn at x lands at -x."""
    return bd.Pos(0, 0, z) * (bd.Rot(0, 180, 0) * bd.Compound(list(faces)))
