# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The common 1.3 inch SH1106 OLED module, LCDWiki MC130GX: the bare board, its print and the
panel's flex on the back.

Part frame: the header plastic's underside is z = 0, so the board's underside is at z = PLASTIC.
The outline is the module PCB size in the LCDWiki MC130GX user manual, 35.40 x 33.50 mm, centred
on the origin, the header edge at +Y. The manual gives no drawing, so the long side runs across,
where the 34.5 mm panel needs it. The panel, the header and the parts of the circuit on the back
are their own models.

The names on the front, the print and the places on the back, the notch and the flex are read off
LCDWiki's photos of the board, front and back.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, oled

BOARD_W = 35.40  # LCDWiki MC130GX user manual, module PCB size
BOARD_H = 33.50
HOLE_IN = 2.0  # verify
NOTCH = (13.8, 2.6)  # verify: the bottom edge's cut for the flex, from the photos
HEADER_Y = 15.25  # 1.5 below the top edge
NAME_Y = 12.8  # verify: under the header, over the panel
BACK = oled.Back(
    row=(
        ("C5", -11.1),
        ("C4", -9.15),
        ("R5", -7.36),
        ("R3", -5.42),
        ("R2", -3.63),
        ("R4", -1.84),
        ("D2", 0.05),
        ("C3", 1.84),
        ("R1", 3.73),
        ("C8", 5.52),
        ("C7", 7.31),
        ("C2", 9.26),
        ("C1", 11.15),
    ),  # verify: from the photo of the back
    row_y=-1.3,
    words=(('1.3"OLED IIC', -16.4, 10.3, 1.3, 10.0), ("IIC ADDRESS SELECT", -16.4, 7.8, 1.2, 15.7)),
    jumper=(-9.5, 5.4),
    regulator=(9.16, 4.7),
    supply_cap=(9.16, 7.8),
    regulator_label=(11.2, 4.4),
    supply_cap_label=(10.6, 7.8),
    panel_edge=-11.5,
    extras=(("c", -11.1), ("c", -9.15), ("r", -7.36), ("d", 0.05), ("c", 9.26), ("c", 11.15)),
    codes=((-5.42, -1.3, "472"), (-3.63, -1.3, "472"), (-1.84, -1.3, "472"), (3.73, -1.3, "472"), (-10.25, 5.4, "472")),
    flex_wide=21.8,
    flex_tip=10.2,
    traces=(
        ((-1.27, 15.25), (-1.27, 12.0), (0.5, 10.3), (6.6, 10.3), (7.2, 7.8)),
        ((3.81, 15.25), (3.81, 11.6), (5.0, 10.5), (5.0, 3.0), (3.73, 0.2)),
        ((-5.42, -2.3), (-5.42, -3.6), (-3.2, -4.6)),
        ((7.31, 0.1), (7.31, 3.0), (8.5, 4.0)),
    ),
)


def oled_sh1106_128x64_shape():
    children = oled.shape(BOARD_W, BOARD_H, HOLE_IN, NOTCH, HEADER_Y, NAME_Y, BACK)
    return bd.Compound(children=children, label="oled_sh1106_128x64")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(oled_sh1106_128x64_shape(), "oled-sh1106-128x64", None, Path(sys.argv[1]))
