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
}

impl View {
    pub fn name(self) -> &'static str {
        match self {
            View::Iso => "iso",
            View::Top => "top",
            View::Front => "front",
        }
    }
}

/// The viewer's 3D view direction from the target, a unit vector.
pub(crate) fn back() -> V3 {
    let (tilt, azimuth) = (TILT_DEG.to_radians(), AZIMUTH_DEG.to_radians());
    v3(
        libm::sin(tilt) * libm::sin(azimuth),
        libm::cos(tilt),
        libm::sin(tilt) * libm::cos(azimuth),
    )
}

fn usable(length: f64) -> f64 {
    (length - 2.0 * INSET_PX).max(length / 2.0)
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
    let (uw, uh) = (usable(w), usable(h));
    match view {
        View::Top => {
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
