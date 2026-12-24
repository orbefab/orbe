//! Turns one solid or shell into triangles that share the points of its edges.

use std::collections::{BTreeMap, BTreeSet};

use crate::curve::{Curve, Tolerance, follow};
use crate::face::{FaceError, FaceMesh, LoopPoint, NO_EDGE, mesh};
use crate::geometry::{Geometry, span};
use crate::math::{Bounds, V3};
use crate::part21::{Id, Val};
use crate::surface::Surface;
use crate::{Error, Options};

/// How often edges get more points before crossing borders are joined where they cross.
const ROUNDS: u32 = 3;
/// Corners closer than this are one, in millimetres.
const SAME: f64 = 1e-5;
/// The most points one edge may have.
const MAX_EDGE: usize = 20_000;

/// The faces of one solid or shell, as records.
#[derive(Clone, Debug, Default)]
pub struct BodyRecords {
    /// Each face and whether its outward side is turned over.
    pub faces: Vec<(Id, bool)>,
    /// Where the faces of each further shell start. In a solid those are the hollows.
    pub hollows: Vec<usize>,
    /// Whether the faces close a volume, as the file tells it.
    pub solid: bool,
}

/// The triangles of one solid or shell.
#[derive(Clone, Debug, Default)]
pub struct BodyMesh {
    pub points: Vec<V3>,
    /// Each face's record and its triangles.
    pub faces: Vec<(Id, FaceMesh)>,
}

struct Edge {
    ends: [u32; 2],
    curve: Option<(Curve, f64, f64)>,
    /// How often each piece is halved, on top of what the curve needs.
    level: u32,
    points: Vec<u32>,
}

struct Face {
    record: Id,
    surface: Option<Surface>,
    reversed: bool,
    turned: bool,
    loops: Vec<Vec<Side>>,
    mesh: Option<FaceMesh>,
}

/// One part of a border: an edge with its way, or a single point.
#[derive(Clone, Copy)]
enum Side {
    Edge(Id, bool),
    Point(u32),
}

pub struct Builder<'a> {
    g: &'a Geometry<'a>,
    points: Vec<V3>,
    vertices: BTreeMap<Id, u32>,
    /// The corners by where they are, in steps of [`SAME`].
    corners: BTreeMap<[i64; 3], u32>,
    edges: BTreeMap<Id, Edge>,
    warnings: &'a mut Vec<String>,
}

fn arg(args: &[Val], i: usize) -> Val {
    args.get(i).copied().unwrap_or(Val::Null)
}

/// Meshes a body. `triangles` counts what the whole file has so far.
pub fn build(
    g: &Geometry<'_>,
    records: &BodyRecords,
    options: &Options,
    warnings: &mut Vec<String>,
    triangles: &mut usize,
) -> Result<BodyMesh, Error> {
    let mut b = Builder {
        g,
        points: Vec::new(),
        vertices: BTreeMap::new(),
        corners: BTreeMap::new(),
        edges: BTreeMap::new(),
        warnings,
    };
    let mut faces: Vec<Face> = records
        .faces
        .iter()
        .filter_map(|(id, turned)| b.face(*id, *turned))
        .collect();
    let mut bounds = Bounds::EMPTY;
    b.points.iter().for_each(|p| bounds.add(*p));
    let size = bounds.diagonal();
    let tol = Tolerance {
        // A shape kilometres wide is most likely a mistake, and must not take hours.
        chord: options
            .chord
            .unwrap_or_else(|| (size * 2e-4).clamp(0.005, 0.1))
            .max(size * 1e-5),
        angle: options.angle,
    };
    for e in b.edges.values_mut() {
        e.trace(&mut b.points, tol);
    }
    for round in 0..=ROUNDS {
        let mut crossing = BTreeSet::new();
        for f in &mut faces {
            if f.mesh.is_some() {
                continue;
            }
            let Some(surface) = &f.surface else {
                continue;
            };
            let loops: Vec<Vec<LoopPoint>> = f.loops.iter().map(|l| b.lay(l)).collect();
            match mesh(
                surface,
                &loops,
                f.reversed,
                &mut b.points,
                tol,
                round == ROUNDS,
            ) {
                Ok(mut m) => {
                    if f.turned {
                        m.turn_over();
                    }
                    *triangles += m.triangles.len();
                    if *triangles > options.max_triangles {
                        return Err(Error::TooBig(format!(
                            "the shape needs more than {} triangles",
                            options.max_triangles
                        )));
                    }
                    f.mesh = Some(m);
                }
                Err(FaceError::Crossing(edges)) => crossing.extend(edges),
                Err(FaceError::Shape(why)) => {
                    b.warnings.push(format!(
                        "face #{} is missing: {why}",
                        g.file.number(f.record)
                    ));
                    f.surface = None;
                }
            }
        }
        if crossing.is_empty() {
            break;
        }
        for id in &crossing {
            if let Some(e) = b.edges.get_mut(id) {
                e.level += 1;
                e.trace(&mut b.points, tol);
            }
        }
        // The faces next door must follow the edge's new points.
        for f in &mut faces {
            let touches = f.loops.iter().flatten().any(|s| match s {
                Side::Edge(id, _) => crossing.contains(id),
                Side::Point(_) => false,
            });
            if touches && let Some(m) = f.mesh.take() {
                *triangles -= m.triangles.len();
            }
        }
    }
    let mut out = BodyMesh {
        points: b.points,
        faces: faces
            .into_iter()
            .filter_map(|f| Some((f.record, f.mesh?)))
            .collect(),
    };
    if records.solid {
        out.face_out(records);
    }
    out.tidy();
    Ok(out)
}

impl Edge {
    /// Lays the edge's points along its curve.
    fn trace(&mut self, points: &mut Vec<V3>, tol: Tolerance) {
        self.points = vec![self.ends[0]];
        match &self.curve {
            Some((c, a, b)) => {
                let base = follow(&|t| c.eval(t), &c.breaks(*a, *b), tol, MAX_EDGE);
                let parts = if base.len() << self.level > MAX_EDGE {
                    1
                } else {
                    1 << self.level
                };
                for (i, w) in base.windows(2).enumerate() {
                    for k in 1..=parts {
                        if i + 2 == base.len() && k == parts {
                            break;
                        }
                        let t = w[0] + (w[1] - w[0]) * f64::from(k) / f64::from(parts);
                        self.points.push(points.len() as u32);
                        points.push(c.eval(t).0);
                    }
                }
                self.points.push(self.ends[1]);
            }
            None => {
                if self.ends[0] != self.ends[1] {
                    self.points.push(self.ends[1]);
                }
            }
        }
    }
}

impl Builder<'_> {
    fn arg_id(&self, id: Id, i: usize) -> Option<Id> {
        self.g.file.id(arg(self.g.file.args(id), i))
    }

    fn vertex(&mut self, id: Id) -> Option<u32> {
        if let Some(i) = self.vertices.get(&id) {
            return Some(*i);
        }
        let p = self.g.point(id)?;
        // Some files write one corner twice.
        let cell = p.array().map(|c| (c / SAME).round() as i64);
        let near = (0..27).find_map(|k| {
            let at = [k / 9, k / 3 % 3, k % 3];
            let key = [0, 1, 2].map(|a| cell[a].saturating_add(at[a] - 1));
            let i = *self.corners.get(&key)?;
            (self.points[i as usize].dist(p) < SAME).then_some(i)
        });
        let i = near.unwrap_or_else(|| {
            self.points.push(p);
            let i = self.points.len() as u32 - 1;
            self.corners.insert(cell, i);
            i
        });
        self.vertices.insert(id, i);
        Some(i)
    }

    /// Reads an edge once. Later uses find it by its record.
    fn edge(&mut self, id: Id) -> Option<()> {
        if self.edges.contains_key(&id) {
            return Some(());
        }
        let ends = [
            self.vertex(self.arg_id(id, 1)?)?,
            self.vertex(self.arg_id(id, 2)?)?,
        ];
        let number = self.g.file.number(id);
        let forward = self.g.file.flag(arg(self.g.file.args(id), 4));
        let curve = self.arg_id(id, 3).and_then(|c| self.g.curve(c));
        if curve.is_none() {
            self.warnings.push(format!(
                "edge #{number} is drawn straight: its curve does not read"
            ));
        }
        let [a, b] = ends.map(|e| self.points[e as usize]);
        let curve = curve.and_then(|c| {
            if ends[0] != ends[1] {
                if let Curve::Line { .. } = c {
                    // A line between its own two ends, wherever the file has put the curve.
                    return Some((Curve::Line { o: a, d: b - a }, 0.0, 1.0));
                }
                let (t, u) = span(&c, c.nearest(a), c.nearest(b), forward);
                return Some((c, t, u));
            }
            match c.period() {
                Some(_) => {
                    let t = c.nearest(a);
                    let (t, u) = span(&c, t, t, forward);
                    Some((c, t, u))
                }
                None => match &c {
                    Curve::Spline(_) | Curve::Polyline(_) => {
                        let (t, u) = c.domain()?;
                        Some(if forward { (c, t, u) } else { (c, u, t) })
                    }
                    _ => None,
                },
            }
        });
        self.edges.insert(
            id,
            Edge {
                ends,
                curve,
                level: 0,
                points: Vec::new(),
            },
        );
        Some(())
    }

    fn face(&mut self, record: Id, turned: bool) -> Option<Face> {
        let f = self.g.file;
        let number = f.number(record);
        let args = f.args(record).to_vec();
        let mut loops = Vec::new();
        for bound in f.ids_of(arg(&args, 1)) {
            let Some(l) = self.arg_id(bound, 1) else {
                continue;
            };
            let forward = f.flag(arg(f.args(bound), 2));
            let mut sides = Vec::new();
            match f.kind(l) {
                "EDGE_LOOP" => {
                    for o in f.ids_of(arg(f.args(l), 1)) {
                        let (Some(e), way) = (self.arg_id(o, 3), f.flag(arg(f.args(o), 4))) else {
                            continue;
                        };
                        if self.edge(e).is_some() {
                            sides.push(Side::Edge(e, way));
                        } else {
                            self.warnings.push(format!(
                                "face #{number} misses edge #{}: its ends do not read",
                                f.number(e)
                            ));
                        }
                    }
                    self.connect(&mut sides);
                }
                "POLY_LOOP" => {
                    for p in f.ids_of(arg(f.args(l), 1)) {
                        sides.extend(self.vertex(p).map(Side::Point));
                    }
                }
                _ => {}
            }
            if !forward {
                sides.reverse();
                for s in &mut sides {
                    if let Side::Edge(_, way) = s {
                        *way = !*way;
                    }
                }
            }
            if !sides.is_empty() {
                loops.push(sides);
            }
        }
        let read = self.arg_id(record, 2).and_then(|s| self.g.surface(s));
        let Some(read) = read else {
            self.warnings.push(format!(
                "face #{number} is missing: its surface does not read"
            ));
            return None;
        };
        let same = f.flag(arg(&args, 3));
        Some(Face {
            record,
            reversed: same == read.turned,
            surface: Some(read.surface),
            turned,
            loops,
            mesh: None,
        })
    }

    /// Turns edges whose way the file has wrong, when that makes the loop connect.
    fn connect(&self, sides: &mut [Side]) {
        let ends = |s: &Side| match s {
            Side::Edge(id, way) => {
                let [a, b] = self.edges[id].ends;
                if *way { [a, b] } else { [b, a] }
            }
            Side::Point(p) => [*p, *p],
        };
        let n = sides.len();
        let fits = |sides: &[Side]| {
            (0..n)
                .filter(|i| ends(&sides[*i])[1] == ends(&sides[(i + 1) % n])[0])
                .count()
        };
        let good = fits(sides);
        if n < 2 || good == n {
            return;
        }
        for start in [true, false] {
            let mut fixed = sides.to_vec();
            if let (false, Side::Edge(_, way)) = (start, &mut fixed[0]) {
                *way = !*way;
            }
            for i in 1..n {
                let at = ends(&fixed[i - 1])[1];
                let e = ends(&fixed[i]);
                if let Side::Edge(_, way) = &mut fixed[i]
                    && e[0] != at
                    && e[1] == at
                {
                    *way = !*way;
                }
            }
            if fits(&fixed) > good {
                sides.copy_from_slice(&fixed);
                return;
            }
        }
    }

    /// The points of a border loop.
    fn lay(&self, sides: &[Side]) -> Vec<LoopPoint> {
        let mut out: Vec<LoopPoint> = Vec::new();
        for s in sides {
            match s {
                Side::Point(p) => out.push(LoopPoint {
                    point: *p,
                    edge: NO_EDGE,
                }),
                Side::Edge(id, way) => {
                    let pts = &self.edges[id].points;
                    let mut add = |p: u32, edge: u32| {
                        // Where the last edge ended, this one goes on.
                        if let Some(l) = out.last_mut()
                            && l.point == p
                        {
                            l.edge = edge;
                        } else {
                            out.push(LoopPoint { point: p, edge });
                        }
                    };
                    let last = pts.len() - 1;
                    for i in 0..=last {
                        let p = pts[if *way { i } else { last - i }];
                        add(p, if i == last { NO_EDGE } else { *id });
                    }
                }
            }
        }
        // The end of the last edge is the start of the first.
        if out.len() > 1 && out[0].point == out[out.len() - 1].point {
            out.pop();
        }
        out
    }
}

impl FaceMesh {
    pub fn turn_over(&mut self) {
        for t in &mut self.triangles {
            t.swap(1, 2);
        }
        for n in &mut self.normals {
            *n = n.map(|c| -c);
        }
    }
}

impl BodyMesh {
    /// Six times the volume inside these faces, negative when they look inward.
    fn volume(&self, faces: std::ops::Range<usize>) -> f64 {
        let o = self.points.first().copied().unwrap_or_default();
        let mut sum = 0.0;
        for (_, m) in &self.faces[faces] {
            for t in &m.triangles {
                let [a, b, c] = t.map(|i| self.points[m.points[i as usize] as usize] - o);
                sum += a.dot(b.cross(c));
            }
        }
        sum
    }

    /// Turns a solid's outer shell outward and its hollows inward, whatever the file says.
    fn face_out(&mut self, records: &BodyRecords) {
        // A face may be missing, so count the ones that came before the hollow.
        let order: BTreeMap<Id, usize> = records
            .faces
            .iter()
            .enumerate()
            .map(|(i, f)| (f.0, i))
            .collect();
        let before = |i: usize| self.faces.partition_point(|f| order.get(&f.0) < Some(&i));
        let mut cuts = vec![0];
        cuts.extend(records.hollows.iter().map(|i| before(*i)));
        cuts.push(self.faces.len());
        for (i, w) in cuts.windows(2).enumerate() {
            let faces = w[0]..w[1].max(w[0]);
            if (self.volume(faces.clone()) < 0.0) == (i == 0) {
                for (_, m) in &mut self.faces[faces] {
                    m.turn_over();
                }
            }
        }
    }

    /// Drops points no triangle uses.
    fn tidy(&mut self) {
        let mut place = vec![u32::MAX; self.points.len()];
        let mut kept = Vec::new();
        for (_, m) in &mut self.faces {
            for p in &mut m.points {
                let at = &mut place[*p as usize];
                if *at == u32::MAX {
                    *at = kept.len() as u32;
                    kept.push(self.points[*p as usize]);
                }
                *p = *at;
            }
        }
        self.points = kept;
    }

    /// Border pieces that belong to one face only.
    pub fn open_edges(&self) -> usize {
        let mut sides: Vec<(u32, u32, i32)> = Vec::new();
        for (_, m) in &self.faces {
            for t in &m.triangles {
                let t = t.map(|i| m.points[i as usize]);
                for i in 0..3 {
                    let (a, b) = (t[i], t[(i + 1) % 3]);
                    sides.push((a.min(b), a.max(b), if a < b { 1 } else { -1 }));
                }
            }
        }
        sides.sort_unstable();
        sides
            .chunk_by(|x, y| (x.0, x.1) == (y.0, y.1))
            .filter(|c| c.iter().map(|s| s.2).sum::<i32>() != 0)
            .count()
    }
}

/// Reads a body the file already holds as triangles.
pub fn tessellated(g: &Geometry<'_>, faces: &[Id], solid: bool) -> BodyMesh {
    let f = g.file;
    let mut out = BodyMesh::default();
    // Faces write their own points, so equal ones are made one.
    let mut known: BTreeMap<[u64; 3], u32> = BTreeMap::new();
    for &face in faces {
        let args = f.args(face);
        let Some(list) = f.id(arg(args, 1)) else {
            continue;
        };
        let coords = f.list(arg(f.args(list), 2));
        let strips = f.kind(face).starts_with("COMPLEX_");
        // A face names the shape it stands for before its numbers, a surface set does not.
        let first = args.len().saturating_sub(if strips { 3 } else { 2 });
        let picks = f.nums(arg(args, first));
        let whole = |v: &f64| (*v >= 1.0).then_some(*v as usize - 1);
        let index = |n: &f64| -> Option<usize> {
            let i = whole(n)?;
            if picks.is_empty() {
                Some(i)
            } else {
                whole(picks.get(i)?)
            }
        };
        let mut tris: Vec<[usize; 3]> = Vec::new();
        let rows = |i: usize| f.list(arg(args, i)).iter().map(|r| f.nums(*r));
        if strips {
            for s in rows(first + 1) {
                for (i, w) in s.windows(3).enumerate() {
                    let ids = if i % 2 == 0 { [0, 1, 2] } else { [1, 0, 2] };
                    if let [Some(a), Some(b), Some(c)] = ids.map(|k| index(&w[k])) {
                        tris.push([a, b, c]);
                    }
                }
            }
            for s in rows(first + 2) {
                for i in 1..s.len().saturating_sub(1) {
                    if let [Some(a), Some(b), Some(c)] = [0, i, i + 1].map(|k| index(&s[k])) {
                        tris.push([a, b, c]);
                    }
                }
            }
        } else {
            for s in rows(first + 1) {
                if let [Some(a), Some(b), Some(c)] = [0, 1, 2].map(|k| index(s.get(k)?)) {
                    tris.push([a, b, c]);
                }
            }
        }
        let mut m = FaceMesh::default();
        for t in tris {
            let p = t.map(|i| {
                let c = f.nums(*coords.get(i)?);
                let p = crate::math::v3(*c.first()?, *c.get(1)?, *c.get(2)?) * g.units.length;
                p.is_finite().then_some(p)
            });
            let [Some(a), Some(b), Some(c)] = p else {
                continue;
            };
            let Some(n) = (b - a).cross(c - a).unit() else {
                continue;
            };
            let base = m.points.len() as u32;
            for p in [a, b, c] {
                let key = p.array().map(|v| (v + 0.0).to_bits());
                let id = *known.entry(key).or_insert_with(|| {
                    out.points.push(p);
                    out.points.len() as u32 - 1
                });
                m.points.push(id);
                m.normals.push([n.x as f32, n.y as f32, n.z as f32]);
            }
            m.triangles.push([base, base + 1, base + 2]);
        }
        out.faces.push((face, m));
    }
    if solid {
        out.face_out(&BodyRecords::default());
    }
    out.tidy();
    out
}
