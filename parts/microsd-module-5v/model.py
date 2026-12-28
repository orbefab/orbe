# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Blue 5 V microSD module, the usual one: its bare board, `cad.microsd`'s."""

import sys
from pathlib import Path

from cad import glb
from cad.microsd import blue_board_anchors, blue_board_shape

if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit(f"usage: {Path(__file__).name} <output-folder>")
    glb.write(blue_board_shape("microsd_module_5v"), "microsd-module-5v", blue_board_anchors(), Path(sys.argv[1]))
