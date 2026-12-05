# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The host's 5 V inside a USB cable part: a small block hidden in the plug's boot.

Lead 1 (VBUS) and lead 2 (GND) are the chip helper's two pads, at -X and +X.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb
from cad.chip import chip, chip_anchors
from cad.color import plastic

SIZE = (4.0, 2.0, 2.0)

_BODY = plastic("#1E1F22")


def usb_host_5v_shape():
    return bd.Compound(children=chip(*SIZE, _BODY), label="usb_host_5v")


def usb_host_5v_anchors():
    return chip_anchors(SIZE[0])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(usb_host_5v_shape(), "usb-host-5v", usb_host_5v_anchors(), Path(sys.argv[1]))
