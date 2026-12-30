# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""A USB cable's plug, its moulded boot and strain relief, and a stub of cable bending down.

`usb_cable_shape(kind, height, stub)` draws the plug end of a cable for a
``mini-b``, ``micro-b``, ``b`` or ``c`` socket whose mouth is `height` mm over the
table. `usb_cable_mate(kind, height)` gives the `mate` that its part file
declares, and `usb_cable_anchors(kind, height)` one pad anchor per contact,
numbered by USB pin.

Part frame: the table is z = 0, and nothing sits below it. The plug points
along +X with the wide side of its shell up, the way it enters a socket whose
mouth faces -X, its axis along y = 0 at z = `height`. The boot and the strain
relief lie toward -X, where the cable leaves. It runs `LEAD` straight, bends
down to the table and lies on it toward -X until `stub` mm of cable are out
of the strain relief. It falls straight down through two quarter bends of
radius `BEND` when the height leaves room for both, and at 45 degrees with
tighter bends when it does not, as beside an Uno lying on the table.

The mate frame's origin is the centre of the shell's outline in the plane
of the socket's face when the plug is fully in. Its +Z points along +X, into
the socket, its +Y along +Y, and its +X down: ``rotate: [0, 90, 0]``. A
socket whose mouth faces -X declares its mate at the centre of its mouth
with ``rotate: [0, -90, 0]``, so that +Z points out of the mouth, +Y along
+Y and +X up. Mated, the two part frames then agree.

The face views of the plugs and sockets put a mini-B or micro-B plug's pin 1
at +Y, the pins in a row along the shell's wide side, and a B plug's pins 1
and 2 on top with pin 1 at -Y. A C plug goes in either way up. It is drawn with
its A row on top and A1 at +Y, with the seven contacts of that row a USB 2.0
cable uses, A1, A4, A5, A6, A7, A9 and A12, numbered 1 to 7 in that order.

Shell outlines and depths come from the USB 2.0 specification, revision 2.0
(27 April 2000), Figures 6-2, 6-8 and 6-10, Table 6-5 and Section 6.5.4.2;
its ECN #1, Mini-B connector (20 October 2000), Figures 6-3, 6-8, 6-11 and
6-15; the Micro-USB Cables and Connectors Specification, revision 1.01
(4 April 2007), Figures 4-1, 4-2, 4-5, 4-7, 4-8 and 4-10; and the USB Type-C
Cable and Connector Specification, release 2.0 (August 2019), Figures 3-1 and 3-11.
"""

from __future__ import annotations

import math
from dataclasses import dataclass

import build123d as bd

from cad import board, glb, paint
from cad.color import gold, nickel, plastic
from cad.geom import fillet_polyline

CABLE_D = 4.06  # USB 2.0 Table 6-5, the 28/28 shielded cable's nominal outer diameter
LEAD = 2.0  # straight cable out of the strain relief before the bend  # verify
BEND = 10.0  # bend radius of the cable's centreline  # verify

_SHELL = nickel("#C9CCD1")
_BOOT = plastic("#1E1F22")
_JACKET = plastic("#2A2B2F")
_CONTACT = gold()


@dataclass(frozen=True)
class Plug:
    """One USB plug's sizes, in mm, from the drawings named on each kind below.

    ``outline`` is the shell's cross-section as (y, z) corners around its
    centre, wide side up, and ``wall`` the shell's sheet. ``shell`` is the
    shell's length from its tip to the boot, and ``seated`` how deep it sits
    past the socket's face when fully in.
    ``boot`` is the moulding's width, height and length, ``boot_round`` the
    radius of its long edges, and ``relief`` the strain relief's length.
    ``contacts`` maps each USB pin number to the (y, z) of the contact's face
    at its tip, in the shell's outline, and which way that face points: +1
    up, -1 down. ``contact_width`` is a contact's width
    across the row, and ``insulator`` is the plastic that holds them.
    """

    outline: tuple[tuple[float, float], ...]
    wall: float
    shell: float
    seated: float
    boot: tuple[float, float, float]
    boot_round: float
    relief: float
    contacts: dict[int, tuple[float, float, int]]
    contact_width: float
    insulator: str


def _trapezoid(width, height, bottom, side):
    """Wide at the top, upright for `side`, then in at 45 degrees to `bottom` wide.

    When the 45-degree cut would pass the bottom, as micro-B's does by 0.005,
    it ends on the bottom's corner instead.
    """
    w, b, h = width / 2.0, bottom / 2.0, height / 2.0
    knee = h - side
    foot = knee - (w - b)
    if foot <= -h:
        return ((-w, h), (w, h), (w, knee), (b, -h), (-b, -h), (-w, knee))
    return ((-w, h), (w, h), (w, knee), (b, foot), (b, -h), (-b, -h), (-b, foot), (-w, knee))


def _chamfered_top(width, height, cut):
    """A rectangle with its two upper corners cut at 45 degrees, `cut` along each side."""
    w, h = width / 2.0, height / 2.0
    return ((-w, -h), (w, -h), (w, h - cut), (w - cut, h), (-w + cut, h), (-w, h - cut))


def _oval(width, height, steps=8):
    """A rectangle whose two ends are half circles, `steps` chords to a quarter turn."""
    r = height / 2.0
    c = width / 2.0 - r
    turns = [math.pi / 2.0 * i / steps for i in range(steps + 1)]
    quarter = [(c + r * math.sin(a), r * math.cos(a)) for a in turns]
    right = quarter + [(y, -z) for y, z in reversed(quarter[:-1])]
    return tuple(right + [(-y, z) for y, z in reversed(right)])


PLUGS: dict[str, Plug] = {
    # ECN #1 Figure 6-15: 6.8 wide, 3.0 high, the sides upright for 1.08 below
    # the top, then in at 45 degrees to 5.67 wide (1.65 below the top), sheet
    # t 0.3, shell 6.8 MIN to the boot; contacts on 0.8, under the top, their
    # faces down 0.9 +/- 0.05 below the shell's top. Figure 6-11: the socket's
    # mouth is 5.5 deep, and 1.2 MIN stays between its face and the boot.
    # Figure 6-8: boot 11.0 MAX along the shell's wide side, 8.5 MAX across
    # it, 20.0 REF long, R0.5 REF on its edges, 27.0 REF with the strain
    # relief. Like the other kinds, the boot takes the MAX sizes, the only
    # ones drawn.
    "mini-b": Plug(
        outline=_trapezoid(6.8, 3.0, 5.67, 1.08),
        wall=0.3,
        shell=6.8,
        seated=5.5,
        boot=(11.0, 8.5, 20.0),
        boot_round=0.5,
        relief=27.0 - 20.0,
        contacts={n: ((3 - n) * 0.8, 1.5 - 0.9, -1) for n in range(1, 6)},
        contact_width=0.3,  # verify
        insulator="#1E1F22",
    ),
    # Micro-USB 1.01 Figure 4-7: 6.85 wide, 1.8 high, upright 1.03 below the
    # top, then in to 5.3 wide; contacts on 0.65 (2.6 for four pitches), below
    # a slot under the top. The specification gives no sheet; the drawing's
    # wall scales to about 0.2. Figure 4-8: shell 5.4 MIN to the boot, and
    # 0.85 MIN from the shell's top down to the top of the insulator walls
    # ahead of each contact's rounded nose, which the contact's entry must not
    # start above (Detail A); each contact's face, facing up, is placed there.
    # Figure 4-10: the socket's mouth 3.5 deep. Figure 4-5: boot 10.6 MAX
    # wide, 8.5 MAX high. Figures 4-1 and 4-2, Detail B-B: boot 18.5 long,
    # typical.
    "micro-b": Plug(
        outline=_trapezoid(6.85, 1.8, 5.3, 1.03),
        wall=0.20,  # verify
        shell=5.4,
        seated=3.5,  # verify
        boot=(10.6, 8.5, 18.5),
        boot_round=1.6,  # verify
        relief=6.0,  # verify
        contacts={n: ((3 - n) * 0.65, 0.9 - 0.85, 1) for n in range(1, 6)},
        contact_width=0.3,  # verify
        insulator="#1E1F22",
    ),
    # USB 2.0 Figure 6-10: 8.00 wide, 7.26 high, the top corners cut 1.46 at
    # 45 degrees, shell 11.75 MIN to the boot; contacts 1 and 2 over 4 and 3,
    # 1.25 each side of the centre, their faces 3.29 +/- 0.05 apart about it
    # and facing in; Section A-A: 1.16 MAX wide. Section 6.5.4.2: sheet 0.30
    # +/- 0.05. Figure 6-8: the socket takes the plug 8.88 deep, and 2.67 MIN
    # stays between its face and the boot, which is 11.5 MAX wide and 10.5
    # MAX high. Figure 6-2: boot 32.0 long, strain relief 9.0.
    "b": Plug(
        outline=_chamfered_top(8.00, 7.26, 1.46),
        wall=0.30,
        shell=11.75,
        seated=8.88,
        boot=(11.5, 10.5, 32.0),
        boot_round=2.0,  # verify
        relief=9.0,
        contacts={
            1: (-1.25, 3.29 / 2.0, -1),
            2: (1.25, 3.29 / 2.0, -1),
            3: (1.25, -3.29 / 2.0, 1),
            4: (-1.25, -3.29 / 2.0, 1),
        },
        contact_width=1.16,
        insulator="#F2F1EC",
    ),
    # USB Type-C 2.0 Figure 3-11: 8.25 wide, 2.40 high, its ends round, shell
    # 6.65 to the boot, contacts on 0.50, each row facing the socket's tongue.
    # The tongue is 0.7 thick, so a contact's face sits 0.35 from the middle. The
    # drawing's boot is 12.35 MAX wide, 6.5 MAX high and 35 long, for reference.
    # A common cable's is smaller, and two of them fit side by side in a board
    # with two sockets. Figure 3-1: the socket is 6.20 deep to the wall its tongue
    # stands on, and the plug's tip reaches it.
    "c": Plug(
        outline=_oval(8.25, 2.40),
        wall=0.15,  # verify
        shell=6.65,
        seated=6.20,
        boot=(11.0, 6.0, 22.0),  # verify
        boot_round=2.4,  # verify
        relief=6.0,  # verify
        contacts={n: ((6.5 - a) * 0.5, 0.35, -1) for n, a in enumerate((1, 4, 5, 6, 7, 9, 12), 1)},
        contact_width=0.25,
        insulator="#1E1F22",
    ),
}

CONTACT_T = 0.12  # thickness of a contact's visible strip  # verify
RIDGES = 5  # across the boot's top, where a thumb grips it  # verify
RELIEF_RINGS = 3  # round the strain relief  # verify


def _plug(kind: str) -> Plug:
    try:
        return PLUGS[kind]
    except KeyError:
        raise ValueError(f"{kind!r} is not a USB plug kind; use one of {', '.join(sorted(PLUGS))}") from None


def lowest_height(kind: str) -> float:
    """How low a plug can sit: its boot and cable clear the table, and no bend pinches the cable."""
    # At 45 degrees a bend is 0.9 * fall / (2 tan(22.5) sin(45)), which must pass the cable's radius.
    # At exactly that radius the sweep folds the cable's inside to a point and fails.
    fall = 1.001 * CABLE_D / 2.0 * 2.0 * math.tan(math.pi / 8.0) * math.sin(math.pi / 4.0) / 0.9
    return max(_plug(kind).boot[1] / 2.0, CABLE_D / 2.0 + fall)


def _check_height(kind: str, height: float) -> Plug:
    plug = _plug(kind)
    low = lowest_height(kind)
    if height < low:
        raise ValueError(f"{kind}: a plug {height} mm over the table puts its boot into it; it needs {low} mm")
    return plug


def _cable_path(kind: str, x: float, height: float, stub: float):
    """The cable's centreline from x along the plug's axis, down to the table, then along it to `stub` mm."""
    r = CABLE_D / 2.0
    fall = height - r
    if fall > 2.0 * BEND + 0.5:
        bend, slope, run = BEND, math.pi / 2.0, 0.0
    else:
        # A 45-degree fall, its bends small enough to leave a straight between them.
        slope, run = math.pi / 4.0, fall
        bend = min(BEND, 0.9 * fall / (2.0 * math.tan(slope / 2.0) * math.sin(slope)))
    turn = bend * math.tan(slope / 2.0)
    lying = stub - (LEAD + 2.0 * bend * slope + fall / math.sin(slope) - 2.0 * turn)
    if lying < 0.5:
        raise ValueError(f"{kind}: a {stub} mm stub does not reach the table {height} mm below the plug")
    corner = x - LEAD - turn
    points = [(x + 0.2, 0, height), (corner, 0, height), (corner - run, 0, r), (corner - run - turn - lying, 0, r)]
    return fillet_polyline(points, bend)


def _prism(outline, x0: float, x1: float, zc: float):
    """The (y, z) outline, centred at height `zc`, extruded from x0 to x1."""
    plane = bd.Plane(origin=(x0, 0, zc), x_dir=(0, 1, 0), z_dir=(1, 0, 0))
    return bd.extrude(plane * bd.Polygon(*outline, align=None), amount=x1 - x0, dir=(1, 0, 0))


def _inset(outline, by: float):
    """The outline shrunk by `by` toward its centre, as its bounding box shrinks."""
    ys = [y for y, _ in outline]
    zs = [z for _, z in outline]
    sy = 1.0 - 2.0 * by / (max(ys) - min(ys))
    sz = 1.0 - 2.0 * by / (max(zs) - min(zs))
    return tuple((y * sy, z * sz) for y, z in outline)


def _x_at_boot(plug: Plug) -> float:
    """Where the shell meets the boot, behind the mate origin at x = 0."""
    return plug.seated - plug.shell


def usb_cable_shape(kind: str, height: float, stub: float = 40.0):
    """The plug end of a USB cable for a `kind` socket `height` mm over the table, with `stub` mm of cable."""
    plug = _check_height(kind, height)
    zc = height
    tip = plug.seated
    back = _x_at_boot(plug)

    inner = _inset(plug.outline, plug.wall)
    shell = _prism(plug.outline, back, tip, zc) - _prism(inner, back + 1.0, tip + 0.1, zc)
    insulator = _prism(_inset(plug.outline, plug.wall + 0.05), back + 1.0, tip - 0.4, zc)
    children = [paint(shell, "shell", _SHELL), paint(insulator, "insulator", plastic(plug.insulator))]
    for n, (y, z, facing) in sorted(plug.contacts.items()):
        # The strip lies behind its face, away from the side it touches.
        centre = zc + z - facing * CONTACT_T / 2.0
        size = (tip - 0.3 - back - 1.0, plug.contact_width, CONTACT_T)
        strip = bd.Pos((back + 1.0 + tip - 0.3) / 2.0, y, centre) * bd.Box(*size)
        children.append(paint(strip, f"contact-{n}", _CONTACT))

    wide, tall, length = plug.boot
    boot = bd.Pos(back - length / 2.0, 0, zc) * bd.Box(length, wide, tall)
    boot = bd.fillet(boot.edges().filter_by(bd.Axis.X), plug.boot_round)
    end = back - length
    relief_r0 = max(min(wide, tall) * 0.31, CABLE_D / 2.0 + 0.9)
    relief = (
        bd.Plane(origin=(end, 0, zc), x_dir=(0, 1, 0), z_dir=(-1, 0, 0))
        * bd.Pos(0, 0, plug.relief / 2.0)
        * bd.Cone(relief_r0, CABLE_D / 2.0 + 0.35, plug.relief)
    )
    children.append(paint(boot + relief, "boot", _BOOT))
    rings = []
    for k in range(1, RELIEF_RINGS + 1):
        along = plug.relief * k / (RELIEF_RINGS + 0.5)
        r = relief_r0 + (CABLE_D / 2.0 + 0.35 - relief_r0) * along / plug.relief + 0.3
        turns = (math.tau * i / 16 for i in range(16))
        round_ = tuple((r * math.cos(a), r * math.sin(a)) for a in turns)
        rings.append(_prism(round_, end - along - 0.4, end - along + 0.4, zc))
    children.append(paint(bd.Compound(rings), "rings", _BOOT))
    across = wide - 2.0 * plug.boot_round - 1.0
    ridges = [
        bd.Pos(back - length * 0.45 - 2.0 * k, 0, zc + tall / 2.0 + 0.1) * bd.Box(0.9, across, 0.4)
        for k in range(RIDGES)
    ]
    children.append(paint(bd.Compound(ridges), "ridges", _JACKET))
    if kind != "c":  # the two slots a spring of the socket catches in
        top = zc + max(z for _, z in plug.outline) + 0.02
        half = plug.boot[0] * 0.14
        slots = [board.rect(tip - plug.shell * 0.3, y, top, 1.6, 1.2) for y in (-half, half)]
        children.append(paint(bd.Compound(slots), "slots", _BOOT))

    path = _cable_path(kind, end - plug.relief, zc, stub)
    plane = bd.Plane(origin=path @ 0, z_dir=path % 0)
    children.append(paint(bd.sweep(plane * bd.RegularPolygon(CABLE_D / 2.0, 12), path), "cable", _JACKET))
    return bd.Compound(children=children, label=f"usb_cable_{kind.replace('-', '_')}")


def usb_cable_mate(kind: str, height: float) -> dict:
    """The `mate` a cable part declares. Its connector is ``usb-mini-b``, ``usb-micro-b``, ``usb-b`` or ``usb-c``."""
    _check_height(kind, height)
    return {
        "kind": f"usb-{kind}",
        "as": "plug",
        "at": [0.0, 0.0, float(height)],
        "rotate": [0.0, 90.0, 0.0],
    }


def usb_cable_anchors(kind: str, height: float) -> list[glb.Anchor]:
    """One pad per contact, numbered by USB pin, at the centre of its strip's tip toward the socket.

    The asset step finds a lead's end as the centre of the vertices furthest along its axis,
    so the pad sits half the strip's thickness behind the face it touches.
    """
    plug = _check_height(kind, height)
    zc = height
    tip = plug.seated - 0.3
    return [
        glb.Anchor(n, f"contact-{n}", (tip, y, zc + z - facing * CONTACT_T / 2.0), axis=(1.0, 0.0, 0.0), kind="pad")
        for n, (y, z, facing) in sorted(plug.contacts.items())
    ]
