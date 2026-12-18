# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The backlight of a 1.3 inch 240 x 240 ST7789 TFT panel, LEDA to LEDK.

Part frame: on its pads, body underside on z = 0, length along X, centred
on the origin. Lead 1 (the anode, LEDA) is the end cap at -X, lead 2 (the
cathode, LEDK) the one at +X. The panel's LEDs sit inside it and light the
glass from behind. This one chip LED stands in for both, drawn inside the
panel's body, out of sight, as the electrical part.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb
from cad.chip import chip_anchors, led
from cad.color import plastic

SIZE = (1.6, 0.8, 0.55)  # length, width, height  # verify, the stand-in's size

_LENS = plastic("#F4F6FA")


def st7789_tft_backlight_shape():
    return bd.Compound(children=led(*SIZE, _LENS), label="st7789_tft_backlight")


def st7789_tft_backlight_anchors():
    return chip_anchors(SIZE[0])


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(st7789_tft_backlight_shape(), "st7789-tft-backlight", st7789_tft_backlight_anchors(), Path(sys.argv[1]))
