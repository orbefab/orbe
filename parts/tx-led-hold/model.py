# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The TX LED's hold on D1: a small block hidden in the body of its 0603 resistor.

Lead 1 (anode) and lead 2 (cathode) are the chip helper's two pads, at -X and +X.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb
from cad.chip import chip, chip_anchors
from cad.color import plastic

SIZE = (1.2, 0.6, 0.3)

_BODY = plastic("#1E1F22")


def tx_led_hold_shape():
    return bd.Compound(children=chip(*SIZE, _BODY), label="tx_led_hold")


def tx_led_hold_anchors():
    return chip_anchors(SIZE[0])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(tx_led_hold_shape(), "tx-led-hold", tx_led_hold_anchors(), Path(sys.argv[1]))
