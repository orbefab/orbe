# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""InvenSense MPU-6050, QFN-24, 4 x 4.

Part frame: on the board's top at z = 0, centred on the origin, edges along
X and Y. Leads count counter-clockwise from the top: 1 to 6 down the -X
edge from +Y, then along -Y, up +X and back along +Y (`cad.ic.qfn`). The
dot marks lead 1.

From PS-MPU-6000A-00 Rev 3.4 section 11.2. The body is 4.00 mm, 0.90 tall,
on a 0.50 pitch. Terminals are 0.25 wide and 0.35 long, the nominals of b
and L. The exposed die pad has no electrical connection (section 11.4.2),
so it is drawn without a lead.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

QFN_SIZE = 4.0
QFN_HEIGHT = 0.9
QFN_PITCH = 0.5
QFN_TERMINAL = (0.25, 0.35)  # b, L, nominal


def _parts():
    children, anchors = ic.qfn(24, QFN_SIZE, QFN_HEIGHT, QFN_PITCH, QFN_TERMINAL)
    # The first two lines of the mark on the chip, from a photo of the GY-521. The lot and date
    # lines under them change from chip to chip and are left off.
    words = ("INVENSENSE", "MPU-6050")
    children.append(ic.label(words, 0, -0.2, QFN_HEIGHT, QFN_SIZE * 0.86, QFN_SIZE * 0.4))
    return children, anchors


def mpu6050_shape():
    return bd.Compound(children=_parts()[0], label="mpu6050")


def mpu6050_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        mpu6050_shape(),
        "mpu6050",
        mpu6050_anchors(),
        Path(sys.argv[1]),
    )
