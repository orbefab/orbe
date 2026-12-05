# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""ETA Solutions ETA6003Q3Q Li-ion switching charger, QFN3x3-16.

Part frame: on the board's top at z = 0, centred on the origin, edges along
X and Y. Leads count counter-clockwise from the top: 1 to 4 down the -X
edge from +Y, 5 to 8 along -Y, 9 to 12 up +X and 13 to 16 back along +Y
(`cad.ic.qfn`), as the sheet's Pin Configuration numbers them: SYS at 1,
PGND at 5, STAT at 9, USB_DET at 13. The dot marks lead 1.

The sheet's Package Outline is a figure with no dimensions in its text, so
the body is a 3 x 3 QFN with the common 0.5 pitch, 0.75 tall, terminals
0.25 by 0.4 and no exposed pad (# verify all of it).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

QFN_SIZE = 3.0
QFN_HEIGHT = 0.75  # verify
QFN_PITCH = 0.5  # verify
QFN_TERMINAL = (0.25, 0.40)  # verify


def _parts():
    return ic.qfn(16, QFN_SIZE, QFN_HEIGHT, QFN_PITCH, QFN_TERMINAL)


def eta6003q3q_shape():
    return bd.Compound(children=_parts()[0], label="eta6003q3q")


def eta6003q3q_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(eta6003q3q_shape(), "eta6003q3q", eta6003q3q_anchors(), Path(sys.argv[1]))
