# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-BMP280-3.3 pressure sensor breakout: the board, its print, copper and solder.

Part frame: the header plastic's underside is z = 0, so the board's underside is at
z = PLASTIC and its top at PLASTIC + PCB_T. The outline is 15.0 x 11.5 mm, centred on
the origin, 6-pin header along the -Y edge (pin 1 VCC at -X to pin 6 SDO at +X), chips
on top. The BMP280, resistors, capacitors and header are their own models, and the
board draws what lies under them and the resistors' "103".

The pin names are printed on the underside only, with "GY-BM E/P 280" between the
mounting holes. Seen from below with the header still at the bottom, VCC is at the right.

The domoticx.net notes list the module size as 11.5 x 15 mm with 2.54 mm pin pitch.
No maker's file is published, so hole, via, print and copper places are read off two
sellers' photos of this board, within about 0.3 mm:
ampere-electronics.com/product/gy-bmp280-3-3-pressure-module/ (both sides) and
docs.sunfounder.com/projects/umsk/en/latest/01_components_basic/20-component_bmp280.html
(top). The latter's batch prints R1, C1 and so on on top, which the former's does not,
so they are left out.
"""

import sys
from pathlib import Path

from cad import glb, gy_bm280

BOARD_W = 15.0  # domoticx.net/docs/bmp280-information/ ("Module size: 11.5mm*15mm")


def gy_bmp280_shape():
    return gy_bm280.shape(BOARD_W, "gy_bmp280")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_bmp280_shape(), "gy-bmp280", None, Path(sys.argv[1]))
