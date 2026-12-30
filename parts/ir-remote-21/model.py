# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""21-key "Car mp3" NEC infrared remote control body (86 x 40 x 6 mm).

Part frame: lies flat on z = 0, centred on X = 0, Y = 0, faceplate at z = 6.0 mm facing +Z so
all 21 keys and labels are readable from above. IR emitter lens sits on the +Y edge, and the
CR2025 battery tray seam is shown on the underside (-Y end). Outer size 86 x 40 x 6 mm from
the Car mp3 remote spec; faceplate border, label positions and battery tray estimated from
photos (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import plastic
from cad.geom import box

W, H, T, R = 40.0, 86.0, 6.0, 4.5  # spec: 86 x 40 x 6 mm; corner R verify
COL_XS = (-10.5, 0.0, 10.5)  # verify
ROW_YS = (30.5, 20.5, 10.5, 0.5, -9.5, -19.5, -29.5)  # verify
LABEL_DY = 4.9  # printed label centred in the strip above each round keycap  # verify
LEGENDS = (
    ("CH-", "CH", "CH+"),
    ("|<<", ">>|", ">||"),
    ("-", "+", "EQ"),
    ("0", "100+", "200+"),
    ("1", "2", "3"),
    ("4", "5", "6"),
    ("7", "8", "9"),
)

_BODY = plastic("#1A1D22", roughness=0.52)
_FACE = plastic("#22262D", roughness=0.45)
_TRIM = plastic("#6E7480", roughness=0.45)
_LED = plastic("#1D1426", roughness=0.18)
_SILK = plastic("#F0F2F5")


def _body():
    with bd.BuildSketch() as s:
        bd.RectangleRounded(W, H, R)
    return bd.extrude(s.sketch, amount=T)


def _faceplate_trim():
    with bd.BuildSketch() as outer:
        bd.RectangleRounded(W - 3.0, H - 3.0, R - 1.2)
    with bd.BuildSketch() as inner:
        bd.RectangleRounded(W - 4.2, H - 4.2, R - 1.6)
    ring = bd.extrude(outer.sketch - inner.sketch, amount=0.04)
    ring = bd.Pos(0.0, 0.0, T) * ring
    # CR2025 battery tray outline on the underside (-Y end) so the underside looks made.
    yc = -H / 2.0 + 13.0
    tray = mark.track(
        [(-12.0, yc - 11.0), (12.0, yc - 11.0), (12.0, yc + 11.0), (-12.0, yc + 11.0), (-12.0, yc - 11.0)],
        0.0,
        0.55,
    )
    return bd.Compound([ring, board.under(tray, 0.015)])


def _ir_lens():
    # Smoked 3 mm IR emitter LED peeking 1.0 mm out of the +Y edge.
    y0, y1 = H / 2.0 - 0.5, H / 2.0 + 0.6
    stem = bd.Pos(0.0, (y0 + y1) / 2.0, T / 2.0) * bd.Rot(90.0, 0.0, 0.0) * bd.Cylinder(1.5, y1 - y0)
    tip = bd.Pos(0.0, y1, T / 2.0) * bd.Sphere(1.5)
    return (stem + tip).clean()


def _legends():
    children = []
    for r, cy in enumerate(ROW_YS):
        for c, cx in enumerate(COL_XS):
            text = LEGENDS[r][c]
            size = 1.9 if len(text) <= 2 else 1.55
            shape = mark.print_face(cx, cy + LABEL_DY, T + 0.02, text, size, bold=True)
            children.append(paint(shape, f"label-{r}-{c}", _SILK))
    brand = mark.print_face(0.0, -37.5, T + 0.02, "Car mp3", 2.4, bold=True)
    children.append(paint(brand, "label-brand", _SILK))
    return children


def ir_remote_21_shape():
    children = [
        paint(_body(), "body", _BODY),
        paint(_faceplate_trim(), "trim", _TRIM),
        paint(_ir_lens(), "ir-led", _LED),
        *_legends(),
    ]
    return bd.Compound(children=children, label="ir_remote_21")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ir_remote_21_shape(), "ir-remote-21", [], Path(sys.argv[1]))
