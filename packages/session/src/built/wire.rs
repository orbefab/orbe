// Adapted from maker-sandbox (MIT, Copyright 2026 Alwurts).
//! A jumper's path, worked out from its two ends and the part boxes, in the viewer's world, mm
//! with +Y up.

use super::math::{Aabb, V3, along};
use super::{Bounds, WireEnd};

/// The length of a female housing over a lead's tip, in mm.
pub(crate) const HOUSING_MM: f64 = 14.0;
/// How far a female housing slides over the lead's tip, in mm.
pub(crate) const INSERT_MM: f64 = 2.5;
const STUB_MM: f64 = 3.0;
const CLEARANCE_MM: f64 = 1.5;
/// The tube tucks this far into the housing so no seam shows at its end.
const TUCK_MM: f64 = 0.5;
const LEAD_CLEAR_MM: f64 = 2.54;
const SPAN_SAMPLES: usize = 17;
const ARCH_STEP_MM: f64 = 1.0;

/// The colours a jumper takes in turn when the scene sets none.
pub(crate) const PALETTE: [&str; 6] = [
    "#ff8a1e", "#f2d21b", "#2f9e44", "#2f5fd0", "#7b3ff0", "#f4f4f4",
];

fn distance(a: V3, b: V3) -> f64 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

fn arch_lift(length: f64) -> f64 {
    (length * 0.15).clamp(2.0, 12.0)
}

fn controls(from: V3, to: V3, height: f64) -> [V3; 4] {
    let at = |t: f64| -> V3 {
        [
            from[0] + (to[0] - from[0]) * t,
            height,
            from[2] + (to[2] - from[2]) * t,
        ]
    };
    [from, at(0.25), at(0.75), to]
}

fn on_polyline(points: &[V3], t: f64) -> V3 {
    let scaled = t * (points.len() - 1) as f64;
    let index = (scaled.floor() as usize).min(points.len() - 2);
    let local = scaled - index as f64;
    let (from, to) = (points[index], points[index + 1]);
    [
        from[0] + (to[0] - from[0]) * local,
        from[1] + (to[1] - from[1]) * local,
        from[2] + (to[2] - from[2]) * local,
    ]
}

fn sample(points: &[V3]) -> Vec<V3> {
    (0..SPAN_SAMPLES)
        .map(|index| on_polyline(points, index as f64 / (SPAN_SAMPLES - 1) as f64))
        .collect()
}

fn near_lead(point: V3, end: V3) -> bool {
    let (dx, dz) = (point[0] - end[0], point[2] - end[2]);
    (dx * dx + dz * dz).sqrt() <= LEAD_CLEAR_MM
}

fn over(area: &Aabb, point: V3) -> bool {
    point[0] >= area.min[0]
        && point[0] <= area.max[0]
        && point[2] >= area.min[2]
        && point[2] <= area.max[2]
}

/// `side` is 1 for a span that arches over the boxes and -1 for one that hangs under them.
fn clears(points: &[V3], boxes: &[Aabb], ends: [V3; 2], side: f64) -> bool {
    for &point in points {
        if near_lead(point, ends[0]) || near_lead(point, ends[1]) {
            continue;
        }
        for area in boxes.iter().filter(|area| over(area, point)) {
            let blocked = if side > 0.0 {
                point[1] < area.max[1] + CLEARANCE_MM
            } else {
                point[1] > area.min[1] - CLEARANCE_MM
            };
            if blocked {
                return false;
            }
        }
    }
    true
}

fn span(from: V3, to: V3, boxes: &[Aabb], ends: [V3; 2], side: f64) -> Vec<V3> {
    let extreme = if side > 0.0 {
        boxes.iter().fold(0.0_f64, |top, area| top.max(area.max[1]))
    } else {
        boxes.iter().fold(0.0_f64, |low, area| low.min(area.min[1]))
    };
    let cap = extreme + side * 30.0;
    let start = if side > 0.0 {
        from[1].max(to[1])
    } else {
        from[1].min(to[1])
    };
    let mut height = start + side * arch_lift(distance(from, to));
    let mut points = sample(&controls(from, to, height));
    while !clears(&points, boxes, ends, side) && side * (cap - height) > 0.0 {
        height += side * ARCH_STEP_MM;
        points = sample(&controls(from, to, height));
    }
    points
}

/// The wire leaves each end's housing along the lead, then arches over the part boxes, or
/// hangs under them when the leads point down.
pub(crate) fn route(ends: [WireEnd; 2], boxes: &[Aabb]) -> Vec<V3> {
    let [start, finish] = ends;
    let out = HOUSING_MM - INSERT_MM - TUCK_MM;
    let start_out = along(start.at, start.axis, out);
    let finish_out = along(finish.at, finish.axis, out);
    let side = if start.axis[1] + finish.axis[1] >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let mut points = vec![start_out];
    points.extend(span(
        along(start_out, start.axis, STUB_MM),
        along(finish_out, finish.axis, STUB_MM),
        boxes,
        [start.at, finish.at],
        side,
    ));
    points.push(finish_out);
    points
}

/// The box around a wire's points.
pub(crate) fn wire_box(points: &[V3]) -> Bounds {
    let mut area = Aabb::EMPTY;
    for &point in points {
        area.add(point);
    }
    Bounds::of(&area)
}
