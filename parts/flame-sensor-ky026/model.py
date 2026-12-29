# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The red KY-026 flame sensor board. `cad.ky_lm393` draws it and says which pin sits where.

Lead 1 is A0, 2 G, 3 + and 4 D0, each anchored at its pin's tip. Joy-IT's KY-026 page shows the
same board in black. The infrared receiver, the trimmer, the LM393, the LEDs and the resistors are
their own models.
"""

import sys
from pathlib import Path

from cad import glb, ky_lm393


def flame_sensor_ky026_anchors():
    return ky_lm393.pins()[1]


def flame_sensor_ky026_shape():
    return ky_lm393.shape("flame_sensor_ky026")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(flame_sensor_ky026_shape(), "flame-sensor-ky026", flame_sensor_ky026_anchors(), Path(sys.argv[1]))
