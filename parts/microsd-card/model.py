# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A microSD card in a surface-mount socket.

Part frame: on the board at z = 0, upright, the socket's shell centred on the origin. The card goes
in from -X, contacts down, and stands out there. The socket's leads are at +X, contact 1 near the
middle to contact 8 at +Y, as the photo of a board with its traces shows. The card is the SD
Association's 15 x 11 mm. The socket follows that photo and is not from a drawing.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, steel, tin
from cad.geom import box, cyl_z, fuse
from cad.mark import print_face

CARD = (15.0, 11.0, 0.7)
CARD_NOTCH = (5.9, 1.3)  # the card is this much narrower on one side, over its contact end
CARD_OUT = 2.2  # verify, how far it stands out of the socket
CARD_Z = 0.75  # verify

SHELL = (14.8, 14.7, 1.9)  # verify
WALL = 0.2  # verify
WINDOW = (3.6, 1.2, 3.8, 6.0)  # x and y of its centre, then its size, verify

LEAD_PITCH = 1.1  # the card's contacts
LEAD_1_Y = -2.1  # verify
LEAD = (1.6, 0.6, 0.15)  # verify
LEAD_X = SHELL[0] / 2.0 + LEAD[0] / 2.0 - 0.3
TABS = ((-3.0, 1.0), (6.3, 1.0), (-3.0, -1.0), (6.3, -1.0))  # x and side of the shell's feet, verify

_STEEL = steel("#C9C3BA")
_BASE = plastic("#1C1C1E")
_CARD = plastic("#17181B")
_INK = plastic("#E8E8E8")
_TIN = tin()


def _lead_y(contact):
    return LEAD_1_Y + (contact - 1) * LEAD_PITCH


def _shell():
    length, width, high = SHELL
    shell = box(0, 0, high / 2.0, length, width, high)
    shell -= box(-WALL, 0, (high - WALL) / 2.0 - 0.1, length, width - 2 * WALL, high - WALL + 0.2)
    x, y, sx, sy = WINDOW
    shell -= box(x, y, high, sx, sy, 1.0)
    # The card's edge shows where a finger pushes it.
    shell -= cyl_z(-length / 2.0, 0, high - 0.5, high + 0.5, 2.4)
    feet = [box(x, side * (width / 2.0 + 0.4), 0.1, 2.0, 1.0, 0.2) for x, side in TABS]
    return fuse([shell, *feet]).clean()


def _card():
    long, wide, thick = CARD
    x0 = -SHELL[0] / 2.0 - CARD_OUT
    card = box(x0 + long / 2.0, 0, CARD_Z + thick / 2.0, long, wide, thick)
    notch, deep = CARD_NOTCH
    card -= box(x0 + long - notch / 2.0, -wide / 2.0, CARD_Z, notch + 0.02, 2 * deep, 4 * thick)
    grip = box(x0 + 0.5, 0, CARD_Z + thick + 0.1, 0.7, wide - 1.0, 0.24)
    return fuse([card, grip]).clean()


def microsd_card_shape():
    length, width, _ = SHELL
    children = [
        paint(_shell(), "shell", _STEEL),
        paint(box(0.2, 0, 0.3, length - 0.6, width - 2 * WALL - 0.1, 0.5), "base", _BASE),
        paint(_card(), "card", _CARD),
        paint(
            print_face(WINDOW[0] - 0.4, 0.6, CARD_Z + CARD[2] + 0.02, "8 GB", 1.5, rotation=90),
            "print",
            _INK,
        ),
    ]
    for contact in range(1, 9):
        y = _lead_y(contact)
        children.append(paint(box(LEAD_X, y, LEAD[2] / 2.0, *LEAD), f"contact-{contact}", _TIN))
    return bd.Compound(children=children, label="microsd_card")


def microsd_card_anchors():
    # Contacts 1 and 8 are reserved on SPI, so the part's pins count from contact 2.
    return [
        glb.Anchor(contact - 1, f"contact-{contact}", (LEAD_X, _lead_y(contact), 0.0), kind="pad")
        for contact in range(2, 8)
    ]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(microsd_card_shape(), "microsd-card", microsd_card_anchors(), Path(sys.argv[1]))
