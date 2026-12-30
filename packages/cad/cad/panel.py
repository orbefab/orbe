# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""The front of a bare display panel, as flat faces just above its top.

From the edge away from the tail: the glass's clear rim, the black polarizer round the active
area, then the ledge of single glass at the tail's edge, in the body's own colour, with the driver chip bonded to it and
its traces running to the tail.
"""

import build123d as bd

from cad import board, mark, paint
from cad.color import plastic

EDGE = 0.35  # the clear rim the polarizer leaves  # verify
TRACES = 9
# The rim, the traces and the driver are one colour, so a panel costs two draw calls more.
_EDGE = plastic("#7E8999", roughness=0.1)
_POLARIZER = plastic("#121417", roughness=0.1)


def _span(x0, x1, y0, y1, z):
    return board.rect((x0 + x1) / 2.0, (y0 + y1) / 2.0, z, x1 - x0, y1 - y0)


def front(panel, active, active_y, ledge, driver, tail_wide):
    """The painted nodes over a `panel` (wide, deep, high) whose `active` area is centred on
    (0, `active_y`). The ledge is `ledge` deep at the -Y edge, and the driver on it is `driver`
    (wide, deep). The traces spread from the driver to the `tail_wide` tail."""
    wide, deep, high = panel
    ax, ay = active
    z = high + mark.PRINT_T
    left, right = -wide / 2.0, wide / 2.0
    near, far = -deep / 2.0, deep / 2.0
    fold = near + ledge  # where the second sheet of glass ends
    rim = [
        _span(left, left + EDGE, fold, far, z),
        _span(right - EDGE, right, fold, far, z),
        _span(left + EDGE, right - EDGE, far - EDGE, far, z),
        _span(left, right, near, near + EDGE, z),
        _span(left, right, fold - EDGE / 2.0, fold, z),
    ]
    under, over = active_y - ay / 2.0, active_y + ay / 2.0
    polarizer = [
        _span(left + EDGE, right - EDGE, fold, under, z),
        _span(left + EDGE, right - EDGE, over, far - EDGE, z),
        _span(left + EDGE, -ax / 2.0, under, over, z),
        _span(ax / 2.0, right - EDGE, under, over, z),
    ]
    chip_wide, chip_deep = driver
    chip_y = near + EDGE + (ledge - 1.5 * EDGE) * 0.6
    chip_near, chip_far = chip_y - chip_deep / 2.0, chip_y + chip_deep / 2.0
    chip = _span(-chip_wide / 2.0, chip_wide / 2.0, chip_near, chip_far, z + mark.PRINT_T)
    # A few of the traces, from the driver's long side out to the tail's width.
    traces = []
    for k in range(TRACES):
        along = (k / (TRACES - 1) - 0.5) * 2.0
        run = ((along * chip_wide / 2.2, chip_near), (along * tail_wide / 2.0, near + EDGE))
        traces += mark.track(run, z, 0.14)
    return [
        paint(bd.Compound([*rim, *traces, chip]), "glass-edge", _EDGE),
        paint(bd.Compound(polarizer), "polarizer", _POLARIZER),
    ]
