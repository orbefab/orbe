# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""USB 2.0 type-B socket, through-hole, right angle: the Uno's USB socket.

Part frame: the socket's underside (the seating plane) on z = 0, centred on
the origin in X and Y, the cable opening on the -X face. Leads 1 (VBUS),
2 (D-), 3 (D+) and 4 (GND) are the USB pin numbers. Leads 5 and 6 are the
shell's two tabs, 5 at +Y. Each leg is anchored at its tip, 3.0 below the
seat.

The signal pins sit on a 2.5 × 2.0 grid at the back, and the shell tabs
are 12.0 apart. The body, 16.0 × 12.2, and the tongue, 5.6 × 3.18, are Amphenol
drawing 61729 Rev Y, page 1. Its 10.9 height is within that drawing's 11.0 ± 0.5. The opening's
depth is the common type-B socket's (`# verify`). The mouth's two upper corners are cut, as
the plug's are (USB 2.0 Figure 6-10), and two spring slots show on top of the shell.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, paint
from cad.color import nickel, plastic, tin
from cad.geom import box

BODY = (16.0, 12.2, 10.9)  # long, wide, tall
OPENING = (8.45, 7.78, 9.0)  # wide, tall, deep  # verify
TONGUE = (5.6, 3.18, 8.0)  # wide, tall, deep  # verify, deep
CUT = 1.6  # off each upper corner of the mouth  # verify
SLOT = (3.6, 1.4)  # a spring slot, long and wide  # verify
LEGS = {  # lead: x, y, (wide along x, wide along y)
    1: (6.985, -1.25, (0.6, 0.6)),
    2: (6.985, 1.25, (0.6, 0.6)),
    3: (4.985, 1.25, (0.6, 0.6)),
    4: (4.985, -1.25, (0.6, 0.6)),
    5: (2.275, 6.0, (1.6, 0.3)),
    6: (2.275, -6.0, (1.6, 0.3)),
}
BELOW = 3.0

_SHELL = nickel("#C9CCD1")
_PLASTIC = plastic("#F2F1EC")
_TIN = tin()
_SHADOW = plastic("#1B1C1F")


def usb_b_socket_shape():
    length, width, height = BODY
    opening_w, opening_h, opening_d = OPENING
    tongue_w, tongue_h, tongue_d = TONGUE
    zc = height / 2.0
    w, h = opening_w / 2.0, opening_h / 2.0
    corners = ((-w, -h), (w, -h), (w, h - CUT), (w - CUT, h), (-w + CUT, h), (-w, h - CUT))
    plane = bd.Plane(origin=(-length / 2.0 - 0.1, 0, zc), x_dir=(0, 1, 0), z_dir=(1, 0, 0))
    mouth = bd.extrude(plane * bd.Polygon(*corners, align=None), amount=opening_d + 0.1, dir=(1, 0, 0))
    shell = box(0, 0, zc, length, width, height) - mouth
    tongue = box(-length / 2.0 + opening_d - tongue_d / 2.0, 0, zc, tongue_d, tongue_w, tongue_h)
    slots = [board.rect(-length / 2.0 + 4.0, y, height + 0.02, *SLOT) for y in (-3.0, 3.0)]
    children = [
        paint(shell, "housing", _SHELL),
        paint(tongue, "tongue", _PLASTIC),
        paint(bd.Compound(slots), "slots", _SHADOW),
    ]
    for lead, (x, y, (sx, sy)) in LEGS.items():
        children.append(paint(box(x, y, -BELOW / 2.0, sx, sy, BELOW), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="usb_b_socket")


def usb_b_socket_anchors():
    return [glb.Anchor(n, f"lead-{n}", (x, y, -BELOW)) for n, (x, y, _) in LEGS.items()]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(usb_b_socket_shape(), "usb-b-socket", usb_b_socket_anchors(), Path(sys.argv[1]))
