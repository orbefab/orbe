# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""SW-520D ball tilt switch, standing on its two leads.

Part frame: the can's bottom on z = 0, its axis on Z, lead 1 at -X and lead 2 at +X, each
anchored at its tip. Bailin's SW-520 sheet, page 2, gives the can, 5.2 across and 11.5 long, and
the leads, 0.6 round, 8 long and 2.4 apart. The leads are drawn on 2.54, as they stand in a
breadboard. The black sleeve covers the can and leaves the brass rim bare at the bottom
(`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint, tht
from cad.color import gold, plastic, tin
from cad.geom import cyl_z

CAN_D, CAN_H = 5.2, 11.5
LEAD_D, LEAD_L, PITCH = 0.6, 8.0, 2.54
RIM = 0.7  # bare metal under the sleeve  # verify
ROUND = 0.5  # the sleeve's shrunk edge  # verify

_SLEEVE = plastic("#1B1B1D", roughness=0.55)
_METAL = gold("#C9A24B")
_TIN = tin()


def _x(lead):
    return -PITCH / 2.0 if lead == 1 else PITCH / 2.0


def tilt_switch_sw520d_anchors():
    return [glb.Anchor(lead, f"lead-{lead}", (_x(lead), 0.0, -LEAD_L)) for lead in (1, 2)]


def tilt_switch_sw520d_shape():
    sleeve = cyl_z(0, 0, RIM, CAN_H, CAN_D / 2.0)
    sleeve = bd.fillet(sleeve.edges().sort_by(bd.Axis.Z)[-1], ROUND)
    rim = cyl_z(0, 0, 0, RIM, CAN_D / 2.0 - 0.15)
    children = [paint(sleeve, "sleeve", _SLEEVE), paint(rim, "rim", _METAL)]
    for lead in (1, 2):
        children.append(paint(tht.round_lead(_x(lead), 0, -LEAD_L, 0.0, LEAD_D), f"lead-{lead}", _TIN))
    return bd.Compound(children=children, label="tilt_switch_sw520d")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(tilt_switch_sw520d_shape(), "tilt-switch-sw520d", tilt_switch_sw520d_anchors(), Path(sys.argv[1]))
