//! Whether a printed part's mesh fits the parts around it.
//!
//! A keepout and a body are oriented boxes. A clash is as deep as the box's faces must pull in,
//! none of them further than that, before the box clears the case. Once two opposite faces pass
//! each other, the box is a sheet free to sit anywhere between them, in the box or past it. So a
//! wall 5 mm into a board's edge is 5 mm deep, not half the board's thickness, and a lid 0.1 mm
//! past a label's face is 0.1 mm deep however wide the lid is. A clash no deeper than
//! [`MARGIN_MM`] is a touch. A box the case's solid holds all of is inside it.
//!
//! The case is checked only when its triangles are a set of solids: closed shells, each face
//! turned outward from the solid, no shell crossing or touching itself or another, and a shell
//! inside another only as a hollow, or as a solid inside a hollow. Anything else is a [`Flaw`],
//! and its fit is not checked. On such a case each triangle has the solid on one side and air on
//! the other, so where its surface crosses a box, and whether a point is in it, say exactly where
//! the solid is. Whether triangles cross or touch, and which side of a triangle a point is on,
//! are signs found exactly, by Shewchuk's adaptive arithmetic, so no tolerance decides them.
//!
//! Whether a pulled-in box clears the case is exact. The case's triangles are clipped to it, and
//! where no surface crosses it, one point shows whether the solid fills it. A point is inside by
//! the winding number of one ray. The depth is halved down to [`DEPTH_TOLERANCE_MM`]. The tests
//! use add, subtract, multiply, divide, compare and `sqrt`, which IEEE 754 rounds the same on
//! every target.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::FRAC_1_SQRT_2;

use serde_json::Value;

use super::footprint::{Aabb, Mat4, NodeBox, four, three};
use super::frame::Frame;
use super::plug::turn;

/// A clash this deep or shallower, in mm, is a touch. A face that touches a box on the clock case
/// overshoots it by float noise under 1e-6 mm, and a 0.1 mm cut is still found.
const MARGIN_MM: f64 = 0.05;

/// How close a reported depth is to the true one, in mm.
const DEPTH_TOLERANCE_MM: f64 = 1e-6;

/// A gap this thin across a sheet, in mm, between two pieces of surface is float noise where two
/// faces meet, and closes. A float position in metres is good to about 1e-5 mm. A shell thinner
/// than this on average encloses no volume.
const SEAM_MM: f64 = 1e-4;

/// A body primitive thinner than this along an axis, in mm, is a bare face with no volume, such
/// as a legend printed flat on a board with no walls or underside.
const FLAT_MM: f64 = 1e-3;

/// Twice a triangle's area, in mm², under which a box's clip leaves it out, and a shell made
/// only of such triangles bounds nothing.
const NO_AREA: f64 = 1e-12;

/// How close two corners may be, as a share of the mesh's largest extent, and still be one
/// corner: 2^-22. A float in metres holds a corner to 2^-24 of its size, and an exporter that
/// writes each face on its own can round a corner they share a step or two apart on two faces,
/// or write 1e-16 mm on one where the other has 0. On a 200 mm case this is 5e-5 mm, a
/// thousandth of the finest printed layer.
const WELD: f64 = 1.0 / 4_194_304.0;

/// The most triangles a GLB may place, counted before they are made. A printed case
/// tessellated finely has a few hundred thousand, which take under a second to check, and a
/// million take under 2 s.
pub(super) const MOST_TRIANGLES: usize = 2_000_000;

/// The most triangles a leaf of a mesh's tree holds.
const LEAF: usize = 8;

/// How far from zero, as a share of the sum of its terms' sizes, the side of a shadow's edge its
/// middle is on must land to be trusted. Rounding moves it by under 1e-15 of that.
const SIGN_TOLERANCE: f64 = 1e-14;

/// glTF's -90 degree turn about X to +Y up, the one transform the root node may carry.
const TURN: [f64; 4] = [-FRAC_1_SQRT_2, 0.0, 0.0, FRAC_1_SQRT_2];
/// How far each of the root's numbers may sit from [`TURN`], as the viewer allows.
const TURN_TOLERANCE: f64 = 1e-6;

/// One triangle of a mesh, in mm.
#[derive(Clone, Copy)]
pub(super) struct Tri {
    p: [[f64; 3]; 3],
}

/// An oriented box: `axis` is three unit directions, `half` their extents from `centre`.
#[derive(Clone, Copy)]
pub(super) struct Obb {
    centre: [f64; 3],
    axis: [[f64; 3]; 3],
    half: [f64; 3],
}

/// Triangles with each triangle's bounds kept beside it and a tree of bounds over them.
pub(super) struct Mesh {
    tris: Vec<Tri>,
    all: Aabb,
    /// The root first.
    tree: Vec<Branch>,
    /// Triangle indices in the order the leaves hold them.
    order: Vec<usize>,
    /// Each triangle's bounds, in that order.
    bound: Vec<Aabb>,
}

/// A printed part's solids, placed.
pub(super) struct Case {
    mesh: Mesh,
}

#[derive(Clone, Copy)]
struct Branch {
    bound: Aabb,
    below: Below,
}

#[derive(Clone, Copy)]
enum Below {
    /// The two branches under this one.
    Split(usize, usize),
    /// A range of [`Mesh::order`].
    Leaf(usize, usize),
}

/// How far a case reaches into a box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Reach {
    /// How far, in mm, the box's faces must pull in, none further, before it clears the case.
    Depth(f64),
    /// The case's solid holds all of the box.
    Inside,
}

/// Why a printed part's GLB gives no mesh to check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Unread {
    /// The bytes are not a binary glTF this reader takes.
    NotGlb,
    /// The scene has this many root nodes, not one.
    Roots(usize),
    /// The root carries more than glTF's turn to +Y up.
    RootTurn,
    /// The root node holds a mesh itself.
    RootMesh,
    /// The nodes place more than [`MOST_TRIANGLES`] triangles, or have the reader read more than
    /// [`MOST_READ`] corners and indices to place them.
    TooMany,
}

/// Something in a GLB the reader leaves out of the mesh, so its fit is not all checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Left {
    /// A primitive drawn as something other than triangles, points or lines.
    Drawn,
    /// A node, mesh, accessor or index the reader cannot follow.
    Unreadable,
    /// A triangle with a corner that is not a finite number.
    NotFinite,
}

/// The triangles of a printed part's GLB, in the part frame, in mm, and what it left out.
pub(super) struct Shape {
    pub(super) tris: Vec<Tri>,
    /// Each kind of thing left out, once, in order.
    pub(super) left: Vec<Left>,
}

/// Why a printed part's triangles are not a set of solids, so its fit is not checked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Flaw {
    /// No triangle with area is left once the ones with a repeated corner are dropped.
    Empty,
    /// This many edges are run by one face alone, so the mesh is open there.
    Open(usize),
    /// This many edges are run by two faces the same way round, as where one face of a solid is
    /// turned over.
    Turned(usize),
    /// This many edges are run by more than two faces, as where two solids share an edge or a
    /// face, or a face is drawn twice.
    Shared(usize),
    /// A shell encloses no volume.
    Flat,
    /// Two shells meet: they touch, or cross.
    Meet,
    /// A shell's surface crosses or touches itself away from the edges and corners its faces
    /// share.
    Crosses,
    /// A shell faces inward and is no hollow in a solid.
    Inward,
    /// A solid lies in another solid's material.
    Within,
}

/// A printed part's triangles, in its own frame, checked to be a set of solids.
pub(super) struct Solids {
    mesh: Mesh,
}

impl Obb {
    /// This box, which is in some frame, placed by `frame`.
    pub(super) fn placed(&self, frame: &Frame) -> Obb {
        Obb {
            centre: frame.point(self.centre),
            axis: self.axis.map(|axis| turn(&frame.turn, axis)),
            half: self.half,
        }
    }

    /// `point` in this box's own frame.
    fn local(&self, point: [f64; 3]) -> [f64; 3] {
        let from = sub(point, self.centre);
        self.axis.map(|axis| dot(from, axis))
    }

    /// The point `local` in this box's own frame, back where it sits.
    fn world(&self, local: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|j| {
            self.centre[j]
                + self.axis[0][j] * local[0]
                + self.axis[1][j] * local[1]
                + self.axis[2][j] * local[2]
        })
    }
}

/// The oriented box of an axis-aligned box in `frame`.
pub(super) fn obb_of(min: [f64; 3], max: [f64; 3], frame: &Frame) -> Obb {
    let centre = [0, 1, 2].map(|k| (min[k] + max[k]) * 0.5);
    let half = [0, 1, 2].map(|k| (max[k] - min[k]) * 0.5);
    Obb {
        centre: frame.point(centre),
        axis: frame.axes(),
        half,
    }
}

/// A body primitive's box in its part's frame, in mm. `None` when its node flattens an axis, the
/// primitive is a bare face with no thickness, or a number is not finite.
pub(super) fn obb_of_node(node: &NodeBox) -> Option<Obb> {
    let mid = [0, 1, 2].map(|k| (node.min[k] + node.max[k]) * 0.5);
    let span = [0, 1, 2].map(|k| (node.max[k] - node.min[k]) * 0.5);
    let centre = node.node.apply(mid).map(|metres| metres * 1000.0);
    let mut axis = [[0.0; 3]; 3];
    let mut half = [0.0; 3];
    for k in 0..3 {
        let column = node.node.column(k);
        let len = dot(column, column).sqrt();
        if !len.is_finite() || len <= 1e-12 {
            return None;
        }
        axis[k] = column.map(|component| component / len);
        half[k] = span[k] * len * 1000.0;
    }
    let finite = centre.iter().chain(&half).all(|value| value.is_finite());
    let thick = half.iter().all(|extent| *extent * 2.0 >= FLAT_MM);
    (finite && thick).then_some(Obb { centre, axis, half })
}

/// `local` triangles, in a part's frame, as a set of solids, or why they are not one.
///
/// Corners within [`WELD`] of each other are first made one corner. A triangle with two corners
/// the same is then no face, and a shell whose every triangle has no area bounds nothing, so
/// both are dropped. Every edge left must be run by exactly two triangles, one each way round,
/// which cuts the triangles into closed shells. Each shell must enclose volume, and no two
/// triangles may share a point except where they share an edge or a corner of one shell. A
/// shell inside an odd number of others is a hollow and must face inward; any other must face
/// outward.
pub(super) fn solids(local: &[Tri]) -> Result<Solids, Flaw> {
    let (mut tris, mut vertex) = welded(local);
    // A triangle with two corners the same is no face.
    let keep: Vec<bool> = vertex
        .iter()
        .map(|&[a, b, c]| a != b && b != c && c != a)
        .collect();
    keep_only(&mut tris, &mut vertex, &keep);
    let mut found = shells(vertex);
    let bare = |shell: &Vec<usize>, tris: &[Tri]| shell.iter().all(|&at| no_area(&tris[at].p));
    if found.shells.iter().any(|shell| bare(shell, &tris)) {
        let mut keep = vec![true; tris.len()];
        for shell in found.shells.iter().filter(|shell| bare(shell, &tris)) {
            for &at in shell {
                keep[at] = false;
            }
        }
        let mut vertex = std::mem::take(&mut found.vertex);
        keep_only(&mut tris, &mut vertex, &keep);
        found = shells(vertex);
    }
    if tris.is_empty() {
        return Err(Flaw::Empty);
    }
    if found.open > 0 {
        return Err(Flaw::Open(found.open));
    }
    if found.turned > 0 {
        return Err(Flaw::Turned(found.turned));
    }
    if found.shared > 0 {
        return Err(Flaw::Shared(found.shared));
    }
    let mut outward = Vec::with_capacity(found.shells.len());
    for shell in &found.shells {
        let (volume, area) = volume_and_area(shell.iter().map(|&at| &tris[at]));
        if volume.abs().partial_cmp(&(area * SEAM_MM)) != Some(Ordering::Greater) {
            return Err(Flaw::Flat);
        }
        outward.push(volume > 0.0);
    }
    let mesh = mesh_of(tris);
    if let Some(flaw) = contact(&mesh, &found) {
        return Err(flaw);
    }
    // No shell shares a point with another, so a corner of one is inside or outside each other
    // shell, and one ray from it tells which.
    for (at, shell) in found.shells.iter().enumerate() {
        let corner = mesh.tris[shell[0]].p[0];
        let mut hits: Vec<(usize, i64)> = Vec::new();
        mesh.along_x(corner, |index, _| {
            let other = found.of[index];
            if other != at {
                let side = ray_side(corner, &mesh.tris[index].p);
                if side != 0 {
                    hits.push((other, side));
                }
            }
        });
        hits.sort_unstable();
        let around = hits
            .chunk_by(|a, b| a.0 == b.0)
            .filter(|crossings| crossings.iter().map(|hit| hit.1).sum::<i64>() != 0)
            .count();
        match (outward[at], around.is_multiple_of(2)) {
            (false, true) => return Err(Flaw::Inward),
            (true, false) => return Err(Flaw::Within),
            _ => {}
        }
    }
    Ok(Solids { mesh })
}

/// `solids` placed by `frame`. The placed triangles keep the tree's split, which only sets the
/// order they are visited in, and each bound is taken anew.
pub(super) fn placed_case(solids: &Solids, frame: &Frame) -> Case {
    let local = &solids.mesh;
    let tris: Vec<Tri> = local
        .tris
        .iter()
        .map(|tri| Tri {
            p: tri.p.map(|point| frame.point(point)),
        })
        .collect();
    let bound: Vec<Aabb> = local
        .order
        .iter()
        .map(|&index| tri_bounds(&tris[index]))
        .collect();
    let mut tree = local.tree.clone();
    // A branch comes before the branches under it.
    for at in (0..tree.len()).rev() {
        let below = match tree[at].below {
            Below::Leaf(from, to) => union_bounds(&bound[from..to]),
            Below::Split(low, high) => union_bounds(&[tree[low].bound, tree[high].bound]),
        };
        if let Some(below) = below {
            tree[at].bound = below;
        }
    }
    let all = tree.first().map_or(
        Aabb {
            min: [0.0; 3],
            max: [0.0; 3],
        },
        |root| root.bound,
    );
    Case {
        mesh: Mesh {
            tris,
            all,
            tree,
            order: local.order.clone(),
            bound,
        },
    }
}

fn mesh_of(tris: Vec<Tri>) -> Mesh {
    let bound: Vec<Aabb> = tris.iter().map(tri_bounds).collect();
    let all = union_bounds(&bound).unwrap_or(Aabb {
        min: [0.0; 3],
        max: [0.0; 3],
    });
    let (tree, order, bound) = grow(bound);
    Mesh {
        tris,
        all,
        tree,
        order,
        bound,
    }
}

/// `tris` and their corners' `vertex` numbers where `keep` holds.
fn keep_only(tris: &mut Vec<Tri>, vertex: &mut Vec<[usize; 3]>, keep: &[bool]) {
    let mut kept = keep.iter();
    tris.retain(|_| kept.next().copied().unwrap_or(false));
    let mut kept = keep.iter();
    vertex.retain(|_| kept.next().copied().unwrap_or(false));
}

/// `tris` with each set of corners joined by steps of at most [`WELD`] along every axis,
/// from one corner to another, moved onto the least of them. Where those steps chain on to
/// corners further apart than the weld, none of them moves, so no two corners a real feature
/// apart become one. The sets hang only on how far each corner is from each other one, so not
/// on the order of `tris`, nor on how the mesh faces. Each corner comes with a number for its
/// point, the same for corners that are then the same point.
fn welded(tris: &[Tri]) -> (Vec<Tri>, Vec<[usize; 3]>) {
    let mut out = tris.to_vec();
    let (points, mut vertex) = numbered(tris);
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for point in &points {
        for k in 0..3 {
            low[k] = low[k].min(point[k]);
            high[k] = high[k].max(point[k]);
        }
    }
    let weld = (0..3).fold(0.0_f64, |most, k| most.max(high[k] - low[k])) * WELD;
    if !(weld > 0.0 && weld.is_finite()) {
        return (out, vertex);
    }
    // Points in cubes of the grid `weld` wide, each cube's points together. The grid only
    // finds the points that may be near one another: each pair is then measured.
    let mut cells: Vec<([i64; 3], usize)> = points
        .iter()
        .enumerate()
        .map(|(at, point)| {
            // At most 2^22 cubes along any axis, so the cast is exact.
            (
                [0, 1, 2].map(|k| ((point[k] - low[k]) / weld).floor() as i64),
                at,
            )
        })
        .collect();
    cells.sort_unstable();
    let mut cubes: Vec<([i64; 3], usize, usize)> = Vec::new();
    let mut from = 0;
    for group in cells.chunk_by(|a, b| a.0 == b.0) {
        cubes.push((group[0].0, from, from + group.len()));
        from += group.len();
    }
    let mut parent: Vec<usize> = (0..points.len()).collect();
    let root = |parent: &mut Vec<usize>, mut at: usize| {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    };
    // Whether two points are a step of the weld apart. Turning the mesh over negates both
    // sides of each difference exactly, so it moves no answer.
    let near = |a: &[f64; 3], b: &[f64; 3]| (0..3).all(|k| (a[k] - b[k]).abs() <= weld);
    let join = |a: usize, b: usize, parent: &mut Vec<usize>| {
        if near(&points[a], &points[b]) {
            let (a, b) = (root(parent, a), root(parent, b));
            parent[a.max(b)] = a.min(b);
        }
    };
    // Each cube's points against one another, and against those of the cubes after it in
    // order that touch it: the next along Z, and three in each of the next four rows. Each
    // row's cursor only moves on.
    let rows: [[i64; 2]; 4] = [[0, 1], [1, -1], [1, 0], [1, 1]];
    let mut cursor = [0_usize; 4];
    for at in 0..cubes.len() {
        let ([x, y, z], start, end) = cubes[at];
        let mine = &cells[start..end];
        for (step, &(_, a)) in mine.iter().enumerate() {
            for &(_, b) in &mine[step + 1..] {
                join(a, b, &mut parent);
            }
        }
        let against = |other: usize, parent: &mut Vec<usize>| {
            let (_, start, end) = cubes[other];
            for &(_, a) in mine {
                for &(_, b) in &cells[start..end] {
                    join(a, b, parent);
                }
            }
        };
        if at + 1 < cubes.len() && cubes[at + 1].0 == [x, y, z + 1] {
            against(at + 1, &mut parent);
        }
        for (row, [dx, dy]) in rows.into_iter().enumerate() {
            let from = [x + dx, y + dy, z - 1];
            while cursor[row] < cubes.len() && cubes[cursor[row]].0 < from {
                cursor[row] += 1;
            }
            let mut other = cursor[row];
            while other < cubes.len() && cubes[other].0 <= [x + dx, y + dy, z + 1] {
                against(other, &mut parent);
                other += 1;
            }
        }
    }
    drop(cells);
    // Each set's bounds and least point.
    let mut sets: Vec<Option<(Aabb, usize, bool)>> = vec![None; points.len()];
    for (at, point) in points.iter().enumerate() {
        let top = root(&mut parent, at);
        sets[top] = Some(match sets[top] {
            None => (
                Aabb {
                    min: *point,
                    max: *point,
                },
                at,
                false,
            ),
            Some((bound, least, _)) => {
                let lower = point
                    .iter()
                    .zip(&points[least])
                    .map(|(a, b)| a.total_cmp(b))
                    .find(|order| order.is_ne());
                (
                    union_points([bound.min, bound.max, *point].into_iter()),
                    if lower == Some(Ordering::Less) {
                        at
                    } else {
                        least
                    },
                    true,
                )
            }
        });
    }
    let onto: Vec<usize> = (0..points.len())
        .map(|at| match sets[root(&mut parent, at)] {
            Some((bound, least, true)) if (0..3).all(|k| bound.max[k] - bound.min[k] <= weld) => {
                least
            }
            _ => at,
        })
        .collect();
    for (tri, numbers) in out.iter_mut().zip(&mut vertex) {
        for (corner, number) in tri.p.iter_mut().zip(numbers) {
            if onto[*number] != *number {
                *number = onto[*number];
                *corner = points[*number];
            }
        }
    }
    (out, vertex)
}

/// Each point among the corners of `tris` once, its bits the same for 0 and -0, and each
/// corner's number in that list.
fn numbered(tris: &[Tri]) -> (Vec<[f64; 3]>, Vec<[usize; 3]>) {
    // A table of point numbers keyed on the point's bits, never more than half full. Only
    // lookups touch it, so nothing hangs on where in it a point lands.
    let size = (tris.len() * 3).next_power_of_two() * 2;
    let mut slots = vec![u32::MAX; size];
    let mut points: Vec<[f64; 3]> = Vec::new();
    let mut vertex = vec![[0_usize; 3]; tris.len()];
    for (tri, numbers) in tris.iter().zip(&mut vertex) {
        for (point, number) in tri.p.iter().zip(numbers) {
            let bits = point.map(|component| (component + 0.0).to_bits());
            let mut at = bits.iter().fold(0, |hash, &part| mix(hash ^ part)) as usize & (size - 1);
            *number = loop {
                match slots[at] {
                    u32::MAX => {
                        slots[at] = points.len() as u32;
                        points.push(bits.map(f64::from_bits));
                        break points.len() - 1;
                    }
                    known if points[known as usize].map(f64::to_bits) == bits => {
                        break known as usize;
                    }
                    _ => at = (at + 1) & (size - 1),
                }
            };
        }
    }
    (points, vertex)
}

/// SplitMix64's finish, which spreads every bit of `value` over all of the result.
fn mix(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

fn union_points(points: impl Iterator<Item = [f64; 3]>) -> Aabb {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for point in points {
        for k in 0..3 {
            min[k] = min[k].min(point[k]);
            max[k] = max[k].max(point[k]);
        }
    }
    Aabb { min, max }
}

/// Triangles cut into shells across the edges two of them run one each way, and how many edges
/// are run otherwise.
struct Shells {
    /// Each shell's triangle indices.
    shells: Vec<Vec<usize>>,
    /// Each triangle's shell.
    of: Vec<usize>,
    /// Each triangle's corners, as one number for each point.
    vertex: Vec<[usize; 3]>,
    /// Edges run by one triangle.
    open: usize,
    /// Edges run by two triangles the same way.
    turned: usize,
    /// Edges run by more than two triangles.
    shared: usize,
}

/// The shells of the triangles whose corners are the points `vertex` numbers: two triangles are
/// in one shell when they share an edge that no other triangle runs along, one each way round.
fn shells(vertex: Vec<[usize; 3]>) -> Shells {
    // Each edge as its two vertices, lower first, then the triangle and whether it runs the
    // edge from the higher vertex. The reader's cap keeps every number within 32 bits.
    let mut edges: Vec<(u64, u32, bool)> = Vec::with_capacity(vertex.len() * 3);
    for (index, &[a, b, c]) in vertex.iter().enumerate() {
        for (from, to) in [(a, b), (b, c), (c, a)] {
            let edge = |low: usize, high: usize| ((low as u64) << 32) | high as u64;
            match from.cmp(&to) {
                Ordering::Less => edges.push((edge(from, to), index as u32, false)),
                Ordering::Greater => edges.push((edge(to, from), index as u32, true)),
                Ordering::Equal => {}
            }
        }
    }
    edges.sort_unstable();
    let count = vertex.len();
    let mut parent: Vec<usize> = (0..count).collect();
    let root = |parent: &mut Vec<usize>, mut at: usize| {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    };
    let mut out = Shells {
        shells: Vec::new(),
        of: vec![0; count],
        vertex,
        open: 0,
        turned: 0,
        shared: 0,
    };
    for group in edges.chunk_by(|a, b| a.0 == b.0) {
        match group {
            [_] => out.open += 1,
            [one, two] if one.2 == two.2 => out.turned += 1,
            [one, two] => {
                let (a, b) = (
                    root(&mut parent, one.1 as usize),
                    root(&mut parent, two.1 as usize),
                );
                parent[a.max(b)] = a.min(b);
            }
            _ => out.shared += 1,
        }
    }
    let mut slot = vec![usize::MAX; count];
    for index in 0..count {
        let top = root(&mut parent, index);
        if slot[top] == usize::MAX {
            slot[top] = out.shells.len();
            out.shells.push(Vec::new());
        }
        out.of[index] = slot[top];
        out.shells[slot[top]].push(index);
    }
    out
}

/// The volume `tris` enclose, in mm³, below zero for a shell turned inside out, and their area,
/// in mm². The volume is taken about a corner of the shell, so a shell far from the origin loses
/// no digits to it.
fn volume_and_area<'a>(mut tris: impl Iterator<Item = &'a Tri>) -> (f64, f64) {
    let Some(first) = tris.next() else {
        return (0.0, 0.0);
    };
    let from = first.p[0];
    let mut volume = 0.0;
    let mut area = 0.0;
    for tri in std::iter::once(first).chain(tris) {
        let [a, b, c] = tri.p.map(|point| sub(point, from));
        volume += dot(a, cross(b, c));
        let normal = cross(sub(b, a), sub(c, a));
        area += dot(normal, normal).sqrt();
    }
    (volume / 6.0, area / 2.0)
}

/// Why the shells `found` cuts `mesh` into are no set of solids, if two of its triangles share
/// a point they may not: one of two shells, or one away from the edge or corner they share in
/// one shell. Each test is exact, so triangles that only touch share a point.
fn contact(mesh: &Mesh, found: &Shells) -> Option<Flaw> {
    let planes: Vec<Plane> = mesh.tris.iter().map(|tri| Plane::of(&tri.p)).collect();
    let mut flaw = None;
    mesh.each_pair(|p, q| {
        // A triangle whose corners lie on one line is no surface. Its points lie on its
        // longest edge, which the triangle beside it runs too.
        if planes[p].normal == [0; 3] || planes[q].normal == [0; 3] {
            return false;
        }
        let s = Face {
            p: &mesh.tris[p].p,
            plane: planes[p],
        };
        let t = Face {
            p: &mesh.tris[q].p,
            plane: planes[q],
        };
        let (vs, vt) = (found.vertex[p], found.vertex[q]);
        let mut shared = [(0, 0); 3];
        let mut count = 0;
        for (i, mine) in vs.iter().enumerate() {
            if let Some(j) = vt.iter().position(|other| other == mine) {
                shared[count] = (i, j);
                count += 1;
            }
        }
        let one = found.of[p] == found.of[q];
        let meets = match shared[..count] {
            [] => touch(&s, &t),
            _ if !one => true,
            [(i, j)] => meets_past_corner(&s, i, &t, j),
            [(i0, j0), (i1, j1)] => folds(&s, i0, i1, t.p[3 - j0 - j1]),
            _ => true,
        };
        if meets {
            flaw = Some(if one { Flaw::Crosses } else { Flaw::Meet });
        }
        meets
    });
    flaw
}

/// What the contact test asks of a triangle's plane, worked out once.
#[derive(Clone, Copy)]
struct Plane {
    /// The sign of each part of the normal, exact.
    normal: [i8; 3],
    /// The axis [`flatten`] drops.
    drop: usize,
    /// An axis all three corners share their coordinate along, if any.
    level: Option<usize>,
}

impl Plane {
    fn of(tri: &[[f64; 3]; 3]) -> Plane {
        let normal = normal_signs(tri);
        let [a, b, c] = *tri;
        Plane {
            normal: normal.map(sign),
            drop: largest(normal),
            level: (0..3).find(|&k| a[k] == b[k] && b[k] == c[k]),
        }
    }
}

/// A triangle of the mesh with its [`Plane`].
struct Face<'a> {
    p: &'a [[f64; 3]; 3],
    plane: Plane,
}

impl Face<'_> {
    /// [`orient`] of `point` against this triangle.
    fn side(&self, point: [f64; 3]) -> i8 {
        let [a, b, c] = *self.p;
        match self.plane.level {
            Some(k) => self.plane.normal[k] * ((point[k] < a[k]) as i8 - (point[k] > a[k]) as i8),
            None => orient(a, b, c, point),
        }
    }

    /// `point`, in this triangle's plane, as [`flatten`] sees it.
    fn flat(&self, point: [f64; 3]) -> [f64; 2] {
        let drop = self.plane.drop;
        [point[(drop + 1) % 3], point[(drop + 2) % 3]]
    }

    /// [`orient_flat`] of the corners of a triangle in this plane whose normal has the signs
    /// `normal`, as this triangle's [`Face::flat`] sees them.
    fn turn(&self, normal: [i8; 3]) -> i8 {
        normal[self.plane.drop]
    }
}

/// Whether the triangles `s` and `t`, each with its edges and inside, share a point.
fn touch(s: &Face, t: &Face) -> bool {
    let of_t = s.p.map(|point| t.side(point));
    let apart = |side: [i8; 3]| side[0] != 0 && side[0] == side[1] && side[1] == side[2];
    if apart(of_t) {
        return false;
    }
    let of_s = t.p.map(|point| s.side(point));
    if apart(of_s) {
        return false;
    }
    if of_s == [0; 3] {
        let (one, other) = (s.p.map(|p| s.flat(p)), t.p.map(|p| s.flat(p)));
        return overlap_flat(one, s.turn(s.plane.normal), other, s.turn(t.plane.normal));
    }
    // Two triangles that share a point share one on an edge of one of them.
    (0..3).any(|k| {
        let next = (k + 1) % 3;
        crosses(s.p[k], s.p[next], [of_t[k], of_t[next]], t)
            || crosses(t.p[k], t.p[next], [of_s[k], of_s[next]], s)
    })
}

/// Whether the triangles `s` and `t`, which share the corner `s.p[i]`, also `t.p[j]`, and no
/// other, share any other point.
fn meets_past_corner(s: &Face, i: usize, t: &Face, j: usize) -> bool {
    let v = s.p[i];
    let [a, b] = [s.p[(i + 1) % 3], s.p[(i + 2) % 3]];
    let [c, d] = [t.p[(j + 1) % 3], t.p[(j + 2) % 3]];
    // A triangle whose other corners lie on one side of the other's plane meets that plane
    // only in the shared corner.
    let [sa, sb] = [t.side(a), t.side(b)];
    if sa * sb > 0 {
        return false;
    }
    let [sc, sd] = [s.side(c), s.side(d)];
    if sc * sd > 0 {
        return false;
    }
    if sc == 0 && sd == 0 {
        // In one plane they share more than the corner just when an edge from it runs into
        // the other.
        let f = |point: [f64; 3]| s.flat(point);
        let (turn_s, turn_t) = (s.turn(s.plane.normal), s.turn(t.plane.normal));
        let (v, a, b, c, d) = (f(v), f(a), f(b), f(c), f(d));
        // Each test of an edge against the other's two edges from the corner, by four turns.
        let [ac, ad, bc, bd] = [(a, c), (a, d), (b, c), (b, d)].map(|(p, q)| orient_flat(v, p, q));
        let within = |first: i8, second: i8, turn: i8| first * turn >= 0 && second * turn >= 0;
        return within(-ac, ad, turn_t)
            || within(-bc, bd, turn_t)
            || within(ac, -bc, turn_s)
            || within(ad, -bd, turn_s);
    }
    // Such a point on an edge of one of them is on the edge across from the corner, or on an
    // edge from it that lies in the other's plane and runs into it.
    let into = |to: [f64; 3], side: i8, face: &Face, from: [f64; 3], ends: [[f64; 3]; 2]| {
        let f = |point: [f64; 3]| face.flat(point);
        side == 0
            && in_wedge(
                f(to),
                [f(from), f(ends[0]), f(ends[1])],
                face.turn(face.plane.normal),
            )
    };
    crosses(a, b, [sa, sb], t)
        || crosses(c, d, [sc, sd], s)
        || into(a, sa, t, v, [c, d])
        || into(b, sb, t, v, [c, d])
        || into(c, sc, s, v, [a, b])
        || into(d, sd, s, v, [a, b])
}

/// Whether `to` lies between the two edges of `tri` from its first corner, on them included,
/// where `turn` is [`orient_flat`] of `tri`'s corners.
fn in_wedge(to: [f64; 2], tri: [[f64; 2]; 3], turn: i8) -> bool {
    let [v, c, d] = tri;
    orient_flat(v, c, to) * turn >= 0 && orient_flat(v, to, d) * turn >= 0
}

/// Whether `s`, which shares its edge from `s.p[i0]` to `s.p[i1]` with a triangle whose third
/// corner is `b`, lies in one plane with it on one side of that edge, so one folds onto the
/// other.
fn folds(s: &Face, i0: usize, i1: usize, b: [f64; 3]) -> bool {
    if s.side(b) != 0 {
        return false;
    }
    let f = |point: [f64; 3]| s.flat(point);
    let (u, w, a) = (f(s.p[i0]), f(s.p[i1]), f(s.p[3 - i0 - i1]));
    orient_flat(u, w, a) == orient_flat(u, w, f(b))
}

/// Whether the segment from `p` to `q` shares a point with the triangle `tri`, given which
/// side of `tri`'s plane each end is on.
fn crosses(p: [f64; 3], q: [f64; 3], side: [i8; 2], tri: &Face) -> bool {
    let [a, b, c] = *tri.p;
    if side[0] * side[1] > 0 {
        return false;
    }
    if side == [0, 0] {
        let f = |point: [f64; 3]| tri.flat(point);
        return crosses_flat(f(p), f(q), [f(a), f(b), f(c)]);
    }
    let sides = [orient(p, q, a, b), orient(p, q, b, c), orient(p, q, c, a)];
    sides.iter().all(|side| *side >= 0) || sides.iter().all(|side| *side <= 0)
}

/// Whether two triangles in a plane share a point, given [`orient_flat`] of each one's
/// corners: unless the line along some edge of one has the whole other on its far side, they
/// do.
fn overlap_flat(s: [[f64; 2]; 3], turn_s: i8, t: [[f64; 2]; 3], turn_t: i8) -> bool {
    let parts = |one: [[f64; 2]; 3], turn: i8, other: [[f64; 2]; 3]| {
        (0..3).any(|k| {
            let (from, to) = (one[k], one[(k + 1) % 3]);
            other
                .iter()
                .all(|&point| orient_flat(from, to, point) == -turn)
        })
    };
    !parts(s, turn_s, t) && !parts(t, turn_t, s)
}

/// The axis along which `normal` is largest, the first of any tie.
fn largest(normal: [f64; 3]) -> usize {
    (1..3).fold(0, |best, k| {
        if normal[k].abs() > normal[best].abs() {
            k
        } else {
            best
        }
    })
}

/// A point in `tri`'s plane, seen along the axis `tri`'s shadow is largest across, which keeps
/// every sign of [`orient_flat`] in that plane, or turns every one over.
fn flatten(tri: [[f64; 3]; 3]) -> impl Fn([f64; 3]) -> [f64; 2] {
    let drop = largest(normal_signs(&tri));
    let [u, v] = [(drop + 1) % 3, (drop + 2) % 3];
    move |point: [f64; 3]| [point[u], point[v]]
}

/// [`crosses`] in a plane.
fn crosses_flat(p: [f64; 2], q: [f64; 2], tri: [[f64; 2]; 3]) -> bool {
    let within = |point: [f64; 2]| {
        let sides = [0, 1, 2].map(|k| orient_flat(tri[k], tri[(k + 1) % 3], point));
        sides.iter().all(|side| *side >= 0) || sides.iter().all(|side| *side <= 0)
    };
    if within(p) || within(q) {
        return true;
    }
    (0..3).any(|k| segments_meet(p, q, tri[k], tri[(k + 1) % 3]))
}

/// Whether two segments in a plane share a point.
fn segments_meet(p: [f64; 2], q: [f64; 2], a: [f64; 2], b: [f64; 2]) -> bool {
    let on = |from: [f64; 2], to: [f64; 2], point: [f64; 2]| {
        (0..2).all(|k| point[k] >= from[k].min(to[k]) && point[k] <= from[k].max(to[k]))
    };
    let [d1, d2] = [orient_flat(a, b, p), orient_flat(a, b, q)];
    let [d3, d4] = [orient_flat(p, q, a), orient_flat(p, q, b)];
    (d1 * d2 < 0 && d3 * d4 < 0)
        || (d1 == 0 && on(a, b, p))
        || (d2 == 0 && on(a, b, q))
        || (d3 == 0 && on(p, q, a))
        || (d4 == 0 && on(p, q, b))
}

/// Which side of the plane through `a`, `b` and `c` the point `d` is on, exactly, or 0 when it
/// is on it: 1 on the side `a`, `b` and `c` turn clockwise seen from.
fn orient(a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]) -> i8 {
    // Most faces of a case lie square across an axis, and there the side is a comparison. The
    // adaptive sum is slowest when the answer is 0, as it is for every point of such a face.
    for k in 0..3 {
        if a[k] == b[k] && b[k] == c[k] {
            let [u, v] = [(k + 1) % 3, (k + 2) % 3];
            let facing = orient_flat([a[u], a[v]], [b[u], b[v]], [c[u], c[v]]);
            return facing * ((d[k] < a[k]) as i8 - (d[k] > a[k]) as i8);
        }
    }
    let at = |p: [f64; 3]| robust::Coord3D {
        x: p[0],
        y: p[1],
        z: p[2],
    };
    sign(robust::orient3d(at(a), at(b), at(c), at(d)))
}

/// [`orient`] in a plane: which side of the line from `a` to `b` the point `c` is on, 1 on its
/// left.
fn orient_flat(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> i8 {
    sign(flat_turn(a, b, c))
}

/// Twice the area of the triangle `a`, `b`, `c` in a plane, below zero when they turn clockwise,
/// with its sign exact.
fn flat_turn(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    if (a[0] == b[0] && b[0] == c[0]) || (a[1] == b[1] && b[1] == c[1]) {
        return 0.0;
    }
    let at = |p: [f64; 2]| robust::Coord { x: p[0], y: p[1] };
    robust::orient2d(at(a), at(b), at(c))
}

/// The normal of `tri`, each part with its sign exact: twice the area of its shadow across X,
/// Y and Z.
fn normal_signs(tri: &[[f64; 3]; 3]) -> [f64; 3] {
    let [a, b, c] = *tri;
    [0, 1, 2].map(|k| {
        let [u, v] = [(k + 1) % 3, (k + 2) % 3];
        flat_turn([a[u], a[v]], [b[u], b[v]], [c[u], c[v]])
    })
}

/// Whether the corners of `tri` lie on one line, exactly.
fn collinear(tri: &[[f64; 3]; 3]) -> bool {
    normal_signs(tri).iter().all(|part| *part == 0.0)
}

fn sign(value: f64) -> i8 {
    if value > 0.0 {
        1
    } else if value < 0.0 {
        -1
    } else {
        0
    }
}

/// The sign of the sum of `terms`, or 0 when it is within [`SIGN_TOLERANCE`] of their sizes.
fn sign_of(terms: &[f64]) -> i8 {
    let sum: f64 = terms.iter().sum();
    let size: f64 = terms.iter().map(|term| term.abs()).sum();
    let bound = size * SIGN_TOLERANCE;
    if sum > bound {
        1
    } else if sum < -bound {
        -1
    } else {
        0
    }
}

/// A tree of bounds over `bound`: each branch splits its triangles in half along the longest
/// spread of their middles. With it, the triangle indices in the order its leaves hold them,
/// and their bounds in that order.
fn grow(bound: Vec<Aabb>) -> (Vec<Branch>, Vec<usize>, Vec<Aabb>) {
    let mut items: Vec<(Aabb, usize)> = bound.into_iter().zip(0..).collect();
    let mut tree = Vec::new();
    if let Some(&(first, _)) = items.first() {
        let blank = Branch {
            bound: first,
            below: Below::Leaf(0, 0),
        };
        tree.push(blank);
        let mut stack = vec![(0, 0, items.len())];
        while let Some((at, from, to)) = stack.pop() {
            let mut all = items[from].0;
            let mut low = [f64::INFINITY; 3];
            let mut high = [f64::NEG_INFINITY; 3];
            for (one, _) in &items[from..to] {
                for k in 0..3 {
                    all.min[k] = all.min[k].min(one.min[k]);
                    all.max[k] = all.max[k].max(one.max[k]);
                    let mid = one.min[k] + one.max[k];
                    low[k] = low[k].min(mid);
                    high[k] = high[k].max(mid);
                }
            }
            let axis = (1..3).fold(0, |best, k| {
                if high[k] - low[k] > high[best] - low[best] {
                    k
                } else {
                    best
                }
            });
            if to - from <= LEAF || high[axis] - low[axis] <= 0.0 {
                tree[at] = Branch {
                    bound: all,
                    below: Below::Leaf(from, to),
                };
                continue;
            }
            let mid = (from + to) / 2;
            let key = |item: &(Aabb, usize)| item.0.min[axis] + item.0.max[axis];
            items[from..to].select_nth_unstable_by(mid - from, |a, b| {
                key(a).total_cmp(&key(b)).then(a.1.cmp(&b.1))
            });
            let split = tree.len();
            tree.push(blank);
            tree.push(blank);
            tree[at] = Branch {
                bound: all,
                below: Below::Split(split, split + 1),
            };
            stack.push((split, from, mid));
            stack.push((split + 1, mid, to));
        }
    }
    let (bound, order) = items.into_iter().unzip();
    (tree, order, bound)
}

/// Calls `visit` with each index whose bounds `hits` takes, and those bounds, in a tree
/// [`grow`] gave, until it says to stop. Whether it did.
fn each_in(
    tree: &[Branch],
    order: &[usize],
    bound: &[Aabb],
    hits: impl Fn(&Aabb) -> bool,
    mut visit: impl FnMut(usize, &Aabb) -> bool,
) -> bool {
    if tree.is_empty() {
        return false;
    }
    let mut stack = vec![0];
    while let Some(at) = stack.pop() {
        let branch = &tree[at];
        if !hits(&branch.bound) {
            continue;
        }
        match branch.below {
            Below::Split(low, high) => {
                stack.push(high);
                stack.push(low);
            }
            Below::Leaf(from, to) => {
                for (&index, one) in order[from..to].iter().zip(&bound[from..to]) {
                    if hits(one) && visit(index, one) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

impl Mesh {
    /// Calls `visit` with each triangle whose bounds `hits` takes.
    fn each(&self, hits: impl Fn(&Aabb) -> bool, mut visit: impl FnMut(&Tri)) {
        each_in(&self.tree, &self.order, &self.bound, hits, |index, _| {
            visit(&self.tris[index]);
            false
        });
    }

    /// Calls `visit` with the index of each triangle a ray along +X from `point` may cross, and
    /// its bounds.
    fn along_x(&self, point: [f64; 3], mut visit: impl FnMut(usize, &Aabb)) {
        let hits = |bound: &Aabb| {
            point[0] <= bound.max[0]
                && (1..3).all(|k| bound.min[k] <= point[k] && point[k] <= bound.max[k])
        };
        each_in(
            &self.tree,
            &self.order,
            &self.bound,
            hits,
            |index, bound| {
                visit(index, bound);
                false
            },
        );
    }

    /// Calls `visit` with each two triangles whose bounds meet, until it says to stop. Whether
    /// it did.
    fn each_pair(&self, mut visit: impl FnMut(usize, usize) -> bool) -> bool {
        if self.tree.is_empty() {
            return false;
        }
        let mut stack = vec![(0, 0)];
        while let Some((i, j)) = stack.pop() {
            let (x, y) = (&self.tree[i], &self.tree[j]);
            if i == j {
                match x.below {
                    Below::Leaf(from, to) => {
                        for p in from..to {
                            for q in p + 1..to {
                                if !misses(&self.bound[p], &self.bound[q])
                                    && visit(self.order[p], self.order[q])
                                {
                                    return true;
                                }
                            }
                        }
                    }
                    Below::Split(low, high) => {
                        stack.extend([(low, low), (high, high), (low, high)])
                    }
                }
                continue;
            }
            if misses(&x.bound, &y.bound) {
                continue;
            }
            let size = |bound: &Aabb| (0..3).map(|k| bound.max[k] - bound.min[k]).sum::<f64>();
            match (x.below, y.below) {
                (Below::Leaf(from, to), Below::Leaf(on, end)) => {
                    for p in from..to {
                        for q in on..end {
                            if !misses(&self.bound[p], &self.bound[q])
                                && visit(self.order[p], self.order[q])
                            {
                                return true;
                            }
                        }
                    }
                }
                (Below::Split(low, high), Below::Leaf(..)) => {
                    stack.extend([(low, j), (high, j)]);
                }
                (Below::Split(low, high), Below::Split(..)) if size(&x.bound) >= size(&y.bound) => {
                    stack.extend([(low, j), (high, j)]);
                }
                (_, Below::Split(low, high)) => {
                    stack.extend([(i, low), (i, high)]);
                }
            }
        }
        false
    }
}

/// How far `case` reaches into `solid`. `None` when it stays out or only touches. A body `slides`:
/// once its faces pass each other it may sit past them, as a part moves out of the way. A
/// keepout does not, since its depth is how far the case reaches into the room it keeps.
pub(super) fn reach(solid: &Obb, case: &Case, slides: bool) -> Option<Reach> {
    if misses(&obb_bounds(solid), &case.mesh.all) {
        return None;
    }
    let clash = Clash::new(solid, &case.mesh, slides);
    if clash.clears(&clash.trial_by(MARGIN_MM)) {
        return None;
    }
    if clash.held() {
        return Some(Reach::Inside);
    }
    Some(Reach::Depth(clash.depth()))
}

/// How far `case` reaches into the body `solid`, which it reaches into, counting a body the
/// solid holds: the pull at which the body, its faces past each other, slides out of the case.
pub(super) fn depth(solid: &Obb, case: &Case) -> f64 {
    Clash::new(solid, &case.mesh, true).depth()
}

/// Which faces of the keepout `solid`, each axis's low then high, must pull in by `depth` for it
/// to clear `case` while the others stay where they are. `depth` is one [`reach`] gave. A face is kept
/// pulled only if letting it go back would leave a clash, so the faces named are enough and each
/// of them is needed.
pub(super) fn faces(solid: &Obb, case: &Case, depth: f64) -> [[bool; 2]; 3] {
    let clash = Clash::new(solid, &case.mesh, false);
    // A sheet's gap must be wider than a seam, and the depth can sit within one of a face.
    let by = depth + 2.0 * SEAM_MM;
    let mut pull = [[by; 2]; 3];
    for k in 0..3 {
        for side in 0..2 {
            pull[k][side] = 0.0;
            if !clash.clears(&clash.trial(pull)) {
                pull[k][side] = by;
            }
        }
    }
    pull.map(|ends| ends.map(|end| end > 0.0))
}

/// A box and the solid around it.
struct Clash<'a> {
    solid: &'a Obb,
    mesh: &'a Mesh,
    /// Whether a sheet may sit past the box's faces.
    slides: bool,
    /// The last point in the box's frame asked about, and whether it is in the solid.
    asked: Cell<Option<([f64; 3], bool)>>,
}

/// A box with its faces pulled in, in its own frame. Along each axis it spans `lo` to `hi`, or,
/// once its two faces have passed each other, it is a sheet free to sit anywhere from `lo` to
/// `hi`.
#[derive(Clone, Copy)]
struct Trial {
    lo: [f64; 3],
    hi: [f64; 3],
    sheet: [bool; 3],
}

impl Trial {
    fn mid(&self) -> [f64; 3] {
        [0, 1, 2].map(|k| (self.lo[k] + self.hi[k]) * 0.5)
    }

    fn within(&self, point: [f64; 3]) -> bool {
        (0..3).all(|k| point[k] > self.lo[k] && point[k] < self.hi[k])
    }
}

impl<'a> Clash<'a> {
    fn new(solid: &'a Obb, mesh: &'a Mesh, slides: bool) -> Self {
        Clash {
            solid,
            mesh,
            slides,
            asked: Cell::new(None),
        }
    }

    fn inside(&self, local: [f64; 3]) -> bool {
        inside(self.solid.world(local), self.mesh)
    }

    /// [`Clash::inside`], kept for the point most recently asked about, which the bisection asks
    /// about again and again.
    fn inside_kept(&self, local: [f64; 3]) -> bool {
        if let Some((point, known)) = self.asked.get()
            && point == local
        {
            return known;
        }
        let known = self.inside(local);
        self.asked.set(Some((local, known)));
        known
    }

    /// The box with each axis's low and high face pulled in by `pull`. Two faces that pass each
    /// other leave a sheet free to sit anywhere between them, or, unless it slides, anywhere
    /// between them in the box.
    fn trial(&self, pull: [[f64; 2]; 3]) -> Trial {
        let half = self.solid.half;
        let mut trial = Trial {
            lo: [0.0; 3],
            hi: [0.0; 3],
            sheet: [false; 3],
        };
        for k in 0..3 {
            let [low, high] = pull[k];
            let h = half[k];
            if low + high < 2.0 * h {
                trial.lo[k] = low - h;
                trial.hi[k] = h - high;
            } else {
                trial.sheet[k] = true;
                trial.lo[k] = h - high;
                trial.hi[k] = low - h;
                if !self.slides {
                    trial.lo[k] = trial.lo[k].max(-h);
                    trial.hi[k] = trial.hi[k].min(h);
                }
            }
        }
        trial
    }

    fn trial_by(&self, pull: f64) -> Trial {
        self.trial([[pull; 2]; 3])
    }

    /// The least pull that clears the solid.
    fn depth(&self) -> f64 {
        let half = self.solid.half;
        let widest = half.iter().fold(0.0_f64, |most, extent| most.max(*extent));
        let far = self.far();
        // Past twice the largest half size every axis is a sheet free across the box. A body the
        // solid holds slides out further.
        let mut short = MARGIN_MM;
        let mut clear = (2.0 * widest).max(2.0 * MARGIN_MM);
        while clear < far && !self.clears(&self.trial_by(clear)) {
            short = clear;
            clear = (2.0 * clear).min(far);
        }
        while clear - short > DEPTH_TOLERANCE_MM {
            let mid = short + (clear - short) * 0.5;
            if mid <= short || mid >= clear {
                break;
            }
            if self.clears(&self.trial_by(mid)) {
                clear = mid;
            } else {
                short = mid;
            }
        }
        clear
    }

    /// A pull past which some axis is a sheet free to sit beyond the solid.
    fn far(&self) -> f64 {
        let all = self.mesh.all;
        let mut far = f64::INFINITY;
        for (extent, axis) in self.solid.half.iter().zip(&self.solid.axis) {
            let mut out = 0.0_f64;
            for bits in 0..8 {
                let corner = [0, 1, 2].map(|j| {
                    if bits >> j & 1 == 0 {
                        all.min[j]
                    } else {
                        all.max[j]
                    }
                });
                out = out.max(dot(sub(corner, self.solid.centre), *axis).abs());
            }
            far = far.min((2.0 * extent).max(extent + out) + 1.0);
        }
        far
    }

    /// The world bounds of the box `trial` sweeps.
    fn region(&self, trial: &Trial) -> Aabb {
        obb_bounds(&Obb {
            centre: self.solid.world(trial.mid()),
            half: [0, 1, 2].map(|k| (trial.hi[k] - trial.lo[k]) * 0.5),
            ..*self.solid
        })
    }

    /// Calls `visit` with each triangle that meets the box `trial` sweeps, clipped to it, and
    /// the whole triangle, both in the box's frame, until `visit` says to stop. Whether it did.
    fn pieces(
        &self,
        trial: &Trial,
        mut visit: impl FnMut(&[[f64; 3]], &[[f64; 3]; 3]) -> bool,
    ) -> bool {
        let region = self.region(trial);
        let mut poly = Vec::with_capacity(9);
        let mut spare = Vec::with_capacity(9);
        let done = Cell::new(false);
        self.mesh.each(
            |bound| !done.get() && !misses(&region, bound),
            |tri| {
                if done.get() || no_area(&tri.p) {
                    return;
                }
                let local = tri.p.map(|point| self.solid.local(point));
                clip(local, &trial.lo, &trial.hi, &mut poly, &mut spare);
                if !poly.is_empty() && visit(&poly, &local) {
                    done.set(true);
                }
            },
        );
        done.get()
    }

    /// Whether the box clears the solid as `trial` pulls it in.
    fn clears(&self, trial: &Trial) -> bool {
        if misses(&self.region(trial), &self.mesh.all) {
            return true;
        }
        let free: Vec<usize> = (0..3).filter(|&k| trial.sheet[k]).collect();
        match free[..] {
            // The pulled-in box is solid when any surface meets it, else as its middle is.
            [] => !self.pieces(trial, |_, _| true) && !self.inside_kept(trial.mid()),
            [k] => self.clears_along(k, trial),
            [j, k] => self.clears_across([j, k], trial),
            _ => self.clears_anywhere(trial),
        }
    }

    /// Whether the solid holds all of the box: a point anywhere in it is in the solid.
    fn held(&self) -> bool {
        let half = self.solid.half;
        let whole = Trial {
            lo: half.map(|extent| -extent),
            hi: half,
            sheet: [true; 3],
        };
        !self.clears(&whole)
    }

    /// One axis `k` is a sheet. A sheet clears where no surface crosses it and the solid does
    /// not fill it.
    fn clears_along(&self, k: usize, trial: &Trial) -> bool {
        let mut spans: Vec<(f64, f64)> = Vec::new();
        self.pieces(trial, |poly, _| {
            spans.push(span_of(poly.iter().map(|point| point[k])));
            false
        });
        gaps(&mut spans, trial.lo[k], trial.hi[k])
            .into_iter()
            .any(|at| {
                let mut point = trial.mid();
                point[k] = at;
                !self.inside(point)
            })
    }

    /// Two axes are free, so the box is a line that may sit anywhere in a rectangle across them.
    /// The rectangle is cut into strips at every corner and crossing of the surface's shadows on
    /// it, so within a strip each gap between shadows runs from side to side, and one line down
    /// the middle of the strip meets every gap.
    fn clears_across(&self, axes: [usize; 2], trial: &Trial) -> bool {
        let [j, k] = axes;
        let mut shadows: Vec<Vec<[f64; 2]>> = Vec::new();
        self.pieces(trial, |poly, _| {
            shadows.push(poly.iter().map(|point| [point[j], point[k]]).collect());
            false
        });
        let mut cuts = vec![trial.lo[j], trial.hi[j]];
        let mut edges: Vec<(usize, [f64; 2], [f64; 2])> = Vec::new();
        for (index, shadow) in shadows.iter().enumerate() {
            for (at, &from) in shadow.iter().enumerate() {
                cuts.push(from[0]);
                edges.push((index, from, shadow[(at + 1) % shadow.len()]));
            }
        }
        inner_edges_out(&shadows, &mut edges);
        edges.sort_unstable_by(|a, b| a.1[0].min(a.2[0]).total_cmp(&b.1[0].min(b.2[0])));
        for (at, &(index, a0, a1)) in edges.iter().enumerate() {
            let right = a0[0].max(a1[0]);
            for &(other, b0, b1) in &edges[at + 1..] {
                if b0[0].min(b1[0]) > right {
                    break;
                }
                if other != index
                    && let Some(x) = crossing_x(a0, a1, b0, b1)
                {
                    cuts.push(x);
                }
            }
        }
        cuts.retain(|x| *x >= trial.lo[j] && *x <= trial.hi[j]);
        cuts.sort_unstable_by(f64::total_cmp);
        cuts.dedup();
        let mid = trial.mid();
        let mut lines: Vec<f64> = cuts
            .windows(2)
            .filter(|pair| pair[1] > pair[0] + SEAM_MM)
            .map(|pair| (pair[0] + pair[1]) * 0.5)
            .collect();
        if lines.is_empty() {
            lines.push(mid[j]);
        }
        // The lines run in order along `j`, so each cuts only the shadows that span it, picked
        // up as the lines reach them and dropped once passed.
        let along: Vec<(f64, f64)> = shadows
            .iter()
            .map(|shadow| span_of(shadow.iter().map(|point| point[0])))
            .collect();
        let mut by_start: Vec<usize> = (0..shadows.len()).collect();
        by_start.sort_unstable_by(|a, b| along[*a].0.total_cmp(&along[*b].0));
        let mut next = 0;
        let mut spanning: Vec<usize> = Vec::new();
        lines.into_iter().any(|x| {
            while next < by_start.len() && along[by_start[next]].0 <= x {
                spanning.push(by_start[next]);
                next += 1;
            }
            spanning.retain(|&index| along[index].1 >= x);
            let mut spans: Vec<(f64, f64)> = spanning
                .iter()
                .filter_map(|&index| cut_at(&shadows[index], x))
                .collect();
            gaps(&mut spans, trial.lo[k], trial.hi[k])
                .into_iter()
                .any(|y| {
                    let mut point = mid;
                    point[j] = x;
                    point[k] = y;
                    !self.inside(point)
                })
        })
    }

    /// Every axis is free, so the box is a point that may sit anywhere in `trial`. Where the
    /// outside of the solid is in there and its middle is not, some of the solid's surface is
    /// beside it, with the outside just off one side of each piece of it.
    fn clears_anywhere(&self, trial: &Trial) -> bool {
        if !self.inside_kept(trial.mid()) {
            return true;
        }
        self.pieces(trial, |poly, whole| {
            let normal = unit_normal(whole);
            let count = poly.len() as f64;
            let middle = [0, 1, 2].map(|k| poly.iter().map(|point| point[k]).sum::<f64>() / count);
            [-0.5 * SEAM_MM, 0.5 * SEAM_MM].into_iter().any(|side| {
                let off = [0, 1, 2].map(|k| middle[k] + normal[k] * side);
                trial.within(off) && !self.inside(off)
            })
        })
    }
}

/// Drops from `edges` each edge that shadows on both sides of it share. It lies inside their
/// union, so no gap ends on it and where it crosses another edge changes no gap. A
/// surface seen face on is many shadows, and this leaves only its outline.
fn inner_edges_out(shadows: &[Vec<[f64; 2]>], edges: &mut Vec<(usize, [f64; 2], [f64; 2])>) {
    let middles: Vec<[f64; 2]> = shadows
        .iter()
        .map(|shadow| {
            let count = shadow.len() as f64;
            [0, 1].map(|k| shadow.iter().map(|point| point[k]).sum::<f64>() / count)
        })
        .collect();
    let bits = |point: [f64; 2]| point.map(|value| (value + 0.0).to_bits());
    let mut keyed: Vec<([[u64; 2]; 2], i8, usize)> = edges
        .iter()
        .enumerate()
        .map(|(at, &(index, from, to))| {
            let (low, high) = if (from[0], from[1]) <= (to[0], to[1]) {
                (from, to)
            } else {
                (to, from)
            };
            let middle = middles[index];
            let terms = [
                (high[0] - low[0]) * (middle[1] - low[1]),
                -(high[1] - low[1]) * (middle[0] - low[0]),
            ];
            ([bits(low), bits(high)], sign_of(&terms), at)
        })
        .collect();
    keyed.sort_unstable();
    let mut inner = vec![false; edges.len()];
    for group in keyed.chunk_by(|a, b| a.0 == b.0) {
        if group.iter().any(|edge| edge.1 < 0) && group.iter().any(|edge| edge.1 > 0) {
            for edge in group {
                inner[edge.2] = true;
            }
        }
    }
    let mut at = 0;
    edges.retain(|_| {
        at += 1;
        !inner[at - 1]
    });
}

/// Whether no ray of the winding test counts `tri`, as when its corners lie on one line.
fn no_area(tri: &[[f64; 3]; 3]) -> bool {
    let [a, b, c] = *tri;
    let normal = cross(sub(b, a), sub(c, a));
    // A NaN corner leaves no area either.
    !matches!(
        dot(normal, normal).partial_cmp(&(NO_AREA * NO_AREA)),
        Some(Ordering::Greater | Ordering::Equal)
    )
}

fn unit_normal(tri: &[[f64; 3]; 3]) -> [f64; 3] {
    let [a, b, c] = *tri;
    let normal = cross(sub(b, a), sub(c, a));
    let len = dot(normal, normal).sqrt();
    normal.map(|component| component / len)
}

/// The lowest and highest of `values`.
fn span_of(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), value| {
        (low.min(value), high.max(value))
    })
}

/// The middle of each gap that `spans` leave between `from` and `to`. A gap thinner than
/// [`SEAM_MM`] closes. With no span, the middle itself.
fn gaps(spans: &mut [(f64, f64)], from: f64, to: f64) -> Vec<f64> {
    if spans.is_empty() {
        return vec![(from + to) * 0.5];
    }
    spans.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut out = Vec::new();
    let mut at = from;
    for &(start, end) in spans.iter() {
        if start > at + SEAM_MM {
            out.push((at + start) * 0.5);
        }
        at = at.max(end);
    }
    if to > at + SEAM_MM {
        out.push((at + to) * 0.5);
    }
    out
}

/// Where the segments `a0`–`a1` and `b0`–`b1` cross, along the first axis.
fn crossing_x(a0: [f64; 2], a1: [f64; 2], b0: [f64; 2], b1: [f64; 2]) -> Option<f64> {
    let along = [a1[0] - a0[0], a1[1] - a0[1]];
    let other = [b1[0] - b0[0], b1[1] - b0[1]];
    let gap = [b0[0] - a0[0], b0[1] - a0[1]];
    let det = along[0] * other[1] - along[1] * other[0];
    if det == 0.0 {
        return None;
    }
    let s = (gap[0] * other[1] - gap[1] * other[0]) / det;
    let u = (gap[0] * along[1] - gap[1] * along[0]) / det;
    ((0.0..=1.0).contains(&s) && (0.0..=1.0).contains(&u)).then(|| a0[0] + along[0] * s)
}

/// The span of the second axis where the convex `shadow` meets the line at `x` on the first.
fn cut_at(shadow: &[[f64; 2]], x: f64) -> Option<(f64, f64)> {
    let mut low = f64::INFINITY;
    let mut high = f64::NEG_INFINITY;
    for (at, &a) in shadow.iter().enumerate() {
        let b = shadow[(at + 1) % shadow.len()];
        if a[0] == x {
            low = low.min(a[1]);
            high = high.max(a[1]);
        }
        if (a[0] < x && b[0] > x) || (a[0] > x && b[0] < x) {
            let y = a[1] + (b[1] - a[1]) * ((x - a[0]) / (b[0] - a[0]));
            low = low.min(y);
            high = high.max(y);
        }
    }
    (low <= high).then_some((low, high))
}

/// `mm` to the nearest tenth, and at least a tenth when a hit is real but shallower than that.
pub(super) fn shown(mm: f64) -> f64 {
    let tenths = (mm * 10.0).round() / 10.0;
    if tenths < 0.1 { 0.1 } else { tenths }
}

/// `poly` becomes `tri`, given in a box's frame, cut to the box from `lo` to `hi`. A cut point
/// lands exactly on the face it was cut at.
fn clip(
    tri: [[f64; 3]; 3],
    lo: &[f64; 3],
    hi: &[f64; 3],
    poly: &mut Vec<[f64; 3]>,
    spare: &mut Vec<[f64; 3]>,
) {
    poly.clear();
    poly.extend(tri);
    for k in 0..3 {
        for high in [false, true] {
            let past = |point: [f64; 3]| {
                if high {
                    point[k] - hi[k]
                } else {
                    lo[k] - point[k]
                }
            };
            spare.clear();
            let count = poly.len();
            for index in 0..count {
                let a = poly[index];
                let b = poly[(index + 1) % count];
                let past_a = past(a);
                let past_b = past(b);
                if past_a <= 0.0 {
                    spare.push(a);
                }
                if (past_a < 0.0 && past_b > 0.0) || (past_a > 0.0 && past_b < 0.0) {
                    let t = past_a / (past_a - past_b);
                    let mut cut = [0, 1, 2].map(|j| a[j] + (b[j] - a[j]) * t);
                    cut[k] = if high { hi[k] } else { lo[k] };
                    spare.push(cut);
                }
            }
            std::mem::swap(poly, spare);
            if poly.is_empty() {
                return;
            }
        }
    }
}

/// Whether `point` is in the solid, not on its surface: no triangle holds it, and the winding
/// number of a ray from it along +X is not zero. Each test is exact, so on a set of solids this
/// is the solid's inside to the last bit, and a box that only touches the solid clears it.
fn inside(point: [f64; 3], mesh: &Mesh) -> bool {
    if (0..3).any(|k| !(point[k] >= mesh.all.min[k] && point[k] <= mesh.all.max[k])) {
        return false;
    }
    let mut winding: i64 = 0;
    let mut on = false;
    mesh.along_x(point, |index, bound| {
        let tri = &mesh.tris[index].p;
        on = on
            || ((0..3).all(|k| bound.min[k] <= point[k] && point[k] <= bound.max[k])
                && holds(tri, point));
        winding += ray_side(point, tri);
    });
    !on && winding != 0
}

/// Whether the point `p` lies on `tri`, its edges included.
fn holds(tri: &[[f64; 3]; 3], p: [f64; 3]) -> bool {
    let [a, b, c] = *tri;
    if orient(a, b, c, p) != 0 || collinear(tri) {
        return false;
    }
    let flat = flatten(*tri);
    let sides = [(a, b), (b, c), (c, a)].map(|(u, w)| orient_flat(flat(u), flat(w), flat(p)));
    sides.iter().all(|side| *side >= 0) || sides.iter().all(|side| *side <= 0)
}

/// How a ray along +X from `point` crosses `tri`: 1 where it leaves through the side `tri`'s
/// corners turn counterclockwise seen from, -1 where it enters, 0 where it misses. The ray
/// starts from `point` moved a vanishing amount along +Y, less along +Z and less again along
/// -X. That breaks every tie of an exact sign the same way for each triangle, so a ray along a
/// closed surface's edge or through its corner crosses it once, and a point on it counts as
/// just outside along -X.
fn ray_side(point: [f64; 3], tri: &[[f64; 3]; 3]) -> i64 {
    let [a, b, c] = *tri;
    let yz = |p: [f64; 3]| [p[1], p[2]];
    let facing = sign(flat_turn(yz(a), yz(b), yz(c)));
    if facing == 0 {
        return 0;
    }
    for (u, w) in [(a, b), (b, c), (c, a)] {
        let mut side = orient_flat(yz(u), yz(w), yz(point));
        if side == 0 {
            // The point moved along +Y, then +Z, decides.
            side = if u[2] == w[2] {
                sign(w[1] - u[1])
            } else {
                sign(u[2] - w[2])
            };
        }
        if side != facing {
            return 0;
        }
    }
    let mut ahead = orient(a, b, c, point);
    if ahead == 0 {
        let normal = normal_signs(tri);
        ahead = [-normal[1], -normal[2], normal[0]]
            .into_iter()
            .map(sign)
            .find(|part| *part != 0)
            .unwrap_or(0);
    }
    if ahead == facing {
        i64::from(facing)
    } else {
        0
    }
}

fn obb_bounds(box_: &Obb) -> Aabb {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for x in [-1.0, 1.0] {
        for y in [-1.0, 1.0] {
            for z in [-1.0, 1.0] {
                let point = [0, 1, 2].map(|k| {
                    box_.centre[k]
                        + box_.axis[0][k] * box_.half[0] * x
                        + box_.axis[1][k] * box_.half[1] * y
                        + box_.axis[2][k] * box_.half[2] * z
                });
                for k in 0..3 {
                    min[k] = min[k].min(point[k]);
                    max[k] = max[k].max(point[k]);
                }
            }
        }
    }
    Aabb { min, max }
}

fn tri_bounds(tri: &Tri) -> Aabb {
    let mut min = [f64::INFINITY; 3];
    let mut max = [f64::NEG_INFINITY; 3];
    for point in tri.p {
        for k in 0..3 {
            min[k] = min[k].min(point[k]);
            max[k] = max[k].max(point[k]);
        }
    }
    Aabb { min, max }
}

fn union_bounds(boxes: &[Aabb]) -> Option<Aabb> {
    let mut iter = boxes.iter();
    let mut all = *iter.next()?;
    for bound in iter {
        for k in 0..3 {
            all.min[k] = all.min[k].min(bound.min[k]);
            all.max[k] = all.max[k].max(bound.max[k]);
        }
    }
    Some(all)
}

fn misses(a: &Aabb, b: &Aabb) -> bool {
    (0..3).any(|k| a.max[k] < b.min[k] || b.max[k] < a.min[k])
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// Triangles of a GLB, in the part frame, in mm, and what it leaves out.
///
/// The GLB must hold one root node that carries only glTF's turn to +Y up and no mesh of its
/// own, as the viewer takes it. The vertex numbers stay in the part frame, so that turn is not
/// applied. Each node under the root applies its own transform. Triangle strips and fans are
/// read as triangles. Points and lines bound nothing and are passed over. Before any corner or
/// index of a primitive is read, the count of triangles it would bring the total to is held to
/// [`MOST_TRIANGLES`], and the corners and indices it would bring the reading to are held to
/// [`MOST_READ`], both from the counts its accessors declare, so a small GLB that places one
/// mesh many times is refused, not expanded, and a large one is refused before any of it is
/// read. A list of corners is read once, for every primitive that draws from it, and indices
/// are read where they lie in the binary chunk, one triangle at a time.
pub(super) fn mesh_triangles(glb: &[u8]) -> Result<Shape, Unread> {
    let (json, bin) = glb_parts(glb).ok_or(Unread::NotGlb)?;
    let nodes = json
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let scene = json.get("scene").map_or(Some(0), whole);
    let roots = json
        .get("scenes")
        .zip(scene)
        .and_then(|(scenes, scene)| scenes.get(scene))
        .and_then(|scene| scene.get("nodes"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let [root] = roots else {
        return Err(Unread::Roots(roots.len()));
    };
    let Some((root_index, root)) = whole(root).and_then(|index| Some((index, nodes.get(index)?)))
    else {
        return Err(Unread::Roots(0));
    };
    if root.get("mesh").is_some() {
        return Err(Unread::RootMesh);
    }
    if !only_turn(root) {
        return Err(Unread::RootTurn);
    }
    let mut out = Vec::new();
    let mut left = BTreeSet::new();
    let mut budget = MOST_READ;
    let mut lists = BTreeMap::new();
    let mut stack = Vec::new();
    push_children(&mut stack, root, Mat4::IDENTITY, 1);
    let mut ancestors = vec![root_index];
    let mut visits = 0;
    while let Some((index, parent, depth)) = stack.pop() {
        ancestors.truncate(depth);
        let Some((index, node)) = index
            .filter(|index| !ancestors.contains(index))
            .and_then(|index| Some((index, nodes.get(index)?)))
        else {
            left.insert(Left::Unreadable);
            continue;
        };
        visits += 1;
        if visits > nodes.len() {
            left.insert(Left::Unreadable);
            break;
        }
        ancestors.push(index);
        let Some(own) = node_transform(node) else {
            left.insert(Left::Unreadable);
            continue;
        };
        let world = parent.mul(&own);
        if let Some(mesh) = node.get("mesh") {
            match mesh.as_u64() {
                Some(mesh) => {
                    let mut read = Read {
                        out: &mut out,
                        left: &mut left,
                        budget: &mut budget,
                        lists: &mut lists,
                    };
                    emit_mesh(&json, bin, mesh, &world, &mut read)?;
                }
                None => {
                    left.insert(Left::Unreadable);
                }
            }
        }
        push_children(&mut stack, node, world, depth + 1);
    }
    Ok(Shape {
        tris: out,
        left: left.into_iter().collect(),
    })
}

/// A child node's own transform, or `None` when it is not one glTF allows: a `matrix` of 16
/// numbers whose last row is 0, 0, 0, 1, with no `translation`, `rotation` or `scale` beside
/// it, or each of those three of 3, 4 and 3 numbers.
fn node_transform(node: &Value) -> Option<Mat4> {
    let parts = [("translation", 3), ("rotation", 4), ("scale", 3)];
    if let Some(matrix) = node.get("matrix") {
        let items = matrix.as_array().filter(|items| items.len() == 16)?;
        let numbers: Vec<f64> = items.iter().map(Value::as_f64).collect::<Option<_>>()?;
        let affine = [numbers[3], numbers[7], numbers[11], numbers[15]] == [0.0, 0.0, 0.0, 1.0];
        if !affine || parts.iter().any(|(key, _)| node.get(key).is_some()) {
            return None;
        }
    }
    for (key, len) in parts {
        if let Some(value) = node.get(key) {
            let items = value.as_array().filter(|items| items.len() == len)?;
            if items.iter().any(|item| item.as_f64().is_none()) {
                return None;
            }
        }
    }
    Some(Mat4::from_gltf_node(node))
}

/// Puts each child of `node`, placed by `world`, on `stack`, or `None` for one it cannot read.
fn push_children(
    stack: &mut Vec<(Option<usize>, Mat4, usize)>,
    node: &Value,
    world: Mat4,
    depth: usize,
) {
    let Some(children) = node.get("children") else {
        return;
    };
    let Some(children) = children.as_array() else {
        stack.push((None, world, depth));
        return;
    };
    for child in children.iter().rev() {
        stack.push((whole(child), world, depth));
    }
}

/// Whether a root node carries glTF's turn to +Y up and nothing else, as the viewer checks it.
fn only_turn(node: &Value) -> bool {
    if let Some(matrix) = node.get("matrix") {
        // The same turn as a column-major matrix: X stays, Y takes Z, Z takes -Y.
        let want = [
            1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let Some(items) = matrix.as_array().filter(|items| items.len() == 16) else {
            return false;
        };
        return items
            .iter()
            .zip(want)
            .enumerate()
            .all(|(index, (item, want))| {
                item.as_f64().is_some_and(|value| {
                    if (12..15).contains(&index) {
                        value == 0.0
                    } else {
                        (value - want).abs() < TURN_TOLERANCE
                    }
                })
            });
    }
    let turned = node.get("rotation").and_then(four).is_some_and(|q| {
        q.iter()
            .zip(TURN)
            .all(|(got, want)| (got - want).abs() < TURN_TOLERANCE)
    });
    let unshifted = node
        .get("translation")
        .is_none_or(|shift| three(shift).is_some_and(|shift| shift.iter().all(|v| *v == 0.0)));
    let unscaled = node
        .get("scale")
        .is_none_or(|scale| three(scale).is_some_and(|scale| scale.iter().all(|v| *v == 1.0)));
    turned && unshifted && unscaled
}

fn glb_parts(glb: &[u8]) -> Option<(Value, &[u8])> {
    if glb.len() < 20 || &glb[..4] != b"glTF" || &glb[16..20] != b"JSON" {
        return None;
    }
    let json_len = usize::try_from(u32::from_le_bytes(glb[12..16].try_into().ok()?)).ok()?;
    let json_end = json_len.checked_add(20)?;
    let json = serde_json::from_slice(glb.get(20..json_end)?).ok()?;
    let Some(head) = glb.get(json_end..json_end.saturating_add(8)) else {
        return Some((json, &[]));
    };
    if head.len() < 8 || &head[4..8] != b"BIN\0" {
        return Some((json, &[]));
    }
    let bin_len = usize::try_from(u32::from_le_bytes(head[..4].try_into().ok()?)).ok()?;
    let bin_at = json_end.checked_add(8)?;
    let bin = bin_at
        .checked_add(bin_len)
        .and_then(|end| glb.get(bin_at..end))
        .unwrap_or(&[]);
    Some((json, bin))
}

/// `value` as an index or size, or `None` when it is no whole number or does not fit.
fn whole(value: &Value) -> Option<usize> {
    value.as_u64().and_then(|value| usize::try_from(value).ok())
}

/// What [`mesh_triangles`] has read so far.
struct Read<'a> {
    out: &'a mut Vec<Tri>,
    left: &'a mut BTreeSet<Left>,
    /// How many more corners and indices it may read.
    budget: &'a mut usize,
    /// Each `POSITION` accessor read so far, by its number, its corners in metres.
    lists: &'a mut BTreeMap<u64, Vec<[f64; 3]>>,
}

impl Read<'_> {
    /// Takes `count` corners or indices from the budget, or refuses when it is past it. Each
    /// count is no longer than the binary chunk it is read from, so the budget bounds the
    /// reading a small GLB can ask for by placing one mesh many times.
    fn spend(&mut self, count: usize) -> Result<(), Unread> {
        *self.budget = self.budget.checked_sub(count).ok_or(Unread::TooMany)?;
        Ok(())
    }
}

/// The most corners and indices a GLB may have the reader read: twice the three corners of each
/// of [`MOST_TRIANGLES`]. A list of corners counts once, however many primitives draw from it,
/// as an exporter writes one list for a mesh of many materials, since it is read once. A list
/// of indices counts each time a primitive is placed, as each placement reads it again.
pub(super) const MOST_READ: usize = 6 * MOST_TRIANGLES;

fn emit_mesh(
    json: &Value,
    bin: &[u8],
    mesh: u64,
    world: &Mat4,
    read: &mut Read<'_>,
) -> Result<(), Unread> {
    let mirrored = dot(world.column(0), cross(world.column(1), world.column(2))) < 0.0;
    let Some(prims) = json
        .get("meshes")
        .and_then(|meshes| meshes.get(usize::try_from(mesh).ok()?))
        .and_then(|mesh| mesh.get("primitives"))
        .and_then(Value::as_array)
    else {
        read.left.insert(Left::Unreadable);
        return Ok(());
    };
    for prim in prims {
        let Some(mode) = prim.get("mode").map_or(Some(4), Value::as_u64) else {
            read.left.insert(Left::Unreadable);
            continue;
        };
        // Points and lines.
        if mode < 4 {
            continue;
        }
        if mode > 6 {
            read.left.insert(Left::Drawn);
            continue;
        }
        let Some(position) = prim
            .get("attributes")
            .and_then(|attrs| attrs.get("POSITION"))
            .and_then(Value::as_u64)
        else {
            read.left.insert(Left::Unreadable);
            continue;
        };
        let Some(corners) = corner_span(json, bin, position) else {
            read.left.insert(Left::Unreadable);
            continue;
        };
        let (count, indices) = match prim.get("indices") {
            None => (corners.count, None),
            Some(index) => {
                let Some(indices) = index
                    .as_u64()
                    .and_then(|index| index_span(json, bin, index))
                else {
                    read.left.insert(Left::Unreadable);
                    continue;
                };
                (indices.0.count, Some(indices))
            }
        };
        // Fewer than three corners draw no triangle, and a list's corners come in threes.
        if count < 3 || (mode == 4 && count % 3 != 0) {
            read.left.insert(Left::Unreadable);
        }
        let made = if mode == 4 {
            count / 3
        } else {
            count.saturating_sub(2)
        };
        if made > MOST_TRIANGLES - read.out.len() {
            return Err(Unread::TooMany);
        }
        if indices.is_some() {
            read.spend(count)?;
        }
        if !read.lists.contains_key(&position) {
            read.spend(corners.count)?;
            let Some(list) = (0..corners.count)
                .map(|number| corner_at(bin, corners, number))
                .collect()
            else {
                read.left.insert(Left::Unreadable);
                continue;
            };
            read.lists.insert(position, list);
        }
        let list = &read.lists[&position];
        let index = |at: usize| match indices {
            None => Some(at),
            Some((span, size)) => index_at(bin, span, size, at),
        };
        for at in 0..made {
            let picks = match mode {
                4 => [3 * at, 3 * at + 1, 3 * at + 2],
                5 if at % 2 == 0 => [at, at + 1, at + 2],
                5 => [at, at + 2, at + 1],
                _ => [at + 1, at + 2, 0],
            };
            let [Some(a), Some(b), Some(c)] =
                picks.map(|pick| index(pick).and_then(|number| list.get(number).copied()))
            else {
                read.left.insert(Left::Unreadable);
                continue;
            };
            let [a, b, c] = [a, b, c].map(|point| {
                let placed = world.apply(point);
                placed.map(|component| component * 1000.0)
            });
            if ![a, b, c]
                .as_flattened()
                .iter()
                .all(|value| value.is_finite())
            {
                read.left.insert(Left::NotFinite);
                continue;
            }
            // A mirrored node turns each face's corners the other way round.
            let p = if mirrored { [a, c, b] } else { [a, b, c] };
            read.out.push(Tri { p });
        }
    }
    Ok(())
}

/// The span of a `POSITION` accessor of three floats, or `None` when it is not one.
fn corner_span(json: &Value, bin: &[u8], index: u64) -> Option<Span> {
    let acc = json.get("accessors")?.get(usize::try_from(index).ok()?)?;
    if acc.get("type").and_then(Value::as_str) != Some("VEC3")
        || acc.get("componentType") != Some(&Value::from(5126))
    {
        return None;
    }
    view_span(json, bin, acc, 12)
}

/// Corner `number` of `span`, or `None` past its end.
fn corner_at(bin: &[u8], span: Span, number: usize) -> Option<[f64; 3]> {
    if number >= span.count {
        return None;
    }
    let at = span.offset + number * span.stride;
    let bytes: &[u8; 12] = bin.get(at..at + 12)?.try_into().ok()?;
    let (floats, _) = bytes.as_chunks::<4>();
    Some([0, 1, 2].map(|k| f64::from(f32::from_le_bytes(floats[k]))))
}

/// The span of an accessor of indices and the bytes in each, or `None` when it is not one.
fn index_span(json: &Value, bin: &[u8], index: u64) -> Option<(Span, usize)> {
    let acc = json.get("accessors")?.get(usize::try_from(index).ok()?)?;
    if acc.get("type").and_then(Value::as_str) != Some("SCALAR") {
        return None;
    }
    let size = match acc.get("componentType").and_then(Value::as_u64)? {
        5121 => 1,
        5123 => 2,
        5125 => 4,
        _ => return None,
    };
    Some((view_span(json, bin, acc, size)?, size))
}

/// Index `at` of `span`, each `size` bytes, or `None` past its end.
fn index_at(bin: &[u8], span: Span, size: usize, at: usize) -> Option<usize> {
    if at >= span.count {
        return None;
    }
    let from = span.offset + at * span.stride;
    let index = match size {
        1 => *bin.get(from)? as u32,
        2 => u16::from_le_bytes(bin.get(from..from + 2)?.try_into().ok()?) as u32,
        _ => u32::from_le_bytes(bin.get(from..from + 4)?.try_into().ok()?),
    };
    usize::try_from(index).ok()
}

/// Where an accessor's elements lie in the binary chunk.
#[derive(Clone, Copy)]
struct Span {
    count: usize,
    /// Where its first element starts.
    offset: usize,
    /// How far apart its elements start.
    stride: usize,
}

/// An accessor's span in `bin`, its elements each `packed` bytes. `None` unless every element
/// lies in `bin`. A sparse accessor, which changes some elements after they are read, is not
/// followed.
fn view_span(json: &Value, bin: &[u8], acc: &Value, packed: usize) -> Option<Span> {
    if acc.get("sparse").is_some() {
        return None;
    }
    let count = whole(acc.get("count")?)?;
    let view = json
        .get("bufferViews")?
        .get(whole(acc.get("bufferView")?)?)?;
    if view.get("buffer").map_or(Some(0), whole)? != 0 {
        return None;
    }
    let base = view
        .get("byteOffset")
        .map_or(Some(0), whole)?
        .checked_add(acc.get("byteOffset").map_or(Some(0), whole)?)?;
    let stride = view.get("byteStride").map_or(Some(packed), whole)?;
    if stride < packed {
        return None;
    }
    if count > 0 {
        let end = (count - 1)
            .checked_mul(stride)?
            .checked_add(base)?
            .checked_add(packed)?;
        if end > bin.len() {
            return None;
        }
    }
    Some(Span {
        count,
        offset: base,
        stride,
    })
}

// These tests read part format 13 or scene format 5, which only the preview gate opens.
#[cfg(all(test, feature = "preview"))]
mod tests {
    use std::path::Path;
    #[cfg(not(target_arch = "wasm32"))]
    use std::path::PathBuf;
    #[cfg(not(target_arch = "wasm32"))]
    use std::sync::Arc;

    use super::super::frame::Frame;
    use super::*;
    use crate::diagnostic::{Code, Lint};
    use crate::files::Files;

    fn here() -> Frame {
        Frame::of([0.0; 3], [0.0; 3])
    }

    fn cube() -> Obb {
        obb_of([-1.0; 3], [1.0; 3], &here())
    }

    /// The box from `min` to `max` as 12 triangles, each turning counterclockwise seen from
    /// outside.
    fn solid(min: [f64; 3], max: [f64; 3]) -> Vec<Tri> {
        let corner =
            |bits: usize| [0, 1, 2].map(|k| if bits >> k & 1 == 0 { min[k] } else { max[k] });
        let faces = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        faces
            .iter()
            .flat_map(|q| {
                [
                    Tri {
                        p: [corner(q[0]), corner(q[1]), corner(q[2])],
                    },
                    Tri {
                        p: [corner(q[0]), corner(q[2]), corner(q[3])],
                    },
                ]
            })
            .collect()
    }

    fn reversed(tris: &[Tri]) -> Vec<Tri> {
        tris.iter()
            .map(|tri| Tri {
                p: [tri.p[0], tri.p[2], tri.p[1]],
            })
            .collect()
    }

    /// A box with a box-shaped hollow in it.
    fn hollow(outer: ([f64; 3], [f64; 3]), inner: ([f64; 3], [f64; 3])) -> Vec<Tri> {
        let mut tris = solid(outer.0, outer.1);
        tris.extend(reversed(&solid(inner.0, inner.1)));
        tris
    }

    /// The depths native code gives for a wall 0.3 mm into a 2 mm cube, square and turned, and
    /// for a wall 0.5 mm into a sheet, a rod and a cube's middle, where the box's faces meet.
    const DEPTH_BITS: [u64; 5] = [
        4599075945483704731,
        4604976516724844134,
        4602678821508035379,
        4602678821508035379,
        4617653344758084403,
    ];

    /// `tris` as a case at the origin. They must be a set of solids.
    fn case_of(tris: &[Tri]) -> Case {
        let solids = solids(tris).unwrap_or_else(|flaw| panic!("not solids: {flaw:?}"));
        placed_case(&solids, &here())
    }

    /// How far a case reaches into a box, as the lint says it.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Got {
        Depth(f64),
        Inside,
    }

    /// [`super::reach`] for a body, which slides.
    fn reach(solid: &Obb, case: &Case) -> Option<Got> {
        super::reach(solid, case, true).map(|reach| match reach {
            Reach::Inside => Got::Inside,
            Reach::Depth(mm) => Got::Depth(mm),
        })
    }

    fn depth(mm: f64) -> Option<Got> {
        Some(Got::Depth(mm))
    }

    /// Whether `a` and `b` are the same, a depth to within 1e-3 mm.
    fn same(a: Option<Got>, b: Option<Got>) -> bool {
        match (a, b) {
            (Some(Got::Depth(a)), Some(Got::Depth(b))) => (a - b).abs() <= 1e-3,
            (a, b) => a == b,
        }
    }

    #[test]
    fn the_fit_depth_of_a_wall_in_a_box_has_the_same_bits_on_every_target() {
        let depth = |solid: Obb, case: &Case| match reach(&solid, case) {
            Some(Got::Depth(mm)) => mm,
            other => panic!("{other:?}"),
        };
        let wall = case_of(&solid([0.7, -3.0, -3.0], [3.0, 3.0, 3.0]));
        let turned = obb_of(
            [-1.0; 3],
            [1.0; 3],
            &Frame::of([0.3, 0.2, 0.1], [10.0, 20.0, 30.0]),
        );
        let edge = case_of(&solid([-9.0, -9.0, -9.0], [-4.5, 9.0, 9.0]));
        let rod = case_of(&solid([-9.0, -0.3, -0.3], [9.0, 0.3, 0.3]));
        let got = [
            depth(cube(), &wall),
            depth(turned, &wall),
            depth(obb_of([-5.0, -5.0, -0.1], [5.0, 5.0, 0.1], &here()), &edge),
            depth(obb_of([-5.0, -0.1, -0.1], [5.0, 0.1, 0.1], &here()), &edge),
            depth(obb_of([-5.0; 3], [5.0; 3], &here()), &rod),
        ];
        assert!((got[0] - 0.3).abs() < 1e-5, "{got:?}");
        assert!((got[2] - 0.5).abs() < 1e-5, "{got:?}");
        assert!((got[3] - 0.5).abs() < 1e-5, "{got:?}");
        assert!((got[4] - 5.3).abs() < 1e-4, "{got:?}");
        assert_eq!(got.map(f64::to_bits), DEPTH_BITS, "{got:?}");
        let filled = case_of(&solid([-3.0; 3], [3.0; 3]));
        assert_eq!(reach(&cube(), &filled), Some(Got::Inside));
    }

    #[test]
    fn the_fit_of_a_touching_face_is_clear() {
        let touch = case_of(&solid([1.0, -3.0, -3.0], [3.0, 3.0, 3.0]));
        assert_eq!(reach(&cube(), &touch), None);
        let graze = case_of(&solid([0.96, -3.0, -3.0], [3.0, 3.0, 3.0]));
        assert_eq!(reach(&cube(), &graze), None);
        let cut = case_of(&solid([0.9, -3.0, -3.0], [3.0, 3.0, 3.0]));
        assert!(matches!(reach(&cube(), &cut), Some(Got::Depth(mm)) if shown(mm) == 0.1));
    }

    #[test]
    fn the_fit_winding_of_a_closed_box_has_the_same_answer_on_every_target() {
        let one = solid([-1.0; 3], [1.0; 3]);
        let mut twice = one.clone();
        twice.extend(one.clone());
        let inverted = reversed(&one);
        for tris in [&one, &twice, &inverted] {
            let mesh = mesh_of(tris.clone());
            assert!(inside([0.0; 3], &mesh));
            assert!(inside([0.9, -0.9, 0.5], &mesh));
            assert!(!inside([3.0, 0.0, 0.0], &mesh));
            assert!(!inside([0.0, 1.1, 0.0], &mesh));
        }
        let flaw = |tris: &[Tri]| solids(tris).err();
        assert_eq!(flaw(&one), None);
        assert_eq!(flaw(&twice), Some(Flaw::Shared(18)));
        assert_eq!(flaw(&one[2..]), Some(Flaw::Open(4)));
        assert_eq!(flaw(&inverted), Some(Flaw::Inward));
        let mut both = one.clone();
        both.extend(inverted);
        assert_eq!(flaw(&both), Some(Flaw::Shared(18)));
        let mut turned = one.clone();
        turned[0] = reversed(&one[..1])[0];
        assert_eq!(flaw(&turned), Some(Flaw::Turned(3)));
    }

    /// A box from `min` to `max`, in mm.
    type Block = ([f64; 3], [f64; 3]);

    /// The union of `blocks` as one closed mesh. Their faces cut space into a grid of cells,
    /// and each face between a filled cell and an empty one is drawn, turned out of the filled.
    fn blocks_mesh(blocks: &[Block]) -> Vec<Tri> {
        let mut lines: [Vec<f64>; 3] = Default::default();
        for (lo, hi) in blocks {
            for k in 0..3 {
                lines[k].extend([lo[k], hi[k]]);
            }
        }
        for line in &mut lines {
            line.sort_by(f64::total_cmp);
            line.dedup();
        }
        let filled = |cell: [usize; 3]| {
            let mid = [0, 1, 2].map(|k| (lines[k][cell[k]] + lines[k][cell[k] + 1]) * 0.5);
            blocks
                .iter()
                .any(|(lo, hi)| (0..3).all(|k| lo[k] < mid[k] && mid[k] < hi[k]))
        };
        let cells = [0, 1, 2].map(|k| lines[k].len() - 1);
        let mut tris = Vec::new();
        for x in 0..cells[0] {
            for y in 0..cells[1] {
                for z in 0..cells[2] {
                    let cell = [x, y, z];
                    if !filled(cell) {
                        continue;
                    }
                    for k in 0..3 {
                        for out in [false, true] {
                            let mut next = cell;
                            let beside = if out {
                                next[k] += 1;
                                next[k] < cells[k] && filled(next)
                            } else {
                                next[k] > 0 && {
                                    next[k] -= 1;
                                    filled(next)
                                }
                            };
                            if beside {
                                continue;
                            }
                            let (u, v) = ((k + 1) % 3, (k + 2) % 3);
                            let at = |du: usize, dv: usize| {
                                let mut point = [0.0; 3];
                                point[k] = lines[k][cell[k] + usize::from(out)];
                                point[u] = lines[u][cell[u] + du];
                                point[v] = lines[v][cell[v] + dv];
                                point
                            };
                            let quad = [at(0, 0), at(1, 0), at(1, 1), at(0, 1)];
                            let face = [
                                Tri {
                                    p: [quad[0], quad[1], quad[2]],
                                },
                                Tri {
                                    p: [quad[0], quad[2], quad[3]],
                                },
                            ];
                            tris.extend(if out { face.to_vec() } else { reversed(&face) });
                        }
                    }
                }
            }
        }
        tris
    }

    /// The box with half sizes `half` turned by the rows of `axes` and set at `centre`.
    fn turned(centre: [f64; 3], axes: [[f64; 3]; 3], half: [f64; 3]) -> Vec<Tri> {
        solid(half.map(|extent| -extent), half)
            .into_iter()
            .map(|tri| Tri {
                p: tri.p.map(|p| {
                    [0, 1, 2].map(|j| {
                        centre[j] + axes[0][j] * p[0] + axes[1][j] * p[1] + axes[2][j] * p[2]
                    })
                }),
            })
            .collect()
    }

    /// How far a solid that is the union of `blocks` reaches into the body box from `min` to
    /// `max`, worked out from the blocks alone. The body's faces pull in, an axis whose faces
    /// pass each other becomes a sheet anywhere between them, and every block must then sit off
    /// the pulled-in box along one of the three axes, which is tried every way. A body that one
    /// block holds is inside. It reads no triangle, so it checks [`reach`] from outside.
    fn block_reach(min: [f64; 3], max: [f64; 3], blocks: &[Block]) -> Option<Got> {
        block_fit(min, max, blocks).0
    }

    /// [`block_reach`], and the pull at which the body slides clear of the blocks, held by one or
    /// not.
    fn block_fit(min: [f64; 3], max: [f64; 3], blocks: &[Block]) -> (Option<Got>, f64) {
        let centre = [0, 1, 2].map(|k| (min[k] + max[k]) * 0.5);
        let half = [0, 1, 2].map(|k| (max[k] - min[k]) * 0.5);
        let blocks: Vec<Block> = blocks
            .iter()
            .map(|(lo, hi)| {
                (
                    [0, 1, 2].map(|k| lo[k] - centre[k]),
                    [0, 1, 2].map(|k| hi[k] - centre[k]),
                )
            })
            .collect();
        let fits = |pull: f64, along: &[usize]| {
            (0..3).all(|k| {
                let mine: Vec<(f64, f64)> = blocks
                    .iter()
                    .zip(along)
                    .filter(|(_, axis)| **axis == k)
                    .map(|(block, _)| (block.0[k], block.1[k]))
                    .collect();
                if pull < half[k] {
                    let (from, to) = (-half[k] + pull, half[k] - pull);
                    return mine.iter().all(|(lo, hi)| *hi < from || *lo > to);
                }
                let room = pull - half[k];
                let mut spans = mine;
                spans.sort_by(|a, b| a.0.total_cmp(&b.0));
                let mut merged: Vec<(f64, f64)> = Vec::new();
                for (lo, hi) in spans {
                    match merged.last_mut() {
                        Some(last) if lo <= last.1 => last.1 = last.1.max(hi),
                        _ => merged.push((lo, hi)),
                    }
                }
                !merged.iter().any(|(lo, hi)| *lo <= -room && *hi >= room)
            })
        };
        let clears = |pull: f64| {
            let count = u32::try_from(blocks.len()).unwrap();
            (0..3usize.pow(count)).any(|code| {
                let along: Vec<usize> = (0..count).map(|i| code / 3usize.pow(i) % 3).collect();
                fits(pull, &along)
            })
        };
        if clears(MARGIN_MM) {
            return (None, MARGIN_MM);
        }
        // Past this some axis is a sheet free to sit past every block.
        let mut clear = (0..3)
            .map(|k| {
                let out = blocks.iter().fold(0.0_f64, |most, (lo, hi)| {
                    most.max(lo[k].abs()).max(hi[k].abs())
                });
                half[k] + out + 1.0
            })
            .fold(f64::INFINITY, f64::min);
        let mut short = MARGIN_MM;
        for _ in 0..80 {
            let mid = (short + clear) * 0.5;
            if clears(mid) {
                clear = mid;
            } else {
                short = mid;
            }
        }
        let holds = |(lo, hi): &Block| (0..3).all(|k| lo[k] <= -half[k] && hi[k] >= half[k]);
        if blocks.iter().any(holds) {
            return (Some(Got::Inside), clear);
        }
        (depth(clear), clear)
    }

    /// A body box, the solid around it as triangles and as blocks, and what [`reach`] should
    /// give, which the blocks must give too.
    struct Clashing {
        what: &'static str,
        body: Block,
        tris: Vec<Tri>,
        blocks: Vec<Block>,
        want: Option<Got>,
    }

    fn of_blocks(what: &'static str, body: Block, blocks: &[Block], want: Option<Got>) -> Clashing {
        Clashing {
            what,
            body,
            tris: blocks_mesh(blocks),
            blocks: blocks.to_vec(),
            want,
        }
    }

    /// The six slabs of a hollow from `outer` to `inner`.
    fn shell(outer: Block, inner: Block) -> Vec<Block> {
        let ((o0, o1), (i0, i1)) = (outer, inner);
        (0..3)
            .flat_map(|k| {
                let mut low = o1;
                low[k] = i0[k];
                let mut high = o0;
                high[k] = i1[k];
                [(o0, low), (high, o1)]
            })
            .collect()
    }

    fn check(cases: &[Clashing]) {
        for case in cases {
            let (min, max) = case.body;
            let got = reach(&obb_of(min, max, &here()), &case_of(&case.tris));
            let blocks = block_reach(min, max, &case.blocks);
            assert!(
                same(got, case.want) && same(blocks, case.want),
                "{}: mesh {got:?}, blocks {blocks:?}, want {:?}",
                case.what,
                case.want
            );
        }
    }

    #[test]
    fn a_clash_is_as_deep_as_the_faces_must_pull_in() {
        let walls = [
            ([-2.0, -2.0, -2.0], [2.0, 14.0, 14.0]),
            ([22.0, -2.0, -2.0], [26.0, 14.0, 14.0]),
        ];
        let rod = |at: f64| (([2.0, at, at]), [22.0, at + 2.0, at + 2.0]);
        let column = ([4.0, -2.0, 4.0], [8.0, 8.0, 10.0]);
        let skin = ([14.0, -2.0, -2.0], [20.0, 18.0, 18.0]);
        let cube = ([0.0; 3], [20.0; 3]);
        let pocket = ([-5.0; 3], [25.0; 3]);
        let hollow_of = |outer: Block, inner: Block| hollow(outer, inner);
        check(&[
            of_blocks(
                "an L 0.2 mm into two faces of a cube",
                ([0.0; 3], [10.0; 3]),
                &[
                    ([-5.0, -5.0, -5.0], [0.2, 15.0, 15.0]),
                    ([-5.0, -5.0, -5.0], [15.0, 15.0, 0.2]),
                ],
                depth(0.2),
            ),
            of_blocks(
                "the same L into a 40 by 20 by 18 box",
                ([0.0; 3], [40.0, 20.0, 18.0]),
                &[
                    ([-5.0, -5.0, -5.0], [0.2, 25.0, 23.0]),
                    ([-5.0, -5.0, -5.0], [45.0, 25.0, 0.2]),
                ],
                depth(0.2),
            ),
            of_blocks(
                "two rails 0.2 mm into a board's long sides",
                ([0.0; 3], [128.0, 20.0, 1.6]),
                &[
                    ([2.0, -5.0, -5.0], [126.0, 0.2, 5.0]),
                    ([2.0, 19.8, -5.0], [126.0, 25.0, 5.0]),
                ],
                depth(0.2),
            ),
            of_blocks(
                "two tabs 0.2 mm into opposite ends",
                ([0.0; 3], [40.0, 20.0, 10.0]),
                &[
                    ([-5.0, 0.0, -5.0], [0.2, 5.0, 15.0]),
                    ([39.8, 15.0, -5.0], [45.0, 20.0, 15.0]),
                ],
                depth(0.2),
            ),
            of_blocks(
                "a 0.2 mm graze and an 8 mm boss",
                cube,
                &[
                    ([-5.0, -5.0, -5.0], [0.2, 25.0, 25.0]),
                    ([8.0, 12.0, 8.0], [12.0, 25.0, 12.0]),
                ],
                depth(8.0),
            ),
            of_blocks(
                "two plates inside a cube",
                cube,
                &[
                    ([1.0, -5.0, -5.0], [1.5, 25.0, 25.0]),
                    ([18.5, -5.0, -5.0], [19.0, 25.0, 25.0]),
                ],
                depth(1.5),
            ),
            Clashing {
                what: "a pocket 0.2 mm too small on every side",
                body: cube,
                tris: hollow_of(pocket, ([0.2; 3], [19.8; 3])),
                blocks: shell(pocket, ([0.2; 3], [19.8; 3])),
                want: depth(0.2),
            },
            of_blocks(
                "two end walls and a rod through the middle",
                ([0.0; 3], [24.0, 12.0, 12.0]),
                &[walls[0], walls[1], rod(5.0)],
                depth(7.0),
            ),
            of_blocks(
                "a body in the empty corner beside them",
                ([10.0, 0.5, 0.5], [14.0, 2.0, 2.0]),
                &[walls[0], walls[1], rod(5.0)],
                None,
            ),
            of_blocks(
                "end walls and a rod off the middle",
                ([0.0; 3], [24.0, 12.0, 12.0]),
                &[walls[0], walls[1], rod(0.5)],
                depth(2.5),
            ),
            of_blocks(
                "the same in a body 7 mm thick",
                ([0.0; 3], [24.0, 9.0, 7.0]),
                &[walls[0], walls[1], rod(0.5)],
                depth(2.5),
            ),
            of_blocks(
                "a 1 mm rod through a 20 mm cube",
                ([-10.0; 3], [10.0; 3]),
                &[([-30.0, -0.5, -0.5], [30.0, 0.5, 0.5])],
                depth(10.5),
            ),
            of_blocks(
                "a column 8 mm into a cube",
                ([0.0; 3], [16.0; 3]),
                &[column],
                depth(8.0),
            ),
            of_blocks(
                "that column and a 2 mm skin",
                ([0.0; 3], [16.0; 3]),
                &[column, skin],
                depth(8.0),
            ),
            of_blocks(
                "a body whose middle is on the solid's face",
                ([8.0, -2.0, -2.0], [12.0, 2.0, 2.0]),
                &[([-20.0; 3], [10.0, 20.0, 20.0])],
                depth(2.0),
            ),
            Clashing {
                what: "a body in a hollow's void",
                body: ([-4.0; 3], [4.0; 3]),
                tris: hollow_of(([-30.0; 3], [30.0; 3]), ([-10.0; 3], [10.0; 3])),
                blocks: shell(([-30.0; 3], [30.0; 3]), ([-10.0; 3], [10.0; 3])),
                want: None,
            },
            Clashing {
                what: "a body from a hollow's void into its wall",
                body: ([0.0, -2.0, -2.0], [20.0, 2.0, 2.0]),
                tris: hollow_of(([-30.0; 3], [30.0; 3]), ([-10.0; 3], [10.0; 3])),
                blocks: shell(([-30.0; 3], [30.0; 3]), ([-10.0; 3], [10.0; 3])),
                want: depth(10.0),
            },
            of_blocks(
                "a wall 5 mm into a board's edge",
                ([0.0; 3], [60.0, 25.0, 1.6]),
                &[([-5.0, -5.0, -5.0], [5.0, 30.0, 10.0])],
                depth(5.0),
            ),
            of_blocks(
                "a ledge 1 mm up into a board's underside",
                ([0.0; 3], [60.0, 25.0, 1.6]),
                &[([-5.0, -5.0, -5.0], [3.0, 30.0, 1.0])],
                depth(1.0),
            ),
            of_blocks(
                "a body buried in a slab",
                ([0.0; 3], [10.0, 10.0, 5.0]),
                &[([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0])],
                Some(Got::Inside),
            ),
            of_blocks(
                "a plate the case holds, 0.5 mm under the case's face",
                ([0.0, 0.0, 0.0], [10.0, 10.0, 2.0]),
                &[([-50.0, -50.0, -10.0], [50.0, 50.0, 2.5])],
                Some(Got::Inside),
            ),
        ]);
    }

    #[test]
    fn a_box_the_case_holds_slides_out_as_far_as_the_case_reaches_past_it() {
        // A 2 mm plate 0.5 mm under the face comes out with its faces 2.5 mm past each other.
        let plate = obb_of([0.0; 3], [10.0, 10.0, 2.0], &here());
        let case = case_of(&solid([-50.0, -50.0, -10.0], [50.0, 50.0, 2.5]));
        assert_eq!(reach(&plate, &case), Some(Got::Inside));
        let got = super::depth(&plate, &case);
        assert!((got - 2.5).abs() < 1e-3, "{got:?}");
    }

    #[test]
    fn a_skin_under_a_wide_lid_slides_out_as_far_as_the_lid_reaches_past_it() {
        let label = ([5.0, 5.0, 5.0], [15.0, 15.0, 5.02]);
        let wire = ([-0.02, -0.02, -10.0], [0.02, 0.02, 10.0]);
        let speck = ([-0.02; 3], [0.02; 3]);
        let wall = ([-10.0, -10.0, -20.0], [0.2, 10.0, 20.0]);
        let lid = |bottom: f64| [([0.0, 0.0, bottom], [20.0, 20.0, 30.0])];
        for (what, body, blocks, slide) in [
            (
                "a lid 0.1 mm past a label's face",
                label,
                lid(4.92).to_vec(),
                0.1,
            ),
            ("a lid 1 mm past it", label, lid(4.02).to_vec(), 1.0),
            ("a wire 0.2 mm under a wall's face", wire, vec![wall], 0.22),
            ("a speck 0.2 mm under it", speck, vec![wall], 0.22),
        ] {
            let (min, max) = body;
            let solid = obb_of(min, max, &here());
            let case = case_of(&blocks_mesh(&blocks));
            let (blocks_say, blocks_slide) = block_fit(min, max, &blocks);
            let got = super::depth(&solid, &case);
            assert!(
                reach(&solid, &case) == Some(Got::Inside)
                    && blocks_say == Some(Got::Inside)
                    && (got - slide).abs() <= 1e-3
                    && (blocks_slide - slide).abs() <= 1e-3,
                "{what}: {got:?}, blocks {blocks_slide}"
            );
        }
        check(&[of_blocks("a lid 0.04 mm past it", label, &lid(4.98), None)]);
    }

    #[test]
    fn a_speck_that_a_solid_only_touches_at_the_margin_is_clear() {
        for half in [0.02, 0.04] {
            let speck = obb_of([-half; 3], [half; 3], &here());
            // The speck pulled in by the margin may sit anywhere up to `at` about its middle,
            // and the solid touches that room only along one edge or at one corner.
            let at = MARGIN_MM - half;
            let edge = case_of(&solid([at, -5.0, at], [5.0, 5.0, 5.0]));
            assert_eq!(reach(&speck, &edge), None, "{half}");
            let corner = case_of(&solid([at; 3], [5.0; 3]));
            assert_eq!(reach(&speck, &corner), None, "{half}");
            // A solid over all of the speck and that room holds it.
            let low = -at.max(half) - 0.005;
            let over = case_of(&solid([low, -5.0, low], [5.0; 3]));
            assert_eq!(reach(&speck, &over), Some(Got::Inside), "{half}");
        }
    }

    #[test]
    fn solids_that_overlap_are_not_checked_and_their_union_is() {
        // Two walls through a cube, one along each of two axes, leave its far corner empty.
        let walls = |c: f64| {
            [
                ([-10.0, -10.0, -10.0], [c, 10.0, 10.0]),
                ([-10.0, -10.0, -10.0], [10.0, c, 10.0]),
            ]
        };
        let cube = ([-5.0; 3], [5.0; 3]);
        for c in [0.5, 1.0, 1.5, 2.0, 3.0] {
            let blocks = walls(c);
            let apart: Vec<Tri> = blocks.iter().flat_map(|(lo, hi)| solid(*lo, *hi)).collect();
            assert!(matches!(solids(&apart), Err(Flaw::Meet | Flaw::Shared(_))));
            check(&[of_blocks("two walls fused", cube, &blocks, depth(5.0 + c))]);
        }
        check(&[
            of_blocks(
                "a block in two fused walls",
                ([-4.0; 3], [-3.0; 3]),
                &walls(2.0),
                Some(Got::Inside),
            ),
            of_blocks(
                "two fused walls 0.3 mm into the cube",
                cube,
                &[
                    ([-10.0, -10.0, -10.0], [-4.7, 10.0, 10.0]),
                    ([-10.0, -10.0, -10.0], [-4.8, 10.0, 10.0]),
                ],
                depth(0.3),
            ),
        ]);
        // Fused walls that fill a cube between them hold it, though neither wall does alone, and
        // it slides out past the far one.
        let fill = blocks_mesh(&[
            ([-10.0, -10.0, -10.0], [2.0, 10.0, 10.0]),
            ([-1.0, -10.0, -10.0], [10.0, 10.0, 10.0]),
        ]);
        let body = obb_of(cube.0, cube.1, &here());
        assert_eq!(reach(&body, &case_of(&fill)), Some(Got::Inside));
        let slide = super::depth(&body, &case_of(&fill));
        assert!((slide - 15.0).abs() < 1e-3, "{slide}");
    }

    /// A box turned so that its face across `normal`, a unit direction, lies at `at` along it
    /// and the box runs 60 mm back from that face.
    /// A cube of half size `half`, turned so its first axis is `normal`, with its face out that
    /// way at `at` along it. Its second axis is square to `normal` and `side`. `flip` draws each
    /// face's two triangles across its other diagonal.
    fn wall(normal: [f64; 3], at: f64, half: f64, side: [f64; 3], flip: bool) -> Vec<Tri> {
        let across = unit(cross(normal, side));
        let up = cross(normal, across);
        let centre = normal.map(|component| component * (at - half));
        let tris = turned(centre, [normal, across, up], [half; 3]);
        if !flip {
            return tris;
        }
        tris.chunks(2)
            .flat_map(|pair| {
                let [a, b, c] = pair[0].p;
                let d = pair[1].p[2];
                [Tri { p: [a, b, d] }, Tri { p: [b, c, d] }]
            })
            .collect()
    }

    fn unit(v: [f64; 3]) -> [f64; 3] {
        let len = dot(v, v).sqrt();
        v.map(|component| component / len)
    }

    #[test]
    fn two_turned_solids_that_overlap_are_not_checked() {
        let r = FRAC_1_SQRT_2;
        let (a, b) = ([r, r, 0.0], [0.0, r, r]);
        let z = [0.0, 0.0, 1.0];
        let y = [0.0, 1.0, 0.0];
        for (sum, half, sides, flip) in [(6.0, 30.0, [z, z], false), (9.0, 8.0, [y, y], true)] {
            let both = [
                wall(a, sum * r, half, sides[0], false),
                wall(b, sum * r, half, sides[1], flip),
            ];
            assert_eq!(solids(&both.concat()).err(), Some(Flaw::Meet));
            assert_eq!(
                scene_of(
                    &mesh_glb(&both),
                    &block(),
                    Some(&body_glb([-5.0; 3], [5.0; 3]))
                ),
                vec![MEET.to_string()]
            );
        }
    }

    const MEET: &str =
        "scene.fit_unchecked: `case`'s solids touch or overlap, so its fit is not checked";

    /// The lint lines of a case of `tris` around a body from `min` to `max`.
    fn body_in(tris: Vec<Tri>, min: [f64; 3], max: [f64; 3]) -> Vec<String> {
        scene_of(&mesh_glb(&[tris]), &block(), Some(&body_glb(min, max)))
    }

    #[test]
    fn a_hollow_is_the_hollow_of_the_shell_around_it() {
        let mut tris = hollow(([-30.0; 3], [30.0; 3]), ([-10.0; 3], [10.0; 3]));
        // A solid island in the hollow, apart from its walls.
        tris.extend(solid([-8.0, -3.0, -3.0], [0.0, 3.0, 3.0]));
        let case = case_of(&tris);
        let clear = obb_of([2.0, -2.0, -2.0], [8.0, 2.0, 2.0], &here());
        assert_eq!(reach(&clear, &case), None);
        let held = obb_of([-7.0, -2.0, -2.0], [-1.0, 2.0, 2.0], &here());
        assert_eq!(reach(&held, &case), Some(Got::Inside));
        let wall = obb_of([-25.0, -2.0, -2.0], [-15.0, 2.0, 2.0], &here());
        assert_eq!(reach(&wall, &case), Some(Got::Inside));
        // An island that runs into the hollow's wall meets it.
        let mut boss = hollow(([-30.0; 3], [30.0; 3]), ([-10.0; 3], [10.0; 3]));
        boss.extend(solid([-12.0, -3.0, -3.0], [0.0, 3.0, 3.0]));
        assert_eq!(solids(&boss).err(), Some(Flaw::Meet));
        // A hollow in the island is a hollow again.
        let mut nested = tris.clone();
        nested.extend(reversed(&solid([-6.0, -1.0, -1.0], [-2.0, 1.0, 1.0])));
        let case = case_of(&nested);
        let void = obb_of([-5.0, -0.5, -0.5], [-3.0, 0.5, 0.5], &here());
        assert_eq!(reach(&void, &case), None);
    }

    /// Every flaw a printed case can have, each a case of a separate check that once read it
    /// as solids, now says it is not checked and gives no other line. The same shapes fused into
    /// one solid get the exact answer.
    #[test]
    fn a_case_that_is_not_a_set_of_solids_is_not_checked() {
        let unchecked = |why: &str| {
            vec![format!(
                "scene.fit_unchecked: `case`{why}, so its fit is not checked"
            )]
        };
        // A hollow box beside a smaller cup whose walls pass through the hollow's walls, with a
        // body in the hollow's empty air.
        let mut stolen = hollow(([-30.0; 3], [30.0; 3]), ([-20.0; 3], [20.0; 3]));
        stolen.extend(blocks_mesh(&[
            ([-22.0, -22.0, -22.0], [22.0, 22.0, -10.0]),
            ([-22.0, -22.0, -10.0], [-18.0, 22.0, 22.0]),
            ([18.0, -22.0, -10.0], [22.0, 22.0, 22.0]),
            ([-18.0, -22.0, -10.0], [18.0, -18.0, 22.0]),
            ([-18.0, 18.0, -10.0], [18.0, 22.0, 22.0]),
        ]));
        assert_eq!(
            body_in(stolen, [-5.0, -5.0, 2.0], [5.0, 5.0, 12.0]),
            vec![MEET.to_string()]
        );
        // A hollow box sharing a face with a box beside it.
        let mut shared = hollow(([-20.0; 3], [20.0; 3]), ([-10.0; 3], [10.0; 3]));
        shared.extend(solid([20.0, -20.0, -20.0], [40.0, 20.0, 20.0]));
        assert!(matches!(solids(&shared), Err(Flaw::Shared(_))));
        let lines = body_in(shared, [-4.0; 3], [4.0; 3]);
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(
            lines[0].contains("more than two faces run along"),
            "{lines:#?}"
        );
        // Fused, the cavity is empty air and the box beside is solid.
        let fused = blocks_mesh(&[
            ([-20.0, -20.0, -20.0], [40.0, 20.0, -10.0]),
            ([-20.0, -20.0, 10.0], [40.0, 20.0, 20.0]),
            ([-20.0, -20.0, -10.0], [40.0, -10.0, 10.0]),
            ([-20.0, 10.0, -10.0], [40.0, 20.0, 10.0]),
            ([-20.0, -10.0, -10.0], [-10.0, 10.0, 10.0]),
            ([10.0, -10.0, -10.0], [40.0, 10.0, 10.0]),
        ]);
        assert_eq!(
            body_in(fused.clone(), [-4.0; 3], [4.0; 3]),
            Vec::<String>::new()
        );
        assert_eq!(
            body_in(fused, [25.0, -4.0, -4.0], [33.0, 4.0, 4.0]),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
        // A hollow box with a crack in its outer shell.
        let mut cracked = hollow(([-30.0; 3], [30.0; 3]), ([-20.0; 3], [20.0; 3]));
        cracked.remove(0);
        assert_eq!(
            body_in(cracked, [-5.0; 3], [5.0; 3]),
            unchecked("'s mesh is open at 3 edges")
        );
        // An L with a box turned inside out across its corner, and a body where both are.
        let mut l_and_out = blocks_mesh(&[
            ([0.0; 3], [10.0, 30.0, 30.0]),
            ([10.0, 0.0, 0.0], [30.0, 30.0, 10.0]),
        ]);
        l_and_out.extend(reversed(&solid([5.0; 3], [25.0; 3])));
        assert_eq!(
            body_in(l_and_out, [6.0; 3], [9.0; 3]),
            vec![MEET.to_string()]
        );
        // A box turned inside out wholly in a solid is a hollow in it.
        let mut pocket = solid([0.0; 3], [30.0; 3]);
        pocket.extend(reversed(&solid([5.0; 3], [25.0; 3])));
        assert_eq!(body_in(pocket, [6.0; 3], [9.0; 3]), Vec::<String>::new());
        // A hollow box with every face turned over.
        let flipped = reversed(&hollow(([-30.0; 3], [30.0; 3]), ([-20.0; 3], [20.0; 3])));
        let inward = unchecked("'s mesh has a shell that faces inward and is no hollow in a solid");
        assert_eq!(body_in(flipped, [-5.0; 3], [5.0; 3]), inward);
        // A box drawn both ways beside a box far off, and a body in the first.
        let mut doubled = solid([200.0; 3], [210.0; 3]);
        doubled.extend(solid([0.0; 3], [10.0; 3]));
        doubled.extend(reversed(&solid([0.0; 3], [10.0; 3])));
        let lines = body_in(doubled, [2.0; 3], [8.0; 3]);
        assert_eq!(lines.len(), 1, "{lines:#?}");
        assert!(
            lines[0].contains("more than two faces run along"),
            "{lines:#?}"
        );
        // Two small boxes far apart are two solids, and a box turned inside out beside one is not.
        let mut specks = solid([0.0; 3], [1.0; 3]);
        specks.extend(solid([200.0; 3], [201.0; 3]));
        assert_eq!(
            body_in(specks.clone(), [0.25; 3], [0.75; 3]),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
        specks.extend(reversed(&solid([100.0; 3], [101.0; 3])));
        assert_eq!(body_in(specks, [0.25; 3], [0.75; 3]), inward);
        // A solid inside another's material.
        let mut within = solid([0.0; 3], [30.0; 3]);
        within.extend(solid([5.0; 3], [25.0; 3]));
        assert_eq!(
            body_in(within, [6.0; 3], [9.0; 3]),
            unchecked(" has a solid inside another solid")
        );
        // A closed shell of two faces drawn on one another encloses nothing.
        let mut flat = solid([0.0; 3], [10.0; 3]);
        let sheet = [[50.0, 0.0, 0.0], [60.0, 0.0, 0.0], [50.0, 10.0, 0.0]];
        flat.push(Tri { p: sheet });
        flat.push(Tri {
            p: [sheet[0], sheet[2], sheet[1]],
        });
        assert_eq!(
            body_in(flat, [2.0; 3], [8.0; 3]),
            unchecked("'s mesh has a shell that encloses no volume")
        );
    }

    /// The face of four corners as two triangles, each turned so it faces along `out`.
    fn quad(corners: [[f64; 3]; 4], out: [f64; 3]) -> [Tri; 2] {
        let [a, b, c, d] = corners;
        let facing = |p: [[f64; 3]; 3]| {
            let normal = cross(sub(p[1], p[0]), sub(p[2], p[0]));
            if dot(normal, out) < 0.0 {
                Tri {
                    p: [p[0], p[2], p[1]],
                }
            } else {
                Tri { p }
            }
        };
        [facing([a, b, c]), facing([a, c, d])]
    }

    /// A 30 mm cube with a square pocket 10 mm across sunk from its +X face down to
    /// `x = bottom`. Below `x = 0` the pocket runs out through the cube's -X face, which stays
    /// whole, so the one shell crosses itself.
    fn pocketed(bottom: f64) -> Vec<Tri> {
        let mut tris = Vec::new();
        let x = [1.0, 0.0, 0.0];
        let y = [0.0, 1.0, 0.0];
        let z = [0.0, 0.0, 1.0];
        let minus = |v: [f64; 3]| v.map(|component| -component);
        let plain = [
            (
                [
                    [0.0, 0.0, 0.0],
                    [0.0, 30.0, 0.0],
                    [0.0, 30.0, 30.0],
                    [0.0, 0.0, 30.0],
                ],
                minus(x),
            ),
            (
                [
                    [0.0, 0.0, 0.0],
                    [30.0, 0.0, 0.0],
                    [30.0, 0.0, 30.0],
                    [0.0, 0.0, 30.0],
                ],
                minus(y),
            ),
            (
                [
                    [0.0, 30.0, 0.0],
                    [30.0, 30.0, 0.0],
                    [30.0, 30.0, 30.0],
                    [0.0, 30.0, 30.0],
                ],
                y,
            ),
            (
                [
                    [0.0, 0.0, 0.0],
                    [30.0, 0.0, 0.0],
                    [30.0, 30.0, 0.0],
                    [0.0, 30.0, 0.0],
                ],
                minus(z),
            ),
            (
                [
                    [0.0, 0.0, 30.0],
                    [30.0, 0.0, 30.0],
                    [30.0, 30.0, 30.0],
                    [0.0, 30.0, 30.0],
                ],
                z,
            ),
        ];
        for (corners, out) in plain {
            tris.extend(quad(corners, out));
        }
        let ring = |a: f64, b: f64| [30.0, a, b];
        let outer = [
            ring(0.0, 0.0),
            ring(30.0, 0.0),
            ring(30.0, 30.0),
            ring(0.0, 30.0),
        ];
        let inner = [
            ring(10.0, 10.0),
            ring(20.0, 10.0),
            ring(20.0, 20.0),
            ring(10.0, 20.0),
        ];
        for k in 0..4 {
            tris.extend(quad(
                [outer[k], outer[(k + 1) % 4], inner[(k + 1) % 4], inner[k]],
                x,
            ));
        }
        let at = |x: f64, a: f64, b: f64| [x, a, b];
        let walls = [
            (
                [
                    at(bottom, 10.0, 10.0),
                    at(30.0, 10.0, 10.0),
                    at(30.0, 10.0, 20.0),
                    at(bottom, 10.0, 20.0),
                ],
                y,
            ),
            (
                [
                    at(bottom, 20.0, 10.0),
                    at(30.0, 20.0, 10.0),
                    at(30.0, 20.0, 20.0),
                    at(bottom, 20.0, 20.0),
                ],
                minus(y),
            ),
            (
                [
                    at(bottom, 10.0, 10.0),
                    at(30.0, 10.0, 10.0),
                    at(30.0, 20.0, 10.0),
                    at(bottom, 20.0, 10.0),
                ],
                z,
            ),
            (
                [
                    at(bottom, 10.0, 20.0),
                    at(30.0, 10.0, 20.0),
                    at(30.0, 20.0, 20.0),
                    at(bottom, 20.0, 20.0),
                ],
                minus(z),
            ),
            (
                [
                    at(bottom, 10.0, 10.0),
                    at(bottom, 20.0, 10.0),
                    at(bottom, 20.0, 20.0),
                    at(bottom, 10.0, 20.0),
                ],
                x,
            ),
        ];
        for (corners, out) in walls {
            tris.extend(quad(corners, out));
        }
        tris
    }

    #[test]
    fn a_solid_whose_surface_crosses_itself_is_not_checked() {
        assert!(solids(&pocketed(5.0)).is_ok());
        assert!(solids(&pocketed(1e-9)).is_ok());
        // A pocket pushed out through the far face, and one whose floor lies on that face.
        assert_eq!(solids(&pocketed(-10.0)).err(), Some(Flaw::Crosses));
        assert_eq!(solids(&pocketed(0.0)).err(), Some(Flaw::Crosses));
        // A body in the empty air the pushed-out pocket runs through.
        assert_eq!(
            body_in(pocketed(-10.0), [-8.0, 12.0, 12.0], [-2.0, 18.0, 18.0]),
            vec![
                "scene.fit_unchecked: `case`'s mesh has a solid whose surface crosses or touches itself, so its fit is not checked"
                    .to_string()
            ]
        );
        assert_eq!(
            body_in(pocketed(5.0), [6.0, 12.0, 12.0], [25.0, 18.0, 18.0]),
            Vec::<String>::new()
        );
    }

    /// `tris` listed from a triangle with `corner`, that corner first.
    fn led_by(tris: &[Tri], corner: [f64; 3]) -> Vec<Tri> {
        let at = tris
            .iter()
            .position(|tri| tri.p.contains(&corner))
            .expect("a triangle has the corner");
        let mut out = tris.to_vec();
        out.swap(0, at);
        while out[0].p[0] != corner {
            let [a, b, c] = out[0].p;
            out[0].p = [b, c, a];
        }
        out
    }

    /// What the exact tests decide on shapes where a rounding would decide otherwise: a corner
    /// a rounding error off on some faces, a surface that crosses itself or only touches itself,
    /// a sliver under a bar far off, and a box a hair inside another.
    #[test]
    fn the_fit_check_of_a_shape_has_the_same_answer_on_every_target() {
        let clean = solid([0.0; 3], [10.0; 3]);
        let body = obb_of([-1.0, 2.0, -1.0], [1.0, 4.0, 1.0], &here());
        let want = reach(&body, &case_of(&clean));
        assert_eq!(reach(&body, &case_of(&lifted(&clean))), want);
        assert_eq!(solids(&pocketed(-10.0)).err(), Some(Flaw::Crosses));
        assert_eq!(solids(&pocketed(0.0)).err(), Some(Flaw::Crosses));
        assert_eq!(solids(&pocketed(1e-9)).err(), None);
        let mut nested = solid([-10.0; 3], [10.0; 3]);
        nested.extend(reversed(&led_by(
            &solid([-5.0; 3], [10.0 - 1e-12, 5.0, 5.0]),
            [10.0 - 1e-12, -5.0, -5.0],
        )));
        assert_eq!(solids(&nested).err(), None);
        let case = case_of(&nested);
        assert!(inside([10.0 - 5e-13, 0.0, 0.0], &case.mesh));
        assert!(!inside([10.0 - 2e-12, 0.0, 0.0], &case.mesh));
        assert!(!inside([10.0 - 1e-12, 0.0, 0.0], &case.mesh));
    }

    #[test]
    fn a_shell_a_hair_inside_another_is_inside_it() {
        let outer = solid([-10.0; 3], [10.0; 3]);
        for gap in [1e-12, 1e-10, 2e-9, 1e-6, 1.0] {
            // A box with its +X face `gap` short of the outer box's, listed from a corner on it.
            let face = 10.0 - gap;
            let inner = led_by(&solid([-5.0; 3], [face, 5.0, 5.0]), [face, -5.0, -5.0]);
            let with = |more: &[Tri]| {
                let mut tris = outer.clone();
                tris.extend_from_slice(more);
                solids(&tris).err()
            };
            assert_eq!(with(&inner), Some(Flaw::Within), "{gap}");
            assert_eq!(with(&reversed(&inner)), None, "{gap}");
            // A box turned inside out in a hollow is no hollow.
            let mut hollowed = reversed(&solid([-8.0; 3], [8.0; 3]));
            let face = 8.0 - gap;
            hollowed.extend(reversed(&led_by(
                &solid([-5.0; 3], [face, 5.0, 5.0]),
                [face, -5.0, -5.0],
            )));
            assert_eq!(with(&hollowed), Some(Flaw::Inward), "{gap}");
        }
    }

    #[test]
    fn a_sliver_far_from_another_solid_does_not_meet_it() {
        for h in [1e-12, 2e-12, 5e-12, 1e-11, 5e-11] {
            // A 1 mm cube whose top is cut into four triangles about a corner `h` from its edge,
            // so one of them is a sliver.
            let mut tris = solid([0.0; 3], [1.0; 3]);
            let up = [0.0, 0.0, 1.0];
            let [a, b, c, d] = [
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 1.0],
                [1.0, 1.0, 1.0],
                [0.0, 1.0, 1.0],
            ];
            let m = [0.5, h, 1.0];
            let top: Vec<Tri> = [[a, b, m], [b, c, m], [c, d, m], [d, a, m]]
                .into_iter()
                .map(|p| quad([p[0], p[1], p[2], p[2]], up)[0])
                .collect();
            tris.splice(2..4, top);
            assert!(!no_area(&tris[2].p), "{h}");
            // A bar along the cube's diagonal whose long edge passes 10.1 mm over the sliver, so
            // its faces' bounds take in the cube.
            let along = unit([1.0, 1.0, 1.0]);
            let across = unit([1.0, -1.0, 0.0]);
            let axes = [along, across, cross(along, across)];
            let bar = |z: f64| {
                let centre = [0, 1, 2].map(|k| [0.5, 0.0, z][k] + 0.1 * (axes[1][k] + axes[2][k]));
                turned(centre, axes, [30.0, 0.1, 0.1])
            };
            tris.extend(bar(11.1));
            assert_eq!(solids(&tris).err(), None, "{h}");
            // Lowered onto the top, it meets it.
            tris.truncate(14);
            tris.extend(bar(1.0));
            assert_eq!(solids(&tris).err(), Some(Flaw::Meet), "{h}");
        }
    }

    #[test]
    fn a_mesh_with_no_face_left_is_not_checked() {
        let cube = solid([0.0; 3], [10.0; 3]);
        let points: Vec<Tri> = cube.iter().map(|tri| Tri { p: [tri.p[0]; 3] }).collect();
        assert_eq!(solids(&points).err(), Some(Flaw::Empty));
        let lines: Vec<Tri> = cube
            .iter()
            .map(|tri| Tri {
                p: [[0.0; 3], [1.0, 2.0, 3.0], [2.0, 4.0, 6.0]].map(|step| add(tri.p[0], step)),
            })
            .collect();
        assert_eq!(solids(&lines).err(), Some(Flaw::Empty));
        // A node that scales its mesh to nothing.
        let body = body_glb([-5.0; 3], [5.0; 3]);
        let empty = vec![
            "scene.fit_unchecked: `case`'s mesh has no face with area, so its fit is not checked"
                .to_string(),
        ];
        for scale in [[0.0; 3], [1.0, 0.0, 0.0]] {
            let glb = glb_with_root(
                &[solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0])],
                serde_json::json!({ "rotation": TURN, "children": [2] }),
                &[serde_json::json!({ "mesh": 0, "scale": scale })],
            );
            assert_eq!(scene_of(&glb, &block(), Some(&body)), empty);
        }
    }

    fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
    }

    /// `tris` with each corner on `z = 0` lifted by a rounding error on every other face, as an
    /// exporter that writes each face on its own writes them.
    fn lifted(tris: &[Tri]) -> Vec<Tri> {
        tris.iter()
            .enumerate()
            .map(|(at, tri)| Tri {
                p: tri.p.map(|point| {
                    if point[2] == 0.0 && at / 2 % 2 == 1 {
                        [
                            point[0],
                            point[1],
                            1.1102230246251565e-16 * (1 + at % 3) as f64,
                        ]
                    } else {
                        point
                    }
                }),
            })
            .collect()
    }

    #[test]
    fn corners_a_rounding_error_apart_are_one_corner() {
        // A plate and a boss fused on z = 0 and exported by Open Cascade one face at a time.
        let glb = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/mechanics/fused/boss-on-plate.glb"),
        )
        .expect("read the fixture");
        let shape = mesh_triangles(&glb).expect("the GLB reads");
        assert_eq!(solids(&shape.tris).err(), None);
        assert_eq!(
            scene_of(
                &glb,
                &block(),
                Some(&body_glb([-4.0, -4.0, -1.5], [4.0, 4.0, -0.5]))
            ),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
        assert_eq!(
            scene_of(
                &glb,
                &block(),
                Some(&body_glb([3.0, 3.0, 0.5], [4.0, 4.0, 1.5]))
            ),
            Vec::<String>::new()
        );
        // The same, by hand, in either order, gives the depth of the box drawn cleanly.
        let clean = solid([0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
        let noisy = lifted(&clean);
        let mut backwards = noisy.clone();
        backwards.reverse();
        let body = obb_of([-1.0, 2.0, -1.0], [1.0, 4.0, 1.0], &here());
        let want = reach(&body, &case_of(&clean));
        assert!(matches!(want, Some(Got::Depth(_))), "{want:?}");
        assert_eq!(reach(&body, &case_of(&noisy)), want);
        assert_eq!(reach(&body, &case_of(&backwards)), want);
        // Two boxes 0.001 mm apart stay two solids. Closer than the weld, they share corners.
        for (gap, flaw) in [(1e-3, None), (1e-6, Some(Flaw::Shared(5)))] {
            let mut two = clean.clone();
            two.extend(solid([10.0 + gap, 0.0, 0.0], [20.0, 10.0, 10.0]));
            assert_eq!(solids(&two).err(), flaw, "{gap}");
        }
    }

    /// `tris` turned over in X, each face still turning counterclockwise seen from outside.
    fn mirrored_x(tris: &[Tri]) -> Vec<Tri> {
        tris.iter()
            .map(|tri| {
                let p = tri.p.map(|[x, y, z]| [-x, y, z]);
                Tri {
                    p: [p[0], p[2], p[1]],
                }
            })
            .collect()
    }

    #[test]
    fn corners_weld_by_how_far_each_is_from_another_whichever_way_the_mesh_faces() {
        // A mesh 200 mm wide whose X span is half a weld past a whole number of welds, so that
        // turning it over in X moves every corner half a weld across the cubes the weld looks
        // in. Near the middle, a corner and its copy lifted off z = 0 by a rounding error, a
        // corner 0.9 of a weld from them, and one 1.45 welds from all three.
        let w = 200.0 * WELD;
        let span = 100.0 + 0.5 * w;
        let at = (50.0 / w).floor() * w;
        let one = [at + 0.05 * w, at + 0.95 * w, 0.0];
        let lifted = [one[0], one[1], 1e-16];
        let two = [at + 0.95 * w, at + 0.05 * w, 0.0];
        let far = [at + 1.5 * w, at + 1.5 * w, 0.0];
        let tris = vec![
            Tri {
                p: [[0.0; 3], [span, 0.0, 0.0], [0.0, 200.0, 0.0]],
            },
            Tri {
                p: [[0.0; 3], [0.0, 0.0, 100.0], one],
            },
            Tri {
                p: [lifted, two, far],
            },
        ];
        let turned: Vec<Tri> = tris
            .iter()
            .map(|tri| Tri {
                p: tri.p.map(|[x, y, z]| [-x, y, z]),
            })
            .collect();
        for tris in [tris, turned] {
            let (_, vertex) = welded(&tris);
            assert_eq!(vertex[1][2], vertex[2][0], "the lifted copy is its corner");
            assert_eq!(
                vertex[2][0], vertex[2][1],
                "0.9 of a weld apart is one corner"
            );
            assert_ne!(
                vertex[2][0], vertex[2][2],
                "1.45 welds from each is its own"
            );
        }
        // Three boxes with corners at those three points, between two that set the mesh's
        // bounds, are the same set of solids or the same flaw however they face and whatever
        // order they come in.
        let mut boxes = solid([0.0; 3], [10.0; 3]);
        boxes.extend(solid([span - 10.0, 190.0, 0.0], [span, 200.0, 10.0]));
        boxes.extend(solid(
            [one[0] - 5.0, one[1], 0.0],
            [one[0], one[1] + 5.0, 5.0],
        ));
        boxes.extend(solid(
            [two[0], two[1] - 5.0, 0.0],
            [two[0] + 5.0, two[1], 5.0],
        ));
        boxes.extend(solid(far, [far[0] + 5.0, far[1] + 5.0, 5.0]));
        let want = solids(&boxes).err();
        let mut backwards = boxes.clone();
        backwards.reverse();
        assert_eq!(solids(&mirrored_x(&boxes)).err(), want);
        assert_eq!(solids(&backwards).err(), want);
        assert_eq!(solids(&mirrored_x(&backwards)).err(), want);
    }

    #[test]
    fn two_walls_that_overlap_are_not_checked_and_fused_leave_a_graze_quiet() {
        // A 0.08 mm cube and a 0.04 mm speck grazed 0.045 and 0.035 mm from two sides.
        for (half, graze) in [(0.04, 0.045), (0.02, 0.035)] {
            let face = -half + graze;
            let blocks = [
                ([-5.0, -5.0, -5.0], [face, 5.0, 5.0]),
                ([-6.0, -6.0, -6.0], [6.0, face, 6.0]),
            ];
            let apart: Vec<Tri> = blocks.iter().flat_map(|(lo, hi)| solid(*lo, *hi)).collect();
            assert_eq!(
                body_in(apart, [-half; 3], [half; 3]),
                vec![MEET.to_string()]
            );
            assert_eq!(
                body_in(blocks_mesh(&blocks), [-half; 3], [half; 3]),
                Vec::<String>::new()
            );
            let room = part(
                "block",
                &format!(
                    r#""keepouts": {{ "tiny": {{ "box": [[{0}, {0}, {0}], [{1}, {1}, {1}]] }} }}"#,
                    -half, half
                ),
            );
            assert_eq!(
                scene_of(&mesh_glb(&[blocks_mesh(&blocks)]), &room, None),
                Vec::<String>::new()
            );
        }
    }

    #[test]
    fn a_body_across_two_halves_of_a_solid_is_inside_once_they_are_fused() {
        let halves = [
            ([-50.0; 3], [0.001, 50.0, 50.0]),
            ([-0.001, -50.0, -50.0], [50.0, 50.0, 50.0]),
        ];
        let apart: Vec<Tri> = halves.iter().flat_map(|(lo, hi)| solid(*lo, *hi)).collect();
        assert_eq!(body_in(apart, [-5.0; 3], [5.0; 3]), vec![MEET.to_string()]);
        let touching = [
            ([-50.0; 3], [0.0, 50.0, 50.0]),
            ([0.0, -50.0, -50.0], [50.0, 50.0, 50.0]),
        ];
        let apart: Vec<Tri> = touching
            .iter()
            .flat_map(|(lo, hi)| solid(*lo, *hi))
            .collect();
        assert!(solids(&apart).is_err());
        let fused = blocks_mesh(&halves);
        assert_eq!(
            body_in(fused.clone(), [-5.0; 3], [5.0; 3]),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
        let body = obb_of([-5.0; 3], [5.0; 3], &here());
        let slide = super::depth(&body, &case_of(&fused));
        assert!((slide - 55.0).abs() < 1e-3, "{slide}");
        let skin = obb_of([-5.0, -5.0, -0.04], [5.0, 5.0, 0.04], &here());
        assert_eq!(reach(&skin, &case_of(&fused)), Some(Got::Inside));
        let slide = super::depth(&skin, &case_of(&fused));
        assert!((slide - 50.04).abs() < 1e-3, "{slide}");
    }

    #[test]
    fn a_body_that_sticks_out_of_the_solid_is_as_deep_as_the_pull_that_frees_it() {
        let body = ([0.0; 3], [10.0; 3]);
        let through = |x: f64| [([-5.0, -5.0, -5.0], [x, 15.0, 15.0])];
        check(&[
            of_blocks("0.03 mm out", body, &through(9.97), depth(9.97)),
            of_blocks("0.06 mm out", body, &through(9.94), depth(9.94)),
            of_blocks("none out", body, &through(10.0), Some(Got::Inside)),
            of_blocks(
                "inside",
                ([2.0; 3], [8.0; 3]),
                &[([0.0; 3], [10.0; 3])],
                Some(Got::Inside),
            ),
            of_blocks(
                "a 0.1 mm cube 0.02 mm out",
                ([0.0; 3], [0.1; 3]),
                &[([-5.0; 3], [0.08, 5.0, 5.0])],
                depth(0.08),
            ),
        ]);
        let line = |x: f64| {
            scene_of(
                &mesh_glb(&[blocks_mesh(&through(x))]),
                &block(),
                Some(&body_glb([0.0; 3], [10.0; 3])),
            )
        };
        assert_eq!(
            line(9.97),
            vec!["scene.fit: `block` cuts 10.0 mm into `case`".to_string()]
        );
        assert_eq!(
            line(9.94),
            vec!["scene.fit: `block` cuts 9.9 mm into `case`".to_string()]
        );
        assert_eq!(
            line(10.0),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
    }

    #[test]
    fn a_triangle_with_no_area_bounds_nothing() {
        let body = obb_of([-5.0; 3], [5.0; 3], &here());
        let with_line = |wall: f64, line: [[f64; 3]; 3]| {
            let mut tris = solid([wall, -10.0, -10.0], [10.0, 10.0, 10.0]);
            tris.push(Tri { p: line });
            reach(&body, &case_of(&tris))
        };
        let in_air = [[-3.0, -1.0, 2.0], [-2.0, 0.0, 2.5], [-1.0, 1.0, 3.0]];
        let at_middle = [[-1.0, 0.0, 0.0], [0.0, 0.0, 0.0], [1.0, 0.0, 0.0]];
        assert_eq!(with_line(5.0, in_air), None);
        assert_eq!(with_line(5.0, at_middle), None);
        let cut = with_line(4.5, at_middle);
        assert!(same(cut, depth(0.5)), "{cut:?}");
    }

    #[test]
    fn a_wall_drawn_in_strips_thinner_than_a_seam_is_still_a_wall() {
        // A closed wall 0.2 mm tall whose four sides are strips 8e-5 mm high.
        let strip = 8e-5;
        let (x0, x1, y0, y1) = (0.0, 2.0, -5.0, 5.0);
        let levels = 2500;
        let at = |level: usize| level as f64 * strip;
        let corners = [[x0, y0], [x1, y0], [x1, y1], [x0, y1]];
        let mut tris = Vec::new();
        for level in 0..levels {
            let (z0, z1) = (at(level), at(level + 1));
            for side in 0..4 {
                let [a, b] = [corners[side], corners[(side + 1) % 4]];
                tris.push(Tri {
                    p: [[a[0], a[1], z0], [b[0], b[1], z0], [b[0], b[1], z1]],
                });
                tris.push(Tri {
                    p: [[a[0], a[1], z0], [b[0], b[1], z1], [a[0], a[1], z1]],
                });
            }
        }
        let top = at(levels);
        let [a, b, c, d] = corners;
        for (z, flip) in [(0.0, true), (top, false)] {
            let quad = [
                [a[0], a[1], z],
                [b[0], b[1], z],
                [c[0], c[1], z],
                [d[0], d[1], z],
            ];
            let (p, q) = ([quad[0], quad[1], quad[2]], [quad[0], quad[2], quad[3]]);
            for tri in [p, q] {
                tris.push(Tri {
                    p: if flip { [tri[0], tri[2], tri[1]] } else { tri },
                });
            }
        }
        assert!(solids(&tris).is_ok());
        let body = obb_of([-5.0, -2.0, 0.02], [0.1, 2.0, 0.18], &here());
        let got = reach(&body, &case_of(&tris));
        assert!(same(got, depth(0.1)), "{got:?}");
    }

    #[test]
    fn a_keepout_behind_a_wall_names_the_face_to_cut_back_from() {
        // A window 40 mm deep in front of a display's face, and a 2 mm wall 0.5 mm off that face
        // whose opening stops `short` mm in from each end of the window.
        let room = part(
            "block",
            r#""keepouts": { "window": { "box": [[-64, -16, 0], [64, 16, 40]] } }"#,
        );
        let wall = |open: f64| {
            mesh_glb(&[blocks_mesh(&[
                ([-90.0, -40.0, 0.5], [-open, 40.0, 2.5]),
                ([open, -40.0, 0.5], [90.0, 40.0, 2.5]),
                ([-open, -40.0, 0.5], [open, -16.0, 2.5]),
                ([-open, 16.0, 0.5], [open, 40.0, 2.5]),
            ])])
        };
        let line = "scene.keepout: `case` reaches 2.5 mm in from the -Z face of `block`'s keepout `window`";
        assert_eq!(scene_of(&wall(59.0), &room, None), vec![line.to_string()]);
        // Widening the opening by the depth leaves the wall in the window at the same depth.
        assert_eq!(scene_of(&wall(61.5), &room, None), vec![line.to_string()]);
        // Cutting the wall back 2.5 mm from that face, here its whole width in the window, clears.
        assert_eq!(scene_of(&wall(64.0), &room, None), Vec::<String>::new());
        let solid_wall = mesh_glb(&[solid([-90.0, -40.0, 0.5], [90.0, 40.0, 2.5])]);
        assert_eq!(scene_of(&solid_wall, &room, None), vec![line.to_string()]);
    }

    #[test]
    fn a_single_solid_l_reaches_as_far_as_its_two_blocks() {
        // The L's outline across X and Z, run along Y, with its two caps cut into four
        // triangles each.
        let outline = [
            [-5.0, -5.0],
            [15.0, -5.0],
            [15.0, 0.2],
            [0.2, 0.2],
            [0.2, 15.0],
            [-5.0, 15.0],
        ];
        let at = |[x, z]: [f64; 2], y: f64| [x, y, z];
        let mut tris = Vec::new();
        for (index, &a) in outline.iter().enumerate() {
            let b = outline[(index + 1) % outline.len()];
            tris.push(Tri {
                p: [at(a, -5.0), at(b, 15.0), at(b, -5.0)],
            });
            tris.push(Tri {
                p: [at(a, -5.0), at(a, 15.0), at(b, 15.0)],
            });
        }
        for [i, j, k] in [[0, 1, 2], [0, 2, 3], [0, 3, 5], [3, 4, 5]] {
            let [a, b, c] = [outline[i], outline[j], outline[k]];
            tris.push(Tri {
                p: [at(a, -5.0), at(b, -5.0), at(c, -5.0)],
            });
            tris.push(Tri {
                p: [at(a, 15.0), at(c, 15.0), at(b, 15.0)],
            });
        }
        assert!(solids(&tris).is_ok());
        check(&[Clashing {
            what: "one closed L 0.2 mm into two faces of a cube",
            body: ([0.0; 3], [10.0; 3]),
            tris,
            blocks: vec![
                ([-5.0, -5.0, -5.0], [0.2, 15.0, 15.0]),
                ([-5.0, -5.0, -5.0], [15.0, 15.0, 0.2]),
            ],
            want: depth(0.2),
        }]);
    }

    #[test]
    fn a_rod_across_a_cube_from_corner_to_corner_is_not_the_cube_filled() {
        let third = 1.0 / 3.0_f64.sqrt();
        let along = [third; 3];
        let across = [FRAC_1_SQRT_2, -FRAC_1_SQRT_2, 0.0];
        let up = [1.0, 1.0, -2.0].map(|v: f64| v / 6.0_f64.sqrt());
        let body = obb_of([0.0; 3], [20.0; 3], &here());
        // The cube's middle is in the rod, so the depth runs past the middle until a cube
        // about it pokes out of the rod: 10 + 0.2 / (4 / sqrt(6)) mm.
        for (off, want) in [(0.0, 10.122_474), (2.0, 8.897_730)] {
            let centre = [0, 1, 2].map(|k| 10.0 + up[k] * off);
            let rod = turned(centre, [along, across, up], [20.0, 0.2, 0.2]);
            let got = reach(&body, &case_of(&rod));
            assert!(
                same(got, depth(want)),
                "{off} mm off the middle: {got:?}, want {want}"
            );
        }
    }

    #[test]
    fn a_clash_says_how_deep_it_is_in_its_line() {
        let walls_and = |rod: Block| {
            mesh_glb(&[blocks_mesh(&[
                ([-2.0, -2.0, -2.0], [2.0, 14.0, 14.0]),
                ([22.0, -2.0, -2.0], [26.0, 14.0, 14.0]),
                rod,
            ])])
        };
        let body = body_glb([0.0; 3], [24.0, 12.0, 12.0]);
        assert_eq!(
            scene_of(
                &walls_and(([2.0, 5.0, 5.0], [22.0, 7.0, 7.0])),
                &block(),
                Some(&body)
            ),
            vec!["scene.fit: `block` cuts 7.0 mm into `case`".to_string()]
        );
        let corner = body_glb([10.0, 0.5, 0.5], [14.0, 2.0, 2.0]);
        assert_eq!(
            scene_of(
                &walls_and(([2.0, 5.0, 5.0], [22.0, 7.0, 7.0])),
                &block(),
                Some(&corner)
            ),
            Vec::<String>::new()
        );
        let rod = mesh_glb(&[solid([-30.0, -0.5, -0.5], [30.0, 0.5, 0.5])]);
        let room = part(
            "block",
            r#""keepouts": { "room": { "box": [[-10, -10, -10], [10, 10, 10]] } }"#,
        );
        assert_eq!(
            scene_of(&rod, &room, Some(&body_glb([-10.0; 3], [10.0; 3]))),
            vec![
                "scene.keepout: `case` reaches 10.5 mm in from the +Z face of `block`'s keepout `room`"
                    .to_string(),
                "scene.fit: `block` cuts 10.5 mm into `case`".to_string()
            ]
        );
    }

    /// `groups` in mm, each a child node's mesh under a root `root`, written as a GLB whose
    /// accessors carry their bounds.
    fn glb_with_root(groups: &[Vec<Tri>], root: Value, extra_nodes: &[Value]) -> Vec<u8> {
        let mut bin = Vec::new();
        let mut accessors = Vec::new();
        let mut views = Vec::new();
        let mut meshes = Vec::new();
        for tris in groups {
            let mut min = [f64::INFINITY; 3];
            let mut max = [f64::NEG_INFINITY; 3];
            let pos_at = bin.len();
            for tri in tris {
                for point in tri.p {
                    for k in 0..3 {
                        let metres = (point[k] / 1000.0) as f32;
                        min[k] = min[k].min(f64::from(metres));
                        max[k] = max[k].max(f64::from(metres));
                        bin.extend(metres.to_le_bytes());
                    }
                }
            }
            let pos_len = bin.len() - pos_at;
            let idx_at = bin.len();
            let count = tris.len() * 3;
            for index in 0..count {
                bin.extend(u32::try_from(index).unwrap().to_le_bytes());
            }
            let view = views.len();
            views.push(
                serde_json::json!({ "buffer": 0, "byteOffset": pos_at, "byteLength": pos_len }),
            );
            views.push(
                serde_json::json!({ "buffer": 0, "byteOffset": idx_at, "byteLength": count * 4 }),
            );
            let acc = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": view, "componentType": 5126, "count": count, "type": "VEC3",
                "min": min, "max": max
            }));
            accessors.push(serde_json::json!({
                "bufferView": view + 1, "componentType": 5125, "count": count, "type": "SCALAR"
            }));
            meshes.push(serde_json::json!({
                "primitives": [{ "attributes": { "POSITION": acc }, "indices": acc + 1, "mode": 4 }]
            }));
        }
        let mut nodes = vec![root];
        for mesh in 0..groups.len() {
            nodes.push(serde_json::json!({ "mesh": mesh }));
        }
        nodes.extend(extra_nodes.iter().cloned());
        let json = serde_json::json!({
            "asset": { "version": "2.0" },
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": nodes,
            "meshes": meshes,
            "accessors": accessors,
            "bufferViews": views,
            "buffers": [{ "byteLength": bin.len() }]
        });
        pack(&json, &bin)
    }

    /// A GLB of `json` and its binary chunk `bin`.
    fn pack(json: &Value, bin: &[u8]) -> Vec<u8> {
        let mut json_bytes = serde_json::to_vec(json).unwrap();
        while !json_bytes.len().is_multiple_of(4) {
            json_bytes.push(b' ');
        }
        let total = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(u32::try_from(total).unwrap().to_le_bytes());
        out.extend(u32::try_from(json_bytes.len()).unwrap().to_le_bytes());
        out.extend(b"JSON");
        out.extend(json_bytes);
        out.extend(u32::try_from(bin.len()).unwrap().to_le_bytes());
        out.extend(b"BIN\0");
        out.extend(bin);
        out
    }

    /// The root glTF puts over the part frame, with the meshes `1..=count` under it.
    fn turn_root(count: usize) -> Value {
        serde_json::json!({ "rotation": TURN, "children": (1..=count).collect::<Vec<_>>() })
    }

    fn mesh_glb(groups: &[Vec<Tri>]) -> Vec<u8> {
        glb_with_root(groups, turn_root(groups.len()), &[])
    }

    /// A body box from `min` to `max` mm, as the overlap lint reads accessor bounds.
    fn body_glb(min: [f64; 3], max: [f64; 3]) -> Vec<u8> {
        bodies_glb(&[(min, max)])
    }

    /// One body node for each of `boxes`, in mm.
    fn bodies_glb(boxes: &[Block]) -> Vec<u8> {
        let metres = |point: [f64; 3]| point.map(|component| component / 1000.0);
        let count = boxes.len();
        let mut chunk = serde_json::to_vec(&serde_json::json!({
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": std::iter::once(serde_json::json!({ "rotation": TURN, "children": (1..=count).collect::<Vec<_>>() }))
                .chain((0..count).map(|mesh| serde_json::json!({ "mesh": mesh })))
                .collect::<Vec<_>>(),
            "meshes": (0..count)
                .map(|at| serde_json::json!({ "primitives": [{ "attributes": { "POSITION": at } }] }))
                .collect::<Vec<_>>(),
            "accessors": boxes
                .iter()
                .map(|(min, max)| serde_json::json!({
                    "bufferView": 0,
                    "componentType": 5126,
                    "count": 1,
                    "type": "VEC3",
                    "min": metres(*min),
                    "max": metres(*max)
                }))
                .collect::<Vec<_>>(),
            "bufferViews": [{ "buffer": 0, "byteLength": 12 }]
        }))
        .unwrap();
        while !chunk.len().is_multiple_of(4) {
            chunk.push(b' ');
        }
        let mut out = b"glTF".to_vec();
        out.extend(2u32.to_le_bytes());
        out.extend(u32::try_from(20 + chunk.len()).unwrap().to_le_bytes());
        out.extend(u32::try_from(chunk.len()).unwrap().to_le_bytes());
        out.extend(b"JSON");
        out.extend(chunk);
        out
    }

    fn part(id: &str, extra: &str) -> String {
        format!(
            r#"{{ "format": 13, "part": "{id}", "version": "0.1.0", "title": "{id}", "license": "MIT OR Apache-2.0", {extra} }}"#
        )
    }

    /// Every fit, keepout and overlap line, as `code: message`.
    fn fit_lines(files: &Files, scene: &Path) -> Vec<String> {
        match crate::lint(files, scene) {
            Ok(found) => found
                .into_iter()
                .filter(|d| {
                    matches!(
                        d.code,
                        Code::Lint(Lint::Fit | Lint::FitUnchecked | Lint::Keepout | Lint::Overlap)
                    )
                })
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect(),
            Err(err) => panic!("the scene did not read: {err:#?}"),
        }
    }

    const SUPPLY: &str = r#"{
        "format": 1,
        "pins": { "pos": [1], "neg": [2] },
        "params": { "voltage": { "unit": "V", "required": true, "sets": "/voltage" } },
        "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" } }
    }"#;

    /// A scene of `case`, a `fit: "mesh"` part, and `block`, both at the origin, with a supply
    /// off to the side. `block_glb` is the block's body.
    fn scene_of(case_glb: &[u8], block: &str, block_glb: Option<&[u8]>) -> Vec<String> {
        scene_with(Some(case_glb), block, block_glb)
    }

    /// [`scene_of`], with no GLB beside the case's part file when `case_glb` is `None`.
    fn scene_with(case_glb: Option<&[u8]>, block: &str, block_glb: Option<&[u8]>) -> Vec<String> {
        let scene = r#"{
            "format": 4,
            "parts": {
                "case": { "type": "case" },
                "block": { "type": "block" },
                "supply": { "type": "supply", "voltage": "5" }
            },
            "layout": {
                "case": { "at": [0, 0, 0] },
                "block": { "at": [0, 0, 0] },
                "supply": { "at": [500, 0, 0] }
            },
            "ground": "supply.neg"
        }"#;
        let mut files: Vec<(&str, Vec<u8>)> = vec![
            ("proj/scene.jsonc", scene.as_bytes().to_vec()),
            (
                "proj/parts/case/part.jsonc",
                part("case", r#""fit": "mesh""#).into_bytes(),
            ),
            ("proj/parts/block/part.jsonc", block.as_bytes().to_vec()),
            ("proj/parts/supply/part.jsonc", SUPPLY.as_bytes().to_vec()),
        ];
        if let Some(glb) = case_glb {
            files.push(("proj/parts/case/case.glb", glb.to_vec()));
        }
        if let Some(glb) = block_glb {
            files.push(("proj/parts/block/block.glb", glb.to_vec()));
        }
        fit_lines(&Files::memory(files), Path::new("proj/scene.jsonc"))
    }

    fn block() -> String {
        part("block", "")
    }

    #[test]
    fn a_cut_shows_its_depth_and_a_touch_or_a_graze_does_not() {
        let body = body_glb([0.0; 3], [10.0; 3]);
        let cut = |depth: f64| {
            let wall = solid([10.0 - depth, -5.0, -5.0], [20.0, 15.0, 15.0]);
            scene_of(&mesh_glb(&[wall]), &block(), Some(&body))
        };
        let line = |depth: &str| vec![format!("scene.fit: `block` cuts {depth} mm into `case`")];
        assert_eq!(cut(0.0), Vec::<String>::new());
        assert_eq!(cut(0.04), Vec::<String>::new());
        assert_eq!(cut(0.1), line("0.1"));
        assert_eq!(cut(0.3), line("0.3"));
        assert_eq!(cut(0.5), line("0.5"));
        assert_eq!(cut(2.5), line("2.5"));
    }

    #[test]
    fn a_thin_body_inside_the_case_warns() {
        let slab = mesh_glb(&[solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0])]);
        let body = |thick: f64| body_glb([-15.0, -15.0, -thick / 2.0], [15.0, 15.0, thick / 2.0]);
        for thick in [0.05, 0.2, 0.8] {
            assert_eq!(
                scene_of(&slab, &block(), Some(&body(thick))),
                vec!["scene.fit: `block` is inside `case`'s solid".to_string()],
                "{thick} mm"
            );
        }
    }

    #[test]
    fn a_keepout_is_checked_as_a_volume() {
        let room = part(
            "block",
            r#""keepouts": { "plug": { "box": [[0, 0, 0], [2.54, 50, 18]] } }"#,
        );
        let case =
            |min: [f64; 3], max: [f64; 3]| scene_of(&mesh_glb(&[solid(min, max)]), &room, None);
        let line = |what: &str| {
            vec![format!(
                "scene.keepout: `case` {what} `block`'s keepout `plug`"
            )]
        };
        assert_eq!(case([-5.0, -5.0, -5.0], [10.0, 60.0, 30.0]), line("fills"));
        assert_eq!(
            case([-5.0, -5.0, 0.1], [10.0, 60.0, 30.0]),
            line("reaches 17.9 mm in from the +Z face of")
        );
        assert_eq!(
            case([-5.0, -5.0, -5.0], [1.5, 60.0, 30.0]),
            line("reaches 1.5 mm in from the -X face of")
        );
        assert_eq!(
            case([-5.0, 20.0, 9.0], [1.0, 30.0, 30.0]),
            line("reaches 1.0 mm in from the -X face of")
        );
        assert_eq!(
            case([-5.0, -5.0, -5.0], [0.0, 60.0, 30.0]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_slot_cut_from_both_sides_shows_the_deeper_side() {
        let body = body_glb([0.0, 0.0, 0.0], [1.6, 20.0, 20.0]);
        let walls = mesh_glb(&[
            solid([-5.0, -5.0, -5.0], [0.3, 25.0, 25.0]),
            solid([1.4, -5.0, -5.0], [6.0, 25.0, 25.0]),
        ]);
        assert_eq!(
            scene_of(&walls, &block(), Some(&body)),
            vec!["scene.fit: `block` cuts 0.3 mm into `case`".to_string()]
        );
        let past_middle = mesh_glb(&[
            solid([-5.0, -5.0, -5.0], [1.0, 25.0, 25.0]),
            solid([1.4, -5.0, -5.0], [6.0, 25.0, 25.0]),
        ]);
        assert_eq!(
            scene_of(&past_middle, &block(), Some(&body)),
            vec!["scene.fit: `block` cuts 1.0 mm into `case`".to_string()]
        );
    }

    #[test]
    fn a_keepout_crossed_at_both_ends_is_as_deep_as_its_faces_must_pull_in() {
        let room = part(
            "block",
            r#""keepouts": { "window": { "box": [[0, 0, 0], [40, 20, 10]] } }"#,
        );
        // Two strips of a plate run across the window's ends 2 to 4 mm up its floor, and a
        // boss on one strip stops short of every face. With every face 4 mm in, the floor is
        // over the strips and the end is past the boss.
        let strips = mesh_glb(&[
            blocks_mesh(&[
                ([-5.0, -5.0, 2.0], [5.0, 25.0, 4.0]),
                ([1.0, 5.0, 4.0], [4.0, 8.0, 4.5]),
            ]),
            solid([35.0, -5.0, 2.0], [45.0, 25.0, 4.0]),
        ]);
        assert_eq!(
            scene_of(&strips, &room, None),
            vec![
                "scene.keepout: `case` reaches 4.0 mm in from the -X and -Z faces of `block`'s keepout `window`".to_string()
            ]
        );
    }

    #[test]
    fn a_part_in_a_printed_case_is_not_an_overlap() {
        let case = mesh_glb(&[hollow(
            ([-50.0, -50.0, -10.0], [50.0, 50.0, 30.0]),
            ([-48.0, -48.0, -8.0], [48.0, 48.0, 28.0]),
        )]);
        let body = body_glb([0.0; 3], [10.0; 3]);
        assert_eq!(scene_of(&case, &block(), Some(&body)), Vec::<String>::new());
        let wide = body_glb([0.0; 3], [48.3, 10.0, 10.0]);
        assert_eq!(
            scene_of(&case, &block(), Some(&wide)),
            vec!["scene.fit: `block` cuts 0.3 mm into `case`".to_string()]
        );
    }

    #[test]
    fn two_printed_parts_are_not_checked_body_to_body() {
        let floor = mesh_glb(&[solid([-50.0, -50.0, -5.0], [50.0, 50.0, 0.0])]);
        let printed = part("block", r#""fit": "mesh""#);
        let touching = mesh_glb(&[solid([-10.0, -10.0, 0.0], [10.0, 10.0, 20.0])]);
        assert_eq!(
            scene_of(&floor, &printed, Some(&touching)),
            Vec::<String>::new()
        );
        let sunk = mesh_glb(&[solid([-10.0, -10.0, -3.0], [10.0, 10.0, 20.0])]);
        assert_eq!(
            scene_of(&floor, &printed, Some(&sunk)),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_mesh_that_is_not_closed_warns_once_and_is_not_checked() {
        let slab = solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0]);
        let body = body_glb([0.0; 3], [10.0, 10.0, 5.0]);
        let mut open = slab.clone();
        open.drain(2..4);
        assert_eq!(
            scene_of(&mesh_glb(&[open]), &block(), Some(&body)),
            vec![
                "scene.fit_unchecked: `case`'s mesh is open at 4 edges, so its fit is not checked"
                    .to_string()
            ]
        );
        let shared = "scene.fit_unchecked: `case`'s mesh has 18 edges that more than two faces run along, as where two solids share an edge or a face, or a face is drawn twice, so its fit is not checked";
        let mut twice = slab.clone();
        twice.extend(slab.clone());
        assert_eq!(
            scene_of(&mesh_glb(&[twice]), &block(), Some(&body)),
            vec![shared.to_string()]
        );
        let mut both = slab.clone();
        both.extend(reversed(&slab));
        assert_eq!(
            scene_of(&mesh_glb(&[both]), &block(), Some(&body)),
            vec![shared.to_string()]
        );
    }

    #[test]
    fn a_root_that_carries_more_than_the_turn_is_refused() {
        let slab = vec![solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0])];
        let body = body_glb([55.0, 0.0, 0.0], [65.0, 10.0, 5.0]);
        let refused = |glb: Vec<u8>, why: &str| {
            assert_eq!(
                scene_of(&glb, &block(), Some(&body)),
                vec![format!(
                    "scene.fit_unchecked: `case`'s GLB {why}, so its fit is not checked"
                )]
            );
        };
        refused(
            glb_with_root(
                &slab,
                serde_json::json!({ "rotation": TURN, "translation": [0.02, 0.0, 0.0], "children": [1] }),
                &[],
            ),
            "root carries more than glTF's turn to +Y up",
        );
        refused(
            glb_with_root(&slab, serde_json::json!({ "children": [1] }), &[]),
            "root carries more than glTF's turn to +Y up",
        );
        refused(
            glb_with_root(
                &slab,
                serde_json::json!({ "rotation": TURN, "mesh": 0 }),
                &[],
            ),
            "root node holds a mesh",
        );
        let one = glb_with_root(&slab, turn_root(1), &[]);
        let (mut json, bin) = glb_parts(&one).expect("the GLB reads");
        json["scenes"][0]["nodes"] = serde_json::json!([0, 1]);
        let two = pack(&json, bin);
        refused(two, "has 2 root nodes, not one");

        // A child's own shift is the mesh's, so the slab moves onto the block.
        let shifted = glb_with_root(
            &slab,
            serde_json::json!({ "rotation": TURN, "children": [2] }),
            &[serde_json::json!({ "translation": [0.02, 0.0, 0.0], "children": [1] })],
        );
        assert_eq!(
            scene_of(&shifted, &block(), Some(&body)),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
        let matrix = glb_with_root(
            &slab,
            serde_json::json!({
                "matrix": [1, 0, 0, 0, 0, 0, -1, 0, 0, 1, 0, 0, 0, 0, 0, 1],
                "children": [1]
            }),
            &[],
        );
        assert_eq!(
            scene_of(&matrix, &block(), Some(&body)),
            Vec::<String>::new()
        );
    }

    /// A GLB of a box from `min` to `max` mm as six primitives, one a face, drawn in `mode`, a
    /// fan or a strip, beside a box of triangles far off.
    fn faces_glb(min: [f64; 3], max: [f64; 3], mode: u64) -> Vec<u8> {
        let far = glb_with_root(&[solid([200.0; 3], [210.0; 3])], turn_root(2), &[]);
        let (mut json, bin) = glb_parts(&far).expect("the GLB reads");
        let mut bin = bin.to_vec();
        let corner =
            |bits: usize| [0, 1, 2].map(|k| if bits >> k & 1 == 0 { min[k] } else { max[k] });
        let pos_at = bin.len();
        for bits in 0..8 {
            for value in corner(bits) {
                bin.extend(((value / 1000.0) as f32).to_le_bytes());
            }
        }
        let faces: [[u32; 4]; 6] = [
            [0, 2, 3, 1],
            [4, 5, 7, 6],
            [0, 1, 5, 4],
            [2, 6, 7, 3],
            [0, 4, 6, 2],
            [1, 3, 7, 5],
        ];
        let idx_at = bin.len();
        for [a, b, c, d] in faces {
            let order = if mode == 5 {
                [b, c, a, d]
            } else {
                [a, b, c, d]
            };
            for index in order {
                bin.extend(index.to_le_bytes());
            }
        }
        let views = json["bufferViews"].as_array_mut().expect("views");
        let view = views.len();
        views.push(serde_json::json!({ "buffer": 0, "byteOffset": pos_at, "byteLength": 96 }));
        views.push(serde_json::json!({ "buffer": 0, "byteOffset": idx_at, "byteLength": 96 }));
        let accessors = json["accessors"].as_array_mut().expect("accessors");
        let acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": view, "componentType": 5126, "count": 8, "type": "VEC3"
        }));
        for face in 0..6 {
            accessors.push(serde_json::json!({
                "bufferView": view + 1, "byteOffset": face * 16, "componentType": 5125,
                "count": 4, "type": "SCALAR"
            }));
        }
        let primitives: Vec<Value> = (0..6)
            .map(|face| {
                serde_json::json!({
                    "attributes": { "POSITION": acc }, "indices": acc + 1 + face, "mode": mode
                })
            })
            .collect();
        json["meshes"]
            .as_array_mut()
            .expect("meshes")
            .push(serde_json::json!({ "primitives": primitives }));
        json["nodes"]
            .as_array_mut()
            .expect("nodes")
            .push(serde_json::json!({ "mesh": 1 }));
        json["buffers"][0]["byteLength"] = bin.len().into();
        pack(&json, &bin)
    }

    #[test]
    fn every_part_of_a_glb_is_checked_or_said_to_be_left_out() {
        let (min, max) = ([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0]);
        let body = body_glb([0.0; 3], [10.0, 10.0, 5.0]);
        let inside = vec!["scene.fit: `block` is inside `case`'s solid".to_string()];
        // Fans and strips are triangles.
        assert_eq!(
            scene_of(&faces_glb(min, max, 6), &block(), Some(&body)),
            inside
        );
        assert_eq!(
            scene_of(&faces_glb(min, max, 5), &block(), Some(&body)),
            inside
        );
        // Points and lines bound nothing.
        assert_eq!(
            scene_of(&faces_glb(min, max, 1), &block(), Some(&body)),
            Vec::<String>::new()
        );
        let drawn = "scene.fit_unchecked: `case`'s GLB draws a mesh as neither triangles, strips, fans, points nor lines, so that mesh's fit is not checked";
        assert_eq!(
            scene_of(&faces_glb(min, max, 7), &block(), Some(&body)),
            vec![drawn.to_string()]
        );
        let unread = "scene.fit_unchecked: `case`'s GLB has a node or mesh this reader cannot follow, such as a compressed one, so its fit is not all checked";
        let glb = faces_glb(min, max, 4);
        let (json, bin) = glb_parts(&glb).expect("the GLB reads");
        let mut short = json.clone();
        short["accessors"][2]["componentType"] = 5123.into();
        let mut gone = json.clone();
        gone["nodes"][0]["children"] = serde_json::json!([1, 2, 9]);
        let mut loops = json.clone();
        loops["nodes"][2]["children"] = serde_json::json!([2]);
        for broken in [short, gone, loops] {
            let lines = scene_of(&pack(&broken, bin), &block(), Some(&body));
            assert!(lines.contains(&unread.to_string()), "{lines:#?}");
        }
        let mut odd = json.clone();
        odd["accessors"][2]["count"] = 2.into();
        // Offsets and counts past any length are refused, not added up, and a sparse accessor,
        // which changes some corners after they are read, is not followed.
        let mut far = json.clone();
        far["bufferViews"][0]["byteOffset"] = (u64::MAX - 4).into();
        let mut many = json.clone();
        many["accessors"][0]["count"] = u64::MAX.into();
        let mut strided = json.clone();
        strided["bufferViews"][0]["byteStride"] = (u64::MAX / 2).into();
        let mut sparse = json.clone();
        sparse["accessors"][0]["sparse"] = serde_json::json!({ "count": 1 });
        for broken in [odd, far, many, strided, sparse] {
            let lines = scene_of(&pack(&broken, bin), &block(), Some(&body));
            assert!(lines.contains(&unread.to_string()), "{lines:#?}");
        }
        let mut long = pack(&json, bin);
        long[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(mesh_triangles(&long).err(), Some(Unread::NotGlb));
        assert_eq!(
            scene_with(None, &block(), Some(&body)),
            vec![
                "scene.fit_unchecked: `case` is checked by its mesh, and has no GLB beside its part file"
                    .to_string()
            ]
        );
    }

    #[test]
    fn a_mirrored_node_beside_its_twin_still_encloses_its_volume() {
        let half = [solid([5.0, -10.0, -10.0], [15.0, 10.0, 10.0])];
        let twins = glb_with_root(
            &half,
            serde_json::json!({ "rotation": TURN, "children": [1, 2] }),
            &[serde_json::json!({ "mesh": 0, "scale": [-1.0, 1.0, 1.0] })],
        );
        assert_eq!(
            scene_of(&twins, &block(), Some(&body_glb([-2.0; 3], [2.0; 3]))),
            Vec::<String>::new()
        );
        assert_eq!(
            scene_of(
                &twins,
                &block(),
                Some(&body_glb([-12.0, -2.0, -2.0], [-8.0, 2.0, 2.0]))
            ),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
    }

    #[test]
    fn a_glb_that_places_more_triangles_than_any_case_is_not_read() {
        // A strip of 1500 one-byte indices placed by 2000 nodes is three million triangles.
        let mut bin = Vec::new();
        for point in [[0.0f32, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, 0.01, 0.0]] {
            for value in point {
                bin.extend(value.to_le_bytes());
            }
        }
        bin.extend((0..1500).map(|at| (at % 3) as u8));
        let nodes = 2000;
        let json = serde_json::json!({
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": std::iter::once(serde_json::json!({ "rotation": TURN, "children": (1..=nodes).collect::<Vec<_>>() }))
                .chain((0..nodes).map(|_| serde_json::json!({ "mesh": 0 })))
                .collect::<Vec<_>>(),
            "meshes": [{ "primitives": [{ "attributes": { "POSITION": 0 }, "indices": 1, "mode": 5 }] }],
            "accessors": [
                { "bufferView": 0, "componentType": 5126, "count": 3, "type": "VEC3" },
                { "bufferView": 1, "componentType": 5121, "count": 1500, "type": "SCALAR" }
            ],
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": 36 },
                { "buffer": 0, "byteOffset": 36, "byteLength": 1500 }
            ],
            "buffers": [{ "byteLength": bin.len() }]
        });
        let glb = pack(&json, &bin);
        assert!(glb.len() < 64 * 1024, "{}", glb.len());
        assert_eq!(mesh_triangles(&glb).err(), Some(Unread::TooMany));
        // One triangle of a mesh whose list holds 100,000 corners, placed by 130 nodes, reads
        // the list once and only the corners it draws.
        let mut many = json.clone();
        let corners = 100_000;
        let mut big = vec![0; corners * 12];
        big[12..16].copy_from_slice(&0.01f32.to_le_bytes());
        big[28..32].copy_from_slice(&0.01f32.to_le_bytes());
        big.extend([0, 1, 2]);
        many["nodes"] = std::iter::once(
            serde_json::json!({ "rotation": TURN, "children": (1..=130).collect::<Vec<_>>() }),
        )
        .chain((0..130).map(|_| serde_json::json!({ "mesh": 0 })))
        .collect::<Vec<_>>()
        .into();
        many["meshes"][0]["primitives"][0]["mode"] = 4.into();
        many["accessors"][0]["count"] = corners.into();
        many["accessors"][1]["count"] = 3.into();
        many["bufferViews"] = serde_json::json!([
            { "buffer": 0, "byteOffset": 0, "byteLength": corners * 12 },
            { "buffer": 0, "byteOffset": corners * 12, "byteLength": 3 }
        ]);
        many["buffers"][0]["byteLength"] = big.len().into();
        let placed = mesh_triangles(&pack(&many, &big)).expect("the GLB reads");
        assert_eq!((placed.tris.len(), placed.left.len()), (130, 0));
        // One list of more indices than the reader reads is refused from its count.
        let past = MOST_READ + 3;
        let mut long = json.clone();
        long["nodes"] = serde_json::json!([{ "rotation": TURN, "children": [1] }, { "mesh": 0 }]);
        long["meshes"][0]["primitives"][0]["mode"] = 4.into();
        long["accessors"][1]["count"] = past.into();
        long["bufferViews"][1]["byteLength"] = past.into();
        let mut bin = bin.clone();
        bin.resize(36 + past, 0);
        long["buffers"][0]["byteLength"] = bin.len().into();
        assert_eq!(
            mesh_triangles(&pack(&long, &bin)).err(),
            Some(Unread::TooMany)
        );
        assert_eq!(
            scene_of(&glb, &block(), Some(&body_glb([-5.0; 3], [5.0; 3]))),
            vec![format!(
                "scene.fit_unchecked: `case`'s GLB places more than {MOST_TRIANGLES} triangles, or reads more than {MOST_READ} corners and indices to place them, so its fit is not checked"
            )]
        );
    }

    /// The box from the origin to `n` mm along each axis, each face cut into `n` by `n`
    /// squares, as triangles turning counterclockwise seen from outside.
    fn tiled(n: usize) -> Vec<Tri> {
        let size = n as f64;
        let mut tris = Vec::new();
        for quad in solid([0.0; 3], [size; 3]).chunks(2) {
            let [o, a, _] = quad[0].p;
            let d = quad[1].p[2];
            let step = |from: [f64; 3], to: [f64; 3]| [0, 1, 2].map(|k| (to[k] - from[k]) / size);
            let (u, v) = (step(o, a), step(o, d));
            let at =
                |i: usize, j: usize| [0, 1, 2].map(|k| o[k] + u[k] * i as f64 + v[k] * j as f64);
            for i in 0..n {
                for j in 0..n {
                    let [p, q, r, s] = [at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
                    tris.push(Tri { p: [p, q, r] });
                    tris.push(Tri { p: [p, r, s] });
                }
            }
        }
        tris
    }

    #[test]
    fn primitives_that_share_one_list_of_corners_read_it_once() {
        // A box of 202,800 triangles on 101,402 corners, drawn as 120 primitives that each
        // index into the one list of corners, as exporters write a mesh of many materials.
        let tris = tiled(130);
        let (points, vertex) = numbered(&tris);
        assert_eq!((tris.len(), points.len()), (202_800, 101_402));
        let parts = 120;
        assert!(parts * points.len() > MOST_READ);
        let mut bin = Vec::new();
        for point in &points {
            for value in point {
                bin.extend(((value / 1000.0) as f32).to_le_bytes());
            }
        }
        let index_at = bin.len();
        for corner in vertex.as_flattened() {
            bin.extend(u32::try_from(*corner).unwrap().to_le_bytes());
        }
        let each = tris.len() * 3 / parts;
        let json = serde_json::json!({
            "scene": 0,
            "scenes": [{ "nodes": [0] }],
            "nodes": [{ "rotation": TURN, "children": [1] }, { "mesh": 0 }],
            "meshes": [{ "primitives": (1..=parts)
                .map(|acc| serde_json::json!({ "attributes": { "POSITION": 0 }, "indices": acc }))
                .collect::<Vec<_>>() }],
            "accessors": std::iter::once(serde_json::json!(
                { "bufferView": 0, "componentType": 5126, "count": points.len(), "type": "VEC3" }
            ))
            .chain((0..parts).map(|part| serde_json::json!({
                "bufferView": 1, "byteOffset": part * each * 4, "componentType": 5125,
                "count": each, "type": "SCALAR"
            })))
            .collect::<Vec<_>>(),
            "bufferViews": [
                { "buffer": 0, "byteOffset": 0, "byteLength": index_at },
                { "buffer": 0, "byteOffset": index_at, "byteLength": bin.len() - index_at }
            ],
            "buffers": [{ "byteLength": bin.len() }]
        });
        let shape = mesh_triangles(&pack(&json, &bin)).expect("the GLB reads");
        assert_eq!((shape.tris.len(), shape.left.len()), (tris.len(), 0));
        assert_eq!(solids(&shape.tris).err(), None);
    }

    #[test]
    fn a_node_or_primitive_that_does_not_read_is_left_out() {
        let unread = "scene.fit_unchecked: `case`'s GLB has a node or mesh this reader cannot follow, such as a compressed one, so its fit is not all checked";
        let body = body_glb([-5.0; 3], [5.0; 3]);
        let slab = glb_with_root(
            &[solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0])],
            turn_root(1),
            &[],
        );
        let (json, bin) = glb_parts(&slab).expect("the GLB reads");
        let mut identity = [0.0; 16];
        for k in 0..4 {
            identity[k * 5] = 1.0;
        }
        let mut perspective = identity;
        perspective[3] = 1.0;
        perspective[15] = 2.0;
        for transform in [
            serde_json::json!({ "translation": "far" }),
            serde_json::json!({ "translation": [1.0, 2.0] }),
            serde_json::json!({ "rotation": [0.0, 0.0, 0.0] }),
            serde_json::json!({ "scale": [1.0, "1", 1.0] }),
            serde_json::json!({ "matrix": identity[..15].to_vec() }),
            serde_json::json!({ "matrix": perspective.to_vec() }),
            serde_json::json!({ "matrix": identity.to_vec(), "scale": [2.0, 2.0, 2.0] }),
        ] {
            let mut broken = json.clone();
            for (key, value) in transform.as_object().expect("an object") {
                broken["nodes"][1][key] = value.clone();
            }
            assert_eq!(
                scene_of(&pack(&broken, bin), &block(), Some(&body)),
                vec![
                    unread.to_string(),
                    "scene.fit_unchecked: `case`'s GLB has no triangles, so its fit is not checked"
                        .to_string()
                ],
                "{transform}"
            );
        }
        let mut whole = json.clone();
        whole["nodes"][1]["matrix"] = identity.to_vec().into();
        assert_eq!(
            scene_of(&pack(&whole, bin), &block(), Some(&body)),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );
        // A strip or fan of fewer than three corners beside a closed box.
        for mode in [5, 6] {
            let glb = faces_glb([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0], 4);
            let (mut json, bin) = glb_parts(&glb).expect("the GLB reads");
            let accessors = json["accessors"].as_array_mut().expect("accessors");
            let short = accessors.len();
            accessors.push(serde_json::json!({
                "bufferView": 3, "componentType": 5125, "count": 2, "type": "SCALAR"
            }));
            json["meshes"][1]["primitives"]
                .as_array_mut()
                .expect("primitives")
                .push(serde_json::json!({ "attributes": { "POSITION": 2 }, "indices": short, "mode": mode }));
            let lines = scene_of(&pack(&json, bin), &block(), Some(&body));
            assert!(lines.contains(&unread.to_string()), "{mode}: {lines:#?}");
        }
    }

    #[test]
    fn a_rib_through_a_skin_is_as_deep_as_it_reaches_past_the_skin() {
        // A label 0.02 mm thick on a body, and a rib that runs across it and stops 0.3 mm under
        // the label's face, 0.28 mm into the body.
        let labelled = bodies_glb(&[
            ([0.0; 3], [20.0, 20.0, 5.0]),
            ([5.0, 5.0, 5.0], [15.0, 15.0, 5.02]),
        ]);
        let rib = |bottom: f64| mesh_glb(&[solid([8.0, -5.0, bottom], [12.0, 25.0, 30.0])]);
        assert_eq!(
            scene_of(&rib(4.72), &block(), Some(&labelled)),
            vec!["scene.fit: `block` cuts 0.3 mm into `case`".to_string()]
        );
        assert_eq!(
            scene_of(&rib(5.02), &block(), Some(&labelled)),
            Vec::<String>::new()
        );
        assert_eq!(
            scene_of(&rib(4.99), &block(), Some(&labelled)),
            Vec::<String>::new()
        );
        // A thin body cut through away from its middle, by a wall too tall to slide off.
        assert_eq!(
            scene_of(
                &mesh_glb(&[solid([-5.0, -5.0, -50.0], [6.0, 25.0, 50.0])]),
                &block(),
                Some(&body_glb([0.0; 3], [20.0, 20.0, 0.02]))
            ),
            vec!["scene.fit: `block` cuts 6.0 mm into `case`".to_string()]
        );
        // A face with no thickness holds no volume, and a solid that cuts it away from its
        // middle cuts the body under it.
        let printed = bodies_glb(&[
            ([0.0; 3], [20.0, 20.0, 1.6]),
            ([2.0, 2.0, 1.62], [18.0, 18.0, 1.62]),
        ]);
        assert_eq!(
            scene_of(
                &mesh_glb(&[solid([5.0, 5.0, 1.62], [8.0, 8.0, 30.0])]),
                &block(),
                Some(&printed)
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            scene_of(
                &mesh_glb(&[solid([-5.0, -5.0, -5.0], [4.0, 25.0, 30.0])]),
                &block(),
                Some(&printed)
            ),
            vec!["scene.fit: `block` cuts 4.0 mm into `case`".to_string()]
        );
    }

    /// A scene of `case`, a `fit: "mesh"` part with a mount `m1` at the origin, and `block`
    /// mounted on it.
    fn mounted_on_case(case_glb: &[u8], block: &str, block_glb: &[u8]) -> Vec<String> {
        let scene = r#"{
            "format": 5,
            "parts": {
                "case": { "type": "case" },
                "block": { "type": "block" },
                "supply": { "type": "supply", "voltage": "5" }
            },
            "layout": {
                "case": { "at": [0, 0, 0] },
                "block": { "mount": "case.m1" },
                "supply": { "at": [500, 0, 0] }
            },
            "ground": "supply.neg"
        }"#;
        let case = part(
            "case",
            r#""fit": "mesh", "mounts": { "m1": { "at": [0, 0, 0] } }"#,
        );
        fit_lines(
            &Files::memory([
                ("proj/scene.jsonc", scene.as_bytes().to_vec()),
                ("proj/parts/case/part.jsonc", case.into_bytes()),
                ("proj/parts/case/case.glb", case_glb.to_vec()),
                ("proj/parts/block/part.jsonc", block.as_bytes().to_vec()),
                ("proj/parts/block/block.glb", block_glb.to_vec()),
                ("proj/parts/supply/part.jsonc", SUPPLY.as_bytes().to_vec()),
            ]),
            Path::new("proj/scene.jsonc"),
        )
    }

    #[test]
    fn a_part_mounted_on_the_case_touches_it_only_at_the_mount() {
        let room = part(
            "block",
            r#""keepouts": { "win": { "box": [[0, 0, 0], [10, 10, 10]] } }"#,
        );
        let body = body_glb([0.0; 3], [10.0; 3]);
        let floor = mesh_glb(&[solid([-50.0, -50.0, -10.0], [50.0, 50.0, 0.0])]);
        assert_eq!(mounted_on_case(&floor, &room, &body), Vec::<String>::new());
        let buried = mesh_glb(&[solid([-50.0; 3], [50.0; 3])]);
        assert_eq!(
            mounted_on_case(&buried, &room, &body),
            vec![
                "scene.keepout: `case` fills `block`'s keepout `win`".to_string(),
                "scene.fit: `block` is inside `case`'s solid".to_string()
            ]
        );
    }

    /// Every fit line of a servo with a printed arm on its horn, the arm's mesh `arm_glb`.
    fn arm_on_servo(arm_glb: &[u8]) -> Vec<String> {
        let scene = r#"{
            "format": 5,
            "parts": { "servo": { "type": "test-servo" }, "arm": { "type": "test-arm" } },
            "layout": { "servo": { "at": [0, 0, 0] }, "arm": { "mount": "servo.horn" } },
            "ground": "servo.GND"
        }"#;
        let arm = r#"{
            "format": 13, "part": "test-arm", "version": "0.1.0", "title": "Test arm", "license": "MIT OR Apache-2.0",
            "fit": "mesh"
        }"#;
        let files = Files::memory([
            ("proj/scene.jsonc", scene.as_bytes().to_vec()),
            (
                "proj/parts/test-servo/part.jsonc",
                include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/part.jsonc")
                    .to_vec(),
            ),
            (
                "proj/parts/test-servo/test-servo.glb",
                include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/test-servo.glb")
                    .to_vec(),
            ),
            (
                "proj/parts/test-servo/test-servo.anchors.json",
                include_bytes!(
                    "../../tests/fixtures/mechanics/parts/test-servo/test-servo.anchors.json"
                )
                .to_vec(),
            ),
            ("proj/parts/test-arm/part.jsonc", arm.as_bytes().to_vec()),
            ("proj/parts/test-arm/test-arm.glb", arm_glb.to_vec()),
        ]);
        fit_lines(&files, Path::new("proj/scene.jsonc"))
    }

    #[test]
    fn a_printed_arm_on_a_horn_is_checked_against_its_servo() {
        // The arm's origin is on the horn's top face.
        let flat = mesh_glb(&[solid([-4.0, -4.0, 0.0], [4.0, 60.0, 3.0])]);
        assert_eq!(arm_on_servo(&flat), Vec::<String>::new());
        let around = mesh_glb(&[solid([-100.0; 3], [100.0; 3])]);
        assert_eq!(
            arm_on_servo(&around),
            vec!["scene.fit: `servo` is inside `arm`'s solid".to_string()]
        );
    }

    #[test]
    fn a_part_with_no_pins_is_not_a_missing_model() {
        let scene = r#"{
            "format": 1,
            "parts": {
                "bare": { "type": "bare" },
                "join": { "type": "join" },
                "supply": { "type": "supply", "voltage": "5" }
            },
            "layout": {
                "bare": { "at": [0, 0, 0] },
                "join": { "at": [20, 0, 0] },
                "supply": { "at": [40, 0, 0] }
            },
            "wires": [["join.a", "join.b"]],
            "ground": "supply.neg"
        }"#;
        let files = Files::memory([
            ("proj/scene.jsonc", scene.as_bytes().to_vec()),
            ("proj/parts/bare/part.jsonc", br#"{ "format": 1 }"#.to_vec()),
            (
                "proj/parts/join/part.jsonc",
                br#"{ "format": 1, "pins": { "a": [1], "b": [2] } }"#.to_vec(),
            ),
            ("proj/parts/supply/part.jsonc", SUPPLY.as_bytes().to_vec()),
        ]);
        let found = crate::lint(&files, Path::new("proj/scene.jsonc")).expect("it reads");
        let no_model: Vec<_> = found
            .iter()
            .filter(|d| d.code == Code::Lint(Lint::NoModel))
            .map(|d| d.message.clone())
            .collect();
        assert_eq!(no_model.len(), 1, "{found:#?}");
        assert!(no_model[0].contains("`join`"), "{no_model:#?}");
        assert!(!found.iter().any(|d| d.code == Code::Lint(Lint::MovingWire)));
    }

    #[test]
    fn a_wire_to_a_part_on_a_joint_names_the_joint() {
        let scene = r#"{
            "format": 5,
            "parts": { "servo": { "type": "test-servo" }, "arm": { "type": "test-arm" }, "link": { "type": "test-link" } },
            "layout": {
                "servo": { "at": [-26.67, 86, 0], "rotate": [0, 0, 30] },
                "arm": { "mount": "servo.horn" },
                "link": { "mount": "arm.tip", "rotate": [0, 0, -45] }
            },
            "wires": [["arm.A", "servo.SIGNAL"]],
            "ground": "servo.GND"
        }"#;
        let arm = r#"{
            "format": 13, "part": "test-arm", "version": "0.1.0", "title": "Test arm", "license": "MIT OR Apache-2.0",
            "pins": { "A": [1] },
            "mounts": { "tip": { "at": [0, 60, 3] } }
        }"#;
        let files = Files::memory([
            ("proj/scene.jsonc", scene.as_bytes().to_vec()),
            (
                "proj/parts/test-servo/part.jsonc",
                include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/part.jsonc")
                    .to_vec(),
            ),
            (
                "proj/parts/test-servo/test-servo.glb",
                include_bytes!("../../tests/fixtures/mechanics/parts/test-servo/test-servo.glb")
                    .to_vec(),
            ),
            (
                "proj/parts/test-servo/test-servo.anchors.json",
                include_bytes!(
                    "../../tests/fixtures/mechanics/parts/test-servo/test-servo.anchors.json"
                )
                .to_vec(),
            ),
            ("proj/parts/test-arm/part.jsonc", arm.as_bytes().to_vec()),
            (
                "proj/parts/test-link/part.jsonc",
                include_bytes!("../../tests/fixtures/mechanics/parts/test-link/part.jsonc")
                    .to_vec(),
            ),
        ]);
        let found = crate::lint(&files, Path::new("proj/scene.jsonc")).expect("it reads");
        let wires: Vec<_> = found
            .iter()
            .filter(|d| d.code == Code::Lint(Lint::MovingWire))
            .collect();
        assert_eq!(wires.len(), 1, "{found:#?}");
        assert!(
            wires[0].message.contains("`arm.A`")
                && wires[0].message.contains("`servo.SIGNAL`")
                && wires[0].message.contains("`servo.horn`"),
            "{}",
            wires[0].message
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../..")
            .canonicalize()
            .expect("the repo")
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn with_fields(id: &str, from: &str, fields: &str) -> (PathBuf, Arc<[u8]>) {
        let path = repo().join("parts").join(id).join("part.jsonc");
        let text = std::fs::read_to_string(&path).expect("the catalog part");
        assert_eq!(text.matches(from).count(), 1, "{id} has one {from}");
        (path, text.replacen(from, fields, 1).into_bytes().into())
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn printed(glb: Vec<u8>) -> [(PathBuf, Arc<[u8]>); 2] {
        let case = part("case", r#""fit": "mesh""#);
        [
            (
                repo().join("parts/case/part.jsonc"),
                Arc::<[u8]>::from(case.into_bytes()),
            ),
            (repo().join("parts/case/case.glb"), Arc::<[u8]>::from(glb)),
        ]
    }

    /// Every lint line of a scene at `blocks/devkitc-wifi-ntp-clock/<name>`, which reads the
    /// catalog from disk, with `edits` over it.
    #[cfg(not(target_arch = "wasm32"))]
    fn lint_lines(name: &str, scene: String, edits: Vec<(PathBuf, Arc<[u8]>)>) -> Vec<String> {
        lint_in("devkitc-wifi-ntp-clock", name, scene, edits)
    }

    /// [`lint_lines`] for a scene in the Block `block`.
    #[cfg(not(target_arch = "wasm32"))]
    fn lint_in(
        block: &str,
        name: &str,
        scene: String,
        edits: Vec<(PathBuf, Arc<[u8]>)>,
    ) -> Vec<String> {
        let path = repo().join("blocks").join(block).join(name);
        let mut files = vec![(path.clone(), Arc::<[u8]>::from(scene.into_bytes()))];
        files.extend(edits);
        match crate::lint(&Files::over_disk(files), &path) {
            Ok(found) => found
                .into_iter()
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect(),
            Err(err) => panic!("the scene did not read: {err:#?}"),
        }
    }

    /// Every fit and keepout line of the catalog part `kind`, its layout entry `place`, in a
    /// printed case whose solid is `blocks`. An Uno runs the button Block's firmware.
    #[cfg(not(target_arch = "wasm32"))]
    fn catalog_fit(kind: &str, place: &str, blocks: &[Block]) -> Vec<String> {
        let firmware = if kind == "uno-board" {
            r#", "firmware": "build/button.ino.hex""#
        } else {
            ""
        };
        let scene = format!(
            r#"{{
              "format": 4,
              "parts": {{
                "it": {{ "type": "{kind}"{firmware} }},
                "case": {{ "type": "case" }},
                "supply": {{ "type": "supply", "voltage": "5" }}
              }},
              "layout": {{
                "it": {{ {place} }},
                "case": {{ "at": [0, 0, 0] }},
                "supply": {{ "at": [500, 0, 0] }}
              }},
              "ground": "supply.neg"
            }}"#
        );
        let mut edits: Vec<(PathBuf, Arc<[u8]>)> = printed(mesh_glb(&[blocks_mesh(blocks)])).into();
        edits.push((
            repo().join("parts/supply/part.jsonc"),
            Arc::from(SUPPLY.as_bytes()),
        ));
        lint_in("uno-button-led", "fit.jsonc", scene, edits)
            .into_iter()
            .filter(|line| line.starts_with("scene.fit") || line.starts_with("scene.keepout"))
            .collect()
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_legend_printed_flat_on_a_board_is_not_its_body() {
        // The Uno's legend lies 0.02 mm over its board at z 1.62, the breadboard's at z 8.52,
        // under its 0.05 mm top skin.
        let up = r#""at": [0, 0, 0]"#;
        let face_down = r#""at": [0, 0, 1.62], "rotate": [180, 0, 0]"#;
        let cut = |mm: &str| vec![format!("scene.fit: `it` cuts {mm} mm into `case`")];
        assert_eq!(
            catalog_fit("uno-board", up, &[([5.0, -3.0, 1.62], [11.0, 3.0, 20.0])]),
            Vec::<String>::new()
        );
        assert_eq!(
            catalog_fit(
                "uno-board",
                face_down,
                &[([5.0, -3.0, -10.0], [11.0, 3.0, 0.0])]
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            catalog_fit("uno-board", up, &[([5.0, -3.0, 1.1], [11.0, 3.0, 20.0])]),
            cut("0.5")
        );
        assert_eq!(
            catalog_fit(
                "breadboard-400",
                up,
                &[([8.0, 8.0, 8.52], [14.0, 14.0, 20.0])]
            ),
            Vec::<String>::new()
        );
        assert_eq!(
            catalog_fit(
                "breadboard-400",
                up,
                &[([8.0, 8.0, 8.05], [14.0, 14.0, 20.0])]
            ),
            cut("0.5")
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_flat_lid_that_grazes_a_catalog_part_is_as_deep_as_the_graze() {
        let up = r#""at": [0, 0, 0]"#;
        let lid = |bottom: f64| [([-150.0, -150.0, bottom], [150.0, 150.0, 30.0])];
        let cut = |mm: &str| vec![format!("scene.fit: `it` cuts {mm} mm into `case`")];
        // The breadboard's top skin is 0.05 mm thick, up to z 8.55.
        assert_eq!(catalog_fit("breadboard-400", up, &lid(8.45)), cut("0.1"));
        assert_eq!(catalog_fit("breadboard-400", up, &lid(8.35)), cut("0.2"));
        assert_eq!(
            catalog_fit("breadboard-400", up, &lid(8.55)),
            Vec::<String>::new()
        );
        // The display's glass is 0.05 mm thick, up to z 7.0.
        assert_eq!(catalog_fit("hd44780-1602", up, &lid(6.9)), cut("0.1"));
        // The matrix's diffuser is 0.15 mm thick, up to z 8.0. A lid 0.2 mm past its face holds
        // all of it, and the rest of the module is out.
        assert_eq!(catalog_fit("max7219-8x8", up, &lid(7.8)), cut("0.2"));
        assert_eq!(
            catalog_fit("max7219-matrix-4in1", up, &lid(11.94)),
            vec!["scene.fit: `it.m3` cuts 0.2 mm into `case`".to_string()]
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_cable_of_a_mated_pair_is_left_out_whichever_side_mates() {
        let around = mesh_glb(&[solid([-300.0; 3], [300.0; 3])]);
        let scene = |layout: &str| {
            format!(
                r#"{{
                  "format": 4,
                  "parts": {{
                    "sock": {{ "type": "usb-b-socket" }},
                    "usb": {{ "type": "usb-cable-b" }},
                    "case": {{ "type": "case" }}
                  }},
                  "layout": {{ {layout}, "case": {{ "at": [0, 0, 0] }} }},
                  "ground": "sock.GND"
                }}"#
            )
        };
        for layout in [
            r#""sock": { "at": [0, 0, 0] }, "usb": { "mate": "sock" }"#,
            r#""usb": { "at": [0, 0, 0] }, "sock": { "mate": "usb" }"#,
        ] {
            let fit: Vec<String> =
                lint_lines("cable.jsonc", scene(layout), printed(around.clone()).into())
                    .into_iter()
                    .filter(|line| {
                        line.starts_with("scene.fit") || line.starts_with("scene.keepout")
                    })
                    .collect();
            assert_eq!(
                fit,
                vec!["scene.fit: `sock` is inside `case`'s solid".to_string()],
                "{layout}"
            );
        }
    }

    /// The matrix's mounts and the keepouts a case leaves clear: each header's long pins and
    /// their Dupont housings on the back, and the window in front of the LEDs.
    #[cfg(not(target_arch = "wasm32"))]
    const MATRIX: &str = r#""format": 13,
      "mounts": {
        "h1": { "at": [-66.0, -13.0, 4.14], "hole": 3.0 },
        "h2": { "at": [-66.0, 13.0, 4.14], "hole": 3.0 },
        "h3": { "at": [66.0, -13.0, 4.14], "hole": 3.0 },
        "h4": { "at": [66.0, 13.0, 4.14], "hole": 3.0 }
      },
      "keepouts": {
        "hdr_in_plug": { "box": [[64.77, -6.35, -18.0], [67.31, 6.35, 0.0]] },
        "hdr_out_plug": { "box": [[-67.31, -6.35, -18.0], [-64.77, 6.35, 0.0]] },
        "window": { "box": [[-64.0, -16.0, 12.14], [64.0, 16.0, 52.14]] }
      },"#;

    /// The Dupont housings under both of the DevKitC-1's headers.
    #[cfg(not(target_arch = "wasm32"))]
    const BOARD: &str = r#""format": 13,
      "keepouts": {
        "j1_plug": { "box": [[-12.7, -24.7425, -18.0], [-10.16, 31.1375, 0.0]] },
        "j3_plug": { "box": [[10.16, -24.7425, -18.0], [12.7, 31.1375, 0.0]] }
      },"#;

    /// The plug's boot in the cable's frame. The mate sits at z = 14.19 turned 90° about Y,
    /// so a mate-frame box [[-4, -5, -20], [4, 5, -2]] is this axis-aligned box. It is inside
    /// the opening and still reaches through the wall.
    #[cfg(not(target_arch = "wasm32"))]
    const USB: &str = r#""format": 13, "keepouts": { "plug": { "box": [[-19.6, -4.6, 10.59], [-2.4, 4.6, 17.79]] } },"#;

    /// Every lint line of the clock: the matrix on standoffs behind the window, the board behind
    /// the matrix's Dupont housings with the cable in its UART socket, and the case at `glb_name`.
    #[cfg(not(target_arch = "wasm32"))]
    fn clock(glb_name: &str, board_at: [f64; 3]) -> Vec<String> {
        let glb = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/mechanics/case")
                .join(glb_name),
        )
        .unwrap_or_else(|err| panic!("read {glb_name}: {err}"));
        let [x, y, z] = board_at;
        let scene = format!(
            r#"{{
              "format": 4,
              "parts": {{
                "matrix": {{ "type": "max7219-matrix-4in1" }},
                "board": {{
                  "type": "esp32s3-devkitc-1",
                  "app": "build/clock.ino.bin",
                  "partitions": "build/clock.ino.partitions.bin"
                }},
                "usb": {{ "type": "usb-cable-micro-b" }},
                "case": {{ "type": "case" }}
              }},
              "layout": {{
                "matrix": {{ "at": [0, 0, 14.64], "rotate": [180, 0, 0] }},
                "board": {{ "at": [{x}, {y}, {z}], "rotate": [180, 0, 90] }},
                "usb": {{ "mate": "board.j2" }},
                "case": {{ "at": [0, 0, 0] }}
              }},
              "nets": {{ "GND": "board.GND" }},
              "wires": [
                ["board.5V", "matrix.VCC"],
                ["board.GND", "matrix.GND"],
                ["board.GPIO11", "matrix.DIN"],
                ["board.GPIO10", "matrix.CS"],
                ["board.GPIO12", "matrix.CLK"]
              ]
            }}"#
        );
        let mut edits = vec![
            with_fields("max7219-matrix-4in1", "\"format\": 7,", MATRIX),
            with_fields("esp32s3-devkitc-1", "\"format\": 7,", BOARD),
            with_fields("usb-cable-micro-b", "\"format\": 10,", USB),
        ];
        edits.extend(printed(glb));
        lint_lines("mechanics.jsonc", scene, edits)
    }

    #[cfg(not(target_arch = "wasm32"))]
    const BOARD_AT: [f64; 3] = [-37.5675, 0.0, 43.1];

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn the_clock_case_fits_with_no_warning_at_all() {
        assert_eq!(clock("case.glb", BOARD_AT), Vec::<String>::new());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn each_broken_clock_case_warns_once() {
        let [x, y, z] = BOARD_AT;
        assert_eq!(
            (
                clock("case-through.glb", BOARD_AT),
                clock("case.glb", [x - 2.0, y, z]),
                clock("case-usb.glb", BOARD_AT),
                clock("case-window.glb", BOARD_AT),
            ),
            (
                vec!["scene.fit: `board` cuts 5.7 mm into `case`".to_string()],
                vec!["scene.fit: `board` cuts 1.5 mm into `case`".to_string()],
                vec![
                    "scene.keepout: `case` reaches 1.0 mm in from the +X face of `usb`'s keepout `plug`"
                        .to_string()
                ],
                vec![
                    "scene.keepout: `case` reaches 2.5 mm in from the -Z face of `matrix`'s keepout `window`"
                        .to_string()
                ],
            )
        );
    }
}
