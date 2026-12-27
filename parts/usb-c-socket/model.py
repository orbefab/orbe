# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""USB-C socket, 16 pins, top mount, as on boards that carry USB 2.0.

Sizes from the GCT USB4105 drawing, revision B4 (18 December 2023), and the tongue
from the USB Type-C Cable and Connector Specification, release 2.0, Figure 3-1.
Dimensions marked verify are not from either.

Part frame: standing on the board's top at z = 0, centred on the origin, its
mouth toward -X. Twelve pads leave the back at +X in a row along Y, lead 1 at
+Y to lead 12 at -Y, in the drawing's order: A1 with B12, A4 with B9, B8, A5,
B7, A6, A7, B6, A8, B5, B4 with A9, B1 with A12. Leads 13 to 16 are the
shell's stakes through the board, 13 and 14 beside the mouth and 15 and 16
beside the back, even numbers at -Y.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, tin
from cad.geom import box

L, W = 7.35, 8.94
MOUTH_W, MOUTH_H = 8.34, 2.56
MOUTH_Z = 1.73  # the mouth's middle over the board
WALL = (W - MOUTH_W) / 2.0
DEPTH = 6.20  # Figure 3-1, the mouth to the wall the tongue stands on
TONGUE = (4.45, 6.69, 0.70)  # Figure 3-1
PAD_Y = (3.20, 2.40, 1.75, 1.25, 0.75, 0.25, -0.25, -0.75, -1.25, -1.75, -2.40, -3.20)
PAD_W = (0.60, 0.60, 0.30, 0.30, 0.30, 0.30, 0.30, 0.30, 0.30, 0.30, 0.60, 0.60)
PAD = (1.0, 0.12)  # length, 0.38 of it out of the back, and thickness  # verify
PAD_OUT = 0.38
STAKE_X = (2.60 - L / 2.0, 2.60 + 4.18 - L / 2.0)
STAKE_Y = 8.64 / 2.0
STAKE = (0.95, 0.80)  # below the board's top, and up the shell's side  # verify, the second

_TIN = tin()
_BLACK = plastic("#1E1F22")


def _oval(x0, x1, width, height):
    plane = bd.Plane(origin=(x0, 0, MOUTH_Z), x_dir=(0, 1, 0), z_dir=(1, 0, 0))
    return bd.extrude(plane * bd.SlotOverall(width, height), amount=x1 - x0, dir=(1, 0, 0))


def _pad_x():
    return L / 2.0 + PAD_OUT - PAD[0] / 2.0


def _stake(lead):
    n = lead - 13
    return STAKE_X[n // 2], STAKE_Y * (1 if n % 2 == 0 else -1), (0.80, 1.10)[n // 2]


def usb_c_socket_shape():
    front, back = -L / 2.0, L / 2.0
    wall = front + DEPTH
    shell = _oval(front, back, W, MOUTH_H + 2 * WALL) - _oval(front - 0.1, wall, MOUTH_W, MOUTH_H)
    tl, tw, th = TONGUE
    children = [
        paint(shell, "body", _TIN),
        paint(box(wall - tl / 2.0, 0, MOUTH_Z, tl, tw, th), "tongue", _BLACK),
        # The insulator reaches the board under the shell's back.
        paint(box(back - 0.75, 0, 0.3, 1.4, 6.0, 0.6), "insulator", _BLACK),
    ]
    for lead, (y, w) in enumerate(zip(PAD_Y, PAD_W, strict=True), 1):
        children.append(paint(box(_pad_x(), y, PAD[1] / 2.0, PAD[0], w, PAD[1]), f"lead-{lead}", _TIN))
    down, up = STAKE
    for lead in range(13, 17):
        x, y, long = _stake(lead)
        children.append(paint(box(x, y, (up - down) / 2.0, long, 0.3, up + down), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="usb_c_socket")


def usb_c_socket_anchors():
    pads = [glb.Anchor(n, f"lead-{n}", (_pad_x(), y, 0.0), kind="pad") for n, y in enumerate(PAD_Y, 1)]
    stakes = [glb.Anchor(n, f"lead-{n}", (*_stake(n)[:2], -STAKE[0]), kind="leg") for n in range(13, 17)]
    return pads + stakes


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(usb_c_socket_shape(), "usb-c-socket", usb_c_socket_anchors(), Path(sys.argv[1]))
