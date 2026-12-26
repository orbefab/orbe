//! Where the camera stands for each view, as the viewer's `camera-frame.ts` frames a scene,
//! and the card's tight framing, as the part page frames a part.

use serde_json::{Value, json};

use crate::draw::Mesh;
use crate::math::{Box3, V3, union, v3};
use crate::raster::{Camera, Proj};

/// The viewer's 3D view: off straight down from the front left, 30 degrees of field.
const FOV_DEG: f64 = 30.0;
const TILT_DEG: f64 = 40.0;
const AZIMUTH_DEG: f64 = -35.0;
const MIN_DISTANCE: f64 = 28.0;
const INSET_PX: f64 = 56.0;
/// A picture up to this wide keeps a twentieth of its width clear on each side instead.
const PHONE_PX: f64 = 480.0;
const PHONE_SPAN: f64 = 0.9;
const MIN_FRAME: f64 = 16.0;
const TOP_Y: f64 = 400.0;
/// A card's part fills this much of its half width or half height.
const FILL: f64 = 0.88;

/// Which way the camera looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The viewer's 3D view.
    Iso,
    /// Straight down, as the viewer's top view.
    Top,
    /// Level from the front, without perspective.
    Front,
    /// Straight down on the scene turned over about its left to right line, to see what is
    /// soldered under a board.
    Under,
}

impl View {
    pub fn name(self) -> &'static str {
        match self {
            View::Iso => "iso",
            View::Top => "top",
            View::Front => "front",
            View::Under => "under",
        }
    }
}

/// The viewer's 3D view direction from the target, a unit vector.
pub(crate) fn back() -> V3 {
    direction(AZIMUTH_DEG)
}

fn direction(azimuth_deg: f64) -> V3 {
    let (tilt, azimuth) = (TILT_DEG.to_radians(), azimuth_deg.to_radians());
    v3(
        libm::sin(tilt) * libm::sin(azimuth),
        libm::cos(tilt),
        libm::sin(tilt) * libm::cos(azimuth),
    )
}

/// The width and height of a `w` by `h` picture the scene may fill.
fn usable(w: f64, h: f64) -> (f64, f64) {
    (
        (w - 2.0 * INSET_PX).max(w.min(PHONE_PX) * PHONE_SPAN),
        (h - 2.0 * INSET_PX).max(h / 2.0),
    )
}

/// The box with each side across the floor at least [`MIN_FRAME`].
fn padded(all: Box3) -> Box3 {
    let pad_x = (MIN_FRAME - (all.max.x - all.min.x)).max(0.0) / 2.0;
    let pad_z = (MIN_FRAME - (all.max.z - all.min.z)).max(0.0) / 2.0;
    Box3 {
        min: v3(all.min.x - pad_x, all.min.y, all.min.z - pad_z),
        max: v3(all.max.x + pad_x, all.max.y, all.max.z + pad_z),
    }
}

/// The camera that frames `boxes` in an image `width` by `height`, as the viewer does.
pub(crate) fn frame(view: View, boxes: &[Box3], width: usize, height: usize) -> Camera {
    let all = padded(union(boxes));
    let target = all.centre();
    let (w, h) = (width as f64, height.max(1) as f64);
    let (uw, uh) = usable(w, h);
    match view {
        View::Top | View::Under => {
            let zoom =
                (uw / (all.max.x - all.min.x).max(1.0)).min(uh / (all.max.z - all.min.z).max(1.0));
            Camera::new(
                v3(target.x, TOP_Y, target.z),
                target,
                v3(0.0, 0.0, -1.0),
                Proj::Ortho {
                    half_w: w / 2.0 / zoom,
                    half_h: h / 2.0 / zoom,
                    near: 0.1,
                    far: 2000.0,
                },
            )
        }
        View::Front => {
            let zoom =
                (uw / (all.max.x - all.min.x).max(1.0)).min(uh / (all.max.y - all.min.y).max(1.0));
            let depth = all.max.z - all.min.z;
            Camera::new(
                v3(target.x, target.y, all.max.z + 200.0),
                target,
                v3(0.0, 1.0, 0.0),
                Proj::Ortho {
                    half_w: w / 2.0 / zoom,
                    half_h: h / 2.0 / zoom,
                    near: 0.1,
                    far: 400.0 + depth,
                },
            )
        }
        View::Iso => {
            let back = back();
            let right = v3(back.z, 0.0, -back.x).norm();
            let up = back.cross(right);
            let tan_half = libm::tan(FOV_DEG.to_radians() / 2.0);
            let (tan_v, tan_h) = (tan_half * (uh / h), tan_half * (uw / h));
            let mut needed = MIN_DISTANCE;
            for b in boxes {
                for p in b.corners() {
                    let rel = p - target;
                    let ahead = rel.dot(back);
                    needed = needed
                        .max(ahead + rel.dot(right).abs() / tan_h)
                        .max(ahead + rel.dot(up).abs() / tan_v);
                }
            }
            perspective(target + back * needed, target, needed, 4000.0, w / h)
        }
    }
}

/// Pixels an angled picture keeps free on each side, where its labels go.
const LABEL_PX: f64 = 44.0;
/// The nearest an angled picture stands, in mm.
const CLOSEST: f64 = 60.0;

/// The camera at an angle over `boxes`, from the front left, or from the far side to its back
/// right, with the outline of the boxes centred. Its picture is as tall as they need, from 45%
/// of its width to all of it. `all` is every box drawn, which sets how near and how far it sees.
pub(crate) fn at_an_angle(
    boxes: &[Box3],
    all: &[Box3],
    far_side: bool,
    width: usize,
) -> (Camera, usize) {
    let turn = if far_side { 180.0 } else { 0.0 };
    let back = direction(AZIMUTH_DEG + turn);
    let right = v3(back.z, 0.0, -back.x).norm();
    let up = back.cross(right);
    let tan_v = libm::tan(FOV_DEG.to_radians() / 2.0);
    let w = width as f64;
    let mut target = union(boxes).centre();
    let mut distance = 400.0;
    let mut h = w * 0.7;
    for _ in 0..24 {
        // The outline's sides, as tangents from the middle of the picture.
        let (mut left, mut top) = (f64::MAX, f64::MIN);
        let (mut right_most, mut bottom) = (f64::MIN, f64::MAX);
        for p in boxes.iter().flat_map(Box3::corners) {
            let rel = p - target;
            let ahead = (distance - rel.dot(back)).max(1.0);
            let (x, y) = (rel.dot(right) / ahead, rel.dot(up) / ahead);
            (left, right_most) = (left.min(x), right_most.max(x));
            (bottom, top) = (bottom.min(y), top.max(y));
        }
        let (across, tall) = (right_most - left, top - bottom);
        target = target
            + right * ((left + right_most) / 2.0 * distance)
            + up * ((bottom + top) / 2.0 * distance);
        let inside = w - 2.0 * LABEL_PX;
        h = libm::round((tall / across.max(1e-6) * inside + 2.0 * LABEL_PX).clamp(w * 0.45, w));
        // Pixels to one unit of tangent, as the picture is and as the outline wants it.
        let now = h / 2.0 / tan_v;
        let most = (inside / across.max(1e-6)).min((h - 2.0 * LABEL_PX) / tall.max(1e-6));
        distance = (distance * (0.5 + 0.5 * now / most)).max(CLOSEST);
    }
    let eye = target + back * distance;
    let ahead = || (all.iter().chain(boxes).flat_map(Box3::corners)).map(|p| (eye - p).dot(back));
    // Close about what is drawn, since the depth of far things is told apart less well.
    let near = (ahead().fold(f64::MAX, f64::min) * 0.9).max(distance / 200.0);
    let far = ahead().fold(near * 2.0, f64::max) * 1.1;
    let proj = Proj::Persp {
        fov_y: FOV_DEG.to_radians(),
        aspect: w / h,
        near,
        far,
    };
    let cam = Camera::new(eye, target, v3(0.0, 1.0, 0.0), proj);
    (cam, h as usize)
}

fn perspective(eye: V3, target: V3, distance: f64, far: f64, aspect: f64) -> Camera {
    Camera::new(
        eye,
        target,
        v3(0.0, 1.0, 0.0),
        Proj::Persp {
            fov_y: FOV_DEG.to_radians(),
            aspect,
            near: (distance / 200.0).max(0.1),
            far,
        },
    )
}

/// A card's camera: the 3D view's direction, moved until the meshes' outline sits centred and
/// fills [`FILL`] of the frame, as the part page frames a part.
pub(crate) fn card(meshes: &[Mesh], width: usize, height: usize) -> Camera {
    let mut points = Vec::new();
    for mesh in meshes {
        let step = (mesh.pos.len() / 4000).max(1);
        points.extend(mesh.pos.iter().step_by(step).map(|p| V3::of(*p)));
    }
    let mut bx = Box3::EMPTY;
    for p in &points {
        bx.add(*p);
    }
    if bx.is_empty() {
        bx = Box3 {
            min: v3(0.0, 0.0, 0.0),
            max: v3(0.0, 0.0, 0.0),
        };
    }
    let mut target = bx.centre();
    let back = back();
    let span = (bx.max - bx.min).len();
    let span = if span > 0.0 { span } else { 1.0 };
    let mut distance = span * 3.0;
    let aspect = width as f64 / height.max(1) as f64;
    let tan_v = libm::tan(FOV_DEG.to_radians() / 2.0);
    let tan_h = tan_v * aspect;
    for _ in 0..12 {
        let cam = perspective(
            target + back * distance,
            target,
            distance,
            distance * 20.0,
            aspect,
        );
        let (mut min_x, mut max_x, mut min_y, mut max_y) = (
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        );
        for p in &points {
            let q = cam.view.point(*p);
            if q.z >= 0.0 {
                continue;
            }
            let (x, y) = (q.x / -q.z / tan_h, q.y / -q.z / tan_v);
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            min_y = min_y.min(y);
            max_y = max_y.max(y);
        }
        if !min_x.is_finite() {
            break;
        }
        let right = cam.inv.dir(v3(1.0, 0.0, 0.0));
        let up = cam.inv.dir(v3(0.0, 1.0, 0.0));
        target = target
            + right * ((min_x + max_x) / 2.0 * distance * tan_h)
            + up * ((min_y + max_y) / 2.0 * distance * tan_v);
        let fill = ((max_x - min_x) / 2.0).max((max_y - min_y) / 2.0) / FILL;
        distance *= 0.5 + 0.5 * fill;
    }
    perspective(
        target + back * distance,
        target,
        distance,
        distance * 20.0,
        aspect,
    )
}

/// Where the camera stands, for `--json`, so a viewer can stand in the same place.
pub(crate) fn describe(cam: &Camera) -> Value {
    let three = |p: V3| json!([round(p.x), round(p.y), round(p.z)]);
    let up = cam.inv.dir(v3(0.0, 1.0, 0.0));
    let mut out =
        json!({ "position": three(cam.eye), "target": three(cam.target), "up": three(up) });
    match cam.proj {
        Proj::Persp {
            fov_y, near, far, ..
        } => {
            out["fov_deg"] = json!(round(fov_y.to_degrees()));
            out["near"] = json!(round(near));
            out["far"] = json!(round(far));
        }
        Proj::Ortho {
            half_w,
            half_h,
            near,
            far,
        } => {
            out["half_width"] = json!(round(half_w));
            out["half_height"] = json!(round(half_h));
            out["near"] = json!(round(near));
            out["far"] = json!(round(far));
        }
    }
    out
}

/// Six decimals, so the JSON reads the same on every machine.
fn round(x: f64) -> f64 {
    libm::round(x * 1e6) / 1e6
}
