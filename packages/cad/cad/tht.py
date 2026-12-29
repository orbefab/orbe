# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Through-hole part pieces: leads, bent axial leads, a socket liner, a round LED body, TO-92 and TO-220.

Every part built from these sits on its seating plane: the board's or
breadboard's top on z = 0, leads down -Z.
"""

import math
from itertools import pairwise

import build123d as bd

from cad import mark, paint
from cad.color import plastic, tin
from cad.geom import box, cyl_z, fuse

BREADBOARD_PITCH = 2.54
AXIAL_PITCH = 10.16  # 0.4", the usual bend for a ¼ W resistor or a diode


def round_lead(x, y, z0, z1, d):
    return cyl_z(x, y, z0, z1, d / 2.0)


def square_lead(x, y, z0, z1, w, t=None):
    t = w if t is None else t
    return box(x, y, (z0 + z1) / 2.0, w, t, z1 - z0)


def axial_leads(body_length, body_d, lead_d, pitch=AXIAL_PITCH, below=8.0, lift=0.0):
    """Two leads out of a body lying along X, centred on x = 0, its axis at
    z = body_d / 2 + lift, bent down at ±pitch / 2 to `below` under z = 0."""
    zc = body_d / 2.0 + lift
    r = lead_d / 2.0
    leads = []
    for s in (-1, 1):
        x0, x1 = s * body_length / 2.0, s * pitch / 2.0
        run = abs(x1 - x0) + r
        arm = bd.Pos((x0 + x1 + s * r) / 2.0, 0, zc) * bd.Rot(0, 90, 0) * bd.Cylinder(r, run)
        leg = cyl_z(x1, 0, -below, zc, r)
        leads.append(fuse([arm, leg]).clean())
    return leads


def turned(x0, x1, radius, length, zc, shoulder, neck=None):
    """The skin of an axial body from x0 to x1: a body `length` long and `radius` round, centred
    on x = 0 on the axis at z = zc, its two ends rounded over `shoulder`. `neck` is (radius,
    reach), the waist a resistor has between its caps, which run `reach` in from each end. A band
    is one slice of it, so bands and body meet without a step."""
    half = length / 2.0
    # A shoulder is two flat rings, which reads as round at this size and costs a third of an arc.
    low, mid, in_ = radius - shoulder, radius - 0.29 * shoulder, 0.29 * shoulder
    caps = [(-half, low), (-half + in_, mid), (-half + shoulder, radius)]
    profile = [*caps]
    if neck is not None:
        waist, reach = neck
        waists = [(-half + reach, radius), (-half + reach + 0.35, waist)]
        profile += [*waists, *((-x, r) for x, r in reversed(waists))]
    profile += [(-x, r) for x, r in reversed(caps)]

    faces = []
    for (a, ra), (b, rb) in pairwise(profile):
        lo, hi = max(a, x0), min(b, x1)
        if hi - lo < 1e-6:
            continue
        ends = [bd.Vector(x, 0.0, zc + ra + (rb - ra) * (x - a) / (b - a)) for x in (lo, hi)]
        faces.append(bd.Face.revolve(bd.Edge.make_line(*ends), 360.0, bd.Axis((0, 0, zc), (1, 0, 0))))
    # The flat ends the leads come out of.
    for x, end in ((-half, -1), (half, 1)):
        if x0 - 1e-6 <= x <= x1 + 1e-6:
            faces.append(bd.Face(bd.Wire(bd.Edge.make_circle(low, bd.Plane((x, 0, zc), (0, 1, 0), (end, 0, 0))))))
    return bd.Compound(faces)


def diode(length, dia, lead_d, band, body, band_surface, number, number_size, ink, below):
    """A lying axial diode with round shoulders, its `number` printed on top and its cathode band,
    (wide, in from the +X end), toward +X. Lead 1 at -X is the anode and lead 2 the cathode."""
    half, r = length / 2.0, dia / 2.0
    shoulder = 0.35
    b1 = half - band[1]
    b0 = b1 - band[0]
    slices = ((-half, b0, "body", body), (b0, b1, "band-cathode", band_surface), (b1, half, "body-end", body))
    children = [paint(turned(x0, x1, r, length, r, shoulder), name, surface) for x0, x1, name, surface in slices]
    free = (-half + shoulder, b0 - 0.15)
    print_ = mark.strokes(sum(free) / 2.0, 0.0, dia, number, number_size, fit=free[1] - free[0])
    children.append(paint(bd.Compound(print_), "number", ink))
    anode, cathode = axial_leads(length, dia, lead_d, below=below)
    return [*children, paint(anode, "lead-1", tin()), paint(cathode, "lead-2", tin())]


def socket_liner(x, y, z_mouth, opening, depth, wall):
    """A square tube `wall` thick around a square `opening`, `depth` deep,
    its mouth at z = z_mouth and its other end toward -Z. Cut the housing
    by the tube's outside so the two meet without overlapping."""
    zc = z_mouth - depth / 2.0
    outer = box(x, y, zc, opening + 2.0 * wall, opening + 2.0 * wall, depth)
    return outer - box(x, y, zc, opening, opening, depth + 0.2)


def led_body(d, flange_d, flange_h, height, flat_x=None):
    """A round LED standing on z = 0: flange, barrel and dome, `height` to the
    dome's top; the flange cut flat at x = flat_x (the cathode side) if set."""
    r = d / 2.0
    flange = cyl_z(0, 0, 0, flange_h, flange_d / 2.0)
    if flat_x is not None:
        flange &= box(
            (flat_x - flange_d) / 2.0,
            0,
            flange_h / 2.0,
            flange_d + flat_x,
            flange_d + 1.0,
            flange_h + 1.0,
        )
    barrel = cyl_z(0, 0, flange_h, height - r, r)
    dome = bd.Pos(0, 0, height - r) * bd.Sphere(r)
    dome &= cyl_z(0, 0, height - r, height + 0.1, r + 0.1)
    return fuse([flange, barrel, dome]).clean()


def lying_led(x, y, z, end, pitch=BREADBOARD_PITCH, leg=0.5):
    """A round 5 mm body on its side, its dome toward -X, its flange at `x` and its axis at `z`,
    and the two legs that run back over a board's edge and down through the pads at x = 0, `pitch`
    apart, to `end`. The first leg is at -Y: (body, [leg, leg])."""
    body = bd.Pos(x, y, z) * bd.Rot(0, -90, 0) * led_body(5.0, 5.8, 1.0, 8.6)
    legs = []
    for side in (-1, 1):
        at = y + side * pitch / 2.0
        run = box((x + leg / 2.0) / 2.0, at, z, leg / 2.0 - x, leg, leg)
        legs.append((run + square_lead(0, at, end, z, leg)).clean())
    return body, legs


# Kingbright L-7113 (T-1 3/4): body Φ5.0, flange Φ5.8 × 1.0, 8.6 tall, leads
# 0.5 square on 2.54, at least 25.4 long. The anode is drawn 2 longer. The
# flat's x is on the cathode side.  # verify
# (body Φ, flange Φ, flange height, overall), flat x, lead section,
# leads (number, x, length below the seating plane).
LED_5MM = (
    (5.0, 5.8, 1.0, 8.6),
    2.5,
    0.5,
    ((1, -1.27, 27.4), (2, 1.27, 25.4)),
)

# Kingbright L-934 (T-1): body Φ3.0, about 5.3 tall, leads 0.5 square on
# 2.54, at least 25.4 long. The flange (Φ3.8 × 0.8), the flat's x and the
# anode drawn 2 longer are estimates.  # verify
LED_3MM = (
    (3.0, 3.8, 0.8, 5.3),
    1.6,
    0.5,
    ((1, -1.27, 27.4), (2, 1.27, 25.4)),
)


# How much of what is behind an unlit LED's body shows. The viewer and the renderer draw a lit
# one solid, so its colour and glow don't change.
LED_ALPHA = 0.8
# The plates, darker than a lead, so they show through a pale body as through a red one.
LED_FRAME = plastic("#5E6269")
# Where a plate starts: just above the body's underside, so the two don't flicker.
LED_PLATE_Z = 0.1


def _plate(points, thick):
    """A flat piece of a lead frame: `points` as (x, z), `thick` along Y."""
    wire = bd.Wire.make_polygon([bd.Vector(x, -thick / 2.0, z) for x, z in points], close=True)
    return bd.extrude(bd.Face(wire), amount=thick, dir=(0, 1, 0))


def led_plates(d, height, pitch=BREADBOARD_PITCH):
    """The two plates a body shows inside: (post, anvil). The small post is the anode's, on -X,
    and the large anvil, which carries the die, the cathode's, on +X. Sizes are estimates.  # verify"""
    r, h = d / 2.0, height
    s = min(pitch / 2.0, 0.7 * r)
    w = 0.1 * r
    post = _plate(
        [
            (-s - w, LED_PLATE_Z),
            (-s + w, LED_PLATE_Z),
            (-s + w, 0.56 * h),
            (-0.45 * r, 0.6 * h),
            (-0.45 * r, 0.66 * h),
            (-0.75 * r, 0.66 * h),
            (-s - w, 0.6 * h),
        ],
        0.2 * r,
    )
    anvil = _plate(
        [
            (s - w, LED_PLATE_Z),
            (s + w, LED_PLATE_Z),
            (s + w, 0.4 * h),
            (0.75 * r, 0.5 * h),
            (0.75 * r, 0.66 * h),
            (-0.25 * r, 0.66 * h),
            (-0.25 * r, 0.56 * h),
            (s - w, 0.42 * h),
        ],
        0.55 * r,
    )
    return post, anvil


def round_led(part, size, color, roughness=None):
    """A round through-hole LED. `size` is `LED_5MM` or `LED_3MM`.

    The body is painted `color`, a hex string, as glossy as `roughness` says, and lets the two
    plates of its lead frame show. The leads are tin. Returns the compound and the lead table
    `(lead, x, below)` the anchors use. Each colour's part calls this and sets its own tint.
    """
    body, flat_x, lead_w, leads = size
    d, fd, fh, h = body
    dome = led_body(d, fd, fh, h, flat_x=flat_x)
    children = [paint(dome, "body", plastic(color, alpha=LED_ALPHA, roughness=roughness))]
    children.append(paint(bd.Compound(led_plates(d, h)), "frame", LED_FRAME))
    for lead, x, below in leads:
        children.append(paint(square_lead(x, 0, -below, LED_PLATE_Z, lead_w), f"lead-{lead}", tin()))
    return bd.Compound(children=children, label=part.replace("-", "_")), leads


# The bend sits above the board, so each leg is already on the formed pitch
# where it enters a hole. A bend below the seating plane would enter at the
# body's 1.27 mm pitch and put two legs in one strip.
_TO92_JOG_Z = 1.0


def to92_tips(names, width=4.58, thick=3.6, pitch=1.27, formed=None, below=12.7):
    """Each lead's tip, `(x, y, z)`, names from -X seen from the flat face.

    The leads leave the body on `pitch`. `formed` is the tip spacing, the
    2.54 mm a breadboard's holes use, when the legs are splayed out."""
    r = width / 2.0
    y_lead = (2.0 * r - thick) / 2.0
    n = len(names)
    span = pitch if formed is None else formed
    mid = (n - 1) / 2.0
    return {name: ((k - mid) * span, y_lead, -below) for k, name in enumerate(names)}


def _to92_lead(x_body, x_tip, y, z_top, z_tip, w, t):
    """A lead from the body down to its tip. A splayed lead jogs above the
    board, then runs straight, so the tip is the end of that straight leg."""
    if abs(x_tip - x_body) < 1e-9:
        return square_lead(x_tip, y, z_tip, z_top, w, t)
    stub = square_lead(x_body, y, _TO92_JOG_Z, z_top, w, t)
    span = abs(x_tip - x_body) + w
    jog = box((x_body + x_tip) / 2.0, y, _TO92_JOG_Z, span, t, w)
    leg = square_lead(x_tip, y, z_tip, _TO92_JOG_Z, w, t)
    return fuse([stub, jog, leg]).clean()


def to92(
    names,
    width=4.58,
    thick=3.6,
    height=4.58,
    lead=0.46,
    pitch=1.27,
    below=12.7,
    formed=None,
    standoff=0.0,
):
    """TO-92: a round body cut flat on its -Y face, `thick` from the flat to
    the back; leads in a row along X, names from -X seen from the flat face:
    (body, {name: lead}). The round's axis is the Z axis.

    `formed` splays the tips onto that pitch and stands the body up by
    `standoff`, which has to clear the bend. Straight leads, `formed` left
    unset, hang from the seating plane as the body sits on it."""
    if formed is not None and standoff <= _TO92_JOG_Z + lead / 2.0:
        raise ValueError("a formed TO-92 lead needs the body stood off above the bend")
    r = width / 2.0
    y_flat = r - thick
    body = cyl_z(0, 0, standoff, standoff + height, r) & box(
        0, (y_flat + r) / 2.0, standoff + height / 2.0, width + 1.0, r - y_flat, height + 1.0
    )
    n = len(names)
    mid = (n - 1) / 2.0
    y_lead = (y_flat + r) / 2.0
    t = lead * 0.85
    leads = {}
    for k, name in enumerate(names):
        x_body = (k - mid) * pitch
        x_tip = x_body if formed is None else (k - mid) * formed
        leads[name] = _to92_lead(x_body, x_tip, y_lead, standoff, -below, lead, t)
    return body, leads


_MOULD = plastic("#35353A")
_NUMBER = plastic("#E8E8E8")


def to220_face(y, number):
    """What a TO-220's face at `y` shows toward -Y: the round mould mark near the tab, and the
    part's number below it, as large as the face takes."""
    turn = bd.Pos(0, y, 0) * bd.Rot(90, 0, 0)
    turns = [math.radians(30.0 * k) for k in range(12)]
    rim = [bd.Vector(0.9 * math.cos(t), 7.4 + 0.9 * math.sin(t), mark.PRINT_T) for t in turns]
    dimple = bd.Face(bd.Wire.make_polygon(rim, close=True))
    words = mark.strokes(0.0, 4.4, 0.0, number, 1.8, fit=8.8)
    return [
        paint(turn * dimple, "dimple", _MOULD),
        paint(bd.Compound([turn * face for face in words]), "mark", _NUMBER),
    ]


def to220(
    names,
    body=(10.0, 4.5, 9.15),
    tab=(10.0, 1.3, 6.5),
    hole=(3.7, 2.8),
    lead=(0.8, 0.5),
    pitch=2.54,
    below=13.0,
):
    """TO-220 standing up: the plastic's face toward -Y, the tab's back flush
    with the body's at +Y, the hole through the tab; leads along X, names from
    -X seen from the face: (body, tab, {name: lead})."""
    bx, by, bh = body
    tx, tt, th = tab
    hd, hole_down = hole
    y_back = by / 2.0
    plastic = box(0, 0, bh / 2.0, bx, by, bh)
    metal = box(0, y_back - tt / 2.0, bh + th / 2.0, tx, tt, th)
    hz = bh + th - hole_down
    metal -= bd.Pos(0, y_back - tt / 2.0, hz) * bd.Rot(90, 0, 0) * bd.Cylinder(hd / 2.0, tt + 1.0)
    lw, lt = lead
    n = len(names)
    leads = {
        name: square_lead((k - (n - 1) / 2.0) * pitch, y_back - tt / 2.0 - 0.6, -below, 0.0, lw, lt)
        for k, name in enumerate(names)
    }
    return plastic, metal, leads
