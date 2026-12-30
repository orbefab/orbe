# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Single round membrane button cap inside ir-remote-21.

Part frame: z = 0 sits on the top faceplate of ir-remote-21. The clickable node `cap` is a
6.2 mm diameter, 0.75 mm tall chamfered round dome tinted by `view.tint`, sliding -0.3 mm
along -Z when pressed. Dimensions estimated from Car mp3 remote photos (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import glb, paint
from cad.color import plastic

CAP_R = 3.55  # verify
CAP_H = 0.55  # verify
_CAP = plastic("#1E2024", roughness=0.42)


def _cap():
    solid = bd.Pos(0.0, 0.0, CAP_H / 2.0) * bd.Cylinder(CAP_R, CAP_H)
    return bd.chamfer(solid.edges().filter_by(lambda e: e.center().Z > CAP_H - 0.1), 0.18)


def ir_remote_21_key_shape():
    return bd.Compound(children=[paint(_cap(), "cap", _CAP)], label="ir_remote_21_key")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ir_remote_21_key_shape(), "ir-remote-21-key", [], Path(sys.argv[1]))
