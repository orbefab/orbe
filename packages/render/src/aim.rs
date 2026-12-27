//! One picture aimed at what a caller names, for a page a person builds from: each part and
//! wire in full, faded or left out, framed close from above or at an angle, on paper white,
//! with large labels that cover no other label and no other label's point.

use std::collections::BTreeMap;

use crate::draw::{self, Drawn};
use crate::math::{Box3, V3, hex_linear, v3};
use crate::raster::{self, Camera, Proj};
use crate::{Input, camera, model, png};

/// A label at a point of the world, in mm, +Y up.
#[derive(Clone)]
pub struct Tag {
    pub at: [f64; 3],
    pub text: String,
    /// The edge's colour, such as the wire's, as `#d12b2b`.
    pub edge: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Straight down.
    Above,
    /// Straight down on the scene turned over front to back, to see what is soldered below.
    Below,
    /// At an angle from the front left.
    Angle,
    /// At an angle from the far side.
    Behind,
}

impl Side {
    fn is_flat(self) -> bool {
        matches!(self, Side::Above | Side::Below)
    }
}

/// What one picture shows and how.
#[derive(Clone)]
pub struct Shot {
    /// How strong each top-level part draws, by name. 1 is full, less fades it, and a part that
    /// is absent is left out.
    pub parts: BTreeMap<String, f32>,
    /// The same for each wire, by its place in the session's wires.
    pub wires: BTreeMap<usize, f32>,
    pub tags: Vec<Tag>,
    /// The boards other parts plug into. Only they cast shadows, so their holes stay dark and
    /// no wire smears over them.
    pub boards: Vec<String>,
    /// What to frame, each box as its least and its greatest corner.
    pub frame: Vec<[[f64; 3]; 2]>,
    /// Named points along a board's columns and its rows, for a ruler on two edges of a picture
    /// from above.
    pub columns: Vec<(String, [f64; 3])>,
    pub rows: Vec<(String, [f64; 3])>,
    pub side: Side,
    pub width: usize,
    pub threads: usize,
}

pub struct Shown {
    pub png: Vec<u8>,
    pub width: usize,
    pub height: usize,
    /// The labels with no clear place, which are not drawn.
    pub no_room: Vec<String>,
    /// Each label drawn.
    pub placed: Vec<Placed>,
    /// Each full wire another thing in the picture lies over.
    pub hidden: Vec<Hidden>,
    /// Which columns' numbers and which rows' letters had room on the picture's edges.
    pub columns: Ruled,
    pub rows: Ruled,
}

/// Which names of a ruler had room.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ruled {
    Every,
    /// The number 1 and each fifth.
    Fifths,
    Nothing,
}

impl Ruled {
    fn shows(self, name: &str) -> bool {
        let fifth = |n: u32| n == 1 || n.is_multiple_of(5);
        match self {
            Ruled::Every => true,
            Ruled::Fifths => name.parse().is_ok_and(fifth),
            Ruled::Nothing => false,
        }
    }
}

/// Where a label is.
#[derive(Clone, Debug)]
pub struct Placed {
    pub text: String,
    /// The point it names, in pixels.
    pub at: [i64; 2],
    world: [f64; 3],
    wire: bool,
    /// Whether something stands before that point in a picture at an angle.
    pub behind: bool,
    /// Its left, top, right and bottom, in pixels.
    pub tag: [i64; 4],
}

/// A wire that something hides.
#[derive(Clone, Debug, PartialEq)]
pub struct Hidden {
    /// Its place in the session's wires.
    pub wire: usize,
    pub by: Over,
    /// The share of it that thing covers, 0 to 1.
    pub share: f64,
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Over {
    Wire(usize),
    Part(String),
}

/// How much nearer the camera than a label's point a thing may be, in mm, and not hide it. A leg's
/// own metal is.
const CLEAR: f64 = 3.0;

/// The least share of a wire something must cover to be told of.
const HIDDEN: f64 = 0.25;

/// A scene ready to aim pictures at.
pub struct Scene {
    drawn: Drawn,
}

impl Scene {
    pub fn new(input: &Input) -> Scene {
        let models: BTreeMap<String, Result<model::Model, String>> = (input.models.iter())
            .map(|(url, bytes)| (url.clone(), model::read(bytes)))
            .collect();
        Scene {
            drawn: draw::draw(input.scene, input.frame, &models),
        }
    }

    /// Each top-level part's box, by name, as its least and its greatest corner.
    pub fn boxes(&self) -> BTreeMap<String, [[f64; 3]; 2]> {
        (self.drawn.tops().into_iter())
            .filter(|(_, b)| !b.is_empty())
            .map(|(name, b)| {
                let corner = |p: V3| [p.x, p.y, p.z];
                (bare(&name).to_string(), [corner(b.min), corner(b.max)])
            })
            .collect()
    }

    /// What did not draw as the scene says, one line each.
    pub fn notes(&self) -> &[String] {
        &self.drawn.errors
    }

    /// Draws `shot`. The scene draws once, since the picture takes its meshes.
    pub fn shoot(self, shot: &Shot) -> Shown {
        let mut drawn = self.drawn;
        let names = drawn.top_names.clone();
        keep(&mut drawn, shot, &names);
        let mut turned;
        let shot = if shot.side == Side::Below {
            let at = drawn.turn_over();
            let at = |p: &mut [f64; 3]| {
                let to = at(V3::from(*p));
                *p = [to.x, to.y, to.z];
            };
            turned = shot.clone();
            turned.frame.iter_mut().flatten().for_each(at);
            turned.tags.iter_mut().for_each(|tag| at(&mut tag.at));
            let ruler = turned.columns.iter_mut().chain(&mut turned.rows);
            ruler.for_each(|(_, p)| at(p));
            turned.rows.reverse();
            &turned
        } else {
            shot
        };
        let mut boxes: Vec<Box3> = (shot.frame.iter())
            .map(|[lo, hi]| {
                let mut b = Box3::EMPTY;
                b.add(V3::from(*lo));
                b.add(V3::from(*hi));
                b
            })
            .collect();
        if boxes.is_empty() {
            boxes = drawn.framed();
        }
        let width = shot.width;
        let ruled = shot.side.is_flat() && !shot.columns.is_empty() && !shot.rows.is_empty();
        let (cam, height) = match shot.side {
            Side::Above | Side::Below => above(&crate::math::union(&boxes), width, ruled),
            side => camera::at_an_angle(&boxes, &drawn.extent(), side == Side::Behind, width),
        };
        let settings = raster::Settings {
            width,
            height,
            ss: 2,
            threads: shot.threads.max(1),
            stage: Some(raster::Stage::Paper),
        };
        let mut ink = Ink {
            px: raster::render(&drawn, &cam, &settings),
            w: width as i64,
            h: height as i64,
        };
        let [mut columns, mut rows] = [Ruled::Every; 2];
        let mut area = [2, 2, width as i64 - 2, height as i64 - 2];
        if ruled {
            area = [RULER + 2, 2, width as i64 - 2, height as i64 - RULER - 2];
            [columns, rows] = ink.rulers(&cam, shot);
        }
        let (mut placed, no_room) = ink.tags(&cam, &shot.tags, area);
        let nearest = raster::nearest(&drawn.meshes, &cam, width, height);
        // Straight down, every hole lies under what sits in it, and its label still points at it.
        // A wire end's label points at the top of its housing, among its neighbours.
        if !shot.side.is_flat() {
            for tag in placed.iter_mut().filter(|tag| !tag.wire) {
                let [x, y] = tag.at;
                let (front, _) = nearest[y as usize * width + x as usize];
                let clear = V3::from(tag.world) + (cam.eye - V3::from(tag.world)).norm() * CLEAR;
                tag.behind = f64::from(front) < cam.depth(clear);
            }
        }
        Shown {
            png: png::encode(width, height, &ink.px),
            width,
            height,
            no_room,
            placed,
            columns,
            rows,
            hidden: hidden(&drawn, shot, &names, &cam, &nearest, (width, height)),
        }
    }
}

fn bare(name: &str) -> &str {
    name.trim_start_matches('@')
}

/// What a white wire draws as, in linear light.
const WHITE_WIRE: f32 = 0.6;

/// Drops the meshes `shot` leaves out and pales the ones it fades.
fn keep(drawn: &mut Drawn, shot: &Shot, names: &[String]) {
    let paper = hex_linear(raster::PAPER);
    drawn.meshes.retain_mut(|mesh| {
        let top = mesh.of.and_then(|of| of.top).map(|top| bare(&names[top]));
        let strength = match (top, mesh.wire) {
            (Some(top), _) => shot.parts.get(top),
            (None, Some(wire)) => shot.wires.get(&wire),
            // The soldering, which only a picture from below shows.
            (None, None) => (shot.side == Side::Below).then_some(&1.0),
        };
        let Some(&strength) = strength else {
            return false;
        };
        mesh.casts = top.is_some_and(|top| shot.boards.iter().any(|board| board == top));
        // A white wire on a white board shows no edge, so it draws a light grey.
        if mesh.wire.is_some() && mesh.mat.base.iter().all(|&c| c > 0.6) {
            mesh.mat.base = [WHITE_WIRE; 3];
        }
        if strength < 1.0 {
            for (base, paper) in mesh.mat.base.iter_mut().zip(paper) {
                *base = *base * strength + paper * (1.0 - strength);
            }
            mesh.mat.emissive = [0.0; 3];
            mesh.mat.metallic *= strength;
            mesh.mat.screen = None;
        }
        true
    });
}

/// The most a picture's height is of its width.
const TALL: f64 = 1.3;
/// Pixels a ruler takes along an edge.
const RULER: i64 = 26;

/// The camera straight over `all`, and the height of its picture.
fn above(all: &Box3, width: usize, ruled: bool) -> (Camera, usize) {
    // Left, right, top and bottom, in pixels.
    let edge = if ruled {
        [RULER as f64, 10.0, 10.0, RULER as f64]
    } else {
        [40.0; 4]
    };
    let across = (all.max.x - all.min.x).max(20.0);
    let deep = (all.max.z - all.min.z).max(12.0);
    let usable = width as f64 - edge[0] - edge[1];
    // At 16 pixels to the mm a hole is about 40 pixels from the next, close enough for any page.
    let zoom = (usable / across).min(width as f64 * TALL / deep).min(16.0);
    let height = libm::round(deep * zoom + edge[2] + edge[3]) as usize;
    let x = (all.min.x + all.max.x) / 2.0 + (edge[1] - edge[0]) / 2.0 / zoom;
    let z = (all.min.z + all.max.z) / 2.0 + (edge[3] - edge[2]) / 2.0 / zoom;
    let cam = Camera::new(
        v3(x, 400.0, z),
        v3(x, 0.0, z),
        v3(0.0, 0.0, -1.0),
        Proj::Ortho {
            half_w: width as f64 / 2.0 / zoom,
            half_h: height as f64 / 2.0 / zoom,
            near: 0.1,
            far: 2000.0,
        },
    );
    (cam, height)
}

/// Each full wire that another wire or a part lies over by at least [`HIDDEN`] of what the
/// camera would see of it alone.
fn hidden(
    drawn: &Drawn,
    shot: &Shot,
    names: &[String],
    cam: &Camera,
    nearest: &[(f32, Option<u32>)],
    (w, h): (usize, usize),
) -> Vec<Hidden> {
    let full = |wire: usize| shot.wires.get(&wire).is_some_and(|&k| k >= 1.0);
    let mut out = Vec::new();
    // A wire's first mesh is its tube, and its housings follow.
    let mut last = None;
    for mesh in &drawn.meshes {
        let Some(wire) = mesh.wire.filter(|&w| full(w) && last != Some(w)) else {
            continue;
        };
        last = Some(wire);
        let pixels = raster::covered(mesh, cam, w, h);
        let mut over: BTreeMap<Over, usize> = BTreeMap::new();
        for &pixel in &pixels {
            let Some(front) = nearest[pixel].1.map(|m| &drawn.meshes[m as usize]) else {
                continue;
            };
            let by = match (front.wire, front.of.and_then(|of| of.top)) {
                (Some(other), _) if other != wire => Over::Wire(other),
                (None, Some(top)) => Over::Part(bare(&names[top]).to_string()),
                _ => continue,
            };
            *over.entry(by).or_default() += 1;
        }
        out.extend((over.into_iter()).filter_map(|(by, many)| {
            let share = many as f64 / pixels.len() as f64;
            (share >= HIDDEN).then_some(Hidden { wire, by, share })
        }));
    }
    out
}

/// The glyphs of ASCII 32 to 126 at one size, baked by `font/bake.py`: their bytes, the cell's
/// width and height, and the step from one letter to the next.
type Font = (&'static [u8], i64, i64, i64);
const BIG: Font = (include_bytes!("../font/font22.bin"), 14, 28, 13);
const SMALL: Font = (include_bytes!("../font/font.bin"), 9, 17, 8);

const PAGE: [u8; 3] = [244, 244, 245];
const DARK: [u8; 3] = [17, 17, 17];

/// The letters the fonts have, with a dash for each one they lack.
fn letters(text: &str) -> Vec<u8> {
    (text.chars())
        .map(|c| match c {
            ' '..='~' => c as u8,
            _ => b'-',
        })
        .collect()
}

struct Ink {
    px: Vec<u8>,
    w: i64,
    h: i64,
}

/// A strip `width` pixels wide with each of `words` on it, one every `step` pixels, for the captions
/// below a picture. Three bytes a pixel, rows top to bottom.
pub fn captions(words: &[&str], step: usize, width: usize) -> Vec<u8> {
    let (w, h) = (width as i64, SMALL.2 + 4);
    let px = vec![0; width * h as usize * 4];
    let mut ink = Ink { px, w, h };
    ink.fill([0, 0, w, h], PAGE);
    for (k, word) in words.iter().enumerate() {
        ink.text((k * step) as i64 + 8, 2, word, SMALL);
    }
    let pixels = ink.px.as_chunks::<4>().0.iter();
    pixels.flat_map(|&[r, g, b, _]| [r, g, b]).collect()
}

type P = (i64, i64);

#[derive(Clone, Copy, PartialEq, Eq)]
struct Rect([i64; 4]);

impl Rect {
    fn meets(&self, other: &Rect, gap: i64) -> bool {
        let ([l, t, r, b], [ol, ot, or, ob]) = (self.0, other.0);
        l - gap < or && ol - gap < r && t - gap < ob && ot - gap < b
    }

    fn near(&self, (x, y): P, gap: i64) -> bool {
        let [l, t, r, b] = self.0;
        x > l - gap && x < r + gap && y > t - gap && y < b + gap
    }

    /// The point of its edge nearest `p`.
    fn edge(&self, p: P) -> P {
        let [l, t, r, b] = self.0;
        (p.0.clamp(l, r), p.1.clamp(t, b))
    }

    fn centre(&self) -> P {
        let [l, t, r, b] = self.0;
        ((l + r) / 2, (t + b) / 2)
    }
}

/// The square of how far `p` lies from the line from `a` to `b`.
fn off(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = ((b.0 - a.0) as f64, (b.1 - a.1) as f64);
    let (px, py) = ((p.0 - a.0) as f64, (p.1 - a.1) as f64);
    let long = dx * dx + dy * dy;
    let t = if long > 0.0 {
        ((px * dx + py * dy) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (x, y) = (px - t * dx, py - t * dy);
    x * x + y * y
}

fn crosses(a: P, b: P, c: P, d: P) -> bool {
    let side = |p: P, q: P, r: P| (q.0 - p.0) * (r.1 - p.1) - (q.1 - p.1) * (r.0 - p.0);
    side(a, b, c).signum() * side(a, b, d).signum() < 0
        && side(c, d, a).signum() * side(c, d, b).signum() < 0
}

/// The ways a label may lie from its point, the ones a reader follows best first.
const WAYS: [(f64, f64); 12] = [
    (0.0, -1.0),
    (0.0, 1.0),
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.5, -1.0),
    (-0.5, -1.0),
    (0.5, 1.0),
    (-0.5, 1.0),
    (1.0, -1.0),
    (-1.0, -1.0),
    (1.0, 1.0),
    (-1.0, 1.0),
];

/// How far a label may lie from its point, in steps.
const RINGS: usize = 26;

/// Where the label at `points[i]` goes: the place with the least cost that lies in `area` and
/// covers no other label and no other label's point. `None` when there is no such place.
fn best(
    i: usize,
    (w, h): (i64, i64),
    points: &[P],
    places: &[Option<Rect>],
    area: [i64; 4],
) -> Option<Rect> {
    let p = points[i];
    let others = || (0..points.len()).filter(move |&o| o != i);
    let mut best: Option<(f64, Rect)> = None;
    for ring in 0..RINGS {
        // Every place further out costs more than the best one here.
        let step = ring as f64 * 30.0;
        if best.is_some_and(|(least, _)| least <= step) {
            break;
        }
        for (k, (dx, dy)) in WAYS.iter().enumerate() {
            let far = 13.0 + ring as f64 * 14.0;
            let (hw, hh) = (w as f64 / 2.0, h as f64 / 2.0);
            let aside = |d: f64, half: f64| d * (far + if d.abs() == 1.0 { half } else { 0.0 });
            let x = libm::round(p.0 as f64 + aside(*dx, hw) - hw) as i64;
            let y = libm::round(p.1 as f64 + aside(*dy, hh) - hh) as i64;
            let r = Rect([x, y, x + w, y + h]);
            if x < area[0] || y < area[1] || x + w > area[2] || y + h > area[3] {
                continue;
            }
            // Two wires may end at one point, and a label beside it names both.
            if others().any(|o| points[o] != p && r.near(points[o], 8))
                || others().any(|o| places[o].is_some_and(|q| q.meets(&r, 3)))
            {
                continue;
            }
            let e = r.edge(p);
            let mut cost = step + k as f64;
            for o in others() {
                if points[o] != p && off(points[o], p, e) < 100.0 {
                    cost += 250.0;
                }
                if let Some(q) = places[o] {
                    if crosses(p, e, points[o], q.edge(points[o])) {
                        cost += 200.0;
                    }
                    if off(q.centre(), p, e) < 256.0 {
                        cost += 300.0;
                    }
                }
            }
            if best.is_none_or(|(least, _)| cost < least) {
                best = Some((cost, r));
            }
        }
    }
    best.map(|(_, r)| r)
}

/// A place for each label, worked over until none can do better.
fn arrange(sizes: &[(i64, i64)], points: &[P], area: [i64; 4]) -> Vec<Option<Rect>> {
    let mut places: Vec<Option<Rect>> = vec![None; points.len()];
    for _ in 0..6 {
        let mut moved = false;
        for i in 0..points.len() {
            let now = best(i, sizes[i], points, &places, area);
            moved |= now != places[i];
            places[i] = now;
        }
        if !moved {
            break;
        }
    }
    places
}

impl Ink {
    fn dot(&mut self, x: i64, y: i64, c: [u8; 3], a: f32) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let at = ((y * self.w + x) * 4) as usize;
        for (under, over) in self.px[at..at + 3].iter_mut().zip(c) {
            let mixed = f32::from(over) * a + f32::from(*under) * (1.0 - a);
            *under = libm::roundf(mixed).clamp(0.0, 255.0) as u8;
        }
        self.px[at + 3] = 255;
    }

    fn fill(&mut self, r: [i64; 4], c: [u8; 3]) {
        for y in r[1]..r[3] {
            for x in r[0]..r[2] {
                self.dot(x, y, c, 1.0);
            }
        }
    }

    fn disc(&mut self, at: P, radius: f64, c: [u8; 3]) {
        self.line(at, at, radius, c);
    }

    fn line(&mut self, a: P, b: P, half: f64, c: [u8; 3]) {
        let n = libm::ceil(half) as i64 + 1;
        for y in a.1.min(b.1) - n..=a.1.max(b.1) + n {
            for x in a.0.min(b.0) - n..=a.0.max(b.0) + n {
                let d = libm::sqrt(off((x, y), a, b));
                let cover = (half + 0.5 - d).clamp(0.0, 1.0);
                if cover > 0.0 {
                    self.dot(x, y, c, cover as f32);
                }
            }
        }
    }

    fn text(&mut self, x: i64, y: i64, text: &str, (glyphs, gw, gh, step): Font) {
        for (k, letter) in letters(text).into_iter().enumerate() {
            let first = (i64::from(letter - 32) * gw * gh) as usize;
            for (at, cover) in glyphs[first..][..(gw * gh) as usize].iter().enumerate() {
                if *cover > 0 {
                    let (gx, gy) = (at as i64 % gw, at as i64 / gw);
                    let left = x + k as i64 * step;
                    self.dot(left + gx, y + gy, DARK, f32::from(*cover) / 255.0);
                }
            }
        }
    }

    /// A board's column numbers and row letters along two edges, each in line with its holes,
    /// so a hole can be counted in a close crop. The columns run along the bottom, or down the
    /// left on a board a quarter turned. Gives which columns and which rows had room.
    fn rulers(&mut self, cam: &Camera, shot: &Shot) -> [Ruled; 2] {
        let (w, h) = (self.w, self.h);
        self.fill([0, 0, RULER, h], PAGE);
        self.fill([0, h - RULER, w, h], PAGE);
        let at = |list: &[(String, [f64; 3])]| -> Vec<(String, P)> {
            (list.iter())
                .filter_map(|(name, p)| {
                    let (x, y) = cam.project(V3::from(*p), w as usize, h as usize)?;
                    Some((name.clone(), (libm::round(x) as i64, libm::round(y) as i64)))
                })
                .collect()
        };
        let (columns, rows) = (at(&shot.columns), at(&shot.rows));
        let level = |list: &[(String, P)]| match (list.first(), list.last()) {
            (Some((_, a)), Some((_, b))) => (a.0 - b.0).abs() > (a.1 - b.1).abs(),
            _ => false,
        };
        let is_level = level(&columns);
        let (along, down) = if is_level {
            (columns, rows)
        } else {
            (rows, columns)
        };
        // Every name where each stays clear of the next, else each fifth number where those do.
        // `long` is what a name takes along its edge. The two halves of a cut rail share a place.
        let fit = |list: &[(String, P)], of: fn(P) -> i64, long: fn(&str) -> i64| {
            let clear = |ruled: &Ruled| {
                let shown: Vec<_> = list.iter().filter(|(name, _)| ruled.shows(name)).collect();
                (list.is_empty() || !shown.is_empty())
                    && shown.windows(2).all(|two| {
                        let apart = (of(two[1].1) - of(two[0].1)).abs();
                        apart == 0 || apart * 2 >= long(&two[0].0) + long(&two[1].0) + 8
                    })
            };
            let most = [Ruled::Every, Ruled::Fifths].into_iter().find(clear);
            most.unwrap_or(Ruled::Nothing)
        };
        let wide = |name: &str| letters(name).len() as i64 * SMALL.3;
        let along_fit = fit(&along, |p| p.0, wide);
        for (name, (x, _)) in &along {
            if *x > RULER + 6 && *x < w - 8 && along_fit.shows(name) {
                self.text(x - wide(name) / 2, h - 21, name, SMALL);
            }
        }
        let down_fit = fit(&down, |p| p.1, |_| 10);
        for (name, (_, y)) in &down {
            if *y > 6 && *y < h - RULER - 4 && down_fit.shows(name) {
                self.text(((RULER - wide(name)) / 2).max(1), y - 9, name, SMALL);
            }
        }
        if is_level {
            [along_fit, down_fit]
        } else {
            [down_fit, along_fit]
        }
    }

    /// Draws the labels: a line from each point to its label, a ring on the point, and the
    /// label over them. Gives where each one went, and the text of those with no place.
    fn tags(&mut self, cam: &Camera, tags: &[Tag], area: [i64; 4]) -> (Vec<Placed>, Vec<String>) {
        let point = |tag: &Tag| -> Option<P> {
            let (x, y) = cam.project(V3::from(tag.at), self.w as usize, self.h as usize)?;
            let (x, y) = (libm::round(x) as i64, libm::round(y) as i64);
            (x >= area[0] && y >= area[1] && x <= area[2] && y <= area[3]).then_some((x, y))
        };
        let mut no_room = Vec::new();
        let mut seen: Vec<(&Tag, P)> = Vec::new();
        for tag in tags {
            match point(tag) {
                Some(p) => seen.push((tag, p)),
                None => no_room.push(tag.text.clone()),
            }
        }
        let points: Vec<P> = seen.iter().map(|(_, p)| *p).collect();
        let sizes: Vec<(i64, i64)> = (seen.iter())
            .map(|(tag, _)| (letters(&tag.text).len() as i64 * BIG.3 + 14, BIG.2 + 4))
            .collect();
        let places = arrange(&sizes, &points, area);
        for (p, place) in points.iter().zip(&places) {
            if let Some(r) = place {
                let e = r.edge(*p);
                self.line(*p, e, 2.5, PAGE);
                self.line(*p, e, 1.0, DARK);
            }
        }
        for (p, place) in points.iter().zip(&places) {
            if place.is_some() {
                self.disc(*p, 6.0, DARK);
                self.disc(*p, 4.0, PAGE);
            }
        }
        let mut placed = Vec::new();
        for ((tag, p), place) in seen.iter().zip(&places) {
            let Some(Rect(r)) = *place else {
                no_room.push(tag.text.clone());
                continue;
            };
            placed.push(Placed {
                text: tag.text.clone(),
                at: [p.0, p.1],
                world: tag.at,
                wire: tag.edge.is_some(),
                behind: false,
                tag: r,
            });
            let edge = tag.edge.as_deref().map(edge_colour);
            let thick = if edge.is_some() { 4 } else { 2 };
            self.fill(r, edge.unwrap_or(DARK));
            let inside = [r[0] + thick, r[1] + thick, r[2] - thick, r[3] - thick];
            self.fill(inside, [255; 3]);
            self.text(r[0] + 7, r[1] + 2, &tag.text, BIG);
        }
        (placed, no_room)
    }
}

/// A wire's colour as a label's edge. A white one draws grey, since white on paper shows none.
fn edge_colour(hex: &str) -> [u8; 3] {
    let c = hex_linear(hex)
        .map(|v| libm::roundf(crate::math::linear_to_srgb(v.clamp(0.0, 1.0)) * 255.0) as u8);
    if c.iter().map(|&v| u32::from(v)).sum::<u32>() > 690 {
        [150, 152, 158]
    } else {
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::draw::{Material, Mesh};
    use crate::wire;

    #[test]
    fn no_label_covers_another_or_the_point_of_another() {
        // Twelve wire ends on one side of a chip, 40 pixels apart, and two on one point.
        let mut points: Vec<P> = (0..12).map(|k| (100 + k * 40, 200)).collect();
        points.push((100, 200));
        let sizes = vec![(66, 32); points.len()];
        let area = [2, 2, 718, 498];
        let places = arrange(&sizes, &points, area);
        for (i, a) in places.iter().enumerate() {
            let a = a.expect("a place for each label");
            for (o, b) in places.iter().enumerate().filter(|(o, _)| *o != i) {
                assert!(!a.meets(&b.unwrap(), 0), "{i} and {o}");
                assert!(
                    points[o] == points[i] || !a.near(points[o], 4),
                    "{i} and {o}"
                );
            }
        }
    }

    #[test]
    fn a_label_with_no_clear_place_has_none() {
        let points = vec![(30, 20); 6];
        let places = arrange(&[(56, 32); 6], &points, [0, 0, 60, 80]);
        assert!(places.iter().any(Option::is_none));
    }

    /// Two wires in line with each other, the second 5 mm over the first, and one apart.
    fn three_wires() -> Drawn {
        let line = |y: f64, z: f64| [v3(-20.0, y, z), v3(0.0, y, z), v3(20.0, y, z)];
        let tube = |points: [V3; 3], wire: usize| {
            let mut mesh = wire::tube(&points, Material::plastic([0.5; 3], 0.4));
            mesh.wire = Some(wire);
            mesh
        };
        Drawn {
            milky: Vec::new(),
            meshes: vec![
                tube(line(5.0, 0.0), 0),
                tube(line(10.0, 0.0), 1),
                tube(line(5.0, 20.0), 2),
            ],
            boxes: Vec::new(),
            wire_boxes: Vec::new(),
            parts: Vec::new(),
            top_names: Vec::new(),
            ends: Vec::new(),
            errors: Vec::new(),
        }
    }

    fn shot(wires: &[(usize, f32)]) -> Shot {
        Shot {
            parts: BTreeMap::new(),
            wires: wires.iter().copied().collect(),
            tags: Vec::new(),
            boards: Vec::new(),
            frame: vec![[[-22.0, 0.0, -10.0], [22.0, 12.0, 25.0]]],
            columns: Vec::new(),
            rows: Vec::new(),
            side: Side::Above,
            width: 300,
            threads: 1,
        }
    }

    #[test]
    fn a_wire_left_out_hides_nothing() {
        let scene = Scene {
            drawn: three_wires(),
        };
        let shown = scene.shoot(&shot(&[(0, 1.0), (2, 1.0)]));
        assert_eq!(shown.hidden, []);
        // 44 mm across at 220 usable pixels, and 35 mm deep.
        assert_eq!((shown.width, shown.height), (300, 255));
    }

    #[test]
    fn a_faded_mesh_pales_and_one_left_out_is_gone() {
        let mut drawn = three_wires();
        keep(&mut drawn, &shot(&[(0, 1.0), (1, 0.2)]), &[]);
        let base: Vec<f32> = drawn.meshes.iter().map(|m: &Mesh| m.mat.base[0]).collect();
        assert_eq!(base.len(), 2);
        assert_eq!(base[0], 0.5);
        assert!(base[1] > 0.7);
    }
}
