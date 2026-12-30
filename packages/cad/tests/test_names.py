# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A model whose printed names touch is refused, by name, wherever its shape puts them."""

import build123d as bd
import pytest

from cad import glb, ic, paint
from cad.color import plastic
from cad.mark import lines

WHITE = plastic("#F4F1E8")
PITCH = 2.54


def board(*faces):
    return bd.Compound(children=[paint(bd.Compound([f for each in faces for f in each]), "names", WHITE)])


def pair(fit, rotation=0.0):
    """Two names beside each other along the text, one pin apart, turned about the origin."""
    turn = bd.Rot(0, 0, rotation)
    at = [(turn * bd.Pos(x, 0, 0)).position for x in (0.0, PITCH)]
    return [lines(p.X, p.Y, 0.0, word, 0.9, rotation, fit=fit) for p, word in zip(at, ("3V3", "REF"), strict=True)]


@pytest.mark.parametrize("rotation", (0.0, 90.0, 180.0, 37.0))
def test_two_names_that_touch_are_refused(tmp_path, rotation):
    with pytest.raises(ValueError, match=r"'3V3' at .* and 'REF' at .* mm apart"):
        glb.write(board(*pair(2.1, rotation)), "board", None, tmp_path)
    assert not list(tmp_path.iterdir())


@pytest.mark.parametrize("rotation", (0.0, 90.0, 180.0, 37.0))
def test_two_names_with_a_gap_pass(tmp_path, rotation):
    glb.write(board(*pair(1.95, rotation)), "board", None, tmp_path)
    assert not (tmp_path / "board.glb").is_file()


def test_two_lines_may_stand_closer_than_two_names_on_one(tmp_path):
    glb.write(board(lines(0, 0, 0.0, "GND", 0.9), lines(0, 1.35, 0.0, "VIN", 0.9)), "board", None, tmp_path)
    with pytest.raises(ValueError, match="'GND' at .* and 'VIN' at"):
        glb.write(board(lines(0, 0, 0.0, "GND", 0.9), lines(0, 1.15, 0.0, "VIN", 0.9)), "board", None, tmp_path)


def test_a_name_over_another_is_refused(tmp_path):
    names = lines(0, 0, 0.0, "RESET", 1.0), lines(0, 0.2, 0.0, "I", 0.5)
    with pytest.raises(ValueError, match="'RESET' at .* and 'I' at .*0.00 mm apart"):
        glb.write(board(*names), "board", None, tmp_path)


def test_names_count_where_the_shape_puts_them(tmp_path):
    """Drawn far apart and then moved together, on a board that hangs upside down."""
    one, other = (paint(bd.Compound(lines(x, 0, 0.0, word, 0.9)), word, WHITE) for x, word in ((0, "TX"), (50, "RX")))
    flipped = bd.Rot(180, 0, 0) * bd.Compound(children=[one, bd.Pos(-48.4, 0, 0) * other])
    with pytest.raises(ValueError, match="'TX' at .* and 'RX' at"):
        glb.write(flipped, "board", None, tmp_path)


def test_names_on_two_heights_and_a_chips_own_lines_pass(tmp_path):
    shape = board(lines(0, 0, 0.0, "L", 0.9), lines(0, 0, 1.0, "ON", 0.9))
    chip = ic.label(("ATMEL", "MEGA328P", "AU"), 20, 0, 0.0, 5.0, 3.0)
    glb.write(bd.Compound(children=[shape, chip]), "board", None, tmp_path)
