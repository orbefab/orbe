# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A printed case for the scene's and the viewer's tests: a 40 x 30 x 20 mm block from (5, -10, 0).

It is exported with build123d alone, as a case script outside this repo writes its GLB. The
pieces sit in one labelled compound at the origin, so the GLB's root node carries only glTF's
turn to +Y up and each piece is a node under it with its own place. A shape exported on its own
puts its mesh and its place on the root node, which orbe and the viewer do not read.

    packages/cad/.venv/bin/python packages/scene/tests/fixtures/mechanics/parts/test-case/model.py \\
        packages/scene/tests/fixtures/mechanics/parts/test-case/test-case.glb
"""

import sys

import build123d as bd

SIZE = (40.0, 30.0, 20.0)
CORNER = (5.0, -10.0, 0.0)


def case_shape():
    shell = bd.Box(*SIZE, align=(bd.Align.MIN, bd.Align.MIN, bd.Align.MIN)).moved(bd.Location(CORNER))
    shell.label = "shell"
    return bd.Compound(children=[shell], label="test-case")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("usage: model.py <out.glb>")
    if not bd.export_gltf(case_shape(), sys.argv[1], binary=True):
        raise SystemExit(f"could not write {sys.argv[1]}")
