# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Hynitron CST816S self-capacitance touch controller, QFN-20, 3 x 3.

Part frame: on the board's top at z = 0, centred on the origin, edges along
X and Y. Leads count counter-clockwise from the top: 1 to 5 down the -X
edge from +Y, then 6 to 10 along -Y, 11 to 15 up +X and 16 to 20 back along
+Y (`cad.ic.qfn`). The sheet's pinout (section 3) numbers them the same
way, CMOD0 at 1 and IRQ at 20. The exposed pad is lead 21, the GND the
pinout marks on it. The dot marks lead 1.

From CST816S Datasheet Rev V1.4, Figure 11 (QFN20 Outline Dimensions),
nominals: A 0.55, D and E 3.00, D2 and E2 1.70, e 0.40, b 0.20, L 0.30.
The terminal thickness is the default 0.05, which is A1 maximum.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

QFN_SIZE = 3.0
QFN_HEIGHT = 0.55
QFN_PITCH = 0.4
QFN_TERMINAL = (0.20, 0.30)  # b, L, nominal
QFN_EXPOSED = 1.70


def _parts():
    return ic.qfn(20, QFN_SIZE, QFN_HEIGHT, QFN_PITCH, QFN_TERMINAL, exposed=QFN_EXPOSED)


def cst816s_qfn20_shape():
    return bd.Compound(children=_parts()[0], label="cst816s_qfn20")


def cst816s_qfn20_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        cst816s_qfn20_shape(),
        "cst816s-qfn20",
        cst816s_qfn20_anchors(),
        Path(sys.argv[1]),
    )
