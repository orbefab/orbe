//! A CPU rasterizer with a visibility buffer, deferred shading with the viewer's lights, room
//! image and finishes, a shadow map, the viewer's floor grid and its bloom. It draws the image a
//! strip of rows at a time, so a strip's buffers are all it holds beyond the output. Each pixel
//! is worked out from fixed inputs alone and every transcendental goes through `libm`, so the
//! same scene gives the same bytes on every machine and thread count.

use crate::draw::{Bloom, Drawn, Mesh};
use crate::math::{M4, V3, hex_linear, linear_to_srgb, luminance, srgb_to_linear, union, v3};

pub(crate) enum Proj {
    Persp {
        fov_y: f64,
        aspect: f64,
        near: f64,
        far: f64,
    },
    Ortho {
        half_w: f64,
        half_h: f64,
        near: f64,
        far: f64,
    },
}

pub(crate) struct Camera {
    pub(crate) eye: V3,
    pub(crate) target: V3,
    /// World to view.
    pub(crate) view: M4,
    pub(crate) proj: Proj,
    /// View to world.
    pub(crate) inv: M4,
}

impl Camera {
    pub(crate) fn new(eye: V3, target: V3, up: V3, proj: Proj) -> Camera {
        let view = look_at(eye, target, up);
        Camera {
            eye,
            target,
            inv: view.inverse_affine(),
            view,
            proj,
        }
    }

    fn clip(&self, p: [f32; 3]) -> [f64; 4] {
        let q = self.view.point(V3::of(p));
        match self.proj {
            Proj::Persp {
                fov_y,
                aspect,
                near,
                far,
            } => {
                let f = 1.0 / libm::tan(fov_y / 2.0);
                [
                    f / aspect * q.x,
                    f * q.y,
                    (far + near) / (near - far) * q.z + 2.0 * far * near / (near - far),
                    -q.z,
                ]
            }
            Proj::Ortho {
                half_w,
                half_h,
                near,
                far,
            } => [
                q.x / half_w,
                q.y / half_h,
                -2.0 / (far - near) * q.z - (far + near) / (far - near),
                1.0,
            ],
        }
    }

    /// The world ray through the point at NDC (x, y).
    fn ray(&self, nx: f64, ny: f64) -> (V3, V3) {
        match self.proj {
            Proj::Persp { fov_y, aspect, .. } => {
                let t = libm::tan(fov_y / 2.0);
                (
                    self.eye,
                    self.inv.dir(v3(nx * t * aspect, ny * t, -1.0)).norm(),
                )
            }
            Proj::Ortho { half_w, half_h, .. } => (
                self.inv.point(v3(nx * half_w, ny * half_h, 0.0)),
                self.inv.dir(v3(0.0, 0.0, -1.0)).norm(),
            ),
        }
    }

    /// Where `p` lands in an image `w` by `h`, in pixels, or `None` behind the camera.
    /// The depth [`nearest`] gives a thing at `p`.
    pub(crate) fn depth(&self, p: V3) -> f64 {
        let c = self.clip(p.f32());
        c[2] / c[3]
    }

    pub(crate) fn project(&self, p: V3, w: usize, h: usize) -> Option<(f64, f64)> {
        let c = self.clip(p.f32());
        if c[3] <= 0.0 {
            return None;
        }
        let (nx, ny) = (c[0] / c[3], c[1] / c[3]);
        Some(((nx * 0.5 + 0.5) * w as f64, (0.5 - ny * 0.5) * h as f64))
    }
}

/// The view matrix of a camera at `eye` looking at `target`, as three's `lookAt`.
pub(crate) fn look_at(eye: V3, target: V3, up: V3) -> M4 {
    let z = (eye - target).norm();
    let mut x = up.cross(z);
    if x.len() < 1e-9 {
        x = v3(1.0, 0.0, 0.0).cross(z);
    }
    let x = x.norm();
    let y = z.cross(x);
    M4([
        [x.x, x.y, x.z, -x.dot(eye)],
        [y.x, y.y, y.z, -y.dot(eye)],
        [z.x, z.y, z.z, -z.dot(eye)],
        [0.0, 0.0, 0.0, 1.0],
    ])
}

/// The paper of a picture for a page.
pub(crate) const PAPER: &str = "#f4f4f5";

/// The viewer's dark stage: the page, the floor and its grid lines.
pub(crate) struct Stage {
    background: [f32; 3],
    mat: [f32; 3],
    line: [f32; 3],
    major: [f32; 3],
    /// The scene casts its shadow on the floor.
    shadow: bool,
}

impl Stage {
    /// One flat paper white, for a picture on a page that is read or printed.
    pub(crate) fn paper() -> Stage {
        let paper = hex_linear(PAPER);
        Stage {
            background: paper,
            mat: paper,
            line: paper,
            major: paper,
            shadow: false,
        }
    }

    pub(crate) fn dark() -> Stage {
        let line = hex_linear("#262931");
        Stage {
            background: hex_linear("#111216"),
            mat: hex_linear("#16181d"),
            line,
            major: line.map(|c| c + (1.0 - c) * 0.025),
            shadow: true,
        }
    }
}

pub(crate) struct Settings {
    pub(crate) width: usize,
    pub(crate) height: usize,
    /// Samples per pixel along each axis.
    pub(crate) ss: usize,
    pub(crate) threads: usize,
    /// The stage, or none for a clear background with no floor, as a card's picture.
    pub(crate) stage: Option<Stage>,
}

#[derive(Clone, Copy)]
struct Tri {
    sx: [f32; 3],
    sy: [f32; 3],
    z: [f32; 3],
    invw: [f32; 3],
    /// Each corner's weights on the mesh triangle's three vertices.
    bary: [[f32; 3]; 3],
    mesh: u32,
    first: u32,
    back: bool,
}

#[derive(Clone, Copy)]
struct Vis {
    z: f32,
    id: u32,
    l1: f32,
    l2: f32,
}

const NONE: u32 = u32::MAX;
const EMPTY: Vis = Vis {
    z: f32::INFINITY,
    id: NONE,
    l1: 0.0,
    l2: 0.0,
};

/// Sample rows per bin.
const BAND: usize = 16;
/// Output rows per strip, an even number so each strip holds whole rows of the half-size
/// bloom input.
const STRIP: usize = 8;
const SHADOW_SIZE: usize = 2048;

fn opaque(mesh: &Mesh) -> bool {
    mesh.mat.opacity >= 1.0
}

/// The depth and the mesh nearest the camera at each pixel of a picture `w` by `h`, the mesh by
/// its place in `meshes`, among the opaque ones.
pub(crate) fn nearest(
    meshes: &[Mesh],
    cam: &Camera,
    w: usize,
    h: usize,
) -> Vec<(f32, Option<u32>)> {
    let mut seen = vec![(f32::INFINITY, None); w * h];
    for tri in setup(meshes, cam, w, h, opaque) {
        raster_tri(&tri, w, 0, h, |x, y, z, _, _| {
            let at = &mut seen[y * w + x];
            if z < at.0 {
                *at = (z, Some(tri.mesh));
            }
        });
    }
    seen
}

/// The pixels of a picture `w` by `h` that `mesh` would cover with nothing before it.
pub(crate) fn covered(mesh: &Mesh, cam: &Camera, w: usize, h: usize) -> Vec<usize> {
    let mut pixels = Vec::new();
    for tri in setup(std::slice::from_ref(mesh), cam, w, h, opaque) {
        raster_tri(&tri, w, 0, h, |x, y, _, _, _| pixels.push(y * w + x));
    }
    pixels.sort_unstable();
    pixels.dedup();
    pixels
}

/// The triangles in screen space, cut at the near plane, of the meshes `keep` takes.
fn setup(
    meshes: &[Mesh],
    cam: &Camera,
    w: usize,
    h: usize,
    keep: impl Fn(&Mesh) -> bool,
) -> Vec<Tri> {
    let mut out = Vec::new();
    for (mi, mesh) in meshes.iter().enumerate() {
        if !keep(mesh) {
            continue;
        }
        let clip: Vec<[f64; 4]> = mesh.pos.iter().map(|p| cam.clip(*p)).collect();
        for (ti, t) in mesh.idx.as_chunks::<3>().0.iter().enumerate() {
            let c = [
                clip[t[0] as usize],
                clip[t[1] as usize],
                clip[t[2] as usize],
            ];
            let ident = [[1.0f32, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
            let mut poly: Vec<([f64; 4], [f32; 3])> = (0..3).map(|k| (c[k], ident[k])).collect();
            if c.iter().any(|v| v[2] < -v[3]) {
                let inside = |v: &[f64; 4]| v[2] + v[3];
                let mut cut = Vec::new();
                for k in 0..poly.len() {
                    let (a, ba) = poly[k];
                    let (b, bb) = poly[(k + 1) % poly.len()];
                    let (da, db) = (inside(&a), inside(&b));
                    if da >= 0.0 {
                        cut.push((a, ba));
                    }
                    if (da >= 0.0) != (db >= 0.0) {
                        let s = da / (da - db);
                        let sf = s as f32;
                        cut.push((
                            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * s),
                            std::array::from_fn(|i| ba[i] + (bb[i] - ba[i]) * sf),
                        ));
                    }
                }
                poly = cut;
            }
            if poly.len() < 3 {
                continue;
            }
            for k in 1..poly.len() - 1 {
                let corners = [poly[0], poly[k], poly[k + 1]];
                let mut tri = Tri {
                    sx: [0.0; 3],
                    sy: [0.0; 3],
                    z: [0.0; 3],
                    invw: [0.0; 3],
                    bary: [[0.0; 3]; 3],
                    mesh: mi as u32,
                    first: (ti * 3) as u32,
                    back: false,
                };
                let mut ndc = [[0.0f64; 2]; 3];
                for (j, (v, b)) in corners.iter().enumerate() {
                    let iw = 1.0 / v[3];
                    ndc[j] = [v[0] * iw, v[1] * iw];
                    tri.sx[j] = ((v[0] * iw * 0.5 + 0.5) * w as f64) as f32;
                    tri.sy[j] = ((0.5 - v[1] * iw * 0.5) * h as f64) as f32;
                    tri.z[j] = (v[2] * iw) as f32;
                    tri.invw[j] = iw as f32;
                    tri.bary[j] = *b;
                }
                let area = (ndc[1][0] - ndc[0][0]) * (ndc[2][1] - ndc[0][1])
                    - (ndc[2][0] - ndc[0][0]) * (ndc[1][1] - ndc[0][1]);
                tri.back = area < 0.0;
                if tri.back && !mesh.mat.double_sided {
                    continue;
                }
                out.push(tri);
            }
        }
    }
    out
}

/// Each band of `BAND` rows, with the triangles that reach it.
fn bins(tris: &[Tri], h: usize) -> Vec<Vec<u32>> {
    let bands = h.div_ceil(BAND);
    let mut bins = vec![Vec::new(); bands];
    for (i, t) in tris.iter().enumerate() {
        let lo = t.sy.iter().fold(f32::INFINITY, |a, &b| a.min(b));
        let hi = t.sy.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b));
        if !(hi >= 0.0 && lo < h as f32) {
            continue;
        }
        let b0 = (lo.max(0.0) as usize) / BAND;
        let b1 = (hi.min(h as f32 - 1.0) as usize) / BAND;
        for bin in bins.iter_mut().take(b1.min(bands - 1) + 1).skip(b0) {
            bin.push(i as u32);
        }
    }
    bins
}

/// Runs `f(index, chunk)` on each chunk of `chunk` items of `buf`, spread over threads. Each
/// chunk's result depends only on its inputs, so the thread count never changes the output.
fn par_chunks<T: Send>(
    buf: &mut [T],
    chunk: usize,
    threads: usize,
    f: impl Fn(usize, &mut [T]) + Sync,
) {
    let chunks: Vec<(usize, &mut [T])> = buf.chunks_mut(chunk.max(1)).enumerate().collect();
    let threads = threads.max(1);
    if threads == 1 {
        for (i, c) in chunks {
            f(i, c);
        }
        return;
    }
    let mut lanes: Vec<Vec<(usize, &mut [T])>> = (0..threads).map(|_| Vec::new()).collect();
    for (i, c) in chunks {
        lanes[i % threads].push((i, c));
    }
    std::thread::scope(|s| {
        for lane in lanes {
            let f = &f;
            s.spawn(move || {
                for (i, c) in lane {
                    f(i, c);
                }
            });
        }
    });
}

fn edge(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}

/// Calls `hit(x, row, z, l1, l2)` for each sample centre the triangle covers in rows
/// `y0..y0 + rows`, with `row` counted from `y0`.
fn raster_tri(
    t: &Tri,
    w: usize,
    y0: usize,
    rows: usize,
    mut hit: impl FnMut(usize, usize, f32, f32, f32),
) {
    let area = edge(t.sx[0], t.sy[0], t.sx[1], t.sy[1], t.sx[2], t.sy[2]);
    if area == 0.0 || !area.is_finite() {
        return;
    }
    let minx =
        t.sx.iter()
            .fold(f32::INFINITY, |a, &b| a.min(b))
            .floor()
            .max(0.0) as usize;
    let maxx =
        (t.sx.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b)).ceil() as isize).min(w as isize - 1);
    let miny =
        t.sy.iter()
            .fold(f32::INFINITY, |a, &b| a.min(b))
            .floor()
            .max(y0 as f32) as usize;
    let maxy = (t.sy.iter().fold(f32::NEG_INFINITY, |a, &b| a.max(b)).ceil() as isize)
        .min((y0 + rows) as isize - 1);
    if maxx < 0 || maxy < miny as isize {
        return;
    }
    let inv = 1.0 / area;
    for y in miny..=maxy as usize {
        let py = y as f32 + 0.5;
        for x in minx..=maxx as usize {
            let px = x as f32 + 0.5;
            let w0 = edge(t.sx[1], t.sy[1], t.sx[2], t.sy[2], px, py) * inv;
            let w1 = edge(t.sx[2], t.sy[2], t.sx[0], t.sy[0], px, py) * inv;
            let w2 = edge(t.sx[0], t.sy[0], t.sx[1], t.sy[1], px, py) * inv;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let z = w0 * t.z[0] + w1 * t.z[1] + w2 * t.z[2];
            if !(-1.0..=1.0).contains(&z) {
                continue;
            }
            hit(x, y - y0, z, w1, w2);
        }
    }
}

struct ShadowMap {
    cam: Camera,
    depth: Vec<f32>,
}

impl ShadowMap {
    /// 1 where the key light reaches `p`, 0 in full shadow, a 5x5 box of compares between.
    fn lit(&self, p: V3) -> f32 {
        let c = self.cam.clip(p.f32());
        let (x, y, z) = (c[0] / c[3], c[1] / c[3], c[2] / c[3]);
        let size = SHADOW_SIZE as isize;
        let fx = libm::round((x * 0.5 + 0.5) * SHADOW_SIZE as f64 - 0.5) as isize;
        let fy = libm::round((0.5 - y * 0.5) * SHADOW_SIZE as f64 - 0.5) as isize;
        let mut sum = 0.0;
        for dy in -2..=2 {
            for dx in -2..=2 {
                let (sx, sy) = (fx + dx, fy + dy);
                if sx < 0 || sy < 0 || sx >= size || sy >= size {
                    sum += 1.0;
                    continue;
                }
                let d = self.depth[sy as usize * SHADOW_SIZE + sx as usize];
                sum += if (z - 0.0008) as f32 <= d { 1.0 } else { 0.0 };
            }
        }
        sum / 25.0
    }
}

/// The key light's direction, as the viewer's `ShadowKey` sets it.
fn key_direction() -> V3 {
    v3(-0.64, 1.0, 0.08).norm()
}

fn shadow_map(drawn: &Drawn, threads: usize) -> ShadowMap {
    let bx = union(&drawn.boxes);
    let centre = v3(
        (bx.min.x + bx.max.x) / 2.0,
        bx.min.y,
        (bx.min.z + bx.max.z) / 2.0,
    );
    let reach = (bx.max.x - bx.min.x).max(bx.max.z - bx.min.z).max(60.0) * 0.75;
    let distance = reach * 3.0;
    let eye = centre + key_direction() * distance;
    let cam = Camera::new(
        eye,
        centre,
        v3(0.0, 1.0, 0.0),
        Proj::Ortho {
            half_w: reach,
            half_h: reach,
            near: distance * 0.2,
            far: distance * 2.0,
        },
    );
    let tris = setup(&drawn.meshes, &cam, SHADOW_SIZE, SHADOW_SIZE, |m| {
        opaque(m) && m.casts
    });
    let bins = bins(&tris, SHADOW_SIZE);
    let mut depth = vec![f32::INFINITY; SHADOW_SIZE * SHADOW_SIZE];
    par_chunks(&mut depth, BAND * SHADOW_SIZE, threads, |band, rows| {
        let n = rows.len() / SHADOW_SIZE;
        for &ti in &bins[band] {
            raster_tri(
                &tris[ti as usize],
                SHADOW_SIZE,
                band * BAND,
                n,
                |x, y, z, _, _| {
                    let d = &mut rows[y * SHADOW_SIZE + x];
                    if z < *d {
                        *d = z;
                    }
                },
            );
        }
    });
    ShadowMap { cam, depth }
}

fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The room's light panels, as three's `RoomEnvironment` places them about its camera: each
/// direction, with its radiance times its solid angle.
fn panels() -> [(V3, f32); 6] {
    let p = |x: f64, y: f64, z: f64, sa: f64, i: f32| {
        let d = v3(x, y, z);
        (d.norm(), i * (sa / d.dot(d)) as f32)
    };
    [
        p(-16.116, 14.37, 8.208, 2.428 * 2.739, 50.0),
        p(-16.109, 18.021, -8.207, 2.425 * 2.751, 50.0),
        p(14.904, 12.198, -1.832, 0.15 * 4.265 * 6.331, 17.0),
        p(-0.462, 8.89, 14.52, 4.38 * 5.441, 43.0),
        p(3.235, 11.486, -12.541, 2.5 * 2.0, 20.0),
        p(0.0, 20.0, 0.0, 1.0, 100.0),
    ]
}

/// The room's radiance toward `d`, blurred as a finish of `roughness` sees it.
fn room(d: V3, roughness: f32, panels: &[(V3, f32); 6]) -> f32 {
    let y = d.y as f32;
    // A rough finish averages the lit room, and a sharp one sees the darker walls between the
    // panels.
    let rough_mix = smoothstep(0.1, 0.5, roughness);
    let mut l = (0.3 + 0.3 * smoothstep(-0.2, 1.0, y)) * (1.0 - rough_mix)
        + (0.9 + 1.1 * smoothstep(-0.2, 1.0, y)) * rough_mix;
    let s = (roughness * roughness * 0.6 + 0.004).max(0.004);
    for (dir, power) in panels {
        let c = d.dot(*dir) as f32;
        l += power * libm::expf((c - 1.0) / s) / (std::f32::consts::TAU * s);
    }
    l
}

/// The cosine-weighted average of the room around `n`.
fn room_irradiance(n: V3, panels: &[(V3, f32); 6]) -> f32 {
    let mut l = 0.9 + 0.75 * (0.5 + 0.5 * n.y as f32);
    for (dir, power) in panels {
        l += power * (n.dot(*dir) as f32).max(0.0) / std::f32::consts::PI;
    }
    // Matched to the viewer's top view: the board's white and the Nano's blue.
    l * 0.5
}

struct Lights {
    key: V3,
    fill: V3,
    sky: [f32; 3],
    ground: [f32; 3],
    panels: [(V3, f32); 6],
}

const KEY: f32 = 1.9;
const FILL: f32 = 0.55;
const HEMISPHERE: f32 = 0.55;

fn ggx(n: V3, v: V3, l: V3, f0: [f32; 3], rough: f32) -> [f32; 3] {
    let h = (l + v).norm();
    let nl = (n.dot(l) as f32).clamp(0.0, 1.0);
    let nv = (n.dot(v) as f32).abs().clamp(1e-4, 1.0);
    let nh = (n.dot(h) as f32).clamp(0.0, 1.0);
    let vh = (v.dot(h) as f32).clamp(0.0, 1.0);
    let a2 = rough * rough * rough * rough;
    let gv = nl * libm::sqrtf(a2 + (1.0 - a2) * nv * nv);
    let gl = nv * libm::sqrtf(a2 + (1.0 - a2) * nl * nl);
    let vis = 0.5 / (gv + gl).max(1e-6);
    let dd = nh * nh * (a2 - 1.0) + 1.0;
    let d = a2 / (std::f32::consts::PI * dd * dd);
    let fresnel = libm::exp2f((-5.554_73 * vh - 6.983_16) * vh);
    f0.map(|f0| (f0 * (1.0 - fresnel) + fresnel) * vis * d)
}

/// The colour of a triangle at the weights `l1` and `l2`, and its opacity.
fn shade(
    drawn: &Drawn,
    tri: &Tri,
    l1: f32,
    l2: f32,
    cam: &Camera,
    lights: &Lights,
    sm: &ShadowMap,
) -> ([f32; 3], f32) {
    let mesh = &drawn.meshes[tri.mesh as usize];
    let l0 = 1.0 - l1 - l2;
    let pw = [l0 * tri.invw[0], l1 * tri.invw[1], l2 * tri.invw[2]];
    let s = pw[0] + pw[1] + pw[2];
    let pw = pw.map(|v| v / s);
    let mut wv = [0.0f32; 3];
    for k in 0..3 {
        for j in 0..3 {
            wv[j] += pw[k] * tri.bary[k][j];
        }
    }
    let first = tri.first as usize;
    let ix = [
        mesh.idx[first] as usize,
        mesh.idx[first + 1] as usize,
        mesh.idx[first + 2] as usize,
    ];
    let lerp3 = |a: &[[f32; 3]]| -> V3 {
        let mut r = [0.0f64; 3];
        for j in 0..3 {
            for (c, slot) in r.iter_mut().enumerate() {
                *slot += f64::from(wv[j] * a[ix[j]][c]);
            }
        }
        V3::from(r)
    };
    let m = &mesh.mat;
    if tri.back && mesh.printed && m.opacity >= 1.0 && m.double_sided {
        // The inside of a cut piece shows as its flat cut face.
        return (m.base.map(|c| c * 0.55), 1.0);
    }
    let p = lerp3(&mesh.pos);
    let mut n = lerp3(&mesh.nrm).norm();
    if tri.back {
        n = -n;
    }
    let v = match cam.proj {
        Proj::Persp { .. } => (cam.eye - p).norm(),
        Proj::Ortho { .. } => cam.inv.dir(v3(0.0, 0.0, 1.0)).norm(),
    };
    let rough = m.roughness.clamp(0.0525, 1.0);
    let metal = m.metallic;
    // The room's light on a milky body fades as its own grows, as on an LED's lens.
    let (base, emissive) = match &m.milky {
        Some(milky) => {
            let glow = milky.body(p);
            let left = 1.0 - glow.iter().fold(0.0f32, |a, &b| a.max(b)).min(1.0);
            (m.base.map(|c| c * left), glow)
        }
        None => (m.base, m.emissive),
    };
    let diffuse = base.map(|c| c * (1.0 - metal));
    let f0 = base.map(|c| 0.04 * (1.0 - metal) + c * metal);
    let mut out = [0.0f32; 3];
    let inv_pi = 1.0 / std::f32::consts::PI;
    let lit_key = sm.lit(p + n * 0.02);
    for (l, power, shadow) in [(lights.key, KEY, lit_key), (lights.fill, FILL, 1.0)] {
        let nl = (n.dot(l) as f32).max(0.0);
        if nl <= 0.0 {
            continue;
        }
        let irr = nl * power * shadow;
        let spec = ggx(n, v, l, f0, rough);
        for c in 0..3 {
            out[c] += irr * (diffuse[c] * inv_pi + spec[c]);
        }
    }
    let hw = 0.5 * n.y as f32 + 0.5;
    for c in 0..3 {
        let irr = (lights.ground[c] + (lights.sky[c] - lights.ground[c]) * hw) * HEMISPHERE;
        out[c] += irr * diffuse[c] * inv_pi;
    }
    // The room image, with three's split-sum terms for a finish's roughness.
    let nv = (n.dot(v) as f32).abs().clamp(0.0, 1.0);
    let r = n * (2.0 * n.dot(v)) - v;
    let c0 = [-1.0, -0.0275, -0.572, 0.022];
    let c1 = [1.0, 0.0425, 1.04, -0.04];
    let rr: [f32; 4] = std::array::from_fn(|i| rough * c0[i] + c1[i]);
    let a004 = (rr[0] * rr[0]).min(libm::exp2f(-9.28 * nv)) * rr[0] + rr[1];
    let fab = [-1.04 * a004 + rr[2], 1.04 * a004 + rr[3]];
    let env_irr = room_irradiance(n, &lights.panels) * m.env;
    let env_rad = room(r, rough, &lights.panels) * m.env;
    for c in 0..3 {
        let ss = f0[c] * fab[0] + fab[1];
        let ess = fab[0] + fab[1];
        let ems = 1.0 - ess;
        let favg = f0[c] + (1.0 - f0[c]) * 0.047_619;
        let fms = ss * favg / (1.0 - ems * favg);
        let ms = fms * ems;
        out[c] += env_rad * ss + ms * env_irr + diffuse[c] * (1.0 - (ss + ms)) * env_irr;
        out[c] += emissive[c];
    }
    if let Some((img, light)) = &m.screen
        && !mesh.uv.is_empty()
    {
        let (mut u, mut vv) = (0.0, 0.0);
        for j in 0..3 {
            u += wv[j] * mesh.uv[ix[j]][0];
            vv += wv[j] * mesh.uv[ix[j]][1];
        }
        let x = ((u * img.w as f32) as isize).clamp(0, img.w as isize - 1) as usize;
        let y = ((vv * img.h as f32) as isize).clamp(0, img.h as isize - 1) as usize;
        let px = img.px[y * img.w + x];
        for c in 0..3 {
            out[c] += px[c] * light;
        }
    }
    (out, m.opacity)
}

/// One sample: its colour, how much of it is covered, and its two bloom inputs.
#[derive(Clone, Copy, Default)]
struct Px {
    c: [f32; 3],
    a: f32,
    glow: [f32; 3],
}

/// The floor under the scene, as the viewer's `StageFloor` lays it.
struct Floor {
    y: f64,
    cx: f64,
    cz: f64,
    rx: f64,
    rz: f64,
}

/// Draws the scene. Returns 8-bit RGBA, sRGB colour with straight alpha, rows top to bottom.
pub(crate) fn render(drawn: &Drawn, cam: &Camera, s: &Settings) -> Vec<u8> {
    let (w, h) = (s.width * s.ss, s.height * s.ss);
    let sm = shadow_map(drawn, s.threads);
    let lights = Lights {
        key: key_direction(),
        fill: v3(70.0, 50.0, -10.0).norm(),
        sky: hex_linear("#f2f5fa"),
        ground: hex_linear(if s.stage.is_some() {
            "#1c1d20"
        } else {
            "#9a9ca3"
        }),
        panels: panels(),
    };
    let tris = setup(&drawn.meshes, cam, w, h, opaque);
    let tbins = bins(&tris, h);
    let mut glass = setup(&drawn.meshes, cam, w, h, |m| !opaque(m));
    // Far to near, so each see-through face lands over those behind it.
    glass.sort_by(|a, b| {
        let za = a.z[0] + a.z[1] + a.z[2];
        let zb = b.z[0] + b.z[1] + b.z[2];
        zb.total_cmp(&za)
    });
    let gbins = bins(&glass, h);

    let all = union(&drawn.boxes);
    let floor = Floor {
        y: all.min.y - 0.5,
        cx: (all.min.x + all.max.x) / 2.0,
        cz: (all.min.z + all.max.z) / 2.0,
        rx: ((all.max.x - all.min.x) * 1.6).max(140.0),
        rz: ((all.max.z - all.min.z) * 1.6).max(110.0),
    };
    let floor_hit = |px: f64, py: f64| -> Option<V3> {
        let (o, d) = cam.ray(px / w as f64 * 2.0 - 1.0, 1.0 - py / h as f64 * 2.0);
        if d.y.abs() < 1e-9 {
            return None;
        }
        let t = (floor.y - o.y) / d.y;
        if t <= 0.0 {
            return None;
        }
        let p = o + d * t;
        ((p.x - floor.cx).abs() <= floor.rx * 1.1 && (p.z - floor.cz).abs() <= floor.rz * 1.1)
            .then_some(p)
    };
    // One sample's colour, at sample-space point (sx, sy).
    let sample = |sx: f64, sy: f64, v: Vis| -> Px {
        if v.id == NONE {
            let Some(stage) = &s.stage else {
                return Px::default();
            };
            let mut c = stage.background;
            if let Some(p) = floor_hit(sx, sy) {
                let q = |p: V3| (p.x / 10.0, p.z / 10.0);
                let (gx, gz) = q(p);
                let near = |dx: f64, dy: f64| floor_hit(sx + dx, sy + dy).map_or((gx, gz), q);
                let (ax, az) = near(1.0, 0.0);
                let (bx, bz) = near(0.0, 1.0);
                let wx = ((ax - gx).abs() + (bx - gx).abs()).max(1e-6) * s.ss as f64;
                let wz = ((az - gz).abs() + (bz - gz).abs()).max(1e-6) * s.ss as f64;
                let line = |p: f64, fw: f64, width: f64| {
                    ((p - 0.5).rem_euclid(1.0) - 0.5).abs() / (fw * width)
                };
                let minor = 1.0 - line(gx, wx, 1.0).min(line(gz, wz, 1.0)).min(1.0);
                let big = 1.0
                    - line(gx / 5.0, wx / 5.0, 1.4)
                        .min(line(gz / 5.0, wz / 5.0, 1.4))
                        .min(1.0);
                let d = {
                    let (u, v) = ((p.x - floor.cx) / floor.rx, (p.z - floor.cz) / floor.rz);
                    libm::sqrt(u * u + v * v)
                } as f32;
                let fade = smoothstep(0.45, 1.0, d);
                let shadow = if stage.shadow && fade < 1.0 {
                    1.0 - sm.lit(v3(p.x, floor.y + 0.3, p.z))
                } else {
                    0.0
                };
                let light = drawn.milky.iter().map(|milky| milky.table(p));
                let light = light.fold([0.0; 3], |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2]]);
                for i in 0..3 {
                    let a = stage.mat[i] + (stage.line[i] - stage.mat[i]) * minor as f32;
                    let grid = a + (stage.major[i] - a) * big as f32;
                    let g = grid + (stage.background[i] - grid) * fade;
                    c[i] = g * (1.0 - 0.55 * shadow) + light[i] * (1.0 - fade);
                }
            }
            return Px {
                c,
                a: 1.0,
                glow: [0.0; 3],
            };
        }
        let tri = &tris[v.id as usize];
        let (c, _) = shade(drawn, tri, v.l1, v.l2, cam, &lights, &sm);
        let mut px = Px {
            c,
            a: 1.0,
            glow: [0.0; 3],
        };
        match drawn.meshes[tri.mesh as usize].mat.bloom {
            Bloom::Threshold => {
                let k = smoothstep(1.0, 1.2, luminance(c));
                px.glow = c.map(|v| v * k);
            }
            Bloom::Pixel(halo) => px.glow = halo,
            Bloom::None => {}
        }
        px
    };

    let (ow, oh, ss) = (s.width, s.height, s.ss);
    let k = 1.0 / (ss * ss) as f32;
    let blooms = crate::draw::blooms(drawn);
    // Each output pixel as 8-bit sRGB colour with straight alpha. Each strip also gives its
    // rows of the bloom's input, at half size.
    let (hw, hh) = ((ow / 2).max(1), (oh / 2).max(1));
    let mut rgba = vec![0u8; ow * oh * 4];
    let glow_rows = std::sync::Mutex::new(vec![Vec::new(); oh.div_ceil(STRIP)]);
    par_chunks(&mut rgba, STRIP * ow * 4, s.threads, |strip, rows| {
        let rows = rows.as_chunks_mut::<4>().0;
        let oy0 = strip * STRIP;
        let orows = rows.len() / ow;
        let (y0, n) = (oy0 * ss, orows * ss);
        let mut vis = vec![EMPTY; w * n];
        let (b0, b1) = (y0 / BAND, (y0 + n).div_ceil(BAND).min(tbins.len()));
        let mut seen = Vec::new();
        for bin in &tbins[b0..b1] {
            seen.extend_from_slice(bin);
        }
        seen.sort_unstable();
        seen.dedup();
        for &ti in &seen {
            raster_tri(&tris[ti as usize], w, y0, n, |x, y, z, l1, l2| {
                let v = &mut vis[y * w + x];
                if z < v.z {
                    *v = Vis { z, id: ti, l1, l2 };
                }
            });
        }
        let mut hdr = vec![Px::default(); w * n];
        // Shade an output pixel once when all its samples see the same triangle or the floor,
        // and each sample apart on an edge.
        for by in (0..n).step_by(ss) {
            for bx in (0..w).step_by(ss) {
                let first = vis[by * w + bx];
                let mut same = true;
                let (mut l1, mut l2) = (0.0f32, 0.0f32);
                for dy in 0..ss {
                    for dx in 0..ss {
                        let v = vis[(by + dy) * w + bx + dx];
                        same &= v.id == first.id;
                        l1 += v.l1;
                        l2 += v.l2;
                    }
                }
                if same {
                    let centre = Vis {
                        z: first.z,
                        id: first.id,
                        l1: l1 * k,
                        l2: l2 * k,
                    };
                    let px = sample(
                        bx as f64 + ss as f64 * 0.5,
                        (y0 + by) as f64 + ss as f64 * 0.5,
                        centre,
                    );
                    for dy in 0..ss {
                        for dx in 0..ss {
                            hdr[(by + dy) * w + bx + dx] = px;
                        }
                    }
                } else {
                    for dy in 0..ss {
                        for dx in 0..ss {
                            let (x, y) = (bx + dx, by + dy);
                            hdr[y * w + x] =
                                sample(x as f64 + 0.5, (y0 + y) as f64 + 0.5, vis[y * w + x]);
                        }
                    }
                }
            }
        }
        // The see-through faces, far to near, over the opaque ones.
        let mut seen = Vec::new();
        for bin in &gbins[b0..b1.min(gbins.len())] {
            seen.extend_from_slice(bin);
        }
        seen.sort_unstable();
        seen.dedup();
        for &ti in &seen {
            let tri = &glass[ti as usize];
            raster_tri(tri, w, y0, n, |x, y, z, l1, l2| {
                if z >= vis[y * w + x].z {
                    return;
                }
                let (c, a) = shade(drawn, tri, l1, l2, cam, &lights, &sm);
                let px = &mut hdr[y * w + x];
                for i in 0..3 {
                    px.c[i] = px.c[i] * px.a * (1.0 - a) + c[i] * a;
                }
                let covered = px.a + a * (1.0 - px.a);
                if covered > 0.0 {
                    px.c = px.c.map(|v| v / covered);
                }
                px.a = covered;
            });
        }
        // Down to the output size.
        let mut glow = vec![[0.0f32; 3]; if blooms { ow * orows } else { 0 }];
        for (i, o) in rows.iter_mut().enumerate() {
            let (x, y) = (i % ow, i / ow);
            let mut a = [0.0f32; 4];
            for sy in 0..ss {
                for sx in 0..ss {
                    let p = &hdr[(y * ss + sy) * w + x * ss + sx];
                    for c in 0..3 {
                        a[c] += p.c[c].clamp(0.0, 1.0) * p.a;
                        if blooms {
                            glow[i][c] += p.glow[c] * k;
                        }
                    }
                    a[3] += p.a;
                }
            }
            *o = srgb8(a.map(|v| v * k));
        }
        // The bloom's input rows this strip holds, each half-size pixel the mean of four.
        if blooms {
            let mut half = Vec::new();
            // The last strip takes the last half row, even of an odd height.
            let end = if oy0 + orows >= oh {
                hh
            } else {
                (oy0 + orows) / 2
            };
            for hy in oy0 / 2..end {
                for hx in 0..hw {
                    let mut a = [0.0f32; 3];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let (x, y) = ((hx * 2 + dx).min(ow - 1), (hy * 2 + dy).min(oh - 1) - oy0);
                        for c in 0..3 {
                            a[c] += glow[y * ow + x][c] * 0.25;
                        }
                    }
                    half.push(a);
                }
            }
            glow_rows.lock().expect("no strip panicked")[strip] = half;
        }
    });
    let halo = blooms.then(|| {
        let half: Vec<[f32; 3]> = glow_rows.into_inner().expect("no strip panicked").concat();
        bloom(&half, hw, hh)
    });
    // The halo over each pixel it reaches.
    if let Some(halo) = halo {
        par_chunks(&mut rgba, STRIP * ow * 4, s.threads, |strip, rows| {
            for (i, o) in rows.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let (x, y) = (i % ow, strip * STRIP + i / ow);
                let fx = ((x as f32 + 0.5) * 0.5 - 0.5).clamp(0.0, hw as f32 - 1.0);
                let fy = ((y as f32 + 0.5) * 0.5 - 0.5).clamp(0.0, hh as f32 - 1.0);
                let (x0, y0) = (fx as usize, fy as usize);
                let (x1, y1) = ((x0 + 1).min(hw - 1), (y0 + 1).min(hh - 1));
                let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                let mut add = [0.0f32; 3];
                for c in 0..3 {
                    let top = halo[y0 * hw + x0][c] * (1.0 - tx) + halo[y0 * hw + x1][c] * tx;
                    let bot = halo[y1 * hw + x0][c] * (1.0 - tx) + halo[y1 * hw + x1][c] * tx;
                    add[c] = 1.2 * (top * (1.0 - ty) + bot * ty);
                }
                let most = add.iter().fold(0.0f32, |m, &v| m.max(v));
                if most <= 0.0 {
                    continue;
                }
                let below = f32::from(o[3]) / 255.0;
                let a = (below + most).min(1.0);
                let mut p = [0.0f32; 4];
                for c in 0..3 {
                    let premultiplied = srgb_to_linear(f32::from(o[c]) / 255.0) * below;
                    p[c] = (premultiplied + add[c]).min(a);
                }
                p[3] = a;
                *o = srgb8(p);
            }
        });
    }
    rgba
}

/// 8-bit sRGB colour with straight alpha from linear colour multiplied by its alpha.
fn srgb8(p: [f32; 4]) -> [u8; 4] {
    let a = p[3].clamp(0.0, 1.0);
    let mut out = [0u8; 4];
    for c in 0..3 {
        let straight = if a > 0.0 {
            (p[c] / a).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out[c] = libm::roundf(linear_to_srgb(straight) * 255.0) as u8;
    }
    out[3] = libm::roundf(a * 255.0) as u8;
    out
}

/// A blur down a chain of halved images and back up, each level mixed with the blurrier one
/// above it, as the viewer's bloom does.
fn bloom(src: &[[f32; 3]], w: usize, h: usize) -> Vec<[f32; 3]> {
    let mut levels: Vec<(Vec<[f32; 3]>, usize, usize)> = vec![(src.to_vec(), w, h)];
    for _ in 0..7 {
        let (prev, pw, ph) = levels.last().map(|l| (&l.0, l.1, l.2)).expect("a level");
        let (nw, nh) = ((pw / 2).max(1), (ph / 2).max(1));
        let mut next = vec![[0.0f32; 3]; nw * nh];
        for y in 0..nh {
            for x in 0..nw {
                let mut a = [0.0f32; 3];
                let mut wt = 0.0;
                for dy in -1i32..=2 {
                    for dx in -1i32..=2 {
                        let sx = (x as i32 * 2 + dx).clamp(0, pw as i32 - 1) as usize;
                        let sy = (y as i32 * 2 + dy).clamp(0, ph as i32 - 1) as usize;
                        let kx = if (0..=1).contains(&dx) { 2.0 } else { 1.0 };
                        let ky = if (0..=1).contains(&dy) { 2.0 } else { 1.0 };
                        let p = prev[sy * pw + sx];
                        for c in 0..3 {
                            a[c] += p[c] * kx * ky;
                        }
                        wt += kx * ky;
                    }
                }
                next[y * nw + x] = a.map(|v| v / wt);
            }
        }
        levels.push((next, nw, nh));
    }
    let radius = 0.85;
    let mut up = levels.pop().expect("a level");
    while let Some((base, bw, bh)) = levels.pop() {
        let mut next = vec![[0.0f32; 3]; bw * bh];
        for y in 0..bh {
            for x in 0..bw {
                let fx = ((x as f32 + 0.5) * up.1 as f32 / bw as f32 - 0.5)
                    .clamp(0.0, up.1 as f32 - 1.0);
                let fy = ((y as f32 + 0.5) * up.2 as f32 / bh as f32 - 0.5)
                    .clamp(0.0, up.2 as f32 - 1.0);
                let (x0, y0) = (fx as usize, fy as usize);
                let (x1, y1) = ((x0 + 1).min(up.1 - 1), (y0 + 1).min(up.2 - 1));
                let (tx, ty) = (fx - x0 as f32, fy - y0 as f32);
                let g = |xx: usize, yy: usize| up.0[yy * up.1 + xx];
                let b = base[y * bw + x];
                for c in 0..3 {
                    let top = g(x0, y0)[c] * (1.0 - tx) + g(x1, y0)[c] * tx;
                    let bot = g(x0, y1)[c] * (1.0 - tx) + g(x1, y1)[c] * tx;
                    let u = top * (1.0 - ty) + bot * ty;
                    next[y * bw + x][c] = b[c] + (u - b[c]) * radius;
                }
            }
        }
        up = (next, bw, bh);
    }
    up.0
}
