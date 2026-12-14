//! Whether a printed part's mesh fits the parts around it.
//!
//! A keepout and a body are oriented boxes. A clash is as deep as the box's faces must pull in,
//! none of them further than that, before the box clears the case. Once two opposite faces pass
//! each other, the box is a sheet free to sit anywhere between them, in the box or past it. So a
//! wall 5 mm into a board's edge is 5 mm deep, not half the board's thickness, and a lid 0.1 mm
//! past a label's face is 0.1 mm deep however wide the lid is. A clash no deeper than
//! [`MARGIN_MM`] is a touch. A box that one of the case's solids holds all of is inside it.
//!
//! The case is cut into its solids: each closed shell, its triangles joined edge to edge, with
//! the shells turned inside out that it holds as hollows, and every open shell together as one
//! more. A box clears the case exactly when it clears each solid, so whether it clashes is exact,
//! and it is at least as deep as the deepest solid in it. That is its depth, unless two solids
//! meet the box at that depth and they are not shown to leave room together, when the depth is
//! a lower bound.
//!
//! Whether a pulled-in box clears a solid is exact. The solid's triangles are clipped to it, and
//! where no surface crosses it, one point shows whether the solid fills it. A point is inside a
//! solid by the winding number of three rays, so a face drawn twice still counts once. The depth
//! is halved down to [`DEPTH_TOLERANCE_MM`]. The tests use add, subtract, multiply, divide,
//! compare and `sqrt`, which IEEE 754 rounds the same on every target.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::BTreeSet;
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
/// faces meet, and closes. A float position in metres is good to about 1e-5 mm.
const SEAM_MM: f64 = 1e-4;

/// A body primitive thinner than this along an axis, in mm, is a bare face with no volume, such
/// as a legend printed flat on a board with no walls or underside.
const FLAT_MM: f64 = 1e-3;

/// Twice a triangle's area, in mm², under which no ray of the winding test counts it. Such a
/// triangle is no part of a solid's surface, so no test counts it.
const NO_AREA: f64 = 1e-12;

/// The most triangles a leaf of a mesh's tree holds.
const LEAF: usize = 8;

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

/// Triangles of one solid, with each triangle's bounds kept beside it and a tree of bounds over
/// them.
pub(super) struct Mesh {
    tris: Vec<Tri>,
    bound: Vec<Aabb>,
    all: Aabb,
    /// The root first.
    tree: Vec<Branch>,
    /// Triangle indices in the order the leaves hold them.
    order: Vec<usize>,
}

/// A printed part's solids, placed.
pub(super) struct Case {
    solids: Vec<Mesh>,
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
    /// How far, in mm, the box's faces must pull in, none further, before it clears each of the
    /// case's solids. [`exact`] says whether that clears them all together too.
    Depth(f64),
    /// One of the case's solids holds all of the box.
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

/// A printed part's triangles, in its own frame, cut into solids.
pub(super) struct Split {
    solids: Vec<Vec<Tri>>,
    /// How many edges lack a partner. A closed mesh walks each edge once each way, so an open
    /// hole, or a face turned the wrong way, leaves some unpaired.
    pub(super) open: usize,
}

/// `local` triangles, in a part's frame, cut into solids.
pub(super) fn split(local: &[Tri]) -> Split {
    let (shells, open) = shells(local);
    Split {
        solids: solids_of(local, shells),
        open,
    }
}

/// `split`'s solids placed by `frame`.
pub(super) fn placed_case(split: &Split, frame: &Frame) -> Case {
    Case {
        solids: split
            .solids
            .iter()
            .map(|solid| {
                mesh_of(
                    solid
                        .iter()
                        .map(|tri| Tri {
                            p: tri.p.map(|point| frame.point(point)),
                        })
                        .collect(),
                )
            })
            .collect(),
    }
}

fn mesh_of(tris: Vec<Tri>) -> Mesh {
    let bound: Vec<Aabb> = tris.iter().map(tri_bounds).collect();
    let all = union_bounds(&bound).unwrap_or(Aabb {
        min: [0.0; 3],
        max: [0.0; 3],
    });
    let (tree, order) = grow(&bound);
    Mesh {
        tris,
        bound,
        all,
        tree,
        order,
    }
}

/// The shells of `tris`, each with whether some edge of it lacks a partner, and how many edges
/// of them all lack one. Two triangles are in one shell when they share an edge that no other
/// triangle runs along, one each way round. Two closed shells that share an edge each run it
/// both ways, so they stay apart.
fn shells(tris: &[Tri]) -> (Vec<(Vec<usize>, bool)>, usize) {
    // Corners with the same bits are one vertex.
    let key = |point: [f64; 3]| point.map(|component| (component + 0.0).to_bits());
    let mut corners: Vec<([u64; 3], u32)> = Vec::with_capacity(tris.len() * 3);
    for (index, tri) in tris.iter().enumerate() {
        for (corner, point) in tri.p.iter().enumerate() {
            corners.push((key(*point), (index * 3 + corner) as u32));
        }
    }
    corners.sort_unstable();
    let mut vertex = vec![0_u32; corners.len()];
    let mut next = 0;
    for (at, (point, corner)) in corners.iter().enumerate() {
        if at > 0 && corners[at - 1].0 != *point {
            next += 1;
        }
        vertex[*corner as usize] = next;
    }
    drop(corners);
    // Each edge as its two vertices, lower first, then the triangle, its top bit set when the
    // triangle runs the edge from the higher vertex.
    const BACK: u32 = 1 << 31;
    let mut edges: Vec<(u64, u32)> = Vec::with_capacity(tris.len() * 3);
    for index in 0..tris.len() {
        let [a, b, c] = [0, 1, 2].map(|corner| vertex[index * 3 + corner]);
        for (from, to) in [(a, b), (b, c), (c, a)] {
            match from.cmp(&to) {
                Ordering::Less => edges.push(((from as u64) << 32 | to as u64, index as u32)),
                Ordering::Greater => {
                    edges.push(((to as u64) << 32 | from as u64, index as u32 | BACK));
                }
                Ordering::Equal => {}
            }
        }
    }
    edges.sort_unstable();
    let way = |edge: &(u64, u32)| if edge.1 & BACK == 0 { 1_i64 } else { -1 };
    let tri = |edge: &(u64, u32)| (edge.1 & !BACK) as usize;
    let mut parent: Vec<usize> = (0..tris.len()).collect();
    let root = |parent: &mut Vec<usize>, mut at: usize| {
        while parent[at] != at {
            parent[at] = parent[parent[at]];
            at = parent[at];
        }
        at
    };
    let groups: Vec<&[(u64, u32)]> = edges.chunk_by(|a, b| a.0 == b.0).collect();
    let mut open = 0;
    for group in &groups {
        if let [one, two] = group
            && way(one) != way(two)
        {
            let (a, b) = (root(&mut parent, tri(one)), root(&mut parent, tri(two)));
            parent[a.max(b)] = a.min(b);
        }
        if group.iter().map(way).sum::<i64>() != 0 {
            open += 1;
        }
    }
    // An edge is open in a shell when that shell's triangles do not run it as often each way.
    let mut unpaired = Vec::new();
    let mut ways: Vec<(usize, i64)> = Vec::new();
    for group in groups {
        ways.clear();
        ways.extend(
            group
                .iter()
                .map(|edge| (root(&mut parent, tri(edge)), way(edge))),
        );
        ways.sort_unstable();
        for same in ways.chunk_by(|a, b| a.0 == b.0) {
            if same.iter().map(|way| way.1).sum::<i64>() != 0 {
                unpaired.push(same[0].0);
            }
        }
    }
    let mut slot = vec![usize::MAX; tris.len()];
    let mut out: Vec<(Vec<usize>, bool)> = Vec::new();
    for index in 0..tris.len() {
        let top = root(&mut parent, index);
        if slot[top] == usize::MAX {
            slot[top] = out.len();
            out.push((Vec::new(), false));
        }
        out[slot[top]].0.push(index);
    }
    for index in unpaired {
        let top = root(&mut parent, index);
        out[slot[top]].1 = true;
    }
    (out, open)
}

/// `tris` cut into solids. A closed shell that encloses negative volume is a hollow in the
/// smallest closed shell around it, or a solid of its own, turned inside out, when none is. The
/// open shells are one more solid.
fn solids_of(tris: &[Tri], shells: Vec<(Vec<usize>, bool)>) -> Vec<Vec<Tri>> {
    let mut closed: Vec<(Vec<Tri>, f64)> = Vec::new();
    let mut open: Vec<Tri> = Vec::new();
    for (indices, is_open) in shells {
        let shell: Vec<Tri> = indices.iter().map(|&index| tris[index]).collect();
        if is_open {
            open.extend(shell);
        } else {
            let volume = signed_volume(&shell);
            closed.push((shell, volume));
        }
    }
    let mut into: Vec<usize> = (0..closed.len()).collect();
    if closed.iter().any(|(_, volume)| *volume < 0.0) {
        let bounds: Vec<Aabb> = closed
            .iter()
            .map(|(shell, _)| bounds_of(shell.iter().flat_map(|tri| tri.p)))
            .collect();
        // A shell asked about a few times is tried triangle by triangle; one asked about more
        // gets a tree, which costs about as much to grow as those few tries.
        let mut asked = vec![0_usize; closed.len()];
        let mut trees: Vec<Option<Mesh>> = closed.iter().map(|_| None).collect();
        for (index, (shell, volume)) in closed.iter().enumerate() {
            if *volume >= 0.0 {
                continue;
            }
            let bound = bounds[index];
            let [a, b, c] = shell[0].p;
            let on = [0, 1, 2].map(|k| (a[k] + b[k] + c[k]) / 3.0);
            let mut best: Option<usize> = None;
            for (at, (holder, size)) in closed.iter().enumerate() {
                let around = (0..3).all(|k| {
                    bounds[at].min[k] <= bound.min[k] && bounds[at].max[k] >= bound.max[k]
                });
                if *size <= 0.0 || !around || best.is_some_and(|so_far| closed[so_far].1 <= *size) {
                    continue;
                }
                asked[at] += 1;
                let holds = if asked[at] <= 8 {
                    winds(on, holder)
                } else {
                    inside(on, trees[at].get_or_insert_with(|| mesh_of(holder.clone())))
                };
                if holds {
                    best = Some(at);
                }
            }
            if let Some(best) = best {
                into[index] = best;
            }
        }
    }
    let mut solids: Vec<Vec<Tri>> = vec![Vec::new(); closed.len()];
    for (index, (shell, _)) in closed.into_iter().enumerate() {
        solids[into[index]].extend(shell);
    }
    solids.retain(|solid| !solid.is_empty());
    if !open.is_empty() {
        solids.push(open);
    }
    solids
}

/// A tree of bounds over `bound`: each branch splits its triangles in half along the longest
/// spread of their middles.
fn grow(bound: &[Aabb]) -> (Vec<Branch>, Vec<usize>) {
    let mut order: Vec<usize> = (0..bound.len()).collect();
    let mut tree = Vec::new();
    let Some(&first) = bound.first() else {
        return (tree, order);
    };
    let blank = Branch {
        bound: first,
        below: Below::Leaf(0, 0),
    };
    tree.push(blank);
    let mut stack = vec![(0, 0, order.len())];
    while let Some((at, from, to)) = stack.pop() {
        let mut all = bound[order[from]];
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for &index in &order[from..to] {
            let one = &bound[index];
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
        let key = |index: &usize| bound[*index].min[axis] + bound[*index].max[axis];
        order[from..to]
            .select_nth_unstable_by(mid - from, |a, b| key(a).total_cmp(&key(b)).then(a.cmp(b)));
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
    (tree, order)
}

impl Mesh {
    /// Calls `visit` with each triangle whose bounds `hits` takes.
    fn each(&self, hits: impl Fn(&Aabb) -> bool, mut visit: impl FnMut(&Tri)) {
        if self.tree.is_empty() {
            return;
        }
        let mut stack = vec![0];
        while let Some(at) = stack.pop() {
            let branch = &self.tree[at];
            if !hits(&branch.bound) {
                continue;
            }
            match branch.below {
                Below::Split(low, high) => {
                    stack.push(high);
                    stack.push(low);
                }
                Below::Leaf(from, to) => {
                    for &index in &self.order[from..to] {
                        if hits(&self.bound[index]) {
                            visit(&self.tris[index]);
                        }
                    }
                }
            }
        }
    }
}

/// How far `case` reaches into `solid`. `None` when it stays out or only touches. A body `slides`:
/// once its faces pass each other it may sit past them, as a part moves out of the way. A
/// keepout does not, since its depth is how far the case reaches into the room it keeps.
pub(super) fn reach(solid: &Obb, case: &Case, slides: bool) -> Option<Reach> {
    let bound = obb_bounds(solid);
    if case.solids.iter().all(|mesh| misses(&bound, &mesh.all)) {
        return None;
    }
    let fit = Fit::new(solid, case, slides);
    let margin = fit.together.trial_by(MARGIN_MM);
    if fit.clears(&margin) {
        return (!fit.clears_together(&margin)).then_some(Reach::Depth(MARGIN_MM));
    }
    if fit.each.iter().any(Clash::held) {
        return Some(Reach::Inside);
    }
    Some(Reach::Depth(fit.depth()))
}

/// How far `case` reaches into the body `solid`, which it reaches into, counting a body one
/// solid holds: the pull at which the body, its faces past each other, slides out of the case.
pub(super) fn depth(solid: &Obb, case: &Case) -> f64 {
    Fit::new(solid, case, true).depth()
}

/// Whether `depth`, which [`reach`] or [`depth`] gave for `solid`, is all of it: the box pulled in
/// by it clears the solids together, and not only one by one. When it does not, the case reaches
/// at least that deep.
pub(super) fn exact(solid: &Obb, case: &Case, slides: bool, depth: f64) -> bool {
    let fit = Fit::new(solid, case, slides);
    fit.clears_together(&fit.together.trial_by(depth))
}

/// Which faces of the keepout `solid`, each axis's low then high, must pull in by `depth` for it
/// to clear `case` while the others stay where they are. `depth` is one [`reach`] gave. A face is kept
/// pulled only if letting it go back would leave a clash, so the faces named are enough and each
/// of them is needed.
pub(super) fn faces(solid: &Obb, case: &Case, depth: f64) -> [[bool; 2]; 3] {
    let fit = Fit::new(solid, case, false);
    // A sheet's gap must be wider than a seam, and the depth can sit within one of a face.
    let by = depth + 2.0 * SEAM_MM;
    let mut pull = [[by; 2]; 3];
    for k in 0..3 {
        for side in 0..2 {
            pull[k][side] = 0.0;
            if !fit.clears(&fit.together.trial(pull)) {
                pull[k][side] = by;
            }
        }
    }
    pull.map(|ends| ends.map(|end| end > 0.0))
}

/// A box and each solid of a case around it, one by one and together.
struct Fit<'a> {
    each: Vec<Clash<'a>>,
    together: Clash<'a>,
}

impl<'a> Fit<'a> {
    fn new(solid: &'a Obb, case: &'a Case, slides: bool) -> Self {
        Fit {
            each: case
                .solids
                .iter()
                .map(|mesh| Clash::new(solid, vec![mesh], slides))
                .collect(),
            together: Clash::new(solid, case.solids.iter().collect(), slides),
        }
    }

    /// Whether the box clears every solid as `trial` pulls it in.
    fn clears(&self, trial: &Trial) -> bool {
        self.each.iter().all(|clash| clash.clears(trial))
    }

    fn clears_by(&self, pull: f64) -> bool {
        self.clears(&self.together.trial_by(pull))
    }

    /// Whether the box, which clears each solid as `trial` pulls it in, is shown to clear them
    /// all at once. A box with no sheet, or that meets one solid, does. A sheet that crosses no
    /// surface of any solid is wholly in or out of each, so with a free axis or two each gap
    /// between the pieces is tried. With every axis free, it is a point found beside a piece of
    /// surface and outside every solid.
    fn clears_together(&self, trial: &Trial) -> bool {
        if !trial.sheet.contains(&true)
            || self.each.iter().filter(|clash| clash.meets(trial)).count() < 2
        {
            return true;
        }
        self.together.clears(trial)
    }

    /// The least pull that clears every solid.
    fn depth(&self) -> f64 {
        let half = self.together.solid.half;
        let widest = half.iter().fold(0.0_f64, |most, extent| most.max(*extent));
        let far = self.together.far();
        // Past twice the largest half size every axis is a sheet free across the box. A body a
        // solid holds slides out further.
        let mut short = MARGIN_MM;
        let mut clear = (2.0 * widest).max(2.0 * MARGIN_MM);
        while clear < far && !self.clears_by(clear) {
            short = clear;
            clear = (2.0 * clear).min(far);
        }
        while clear - short > DEPTH_TOLERANCE_MM {
            let mid = short + (clear - short) * 0.5;
            if mid <= short || mid >= clear {
                break;
            }
            if self.clears_by(mid) {
                clear = mid;
            } else {
                short = mid;
            }
        }
        clear
    }
}

/// A box and solids around it.
struct Clash<'a> {
    solid: &'a Obb,
    meshes: Vec<&'a Mesh>,
    /// Whether a sheet may sit past the box's faces.
    slides: bool,
    /// The last point in the box's frame asked about, and whether it is in a solid.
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
    fn new(solid: &'a Obb, meshes: Vec<&'a Mesh>, slides: bool) -> Self {
        Clash {
            solid,
            meshes,
            slides,
            asked: Cell::new(None),
        }
    }

    fn inside(&self, local: [f64; 3]) -> bool {
        let point = self.solid.world(local);
        self.meshes.iter().any(|mesh| inside(point, mesh))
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

    /// A pull past which some axis is a sheet free to sit beyond every solid.
    fn far(&self) -> f64 {
        let Some(all) = union_bounds(&self.meshes.iter().map(|mesh| mesh.all).collect::<Vec<_>>())
        else {
            return 2.0 * MARGIN_MM;
        };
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
        for mesh in &self.meshes {
            mesh.each(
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
            if done.get() {
                break;
            }
        }
        done.get()
    }

    /// Whether the box clears the solids as `trial` pulls it in.
    fn clears(&self, trial: &Trial) -> bool {
        let region = self.region(trial);
        if self.meshes.iter().all(|mesh| misses(&region, &mesh.all)) {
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

    /// Whether some surface meets the box `trial` sweeps, or a solid holds its middle.
    fn meets(&self, trial: &Trial) -> bool {
        let region = self.region(trial);
        !self.meshes.iter().all(|mesh| misses(&region, &mesh.all))
            && (self.pieces(trial, |_, _| true) || self.inside_kept(trial.mid()))
    }

    /// Whether one solid holds all of the box: a point anywhere in it is in the solid.
    fn held(&self) -> bool {
        let half = self.solid.half;
        let whole = Trial {
            lo: half.map(|extent| -extent),
            hi: half,
            sheet: [true; 3],
        };
        !self.clears(&whole)
    }

    /// One axis `k` is a sheet. A sheet clears where no surface crosses it and no solid fills
    /// it.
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
        lines.into_iter().any(|x| {
            let mut spans: Vec<(f64, f64)> = shadows
                .iter()
                .filter_map(|shadow| cut_at(shadow, x))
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
    /// outside of a solid is in there and its middle is not, some of the solid's surface is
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

fn bounds_of(points: impl Iterator<Item = [f64; 3]>) -> Aabb {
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

/// Whether `tris` enclose next to no volume for their size, as when every face is drawn both
/// ways round.
pub(super) fn encloses_nothing(tris: &[Tri]) -> bool {
    let volume = signed_volume(tris);
    let bound: Vec<Aabb> = tris.iter().map(tri_bounds).collect();
    let Some(all) = union_bounds(&bound) else {
        return true;
    };
    let size: f64 = (0..3).map(|k| all.max[k] - all.min[k]).product();
    volume.abs().partial_cmp(&(size * 1e-6)) != Some(Ordering::Greater)
}

/// The volume `tris` enclose, in mm³, below zero for a mesh turned inside out.
fn signed_volume(tris: &[Tri]) -> f64 {
    tris.iter()
        .map(|tri| dot(tri.p[0], cross(tri.p[1], tri.p[2])))
        .sum::<f64>()
        / 6.0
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

/// Whether `point` is in the solid: at least two of three rays have a winding number other
/// than zero.
fn inside(point: [f64; 3], mesh: &Mesh) -> bool {
    if (0..3).any(|k| !(point[k] >= mesh.all.min[k] && point[k] <= mesh.all.max[k])) {
        return false;
    }
    let mut votes = 0;
    for dir in ray_dirs() {
        let mut winding: i64 = 0;
        mesh.each(
            |bound| slab(point, dir, bound),
            |tri| {
                if let Some(side) = crossing(point, dir, tri) {
                    winding += side;
                }
            },
        );
        if winding != 0 {
            votes += 1;
        }
    }
    votes >= 2
}

/// [`inside`] for triangles with no tree, each of them tried.
fn winds(point: [f64; 3], tris: &[Tri]) -> bool {
    ray_dirs()
        .into_iter()
        .filter(|dir| {
            tris.iter()
                .filter_map(|tri| crossing(point, *dir, tri))
                .sum::<i64>()
                != 0
        })
        .count()
        >= 2
}

fn ray_dirs() -> [[f64; 3]; 3] {
    // Unequal components, so a ray through a box centre misses the diagonals of its faces.
    let raw: [[f64; 3]; 3] = [[3.0, 0.4, 0.9], [0.5, 3.0, 0.8], [0.7, 0.3, 3.0]];
    raw.map(|dir| {
        let len = (dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2]).sqrt();
        dir.map(|component| component / len)
    })
}

/// +1 where a ray leaves through a triangle, -1 where it enters, taking a triangle's outside as
/// the side its corners turn counterclockwise from. `None` when it misses.
fn crossing(origin: [f64; 3], dir: [f64; 3], tri: &Tri) -> Option<i64> {
    let edge1 = sub(tri.p[1], tri.p[0]);
    let edge2 = sub(tri.p[2], tri.p[0]);
    let pvec = cross(dir, edge2);
    let det = dot(edge1, pvec);
    if det.abs() < NO_AREA {
        return None;
    }
    let inv = 1.0 / det;
    let tvec = sub(origin, tri.p[0]);
    let u = dot(tvec, pvec) * inv;
    let qvec = cross(tvec, edge1);
    let v = dot(dir, qvec) * inv;
    // The boundary is left out, so a ray that skims an edge is not counted twice.
    if u < 0.0 || v < 0.0 || u + v >= 1.0 {
        return None;
    }
    let distance = dot(edge2, qvec) * inv;
    (distance > 1e-8).then_some(if det < 0.0 { 1 } else { -1 })
}

fn slab(origin: [f64; 3], dir: [f64; 3], bound: &Aabb) -> bool {
    let mut enter: f64 = 0.0;
    let mut leave = f64::INFINITY;
    for k in 0..3 {
        if dir[k].abs() < 1e-15 {
            if origin[k] < bound.min[k] || origin[k] > bound.max[k] {
                return false;
            }
            continue;
        }
        let inv = 1.0 / dir[k];
        let mut near = (bound.min[k] - origin[k]) * inv;
        let mut far = (bound.max[k] - origin[k]) * inv;
        if near > far {
            std::mem::swap(&mut near, &mut far);
        }
        enter = enter.max(near);
        leave = leave.min(far);
        if enter > leave {
            return false;
        }
    }
    leave >= 0.0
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
    bounds_of(tri.p.into_iter())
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
/// read as triangles. Points and lines bound nothing and are passed over.
pub(super) fn mesh_triangles(glb: &[u8]) -> Result<Shape, Unread> {
    let (json, bin) = glb_parts(glb).ok_or(Unread::NotGlb)?;
    let nodes = json
        .get("nodes")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let scene = json.get("scene").and_then(Value::as_u64).unwrap_or(0) as usize;
    let roots = json
        .get("scenes")
        .and_then(|scenes| scenes.get(scene))
        .and_then(|scene| scene.get("nodes"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let [root] = roots else {
        return Err(Unread::Roots(roots.len()));
    };
    let Some(root) = root.as_u64().and_then(|index| nodes.get(index as usize)) else {
        return Err(Unread::Roots(0));
    };
    if root.get("mesh").is_some() {
        return Err(Unread::RootMesh);
    }
    if !only_turn(root) {
        return Err(Unread::RootTurn);
    }
    let root_index = roots[0].as_u64().unwrap_or(0) as usize;
    let mut out = Vec::new();
    let mut left = BTreeSet::new();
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
        let world = parent.mul(&Mat4::from_gltf_node(node));
        if let Some(mesh) = node.get("mesh") {
            match mesh.as_u64() {
                Some(mesh) => emit_mesh(&json, bin, mesh, &world, &mut out, &mut left),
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
        stack.push((child.as_u64().map(|index| index as usize), world, depth));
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
    let json_len = u32::from_le_bytes(glb[12..16].try_into().ok()?) as usize;
    let json_end = 20 + json_len;
    let json = serde_json::from_slice(glb.get(20..json_end)?).ok()?;
    if glb.len() < json_end + 8 || &glb[json_end + 4..json_end + 8] != b"BIN\0" {
        return Some((json, &[]));
    }
    let bin_len = u32::from_le_bytes(glb[json_end..json_end + 4].try_into().ok()?) as usize;
    let bin_at = json_end + 8;
    let bin = glb.get(bin_at..bin_at + bin_len).unwrap_or(&[]);
    Some((json, bin))
}

fn emit_mesh(
    json: &Value,
    bin: &[u8],
    mesh: u64,
    world: &Mat4,
    out: &mut Vec<Tri>,
    left: &mut BTreeSet<Left>,
) {
    let mirrored = dot(world.column(0), cross(world.column(1), world.column(2))) < 0.0;
    let Some(prims) = json
        .get("meshes")
        .and_then(|meshes| meshes.get(mesh as usize))
        .and_then(|mesh| mesh.get("primitives"))
        .and_then(Value::as_array)
    else {
        left.insert(Left::Unreadable);
        return;
    };
    for prim in prims {
        let Some(mode) = prim.get("mode").map_or(Some(4), Value::as_u64) else {
            left.insert(Left::Unreadable);
            continue;
        };
        // Points and lines.
        if mode < 4 {
            continue;
        }
        if mode > 6 {
            left.insert(Left::Drawn);
            continue;
        }
        let Some(pos) = prim
            .get("attributes")
            .and_then(|attrs| attrs.get("POSITION"))
            .and_then(Value::as_u64)
            .and_then(|index| read_vec3(json, bin, index))
        else {
            left.insert(Left::Unreadable);
            continue;
        };
        let indices = match prim.get("indices") {
            None => (0..pos.len() as u32).collect(),
            Some(index) => match index
                .as_u64()
                .and_then(|index| read_indices(json, bin, index))
            {
                Some(indices) => indices,
                None => {
                    left.insert(Left::Unreadable);
                    continue;
                }
            },
        };
        let count = indices.len();
        let corners: Vec<[u32; 3]> = match mode {
            4 => {
                if count % 3 != 0 {
                    left.insert(Left::Unreadable);
                }
                indices
                    .chunks_exact(3)
                    .map(|three| [three[0], three[1], three[2]])
                    .collect()
            }
            5 => (2..count)
                .map(|at| {
                    if at % 2 == 0 {
                        [indices[at - 2], indices[at - 1], indices[at]]
                    } else {
                        [indices[at - 2], indices[at], indices[at - 1]]
                    }
                })
                .collect(),
            _ => (2..count)
                .map(|at| [indices[at - 1], indices[at], indices[0]])
                .collect(),
        };
        for corner in corners {
            let [Some(a), Some(b), Some(c)] = corner.map(|index| pos.get(index as usize).copied())
            else {
                left.insert(Left::Unreadable);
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
                left.insert(Left::NotFinite);
                continue;
            }
            // A mirrored node turns each face's corners the other way round.
            let p = if mirrored { [a, c, b] } else { [a, b, c] };
            out.push(Tri { p });
        }
    }
}

fn read_vec3(json: &Value, bin: &[u8], index: u64) -> Option<Vec<[f64; 3]>> {
    let acc = json.get("accessors")?.get(index as usize)?;
    if acc.get("type").and_then(Value::as_str) != Some("VEC3")
        || acc.get("componentType") != Some(&Value::from(5126))
    {
        return None;
    }
    let count = acc.get("count").and_then(Value::as_u64)? as usize;
    let (offset, stride) = view_span(json, bin, acc, 12)?;
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let at = offset + index * stride;
        out.push([
            f32_at(bin, at)? as f64,
            f32_at(bin, at + 4)? as f64,
            f32_at(bin, at + 8)? as f64,
        ]);
    }
    Some(out)
}

fn read_indices(json: &Value, bin: &[u8], index: u64) -> Option<Vec<u32>> {
    let acc = json.get("accessors")?.get(index as usize)?;
    if acc.get("type").and_then(Value::as_str) != Some("SCALAR") {
        return None;
    }
    let size = match acc.get("componentType").and_then(Value::as_u64)? {
        5121 => 1,
        5123 => 2,
        5125 => 4,
        _ => return None,
    };
    let count = acc.get("count").and_then(Value::as_u64)? as usize;
    let (offset, stride) = view_span(json, bin, acc, size)?;
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let at = offset + index * stride;
        let value = match size {
            1 => *bin.get(at)? as u32,
            2 => u16::from_le_bytes(bin.get(at..at + 2)?.try_into().ok()?) as u32,
            _ => u32::from_le_bytes(bin.get(at..at + 4)?.try_into().ok()?),
        };
        out.push(value);
    }
    Some(out)
}

fn view_span(json: &Value, bin: &[u8], acc: &Value, packed: usize) -> Option<(usize, usize)> {
    let view = json
        .get("bufferViews")?
        .get(acc.get("bufferView").and_then(Value::as_u64)? as usize)?;
    if view.get("buffer").and_then(Value::as_u64).unwrap_or(0) != 0 {
        return None;
    }
    let base = view.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize
        + acc.get("byteOffset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let stride = view
        .get("byteStride")
        .and_then(Value::as_u64)
        .map(|stride| stride as usize)
        .unwrap_or(packed);
    if stride < packed || base + packed > bin.len() {
        return None;
    }
    Some((base, stride))
}

fn f32_at(bin: &[u8], at: usize) -> Option<f32> {
    Some(f32::from_le_bytes(bin.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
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

    fn case_of(tris: &[Tri]) -> Case {
        placed_case(&split(tris), &here())
    }

    /// How far a case reaches into a box, as the lint says it.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Got {
        Depth(Depth),
        Inside,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Depth {
        mm: f64,
        at_least: bool,
    }

    /// [`super::reach`] for a body, which slides, with whether its depth is all of it.
    fn reach(solid: &Obb, case: &Case) -> Option<Got> {
        super::reach(solid, case, true).map(|reach| match reach {
            Reach::Inside => Got::Inside,
            Reach::Depth(mm) => Got::Depth(Depth {
                mm,
                at_least: !exact(solid, case, true, mm),
            }),
        })
    }

    fn depth(mm: f64) -> Option<Got> {
        Some(Got::Depth(Depth {
            mm,
            at_least: false,
        }))
    }

    fn at_least(mm: f64) -> Option<Got> {
        Some(Got::Depth(Depth { mm, at_least: true }))
    }

    /// Whether `a` and `b` are the same, a depth to within 1e-3 mm.
    fn same(a: Option<Got>, b: Option<Got>) -> bool {
        match (a, b) {
            (Some(Got::Depth(a)), Some(Got::Depth(b))) => {
                a.at_least == b.at_least && (a.mm - b.mm).abs() <= 1e-3
            }
            (a, b) => a == b,
        }
    }

    #[test]
    fn the_fit_depth_of_a_wall_in_a_box_has_the_same_bits_on_every_target() {
        let depth = |solid: Obb, case: &Case| match reach(&solid, case) {
            Some(Got::Depth(Depth {
                mm,
                at_least: false,
            })) => mm,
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
        assert!(
            matches!(reach(&cube(), &cut), Some(Got::Depth(depth)) if shown(depth.mm) == 0.1 && !depth.at_least)
        );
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
        assert_eq!(split(&one).open, 0);
        assert_eq!(split(&twice).open, 0);
        assert_eq!(split(&one[2..]).open, 4);
        let mut both = one.clone();
        both.extend(inverted);
        assert!(!encloses_nothing(&one));
        assert!(encloses_nothing(&both));
    }

    /// A box from `min` to `max`, in mm.
    type Block = ([f64; 3], [f64; 3]);

    fn blocks_mesh(blocks: &[Block]) -> Vec<Tri> {
        blocks
            .iter()
            .flat_map(|(min, max)| solid(*min, *max))
            .collect()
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
    /// give. A lower bound must be no deeper than what the blocks give.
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
            let truth = match (case.want, blocks) {
                (Some(Got::Depth(want)), Some(Got::Depth(blocks))) if want.at_least => {
                    blocks.mm >= want.mm - 1e-3
                }
                (want, blocks) => same(want, blocks),
            };
            assert!(
                same(got, case.want) && truth,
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
        let got = depth_of(&plate, &case);
        assert!(!got.at_least && (got.mm - 2.5).abs() < 1e-3, "{got:?}");
    }

    fn depth_of(solid: &Obb, case: &Case) -> Depth {
        let mm = super::depth(solid, case);
        Depth {
            mm,
            at_least: !exact(solid, case, true, mm),
        }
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
            let got = depth_of(&solid, &case);
            assert!(
                reach(&solid, &case) == Some(Got::Inside)
                    && blocks_say == Some(Got::Inside)
                    && !got.at_least
                    && (got.mm - slide).abs() <= 1e-3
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
    fn closed_solids_that_overlap_clash_as_one_and_are_deep_at_least_as_either() {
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
            assert_eq!(split(&blocks_mesh(&blocks)).open, 0);
            check(&[of_blocks("two walls", cube, &blocks, at_least(5.0 + c))]);
        }
        check(&[
            of_blocks(
                "a block in two walls that overlap",
                ([-4.0; 3], [-3.0; 3]),
                &walls(2.0),
                Some(Got::Inside),
            ),
            of_blocks(
                "a cube the overlap of two walls fills",
                cube,
                &[
                    ([-10.0, -10.0, -10.0], [2.0, 10.0, 10.0]),
                    ([-1.0, -10.0, -10.0], [10.0, 10.0, 10.0]),
                ],
                at_least(7.0),
            ),
            of_blocks(
                "two walls that overlap, 0.3 mm into the cube",
                cube,
                &[
                    ([-10.0, -10.0, -10.0], [-4.7, 10.0, 10.0]),
                    ([-10.0, -10.0, -10.0], [-4.8, 10.0, 10.0]),
                ],
                depth(0.3),
            ),
        ]);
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
    fn two_turned_solids_that_overlap_are_never_read_as_filling_a_box_they_leave_open() {
        // x + y <= sum and y + z <= sum leave the cube's corner open, so it comes clear once a
        // point past sum / 2 on every axis is in it. Each solid alone takes as long, and the two
        // together are said to take at least that.
        let r = FRAC_1_SQRT_2;
        let (a, b) = ([r, r, 0.0], [0.0, r, r]);
        let z = [0.0, 0.0, 1.0];
        let y = [0.0, 1.0, 0.0];
        for (sum, half, sides, flip, want) in [
            (6.0, 30.0, [z, z], false, "8.0"),
            (9.0, 8.0, [y, y], true, "9.5"),
        ] {
            let both = [
                wall(a, sum * r, half, sides[0], false),
                wall(b, sum * r, half, sides[1], flip),
            ];
            assert_eq!(split(&both.concat()).open, 0);
            let cube = obb_of([-5.0; 3], [5.0; 3], &here());
            let got = reach(&cube, &case_of(&both.concat()));
            let mm: f64 = want.parse().expect("a number");
            assert!(same(got, at_least(mm)), "{sum}: {got:?}");
            assert_eq!(
                scene_of(
                    &mesh_glb(&both),
                    &block(),
                    Some(&body_glb([-5.0; 3], [5.0; 3]))
                ),
                vec![format!(
                    "scene.fit: `block` cuts at least {want} mm into `case`"
                )]
            );
        }
    }

    #[test]
    fn a_hollow_belongs_to_the_shell_around_it_and_not_a_solid_beside_it() {
        // A boss of its own runs into the hollow of a box. A body in the hollow clear of the boss
        // is clear, and one in the boss is inside it.
        let mut tris = hollow(([-30.0; 3], [30.0; 3]), ([-10.0; 3], [10.0; 3]));
        tris.extend(solid([-12.0, -3.0, -3.0], [0.0, 3.0, 3.0]));
        let case = case_of(&tris);
        assert_eq!(case.solids.len(), 2);
        let clear = obb_of([2.0, -2.0, -2.0], [8.0, 2.0, 2.0], &here());
        assert_eq!(reach(&clear, &case), None);
        let held = obb_of([-8.0, -2.0, -2.0], [-2.0, 2.0, 2.0], &here());
        assert_eq!(reach(&held, &case), Some(Got::Inside));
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
        assert_eq!(split(&tris).open, 0);
        assert!(!encloses_nothing(&tris));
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
        assert_eq!(split(&tris).open, 0);
        assert!(!encloses_nothing(&tris));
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
            solid([-5.0, -5.0, 2.0], [5.0, 25.0, 4.0]),
            solid([35.0, -5.0, 2.0], [45.0, 25.0, 4.0]),
            solid([1.0, 5.0, 4.0], [4.0, 8.0, 4.5]),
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
    fn a_mesh_that_is_not_closed_warns_once() {
        let slab = solid([-50.0, -50.0, -10.0], [50.0, 50.0, 10.0]);
        let body = body_glb([0.0; 3], [10.0, 10.0, 5.0]);
        let mut open = slab.clone();
        open.drain(2..4);
        let lines = scene_of(&mesh_glb(&[open]), &block(), Some(&body));
        let about_mesh: Vec<_> = lines
            .iter()
            .filter(|line| line.contains("mesh is open"))
            .collect();
        assert_eq!(about_mesh.len(), 1, "{lines:#?}");
        assert!(
            about_mesh[0].starts_with("scene.fit_unchecked: `case`'s mesh is open at 4 edges"),
            "{lines:#?}"
        );

        let mut twice = slab.clone();
        twice.extend(slab.clone());
        assert_eq!(
            scene_of(&mesh_glb(&[twice]), &block(), Some(&body)),
            vec!["scene.fit: `block` is inside `case`'s solid".to_string()]
        );

        let mut both = slab.clone();
        both.extend(reversed(&slab));
        let lines = scene_of(&mesh_glb(&[both]), &block(), Some(&body));
        assert_eq!(
            lines
                .iter()
                .filter(|line| line.contains("encloses no volume"))
                .count(),
            1,
            "{lines:#?}"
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
        let lines = scene_of(&pack(&odd, bin), &block(), Some(&body));
        assert!(lines.contains(&unread.to_string()), "{lines:#?}");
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
