# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The common 0.96 inch SSD1306 OLED module, LCDWiki MC096GX: the bare board, its print and the
panel's flex on the back.

Part frame: the header plastic's underside is z = 0, so the board's underside is at z = PLASTIC.
The outline, the holes and the header's place are the LCDWiki MC096GX size drawing, 27.30 x
27.80 mm, centred on the origin, the header edge at +Y. The panel, the header and the parts of the
circuit on the back are their own models.

The names on the front, the print and the places on the back, the notch and the flex are read off
LCDWiki's photos of the board, front and back. Those photos print GND first, as `pins` does, while
the size drawing labels the first pin VCC.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, oled

BOARD_W = 27.30  # LCDWiki MC096GX size drawing
BOARD_H = 27.80
HOLE_IN = 2.0
NOTCH = (12.4, 1.5)  # verify: the bottom edge's cut for the flex, from the photos
HEADER_Y = 12.4  # 1.50 below the top edge, as the size drawing has it
NAME_Y = 10.7  # verify: under the header, over the panel
BACK = oled.Back(
    row=(
        ("C5", -11.5),
        ("C4", -9.75),
        ("R4", -7.8),
        ("R2", -6.2),
        ("R1", -4.34),
        ("R3", -2.6),
        ("D2", -0.73),
        ("C3", 1.0),
        ("C7", 5.17),
        ("C8", 6.9),
        ("C2", 9.34),
        ("C1", 11.15),
    ),  # verify: from the photo of the back
    row_y=-0.1,
    words=(("IIC ADDRESS SELECT", -12.7, 8.3, 1.1, 14.0),),
    jumper=(-6.3, 6.3),
    regulator=(2.9, 6.3),
    supply_cap=(6.1, 6.3),
    regulator_label=(3.9, 8.3),
    supply_cap_label=(6.6, 8.3),
    panel_edge=-9.63,
    extras=(("c", -11.5), ("c", -9.75), ("r", -7.8), ("d", -0.73), ("c", 9.34), ("c", 11.15)),
    codes=((-6.2, -0.1, "472"), (-4.34, -0.1, "472"), (-2.6, -0.1, "472"), (-7.05, 6.3, "472")),
    flex_wide=21.4,
    flex_tip=10.6,
    traces=(
        ((-1.27, 12.4), (-1.27, 9.6), (2.0, 8.0), (2.9, 7.5)),
        ((3.81, 12.4), (3.81, 9.3), (4.6, 8.4), (4.6, 2.0), (2.6, 1.0), (1.0, 1.3)),
        ((-4.34, -1.1), (-4.34, -2.4), (-2.4, -3.3)),
        ((5.17, 1.2), (5.17, 4.0), (3.9, 5.2)),
    ),
)


def oled_ssd1306_128x64_shape():
    children = oled.shape(BOARD_W, BOARD_H, HOLE_IN, NOTCH, HEADER_Y, NAME_Y, BACK)
    return bd.Compound(children=children, label="oled_ssd1306_128x64")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(oled_ssd1306_128x64_shape(), "oled-ssd1306-128x64", None, Path(sys.argv[1]))
