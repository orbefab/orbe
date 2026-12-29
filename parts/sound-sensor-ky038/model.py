# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The red KY-038 sound sensor board. `cad.ky_lm393` draws it and says which pin sits where.

Lead 1 is A0, 2 G, 3 + and 4 D0, each anchored at its pin's tip. Joy-IT's KY-038 page shows the
same board in black. The microphone, the trimmer, the LM393, the LEDs and the resistors are their
own models.
"""

import sys
from pathlib import Path

from cad import glb, ky_lm393


def sound_sensor_ky038_anchors():
    return ky_lm393.pins()[1]


def sound_sensor_ky038_shape():
    return ky_lm393.shape("sound_sensor_ky038")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(sound_sensor_ky038_shape(), "sound-sensor-ky038", sound_sensor_ky038_anchors(), Path(sys.argv[1]))
