//! Reads a STEP file, ISO 10303-21, as triangles with colours, names and the tree of parts.
//!
//! [`read`] takes the file's bytes and gives a [`Model`] in millimetres. [`glb::write`] turns
//! the model into a GLB. The same bytes give the same model on every machine. A file that is
//! broken or too big ends in an [`Error`] that says why, and what a file holds beyond the
//! reader's reach is left out with a line in [`Model::warnings`].

mod assembly;
mod body;
mod bspline;
mod cdt;
mod curve;
mod face;
mod geometry;
pub mod glb;
pub mod math;
mod part21;
mod style;
mod surface;

use std::fmt;

pub use face::FaceMesh;
use math::{Bounds, Placement, V3};
pub use style::Colour;

/// How fine the triangles are, and where reading stops.
#[derive(Clone, Debug)]
pub struct Options {
    /// The furthest a triangle may be off the shape, in millimetres. Without one it follows
    /// from each solid's size.
    pub chord: Option<f64>,
    /// The most a surface may turn over one triangle, in radians.
    pub angle: f64,
    pub max_bytes: usize,
    pub max_triangles: usize,
    pub max_nodes: usize,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            chord: None,
            angle: 0.2,
            max_bytes: 200 << 20,
            max_triangles: 5_000_000,
            max_nodes: 100_000,
        }
    }
}

/// Why a file gives no model.
#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    NotStep,
    Syntax {
        line: usize,
        what: String,
    },
    TooBig(String),
    /// A part sits inside itself.
    Loop(String),
    /// The file reads but holds no solid or surface, with what was left out.
    NoShape(Vec<String>),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotStep => write!(f, "this is not a STEP file"),
            Error::Syntax { line, what } => {
                write!(f, "the STEP file is broken at line {line}: {what}")
            }
            Error::TooBig(what) => write!(f, "the STEP file is too big: {what}"),
            Error::Loop(name) => write!(f, "the part `{name}` sits inside itself"),
            Error::NoShape(why) => {
                write!(f, "the STEP file holds no solid or surface")?;
                why.first().map_or(Ok(()), |w| write!(f, ": {w}"))
            }
        }
    }
}

impl std::error::Error for Error {}

/// Everything a file shows.
#[derive(Clone, Debug, Default)]
pub struct Model {
    pub shapes: Vec<Shape>,
    pub nodes: Vec<Node>,
    /// The nodes that sit in no other.
    pub roots: Vec<usize>,
    /// What was left out or drawn another way than the file says.
    pub warnings: Vec<String>,
}

/// A shape, kept once however often it is placed.
#[derive(Clone, Debug)]
pub struct Shape {
    pub name: String,
    pub bodies: Vec<Body>,
}

/// One solid or shell.
#[derive(Clone, Debug)]
pub struct Body {
    pub name: String,
    pub points: Vec<V3>,
    pub faces: Vec<Face>,
    /// Whether the file calls it a solid.
    pub solid: bool,
    /// How many triangle sides have no other side against them. Zero means closed.
    pub open_edges: usize,
}

#[derive(Clone, Debug)]
pub struct Face {
    /// The face's number in the file.
    pub number: u64,
    pub colour: Option<Colour>,
    pub mesh: FaceMesh,
}

/// A part in its place.
#[derive(Clone, Debug)]
pub struct Node {
    pub name: String,
    pub placement: Placement,
    pub shape: Option<usize>,
    pub children: Vec<usize>,
    /// A colour for this use of the shape, over its own.
    pub colour: Option<Colour>,
}

/// The most values a file may hold, about 500 MB in memory. Real files of 200 MB stay below it.
const MAX_VALUES: usize = 20_000_000;

/// Reads a file.
pub fn read(bytes: &[u8], options: &Options) -> Result<Model, Error> {
    if bytes.len() > options.max_bytes {
        return Err(Error::TooBig(format!(
            "it has {} MB and the most is {} MB",
            bytes.len() >> 20,
            options.max_bytes >> 20
        )));
    }
    let file = part21::parse(bytes, MAX_VALUES)?;
    assembly::read(&file, options)
}

/// What a model measures, every part counted where it sits.
#[derive(Clone, Debug)]
pub struct Measures {
    /// Cubic millimetres inside the solids.
    pub volume: f64,
    pub area: f64,
    /// The middle of the solids' mass, all of one density.
    pub centre: V3,
    pub bounds: Bounds,
    pub triangles: usize,
    pub solids: usize,
    pub open_edges: usize,
    /// Open edges of solids, which should have none.
    pub open_solid_edges: usize,
    /// Each solid's volume and its middle.
    pub each: Vec<(f64, V3)>,
}

impl Model {
    /// Every node with a shape, and where it sits in the whole.
    pub fn placed(&self) -> Vec<(usize, Placement, Option<Colour>)> {
        let mut out = Vec::new();
        let mut todo: Vec<(usize, Placement, Option<Colour>)> = self
            .roots
            .iter()
            .rev()
            .map(|r| (*r, Placement::IDENTITY, None))
            .collect();
        while let Some((i, outer, colour)) = todo.pop() {
            let n = &self.nodes[i];
            let here = outer.after(&n.placement);
            let colour = colour.or(n.colour);
            if n.shape.is_some() {
                out.push((i, here, colour));
            }
            todo.extend(n.children.iter().rev().map(|c| (*c, here, colour)));
        }
        out
    }

    pub fn measure(&self) -> Measures {
        let mut m = Measures {
            volume: 0.0,
            area: 0.0,
            centre: V3::default(),
            bounds: Bounds::EMPTY,
            triangles: 0,
            solids: 0,
            open_edges: 0,
            open_solid_edges: 0,
            each: Vec::new(),
        };
        let mut moment = V3::default();
        for (i, at, _) in self.placed() {
            let Some(shape) = self.nodes[i].shape else {
                continue;
            };
            for b in &self.shapes[shape].bodies {
                let pts: Vec<V3> = b.points.iter().map(|p| at.point(*p)).collect();
                pts.iter().for_each(|p| m.bounds.add(*p));
                let o = pts.first().copied().unwrap_or_default();
                let (mut volume, mut first) = (0.0, V3::default());
                for f in &b.faces {
                    m.triangles += f.mesh.triangles.len();
                    for t in &f.mesh.triangles {
                        let [p, q, r] = t.map(|i| pts[f.mesh.points[i as usize] as usize] - o);
                        m.area += (q - p).cross(r - p).len() / 2.0;
                        let v = p.dot(q.cross(r)) / 6.0;
                        volume += v;
                        first = first + (p + q + r) * (v / 4.0);
                    }
                }
                m.open_edges += b.open_edges;
                if b.solid {
                    m.solids += 1;
                    m.open_solid_edges += b.open_edges;
                    m.volume += volume.abs();
                    let sign = if volume < 0.0 { -1.0 } else { 1.0 };
                    let own = first * sign + o * volume.abs();
                    moment = moment + own;
                    m.each
                        .push((volume.abs(), own * (1.0 / volume.abs().max(1e-300))));
                }
            }
        }
        if m.volume > 0.0 {
            m.centre = moment * (1.0 / m.volume);
        }
        m
    }
}
