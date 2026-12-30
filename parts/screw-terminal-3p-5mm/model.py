# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""3-position PCB screw terminal on a 5.0 mm pitch.

Part frame: the block's underside is z = 0, centred on the origin, the clamps
along X with lead 1 at -X. Each wire entry faces +Y and each screw is on top.
An entry is a round hole with the clamp's two jaws in it, dark behind them.
The anchor is the mouth of a clamp, where a wire or a jumper's pin goes in.
The pins under the block are not drawn: on a module they are under the board.
The sizes are a common 5.0 mm terminal block's (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, paint
from cad.color import nickel, plastic
from cad.geom import box, cyl_z

COUNT = 3
PITCH = 5.0
BODY = (COUNT * PITCH, 7.6, 10.0)  # along X, deep, tall  # verify
ENTRY = (3.6, 3.6)  # round entry, centre above the underside  # verify
CLAMP = (1.9, 0.35, 3.0)  # the two jaws: apart, thick, and the entry's depth  # verify
DARK = 0.5  # how far back the entry reads dark  # verify
SCREW = (4.6, 3.8, 1.6)  # well diameter, head diameter, head below the top  # verify

_BLUE = plastic("#1E64C8")
_METAL = nickel("#B9BEC6")
_JAW = nickel("#7C818A")
_SHADOW = plastic("#14161A")


def _x(lead):
    return (lead - (COUNT + 1) / 2.0) * PITCH


def screw_terminal_3p_5mm_anchors():
    _, deep, _ = BODY
    return [
        glb.Anchor(n, f"clamp-{n}", (_x(n), deep / 2.0, ENTRY[1]), axis=(0.0, 1.0, 0.0), kind="socket")
        for n in range(1, COUNT + 1)
    ]


def _along_y(x, y0, y1, z, radius):
    return bd.Pos(x, (y0 + y1) / 2.0, z) * bd.Rot(90, 0, 0) * bd.Cylinder(radius, y1 - y0)


def _clamp(lead):
    """The metal jaws the screw closes on a wire, running to the entry's mouth."""
    _, deep, _ = BODY
    _, z = ENTRY
    apart, thick, depth = CLAMP
    y = deep / 2.0 - depth / 2.0
    jaws = [box(_x(lead), y, z + side * (apart + thick) / 2.0, apart, depth, thick) for side in (-1, 1)]
    return jaws[0] + jaws[1]


def screw_terminal_3p_5mm_shape():
    long, deep, tall = BODY
    across, z = ENTRY
    _, _, depth = CLAMP
    well, head, sink = SCREW
    body = box(0, 0, tall / 2.0, long, deep, tall)
    for n in range(1, COUNT + 1):
        body = body - _along_y(_x(n), deep / 2.0 - depth, deep / 2.0 + 0.1, z, across / 2.0)
        body = body - cyl_z(_x(n), -0.6, tall - sink - 0.5, tall + 0.1, well / 2.0)
    # Grooves between the positions, as on a block of single terminals.
    for n in range(1, COUNT):
        body = body - box(_x(n) + PITCH / 2.0, 0, tall - 1.0, 0.6, deep + 0.2, 2.2)
    children = [paint(body, "body", _BLUE)]
    dark = []
    for n in range(1, COUNT + 1):
        screw = cyl_z(_x(n), -0.6, tall - sink - 0.5, tall - sink, head / 2.0)
        children.append(paint(screw, f"screw-{n}", _METAL))
        children.append(paint(_clamp(n), f"clamp-{n}", _JAW))
        # The screw's slot, and the dark behind the wire's opening.
        dark.append(board.rect(_x(n), -0.6, tall - sink + 0.02, head - 0.3, 0.7))
        dark.append(_along_y(_x(n), deep / 2.0 - DARK - 0.1, deep / 2.0 - DARK, z, across / 2.0 - 0.02))
    children.append(paint(bd.Compound(dark), "shadow", _SHADOW))
    return bd.Compound(children=children, label="screw_terminal_3p_5mm")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(
        screw_terminal_3p_5mm_shape(),
        "screw-terminal-3p-5mm",
        screw_terminal_3p_5mm_anchors(),
        Path(sys.argv[1]),
    )
