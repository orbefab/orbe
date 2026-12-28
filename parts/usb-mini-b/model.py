# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""USB mini-B socket, surface mount: the Nano's USB connector.

Part frame: the shell standing on the board's top at z = 0, centred on the
origin, its mouth toward -X. Five pads leave the back at +X on 0.8 along
Y, lead 1 (VBUS) at +Y to lead 5 (GND) at -Y, as in
the USB 2.0 ECN #1, Mini-B connector, Figure 6-11. The shell's top has the two
spring slots by the mouth and the cross slot behind them that photos of the
Nano clone show.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic, tin
from cad.geom import box

USB_W = 7.7  # verify
USB_H = 4.0  # verify
USB_L = 8.0  # verify
USB_MOUTH = (4.4, 6.1, 2.2)  # depth, width, height
USB_PAD = (1.2, 0.5, 0.1)  # length out of the back, width, thickness  # verify
USB_PAD_PITCH = 0.8  # verify

# x from the mouth, y, length, width of each slot in the shell's top  # verify
USB_SLOTS = (
    (2.2, -1.9, 3.0, 0.5),
    (2.2, 1.9, 3.0, 0.5),
    (5.6, 0.0, 2.4, 0.5),
    (4.6, 0.0, 0.5, 2.0),
    (6.8, 0.0, 0.5, 2.0),
)

_TIN = tin()
_DARK = plastic("#2A2E33")
_TONGUE = plastic("#F2F1EC")


def _pad_xy(lead):
    return USB_L / 2.0 + USB_PAD[0] / 2.0, (3 - lead) * USB_PAD_PITCH


def usb_mini_b_shape():
    z = USB_H / 2.0
    front = -USB_L / 2.0
    shell = box(0, 0, z, USB_L, USB_W, USB_H)
    for sign in (-1.0, 1.0):
        shell += box(front + 1.6, sign * (USB_W / 2.0 + 0.15), 0.35, 2.2, 0.8, 0.7)
    depth, mouth_w, mouth_h = USB_MOUTH
    cutter = box(front - 0.2 + depth / 2.0, 0, z + 0.2, depth + 0.4, mouth_w, mouth_h)
    shell -= cutter
    for x, y, long, wide in USB_SLOTS:
        shell -= box(front + x, y, USB_H, long, wide, 0.5)
    children = [
        paint(shell, "body", _TIN),
        paint(box(front + depth - 0.35, 0, z + 0.2, 0.4, mouth_w - 0.5, mouth_h - 0.4), "mouth", _DARK),
        paint(box(front + 0.9, 0, z - 0.35, 2.2, 3.6, 0.4), "tongue", _TONGUE),
    ]
    length, width, thick = USB_PAD
    for lead in range(1, 6):
        children.append(paint(box(*_pad_xy(lead), thick / 2.0, length, width, thick), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="usb_mini_b")


def usb_mini_b_anchors():
    return [glb.Anchor(n, f"lead-{n}", (*_pad_xy(n), 0.0), kind="pad") for n in range(1, 6)]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(usb_mini_b_shape(), "usb-mini-b", usb_mini_b_anchors(), Path(sys.argv[1]))
