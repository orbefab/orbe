# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""21-key "Car mp3" NEC infrared remote control body (86 x 40 x 6 mm).

Part frame: lies flat on z = 0, centred on X = 0, Y = 0, silver faceplate at z = 6.0 mm facing +Z
so all 21 keys and their white keycap legends are readable from above. IR emitter lens sits on
the +Y edge, and the CR2025 battery tray seam is shown on the underside (-Y end). Outer size
86 x 40 x 6 mm from the Car mp3 remote spec; faceplate, captions and battery tray estimated from
seller photos (`# verify`).
"""

import sys
from pathlib import Path

import build123d as bd

from cad import board, glb, mark, paint
from cad.color import plastic
from cad.geom import box

W, H, T, R = 40.0, 86.0, 6.0, 4.5  # spec: 86 x 40 x 6 mm; corner R verify
CAP_H = 0.55  # matches ir-remote-21-key cap height  # verify
COL_XS = (-10.5, 0.0, 10.5)  # verify
ROW_YS = (30.5, 20.5, 10.5, 0.5, -9.5, -19.5, -29.5)  # verify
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
_FACE = plastic("#C8CCD2", roughness=0.38)  # silver faceplate from seller photos  # verify
_TRIM = plastic("#6E7480", roughness=0.45)
_DARK = plastic("#1C1F26", roughness=0.45)
_RED = plastic("#C92A2A", roughness=0.4)
_LED = plastic("#1D1426", roughness=0.18)
_WHITE = plastic("#F7F8FA")


def _body():
    with bd.BuildSketch() as s:
        bd.RectangleRounded(W, H, R)
    return bd.extrude(s.sketch, amount=T)


def _faceplate():
    with bd.BuildSketch() as s:
        bd.RectangleRounded(W - 2.6, H - 2.6, R - 1.0)
    return bd.Pos(0.0, 0.0, T) * bd.extrude(s.sketch, amount=0.04)


def _underside_tray():
    # CR2025 battery tray outline on the underside (-Y end) so the underside looks made.
    yc = -H / 2.0 + 13.0
    tray = mark.track(
        [(-12.0, yc - 11.0), (12.0, yc - 11.0), (12.0, yc + 11.0), (-12.0, yc + 11.0), (-12.0, yc - 11.0)],
        0.0,
        0.55,
    )
    return board.under(tray, 0.015)


def _ir_lens():
    # Smoked 3 mm IR emitter LED peeking 1.0 mm out of the +Y edge.
    y0, y1 = H / 2.0 - 0.5, H / 2.0 + 0.6
    stem = bd.Pos(0.0, (y0 + y1) / 2.0, T / 2.0) * bd.Rot(90.0, 0.0, 0.0) * bd.Cylinder(1.5, y1 - y0)
    tip = bd.Pos(0.0, y1, T / 2.0) * bd.Sphere(1.5)
    return (stem + tip).clean()


def _face_captions():
    z = T + 0.05
    shapes = [
        # CHANNEL bracket and label above Row 1
        *mark.track([(-10.5, 35.6), (-10.5, 37.2), (-5.8, 37.2)], z - mark.PRINT_T, 0.35),
        *mark.track([(5.8, 37.2), (10.5, 37.2), (10.5, 35.6)], z - mark.PRINT_T, 0.35),
        mark.print_face(0.0, 37.2, z, "CHANNEL", 1.5, bold=True),
        # Small dark captions above Rows 2 and 3
        mark.print_face(COL_XS[0], ROW_YS[1] + 4.7, z, "PREV", 1.15, bold=True),
        mark.print_face(COL_XS[1], ROW_YS[1] + 4.7, z, "NEXT", 1.15, bold=True),
        mark.print_face(COL_XS[2], ROW_YS[1] + 4.7, z, "PLAY/PAUSE", 1.0, bold=True),
        mark.print_face(COL_XS[0], ROW_YS[2] + 4.7, z, "VOL-", 1.15, bold=True),
        mark.print_face(COL_XS[1], ROW_YS[2] + 4.7, z, "VOL+", 1.15, bold=True),
        # Bottom "Car mp3" dark text beside the red C mark
        mark.print_face(1.7, -36.4, z, "ar", 2.6, bold=True),
        mark.print_face(2.5, -38.8, z, "mp3", 1.9, bold=True),
    ]
    return paint(bd.Compound(shapes), "captions", _DARK)


def _brand_accent():
    z = T + 0.05
    # Red C and underline of the Car mp3 badge at the bottom.
    c_mark = mark.print_face(-2.0, -37.2, z, "C", 4.6, bold=True)
    bar = box(0.9, -40.2, z + 0.005, 9.6, 0.45, 0.01)
    return paint(bd.Compound([c_mark, bar]), "brand-red", _RED)


def _key_legends():
    # Crisp white legends centred directly on top of each coloured round keycap.
    z = T + CAP_H + 0.02
    shapes = []
    for r, cy in enumerate(ROW_YS):
        for c, cx in enumerate(COL_XS):
            text = LEGENDS[r][c]
            size = 2.7 if len(text) == 1 else (2.05 if len(text) == 2 else (1.75 if len(text) == 3 else 1.45))
            shapes.append(mark.print_face(cx, cy, z, text, size, bold=True))
    return paint(bd.Compound(shapes), "key-legends", _WHITE)


def ir_remote_21_shape():
    children = [
        paint(_body(), "body", _BODY),
        paint(_faceplate(), "faceplate", _FACE),
        paint(_underside_tray(), "trim", _TRIM),
        paint(_ir_lens(), "ir-led", _LED),
        _face_captions(),
        _brand_accent(),
        _key_legends(),
    ]
    return bd.Compound(children=children, label="ir_remote_21")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(ir_remote_21_shape(), "ir-remote-21", [], Path(sys.argv[1]))
