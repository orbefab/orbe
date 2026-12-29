# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The ten bare traces of the red water level sensor, five on the supply and five on the transistor.

Part frame: the traces lie along X on z = 0, the board's top, centred on the board's own middle,
which is where the board's layout puts them. Each reaches from the board's end at -X to its start
at +X. From +Y they alternate, a sense trace first, as Circuit Digest's photo of the HW-038 board
colours them. The supply's five start in a round pad. Places are read off that photo (`# verify`).

Lead 1 (FEED) is the supply's five and lead 2 (SENSE) the other five, each anchored on the middle
one. Lead 3 (WATER) is no point of the real board, and its anchor is hidden inside it.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, paint
from cad.color import Finish, plastic, srgb
from cad.geom import box

COUNT, PITCH = 10, 1.89  # verify
START, END = 11.4, -30.4  # verify
WIDE, TALL = 0.85, 0.05  # verify
PAD = 0.75  # verify

_SOLDER = srgb("#B9BDC3", finish=Finish.METAL, roughness=0.5)
_HIDDEN = plastic("#C5C8CE")


def _y(k):
    return ((COUNT - 1) / 2.0 - k) * PITCH


def _traces(first):
    long = START - END
    bars = [box((START + END) / 2.0, _y(k), TALL / 2.0, long, WIDE, TALL) for k in range(first, COUNT, 2)]
    pads = [board.disc(START, _y(k), TALL + 0.02, PAD, 10) for k in range(first, COUNT, 2)] if first else []
    return bd.Compound([*bars, *pads])


def water_level_sensor_comb_anchors():
    return [
        glb.Anchor(1, "feed", (START, _y(5), TALL + 0.02), axis=(0.0, 0.0, 1.0), kind="pad"),
        glb.Anchor(2, "sense", ((START + END) / 2.0, _y(4), TALL), axis=(0.0, 0.0, 1.0), kind="pad"),
        glb.Anchor(3, "water", (0.0, 0.0, -0.5), axis=(0.0, 0.0, 1.0), kind="pad"),
    ]


def water_level_sensor_comb_shape():
    children = [
        paint(_traces(1), "feed", _SOLDER),
        paint(_traces(0), "sense", _SOLDER),
        paint(box(0, 0, -0.6, 0.4, 0.4, 0.2), "water", _HIDDEN),
    ]
    return bd.Compound(children=children, label="water_level_sensor_comb")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        water_level_sensor_comb_shape(), "water-level-sensor-comb", water_level_sensor_comb_anchors(), Path(sys.argv[1])
    )
