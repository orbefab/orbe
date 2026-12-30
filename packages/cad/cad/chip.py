# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Two-ended chip parts: 0603 resistors, capacitors and LEDs, tantalums, crystals.

A chip sits on its pads: body underside on z = 0, length along X, centred
on the origin. Each end cap wraps the end from the pad up to just proud of
the top; lead 1 is the cap at -X, lead 2 the cap at +X.
"""

import build123d as bd

from cad import board, glb, paint
from cad.color import plastic, tin
from cad.geom import box, cyl_z

TIN = tin()
CAP_PROUD = 0.03


def cap_length(length: float) -> float:
    return min(0.32, length * 0.28)


def chip(length, width, height, body, ends=TIN):
    """[body, lead-1, lead-2], painted and labelled."""
    cap = cap_length(length)
    offset = length / 2.0 - cap / 2.0
    tall = height + CAP_PROUD
    parts = [paint(box(0, 0, height / 2.0, length, width, height), "body", body)]
    for lead, sign in ((1, -1.0), (2, 1.0)):
        parts.append(
            paint(
                box(sign * offset, 0, tall / 2.0, cap, width * 0.92, tall),
                f"lead-{lead}",
                ends,
            )
        )
    return parts


_CERAMIC = plastic("#F3E6C4")
_DOME = plastic("#F7F5F2", alpha=0.35, roughness=0.08)


def led(length, width, height, lens):
    """A ceramic chip, a coloured die named `body`, and a clear dome over it.

    The end caps match `chip`, so the pad anchors stay. The die is the node
    a viewer tints and lights, and it is opaque so a full current still
    reaches the brightness the viewer blooms at. The dome is clear and is
    not that node, so the die shows through without dimming the reading.
    """
    cap = cap_length(length)
    offset = length / 2.0 - cap / 2.0
    tall = height + CAP_PROUD
    ceramic_h = height * 0.58
    body_h = height * 0.34
    inset = cap + 0.04
    body_l = max(0.4, length - 2.0 * inset)
    body_w = width * 0.7
    gap = length - 2.0 * cap
    radius = min(width * 0.46, gap * 0.46, width / 2.0 - 0.02)
    body_top = ceramic_h + body_h
    parts = [
        paint(box(0, 0, ceramic_h / 2.0, length, width, ceramic_h), "package", _CERAMIC),
        paint(box(0, 0, ceramic_h + body_h / 2.0, body_l, body_w, body_h), "body", lens),
        paint(cyl_z(0, 0, ceramic_h + body_h * 0.2, body_top + height * 0.12, radius), "lens", _DOME),
    ]
    for lead, sign in ((1, -1.0), (2, 1.0)):
        parts.append(paint(box(sign * offset, 0, tall / 2.0, cap, width * 0.92, tall), f"lead-{lead}", TIN))
    return parts


def chip_anchors(length):
    offset = length / 2.0 - cap_length(length) / 2.0
    return [
        glb.Anchor(lead, f"lead-{lead}", (sign * offset, 0.0, 0.0), kind="pad") for lead, sign in ((1, -1.0), (2, 1.0))
    ]


DIE = plastic("#4A4238")


def pixel_dies(z, driver, emitters, radius):
    """What an addressable LED's window shows, flat at `z`: its driver (x, y, long, wide) and a
    dot of `radius` at each (x, y) of `emitters`."""
    x, y, long, wide = driver
    dots = [board.disc(ex, ey, z, radius, 6) for ex, ey in emitters]
    return bd.Compound([board.rect(x, y, z, long, wide), *dots])
