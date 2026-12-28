# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""GY-BME280-3.3 humidity, pressure and temperature breakout: the bare board.

It is the purple "GY-BM E/P 280" board the GY-BMP280 is built on, with a BME280 fitted, and
`cad.gy_bm280` draws it. The photos of the 6-pin GY-BME280 on the LEAP#830 page show the same
names underneath, header pin 1 VCC at -X to pin 6 SDO at +X, and the same places on top. The
outline, 15.5 x 11.5 mm, is the ProtoSupplies GY-BME280 listing's. The BME280, resistors,
capacitors and header are their own models.
"""

import sys
from pathlib import Path

from cad import glb, gy_bm280

BOARD_W = 15.5  # ProtoSupplies GY-BME280 listing, "15.5 x 11.5mm"


def gy_bme280_shape():
    return gy_bm280.shape(BOARD_W, "gy_bme280")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(gy_bme280_shape(), "gy-bme280", None, Path(sys.argv[1]))
