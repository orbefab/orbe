# Copyright (c) 2026 Orbefab. SPDX-License-Identifier: MIT OR Apache-2.0
"""Axis-aligned boxes and Z cylinders. Boxes and cylinders are centered by build123d."""

import build123d as bd


def box(cx: float, cy: float, cz: float, sx: float, sy: float, sz: float):
    return bd.Pos(cx, cy, cz) * bd.Box(sx, sy, sz)


def chamfer_box(cx: float, cy: float, cz: float, sx: float, sy: float, sz: float, cut: float):
    """A box whose top edges are cut by `cut`, as a moulded body's or a drawn metal lid's are."""
    solid = box(cx, cy, cz, sx, sy, sz)
    return bd.chamfer(solid.edges().group_by(bd.Axis.Z)[-1], cut)


def cyl_z(cx: float, cy: float, z0: float, z1: float, radius: float):
    height = z1 - z0
    return bd.Pos(cx, cy, z0 + height / 2.0) * bd.Cylinder(radius, height)


def fuse(shapes):
    acc = shapes[0]
    for shape in shapes[1:]:
        acc = acc + shape
    return acc


def fillet_polyline(points, radius: float):
    """A filleted open polyline wire through `points`, with deterministic corner arcs.

    build123d's ``FilletPolyline`` builds each corner triangle's closing edge from
    a ``set`` of ``Vertex`` objects, whose iteration order follows OCCT pointer
    hashes. For non-axis-aligned corners that flips the closing edge and shifts the
    fillet circle by 1 ULP between runs. Passing the two endpoints in path order
    keeps the wire and swept mesh byte-identical across runs.
    """
    pts = [bd.Vector(p) for p in points]
    if len(pts) < 2:
        raise ValueError("fillet_polyline requires two or more points")
    if len(pts) == 2:
        return bd.Wire([bd.Edge.make_line(pts[0], pts[1])])
    fillets = []
    for i in range(1, len(pts) - 1):
        p_prev, p_curr, p_next = pts[i - 1], pts[i], pts[i + 1]
        e1 = bd.Edge.make_line(p_prev, p_curr)
        e2 = bd.Edge.make_line(p_curr, p_next)
        e3 = bd.Edge.make_line(p_prev, p_next)
        wire = bd.Wire([e1, e2, e3])
        v_curr = min(wire.vertices(), key=lambda v: (bd.Vector(*v) - p_curr).length)
        fillet_face = bd.Face(wire).fillet_2d(radius, [v_curr])
        arc = fillet_face.edges().filter_by(bd.GeomType.CIRCLE)[0]
        if (arc @ 0 - p_prev).length > (arc @ 1 - p_prev).length:
            arc = arc.reversed()
        fillets.append(arc)
    segs = [bd.Edge.make_line(pts[0], fillets[0] @ 0)]
    for i, arc in enumerate(fillets):
        segs.append(arc)
        if i + 1 < len(fillets):
            segs.append(bd.Edge.make_line(arc @ 1, fillets[i + 1] @ 0))
    segs.append(bd.Edge.make_line(fillets[-1] @ 1, pts[-1]))
    return bd.Wire(segs)


def formed_foot(cx, cy, cz, sx, sy, sz, *, axis, sign, rise=0.42, tuck=0.28):
    """A flat foot with a gull-wing bend toward the body.

    ``axis`` is ``"x"`` or ``"y"``. ``sign`` is +1 when the body lies in that
    axis's positive direction. The foot is the whole pad, so its underside
    stays where it was. The riser stands on the foot's top, clear of that
    underside, and the shoulder tucks into the body.
    """
    foot = box(cx, cy, cz, sx, sy, sz)
    along = sx if axis == "x" else sy
    bend = min(max(along * 0.42, 0.2), 0.55)
    shift = sign * (along - bend) / 2.0
    rx, ry = (cx + shift, cy) if axis == "x" else (cx, cy + shift)
    top = cz + sz / 2.0
    riser_h = rise + 0.02
    cross = 0.9
    riser = box(
        rx,
        ry,
        top - 0.02 + riser_h / 2.0,
        bend if axis == "x" else sx * cross,
        sy * cross if axis == "x" else bend,
        riser_h,
    )
    sh_t = max(min(sz, rise * 0.55), 0.06)
    tuck_shift = sign * (bend / 2.0 + tuck / 2.0 - 0.02)
    shx, shy = (rx + tuck_shift, ry) if axis == "x" else (rx, ry + tuck_shift)
    shoulder = box(
        shx,
        shy,
        top - 0.02 + riser_h - sh_t / 2.0,
        tuck if axis == "x" else sx * cross,
        sy * cross if axis == "x" else tuck,
        sh_t,
    )
    return fuse([foot, riser, shoulder])
