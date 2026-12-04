# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Each USB plug sits on its socket's mouth, fits inside the socket, and builds the same bytes twice."""

import importlib.util
import math
import subprocess
import sys
import textwrap
from pathlib import Path

import build123d as bd
import pytest

from cad.cable import PLUGS, _cable_path, usb_cable_anchors, usb_cable_mate, usb_cable_shape

REPO = Path(__file__).resolve().parents[3]
SOCKETS = {"mini-b": "usb-mini-b", "micro-b": "usb-micro-b", "b": "usb-b-socket"}
BODY = {"mini-b": "body", "micro-b": "body", "b": "housing"}
SOCKET_ROTATE = (0.0, -90.0, 0.0)
# The space a fully mated plug leaves between the socket's face and its boot, at least:
# ECN #1 Figure 6-11 for mini-B, USB 2.0 Figure 6-8 for B. Micro-USB 1.01 gives none.
BOOT_GAP = {"mini-b": 1.2, "micro-b": 0.0, "b": 2.67}
TOL = 1e-6
# An Uno lying on the table holds its B socket's axis about 7 mm up; a board on a breadboard, higher.
HEIGHTS = (7.0, 24.0)


def socket_shape(kind):
    part = SOCKETS[kind]
    spec = importlib.util.spec_from_file_location(
        f"socket_{kind.replace('-', '_')}", REPO / "parts" / part / "model.py"
    )
    module = importlib.util.module_from_spec(spec)
    # Bytecode beside a part's model.py would be published with the part.
    sys.dont_write_bytecode = True
    spec.loader.exec_module(module)
    return getattr(module, f"{part.replace('-', '_')}_shape")()


def node(shape, label):
    found = [child for child in shape.children if child.label == label]
    assert len(found) == 1, f"{label}: {[c.label for c in shape.children]}"
    return found[0]


def mouth_centre(kind):
    """The centre of the hole in the socket body's face toward -X, where its mate sits."""
    body = node(socket_shape(kind), BODY[kind])
    box = body.bounding_box()
    face = box.min.X
    slab = bd.Pos(face + 0.05, (box.min.Y + box.max.Y) / 2, (box.min.Z + box.max.Z) / 2) * bd.Box(
        0.1, box.size.Y + 1.0, box.size.Z + 1.0
    )
    hole = (slab - body).solids()
    inside = [s for s in hole if s.bounding_box().min.Y > box.min.Y and s.bounding_box().max.Y < box.max.Y]
    assert len(inside) == 1, f"{kind}: the socket's face has {len(inside)} holes"
    centre = inside[0].bounding_box().center()
    return (face, centre.Y, centre.Z), inside[0].bounding_box()


def rotation(rotate):
    """URDF's fixed-axis X, then Y, then Z, as the scene's layout and mate use it."""
    rx, ry, rz = (math.radians(a) for a in rotate)
    cx, sx, cy, sy, cz, sz = math.cos(rx), math.sin(rx), math.cos(ry), math.sin(ry), math.cos(rz), math.sin(rz)
    return [
        [cy * cz, cz * sx * sy - cx * sz, cx * cz * sy + sx * sz],
        [cy * sz, cx * cz + sx * sy * sz, cx * sy * sz - cz * sx],
        [-sy, cy * sx, cx * cy],
    ]


def matmul(a, b):
    return [[sum(a[r][k] * b[k][c] for k in range(3)) for c in range(3)] for r in range(3)]


def transpose(a):
    return [[a[c][r] for c in range(3)] for r in range(3)]


FACING = [[-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]]


def mated_turn(plug_rotate):
    """The plug part's turn in the socket part's frame: socket mate, facing, then the plug mate undone."""
    return matmul(matmul(rotation(SOCKET_ROTATE), FACING), transpose(rotation(plug_rotate)))


@pytest.mark.parametrize("kind", sorted(PLUGS))
def test_mate_frames_face_each_other(kind):
    """With the socket's mate turned [0, -90, 0], the mated plug's frame is the socket's, only moved."""
    mate = usb_cable_mate(kind, 24.0)
    assert mate["as"] == "plug"
    assert mate["kind"] == f"usb-{kind}"
    turn = mated_turn(mate["rotate"])
    for r in range(3):
        for c in range(3):
            assert abs(turn[r][c] - (1.0 if r == c else 0.0)) < 1e-12, turn
    socket_z = rotation(SOCKET_ROTATE)
    assert [round(socket_z[k][2], 12) for k in range(3)] == [-1.0, 0.0, 0.0], "the socket's +Z leaves its mouth"


@pytest.mark.parametrize("kind", sorted(PLUGS))
def test_mating_face_at_mate_origin(kind):
    """The mate origin is the shell outline's centre in the plane of the socket's face."""
    plug = PLUGS[kind]
    at = usb_cable_mate(kind, 24.0)["at"]
    shape = usb_cable_shape(kind, 24.0)
    shell = node(shape, "shell").bounding_box()
    assert abs((shell.min.Y + shell.max.Y) / 2 - at[1]) < TOL
    assert abs((shell.min.Z + shell.max.Z) / 2 - at[2]) < TOL
    assert abs(shell.max.X - (at[0] + plug.seated)) < TOL, "the tip sits as deep as the socket takes it"
    boot = node(shape, "boot").bounding_box()
    assert boot.max.X <= at[0] - BOOT_GAP[kind] + TOL, "the boot stays off the socket's face"
    assert abs(boot.max.X - shell.min.X) < TOL, "the shell leaves the boot"


@pytest.mark.parametrize("kind", sorted(PLUGS))
def test_plug_fits_socket(kind):
    """Mated, the shell lies inside the socket's box, and the boot stays out in front of it."""
    (fx, fy, fz), _ = mouth_centre(kind)
    at = usb_cable_mate(kind, 24.0)["at"]
    shift = (fx - at[0], fy - at[1], fz - at[2])
    shape = usb_cable_shape(kind, 24.0)
    socket = socket_shape(kind).bounding_box()
    shell = node(shape, "shell").bounding_box()
    lo = (shell.min.X + shift[0], shell.min.Y + shift[1], shell.min.Z + shift[2])
    hi = (shell.max.X + shift[0], shell.max.Y + shift[1], shell.max.Z + shift[2])
    assert socket.min.Y <= lo[1] and hi[1] <= socket.max.Y, (kind, lo, hi, socket)
    assert socket.min.Z <= lo[2] and hi[2] <= socket.max.Z, (kind, lo, hi, socket)
    assert hi[0] <= socket.max.X, (kind, hi, socket)
    boot = node(shape, "boot").bounding_box()
    assert boot.max.X + shift[0] < fx


@pytest.mark.parametrize("height", HEIGHTS)
@pytest.mark.parametrize("kind", sorted(PLUGS))
def test_stub_reaches_the_table(kind, height):
    """The cable lies on z = 0 and nothing goes below it; the plug's axis is at `height`."""
    shape = usb_cable_shape(kind, height)
    assert abs(shape.bounding_box().min.Z) < 0.01
    assert abs(node(shape, "cable").bounding_box().min.Z) < 0.01
    shell = node(shape, "shell").bounding_box()
    assert abs((shell.min.Z + shell.max.Z) / 2 - height) < TOL
    assert usb_cable_mate(kind, height)["at"] == [0.0, 0.0, height]


@pytest.mark.parametrize("height", HEIGHTS)
@pytest.mark.parametrize("stub", (40.0, 60.0))
def test_stub_length(height, stub):
    """The centreline is `stub` long past the strain relief, plus the 0.2 that runs into it."""
    assert abs(_cable_path("b", 0.0, height, stub).length - (stub + 0.2)) < 1e-6


@pytest.mark.parametrize("kind", sorted(PLUGS))
def test_anchors_are_contact_tips(kind):
    shape = usb_cable_shape(kind, 24.0)
    anchors = usb_cable_anchors(kind, 24.0)
    assert [a.lead for a in anchors] == sorted(PLUGS[kind].contacts)
    for anchor in anchors:
        box = node(shape, anchor.node).bounding_box()
        assert anchor.kind == "pad" and anchor.axis == (1.0, 0.0, 0.0)
        assert abs(box.max.X - anchor.at[0]) < TOL
        assert abs(box.center().Y - anchor.at[1]) < TOL and abs(box.center().Z - anchor.at[2]) < TOL


def test_refusals():
    with pytest.raises(ValueError, match="not a USB plug kind"):
        usb_cable_shape("usb-c", 24.0)
    with pytest.raises(ValueError, match="puts its boot into it"):
        usb_cable_shape("b", 5.0)
    with pytest.raises(ValueError, match="does not reach the table"):
        usb_cable_shape("b", 24.0, stub=30.0)


BUILD = textwrap.dedent(
    """
    import sys
    from pathlib import Path
    from cad import glb
    from cad.cable import usb_cable_anchors, usb_cable_shape
    kind, folder = sys.argv[1], Path(sys.argv[2])
    height = float(sys.argv[3])
    glb.write(usb_cable_shape(kind, height), "usb-cable-" + kind, usb_cable_anchors(kind, height), folder)
    """
)


@pytest.mark.parametrize("height", HEIGHTS)
@pytest.mark.parametrize("kind", sorted(PLUGS))
def test_same_bytes_twice(kind, height, tmp_path):
    """Two fresh processes write byte-identical GLBs and anchors, for a straight and a 45-degree fall."""
    runs = []
    for run in ("one", "two"):
        folder = tmp_path / run
        command = [sys.executable, "-c", BUILD, kind, str(folder), str(height)]
        subprocess.run(command, check=True, capture_output=True)
        runs.append(folder)
    for name in (f"usb-cable-{kind}.glb", f"usb-cable-{kind}.anchors.json"):
        first, second = ((folder / name).read_bytes() for folder in runs)
        assert first and first == second, name
