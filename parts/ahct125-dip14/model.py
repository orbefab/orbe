# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""TI SN74AHCT125N, PDIP-14 (300 mil).

Part frame: the seating plane (the leads' shoulders) on z = 0, upright,
centred on the origin, the notch at -X. Seen from the top, lead 1 is the
-X end of the -Y row; leads count counter-clockwise, 1 to 7 along -Y
toward +X and 8 to 14 back along +Y (`cad.ic.dip`). Each leg is anchored at
its tip.

From TI's N (R-PDIP-T**) outline, drawing 4040049/E, on page 36 of
SCLS264R: for 14 leads the body is 18.92 to 19.69 long and 6.10 to 6.60
wide, 5.08 above the seating plane at most, standoff 0.51 at least, rows
7.62 to 8.26 apart, pitch 2.54, leads 3.18 below the seating plane at
least. The body is the middle of each range, 19.31 by 6.35, and the
standoff is the 0.51 minimum. The body's thickness is not drawn
(`# verify`), and 3.3 keeps its top under the 5.08 maximum.
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, ic

DIP_BODY = (19.31, 6.35, 3.3)  # long, wide, thick  # verify, thick
DIP_STANDOFF = 0.51
DIP_BELOW = 3.3  # drawing minimum 3.18


def _parts():
    return ic.dip(14, DIP_BODY, DIP_STANDOFF, below=DIP_BELOW, words=("SN74AHCT125N",))


def ahct125_dip14_shape():
    return bd.Compound(children=_parts()[0], label="ahct125-dip14")


def ahct125_dip14_anchors():
    return _parts()[1]


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ahct125_dip14_shape(), "ahct125-dip14", ahct125_dip14_anchors(), Path(sys.argv[1]))
