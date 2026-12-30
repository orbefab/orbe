//! A CPU rasterizer with a visibility buffer, deferred shading with the viewer's lamp, room
//! image and finishes, a shadow map, the shade where things touch, the viewer's Grid background
//! and its bloom. It draws the image a
//! strip of rows at a time, so a strip's buffers are all it holds beyond the output. Each pixel
//! is worked out from fixed inputs alone and every transcendental goes through `libm`, so the
//! same scene gives the same bytes on every machine and thread count.

use crate::draw::{Bloom, Drawn, Mesh};
use crate::math::{Box3, M4, V3, hex_linear, linear_to_srgb, luminance, srgb_to_linear, union, v3};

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

/// What lies under the scene.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Stage {
    /// The viewer's Grid background, as a dark page shows it.
    Grid,
    /// One flat paper white, for a picture on a page that is read or printed.
    Paper,
}

/// A background's lamp, and its light from all around, from above and from below.
struct Light {
    lamp: f32,
    above: [f32; 3],
    below: [f32; 3],
}

impl Light {
    /// The viewer's light on a desk with no mat: on a dark page for the Grid, else on a light one.
    fn on(stage: Option<Stage>) -> Light {
        let (lamp, above, below, strength) = if stage == Some(Stage::Grid) {
            (2.0, "#f2f5fa", "#3a3c42", 1.25)
        } else {
            (1.7, "#ffffff", "#b4b4b4", 1.7)
        };
        let of = |hex| hex_linear(hex).map(|c| c * strength);
        Light {
            lamp,
            above: of(above),
            below: of(below),
        }
    }

    /// What reaches a matt surface facing `n`, times pi, where `lit` of the lamp and `open` of
    /// the light around it do.
    fn matt(&self, n: V3, lit: f32, open: f32) -> [f32; 3] {
        let lamp = self.lamp * (n.dot(lamp_direction()) as f32).max(0.0) * lit;
        let up = 0.5 * n.y as f32 + 0.5;
        std::array::from_fn(|c| {
            let around = self.below[c] + (self.above[c] - self.below[c]) * up;
            lamp * (0.4 * open + 0.6) + around * open
        })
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
    /// The sum of its corners' NDC depths, to draw see-through faces far to near.
    far: f32,
    /// The NDC depth over its plane, from [`plane`].
    depth: [f32; 3],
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
/// How far the floor lies under the lowest thing, in mm.
const FLOOR: f64 = 0.5;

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
    for tri in setup(meshes, cam, w, h, false, opaque) {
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
    for tri in setup(std::slice::from_ref(mesh), cam, w, h, false, opaque) {
        raster_tri(&tri, w, 0, h, |x, y, _, _, _| pixels.push(y * w + x));
    }
    pixels.sort_unstable();
    pixels.dedup();
    pixels
}

/// The triangles in screen space, cut at the near plane, of the meshes `keep` takes: those that
/// face the camera, or with `away` those that face away from it.
fn setup(
    meshes: &[Mesh],
    cam: &Camera,
    w: usize,
    h: usize,
    away: bool,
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
                    far: 0.0,
                    depth: [0.0; 3],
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
                    tri.far += (v[2] * iw) as f32;
                    tri.invw[j] = iw as f32;
                    tri.bary[j] = *b;
                }
                let area = (ndc[1][0] - ndc[0][0]) * (ndc[2][1] - ndc[0][1])
                    - (ndc[2][0] - ndc[0][0]) * (ndc[1][1] - ndc[0][1]);
                tri.back = area < 0.0;
                if tri.back != away && (away || !mesh.mat.double_sided) {
                    continue;
                }
                tri.depth = plane(&c, w as f64, h as f64);
                out.push(tri);
            }
        }
    }
    out
}

/// The NDC depth over the plane of the triangle with clip corners `c`, in a picture `w` by `h`:
/// what it is at the top left corner, and how much it grows a sample to the right and one down.
///
/// Mixed from the projected corners in `f32`, it is off by more than print stands above its
/// surface once a corner lands far outside the picture, as a board's does close up.
fn plane(c: &[[f64; 4]; 3], w: f64, h: f64) -> [f32; 3] {
    let row = |i: usize| v3(c[0][i], c[1][i], c[2][i]);
    let (x, y, z, q) = (row(0), row(1), row(2), row(3));
    // At each corner z = a x + b y + d w, which holds behind the camera too.
    let yq = y.cross(q);
    let det = x.dot(yq);
    let (a, b, d) = (
        z.dot(yq) / det,
        z.dot(q.cross(x)) / det,
        z.dot(x.cross(y)) / det,
    );
    [d - a + b, 2.0 * a / w, -2.0 * b / h].map(|v| v as f32)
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
        let row = t.depth[0] + t.depth[2] * py;
        for x in minx..=maxx as usize {
            let px = x as f32 + 0.5;
            let w0 = edge(t.sx[1], t.sy[1], t.sx[2], t.sy[2], px, py) * inv;
            let w1 = edge(t.sx[2], t.sy[2], t.sx[0], t.sy[0], px, py) * inv;
            let w2 = edge(t.sx[0], t.sy[0], t.sx[1], t.sy[1], px, py) * inv;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let z = row + t.depth[1] * px;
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
    /// Where the lamp is looked for around a point, in pixels of the map: a disk.
    disk: [(f64, f64); 24],
}

impl ShadowMap {
    /// How much of the lamp reaches a surface at `p` that faces `n`, 0 in full shadow.
    fn lit(&self, p: V3, n: V3) -> f32 {
        let c = self.cam.clip((p + n * 0.05).f32());
        let at = |v: f64| (v * 0.5 + 0.5) * SHADOW_SIZE as f64 - 0.5;
        let z = (c[2] - 0.0012) as f32;
        let reaches = |x: isize, y: isize| {
            let size = SHADOW_SIZE as isize;
            let inside = x >= 0 && y >= 0 && x < size && y < size;
            !inside || z <= self.depth[y as usize * SHADOW_SIZE + x as usize]
        };
        let mut sum = 0.0;
        for (dx, dy) in self.disk {
            let (x, y) = (at(c[0]) + dx, at(-c[1]) + dy);
            let (x0, y0) = (libm::floor(x), libm::floor(y));
            for (ox, wx) in [(0, 1.0 - (x - x0)), (1, x - x0)] {
                for (oy, wy) in [(0, 1.0 - (y - y0)), (1, y - y0)] {
                    if reaches(x0 as isize + ox, y0 as isize + oy) {
                        sum += wx * wy;
                    }
                }
            }
        }
        sum as f32 / self.disk.len() as f32
    }
}

/// The way to the lamp, as the viewer's `LAMP`.
fn lamp_direction() -> V3 {
    v3(-0.8, 1.0, -0.1).norm()
}

fn shadow_map(drawn: &Drawn, threads: usize) -> ShadowMap {
    let bx = union(&drawn.boxes);
    let mut centre = bx.centre();
    centre.y = bx.min.y;
    let size = bx.max - bx.min;
    let half = (libm::hypot(size.x, size.z) / 2.0 + 6.0).max(30.0);
    let cam = Camera::new(
        centre + lamp_direction() * (half * 3.0),
        centre,
        v3(0.0, 1.0, 0.0),
        Proj::Ortho {
            half_w: half,
            half_h: half,
            near: half * 0.6,
            far: half * 6.0,
        },
    );
    // The blur is a length on the floor, so a small board and a large one cast the same soft edge.
    let blur = (0.45 * SHADOW_SIZE as f64 / half).min(9.0);
    let disk = std::array::from_fn(|k| {
        let (r, turn) = (libm::sqrt((k as f64 + 0.5) / 24.0) * blur, k as f64 * 2.4);
        (r * libm::cos(turn), r * libm::sin(turn))
    });
    // The far faces cast, so a face the lamp reaches never lies in its own shadow.
    let tris = setup(&drawn.meshes, &cam, SHADOW_SIZE, SHADOW_SIZE, true, |m| {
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
    ShadowMap { cam, depth, disk }
}

const SHADE_SIZE: usize = 512;

/// The shade where things touch, as the viewer's `shade.ts`: the heights of the scene from
/// straight above, whose spread around a point says how much of its sky the things there hide.
struct Shade {
    /// The least x and z of the picture, and how wide it is.
    x: f64,
    z: f64,
    wide: f64,
    floor: f64,
    /// Each pixel's mean height over the floor in mm, and its mean square, near it and around it.
    near: Vec<[f32; 2]>,
    around: Vec<[f32; 2]>,
}

impl Shade {
    fn new(drawn: &Drawn) -> Shade {
        let bx = union(&drawn.boxes);
        let (at, size, floor) = (bx.centre(), bx.max - bx.min, bx.min.y - FLOOR);
        let wide = size.x.max(size.z) + 60.0;
        let (half, near, far) = (wide / 2.0, 1.0, 2000.0);
        let eye = v3(at.x, 1000.0, at.z);
        let proj = Proj::Ortho {
            half_w: half,
            half_h: half,
            near,
            far,
        };
        let cam = Camera::new(eye, v3(at.x, 0.0, at.z), v3(0.0, 0.0, -1.0), proj);
        let heights: Vec<[f32; 2]> = nearest(&drawn.meshes, &cam, SHADE_SIZE, SHADE_SIZE)
            .into_iter()
            .map(|(z, _)| {
                let down = (f64::from(z.min(1.0)) * (far - near) + far + near) / 2.0;
                let h = (eye.y - down - floor).max(0.0) as f32;
                [h, h * h]
            })
            .collect();
        let px = SHADE_SIZE as f64 / wide;
        Shade {
            x: at.x - half,
            z: at.z - half,
            wide,
            floor,
            near: blurred(&heights, 0.9 * px),
            around: blurred(&heights, 4.8 * px),
        }
    }

    /// How much of the light around reaches a surface at `p` that faces `n`.
    fn open(&self, p: V3, n: V3) -> f32 {
        let hidden = |from: &[[f32; 2]], mm: f64| {
            let to = |v: f64| {
                let v = v / self.wide * SHADE_SIZE as f64 - 0.5;
                let v = v.clamp(0.0, SHADE_SIZE as f64 - 1.001);
                (v as usize, (v - libm::floor(v)) as f32)
            };
            let (x, tx) = to(p.x + n.x * mm * 0.6 - self.x);
            let (z, tz) = to(p.z + n.z * mm * 0.6 - self.z);
            let k = z * SHADE_SIZE + x;
            let m: [f32; 2] = std::array::from_fn(|c| {
                let row = |k: usize| from[k][c] + (from[k + 1][c] - from[k][c]) * tx;
                row(k) + (row(k + SHADE_SIZE) - row(k)) * tz
            });
            let above = m[0] - (p.y - self.floor) as f32;
            let s = libm::sqrtf((m[1] - m[0] * m[0]).max(1e-4));
            let z = above / s;
            let over = s * 0.3989 * libm::expf(-0.5 * z * z) + above / (1.0 + libm::expf(-1.7 * z));
            over / (over + mm as f32 * 0.9)
        };
        (1.0 - 0.75 * hidden(&self.near, 1.6)) * (1.0 - 0.7 * hidden(&self.around, 9.0))
    }
}

/// `from`, a square picture, blurred by a bell `sigma` pixels wide.
fn blurred(from: &[[f32; 2]], sigma: f64) -> Vec<[f32; 2]> {
    let size = SHADE_SIZE as isize;
    let reach = libm::ceil(sigma * 3.0) as isize;
    let bell: Vec<f32> = (-reach..=reach)
        .map(|d| libm::exp(-((d * d) as f64) / (2.0 * sigma * sigma)) as f32)
        .collect();
    let all: f32 = bell.iter().sum();
    // Each pass blurs along the rows and turns the picture on its diagonal.
    let pass = |from: &[[f32; 2]]| -> Vec<[f32; 2]> {
        let at = |k: isize| {
            let (x, y) = (k / size, k % size);
            let mut sum = [0.0; 2];
            for (d, weight) in (-reach..=reach).zip(&bell) {
                let near = from[(y * size + (x + d).clamp(0, size - 1)) as usize];
                sum = std::array::from_fn(|c| sum[c] + near[c] * weight / all);
            }
            sum
        };
        (0..size * size).map(at).collect()
    };
    pass(&pass(from))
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

/// The room's strength on a metal finish. Other finishes mirror none of it.
const METAL_ROOM: f32 = 0.6;

/// What lights the scene.
struct Lights {
    light: Light,
    shadow: ShadowMap,
    shade: Shade,
    panels: [(V3, f32); 6],
}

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
    let lit = lights.shadow.lit(p, n);
    let matt = lights.light.matt(n, lit, lights.shade.open(p, n));
    let to_lamp = lamp_direction();
    let shine = lights.light.lamp * (n.dot(to_lamp) as f32).max(0.0) * lit;
    let spec = ggx(n, v, to_lamp, f0, rough);
    for c in 0..3 {
        out[c] += matt[c] * diffuse[c] * inv_pi + shine * spec[c] + emissive[c];
    }
    if metal >= 0.5 {
        // The room image, turned as the viewer turns it, with three's split-sum terms for a
        // finish's roughness.
        let (sin, cos) = (libm::sin(0.7), libm::cos(0.7));
        let turned = |d: V3| v3(d.x, d.y * cos + d.z * sin, d.z * cos - d.y * sin);
        let nv = (n.dot(v) as f32).abs().clamp(0.0, 1.0);
        let r = n * (2.0 * n.dot(v)) - v;
        let c0 = [-1.0, -0.0275, -0.572, 0.022];
        let c1 = [1.0, 0.0425, 1.04, -0.04];
        let rr: [f32; 4] = std::array::from_fn(|i| rough * c0[i] + c1[i]);
        let a004 = (rr[0] * rr[0]).min(libm::exp2f(-9.28 * nv)) * rr[0] + rr[1];
        let fab = [-1.04 * a004 + rr[2], 1.04 * a004 + rr[3]];
        let env_irr = room_irradiance(turned(n), &lights.panels) * METAL_ROOM;
        let env_rad = room(turned(r), rough, &lights.panels) * METAL_ROOM;
        for c in 0..3 {
            let ss = f0[c] * fab[0] + fab[1];
            let ess = fab[0] + fab[1];
            let ems = 1.0 - ess;
            let favg = f0[c] + (1.0 - f0[c]) * 0.047_619;
            let fms = ss * favg / (1.0 - ems * favg);
            let ms = fms * ems;
            out[c] += env_rad * ss + ms * env_irr + diffuse[c] * (1.0 - (ss + ms)) * env_irr;
        }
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

/// The viewer's Grid background, as its `StageFloor` lays it under the scene: lines each cm and a
/// bold one each five, and orbe's ring in the cell past the back right corner of the field.
struct Grid {
    y: f64,
    /// The front left corner of the field, where the lines start, and the middle of the ring.
    zero: V3,
    ring: V3,
    /// The middle of what is drawn on, and how far the floor reaches.
    middle: V3,
    far: f64,
    desk: [f32; 3],
    line: [f32; 3],
    ink: [f32; 3],
    dot: [f32; 3],
    back: [f32; 3],
}

impl Grid {
    fn new(b: Box3) -> Grid {
        let half = |span: f64| libm::ceil((span + 40.0) / 10.0) * 5.0;
        let (wide, deep) = (half(b.max.x - b.min.x), half(b.max.z - b.min.z));
        let (y, zero) = (b.min.y - FLOOR, v3(b.min.x - 20.0, 0.0, b.max.z + 20.0));
        Grid {
            y,
            zero,
            ring: zero + v3(2.0 * wide - 5.0, 0.0, -2.0 * deep - 5.0),
            middle: zero + v3(wide, 0.0, -deep - 5.0),
            far: (2.0 * libm::hypot(wide, deep + 5.0)).max(150.0),
            desk: hex_linear("#2a2d35"),
            line: hex_linear("#555a67"),
            ink: hex_linear("#7a8092"),
            dot: hex_linear("#e85d04"),
            back: hex_linear("#0f1013"),
        }
    }

    /// What is drawn at `p`, where a pixel is `wx` by `wz` mm.
    fn drawn(&self, p: V3, wx: f64, wz: f64) -> [f32; 3] {
        let soft = |a: f64, px: f64, v: f64| 1.0 - smoothstep(a as f32, (a + px) as f32, v as f32);
        let line = |cell: f64, wide: f64| {
            let along = |v: f64, px: f64| {
                let off = ((v / cell - 0.5).rem_euclid(1.0) - 0.5).abs() * cell;
                soft(wide * 0.5, px, off) * (wide / px).min(1.0) as f32
            };
            along(p.x - self.zero.x, wx).max(along(p.z - self.zero.z, wz))
        };
        let px = wx.max(wz);
        let from = |at: V3| libm::hypot(p.x - at.x, p.z - at.z);
        // In the ring's own drawing it is 232 wide, and here it is 10 mm.
        let unit = 10.0 / 232.0;
        let off = from(self.ring);
        let ring = soft(16.0 * unit, px, (off - 100.0 * unit).abs());
        let dot = from(self.ring + v3(61.6 * unit, 0.0, -78.8 * unit));
        let lines = (line(10.0, 0.22) * 0.5).max(line(50.0, 0.34) * 0.95);
        let mut c = mix(self.desk, self.line, lines * (1.0 - soft(5.7, px, off)));
        c = mix(c, self.ink, ring);
        mix(c, self.dot, soft(32.0 * unit, px, dot))
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|c| a[c] + (b[c] - a[c]) * t)
}

/// Draws the scene. Returns 8-bit RGBA, sRGB colour with straight alpha, rows top to bottom.
pub(crate) fn render(drawn: &Drawn, cam: &Camera, s: &Settings) -> Vec<u8> {
    let (w, h) = (s.width * s.ss, s.height * s.ss);
    let lights = Lights {
        light: Light::on(s.stage),
        shadow: shadow_map(drawn, s.threads),
        shade: Shade::new(drawn),
        panels: panels(),
    };
    let tris = setup(&drawn.meshes, cam, w, h, false, opaque);
    let tbins = bins(&tris, h);
    let mut glass = setup(&drawn.meshes, cam, w, h, false, |m| !opaque(m));
    // Far to near, so each see-through face lands over those behind it.
    glass.sort_by(|a, b| b.far.total_cmp(&a.far));
    let gbins = bins(&glass, h);

    let grid = Grid::new(union(&drawn.boxes));
    let floor_hit = |px: f64, py: f64| -> Option<V3> {
        let (o, d) = cam.ray(px / w as f64 * 2.0 - 1.0, 1.0 - py / h as f64 * 2.0);
        let t = (grid.y - o.y) / d.y;
        (d.y.abs() > 1e-9 && t > 0.0).then(|| o + d * t)
    };
    // One sample's colour, at sample-space point (sx, sy).
    let sample = |sx: f64, sy: f64, v: Vis| -> Px {
        if v.id == NONE {
            let mut c = match s.stage {
                None => return Px::default(),
                Some(Stage::Paper) => hex_linear(PAPER),
                Some(Stage::Grid) => grid.back,
            };
            if s.stage == Some(Stage::Grid)
                && let Some(p) = floor_hit(sx, sy)
            {
                let near = |dx: f64, dy: f64| floor_hit(sx + dx, sy + dy).unwrap_or(p) - p;
                let (a, b) = (near(1.0, 0.0), near(0.0, 1.0));
                let wide = |a: f64, b: f64| ((a.abs() + b.abs()) * s.ss as f64).max(1e-6);
                let drawn_at = grid.drawn(p, wide(a.x, b.x), wide(a.z, b.z));
                let up = v3(0.0, 1.0, 0.0);
                let light = &lights.light;
                let matt = light.matt(up, lights.shadow.lit(p, up), lights.shade.open(p, up));
                let away = (p - grid.middle) * (1.0 / grid.far);
                let left = libm::exp(-1.5 * (away.x * away.x + away.z * away.z)) as f32;
                let glow = drawn.milky.iter().map(|milky| milky.table(p));
                let glow = glow.fold([0.0; 3], |a, b| std::array::from_fn(|c| a[c] + b[c]));
                let lit =
                    std::array::from_fn(|c| drawn_at[c] * matt[c] / std::f32::consts::PI + glow[c]);
                c = mix(grid.back, lit, left);
            }
            return Px {
                c,
                a: 1.0,
                glow: [0.0; 3],
            };
        }
        let tri = &tris[v.id as usize];
        let (c, _) = shade(drawn, tri, v.l1, v.l2, cam, &lights);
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
                let (c, a) = shade(drawn, tri, l1, l2, cam, &lights);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::Material;

    /// A level rectangle `wide` by `deep` at height `y`, facing up.
    fn flat(wide: f32, deep: f32, y: f32) -> Mesh {
        let (x, z) = (wide / 2.0, deep / 2.0);
        Mesh {
            pos: vec![[-x, y, -z], [-x, y, z], [x, y, z], [x, y, -z]],
            nrm: vec![[0.0, 1.0, 0.0]; 4],
            uv: Vec::new(),
            idx: vec![0, 1, 2, 0, 2, 3],
            mat: Material::plastic([0.5; 3], 0.5),
            printed: false,
            of: None,
            wire: None,
            casts: true,
        }
    }

    #[test]
    fn print_stays_whole_on_a_board_that_reaches_behind_a_close_camera() {
        let meshes = [flat(165.0, 55.0, 0.0), flat(100.0, 0.6, 0.02)];
        let cam = Camera::new(
            v3(-16.0, 28.0, 24.0),
            v3(0.0, 0.0, 0.0),
            v3(0.0, 1.0, 0.0),
            Proj::Persp {
                fov_y: 0.4,
                aspect: 4.0 / 3.0,
                near: 0.2,
                far: 4000.0,
            },
        );
        let (w, h) = (640, 480);
        let line = covered(&meshes[1], &cam, w, h);
        let seen = nearest(&meshes, &cam, w, h);
        let lost = line.iter().filter(|&&p| seen[p].1 != Some(1)).count();
        assert!(line.len() > 1000, "the line is in the picture");
        assert_eq!(lost, 0, "of {}", line.len());
    }
}
