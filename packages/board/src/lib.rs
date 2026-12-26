//! A board as orbe reads one: an outline, pads with names and places, and copper that joins
//! them. [`holes`] makes a hole board of any size and [`kicad`] reads a KiCad board file. Both
//! give a [`Board`], and [`part`] writes it as a part folder, so a scene seats parts on either
//! the way it does on a breadboard.

pub mod copper;
pub mod guess;
pub mod holes;
pub mod kicad;
mod letters;
mod mesh;
pub mod part;
pub mod sexpr;

pub type P = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Round,
    Rect,
}

/// One place a lead is soldered. Several places may share a name, as a switch's joined legs do.
#[derive(Clone, Debug)]
pub struct Pad {
    /// The footprint it belongs to, by its index. None on a hole board.
    pub print: Option<usize>,
    pub name: String,
    pub at: P,
    pub size: P,
    /// Degrees, counterclockwise from above.
    pub angle: f64,
    pub shape: Shape,
    pub drill: Option<f64>,
    /// The copper layers it is on. `*` is every one.
    pub layers: Vec<String>,
    pub net: Option<String>,
    /// What the design calls it, such as `K`.
    pub function: Option<String>,
}

impl Pad {
    pub fn on(&self, layer: &str) -> bool {
        self.layers.iter().any(|on| on == "*" || on == layer)
    }

    /// Its corners, or points around it when it is round, `grow` mm out.
    pub fn edge(&self, grow: f64) -> Vec<P> {
        let (w, h) = (self.size[0] / 2.0 + grow, self.size[1] / 2.0 + grow);
        let local: Vec<P> = match self.shape {
            Shape::Rect => vec![[-w, -h], [w, -h], [w, h], [-w, h]],
            Shape::Round => {
                // A capsule, which is a circle when both sides are equal.
                let r = w.min(h);
                let (dx, dy) = (w - r, h - r);
                (0..16)
                    .map(|k| {
                        let a = (f64::from(k) + 0.5) * std::f64::consts::TAU / 16.0;
                        [
                            r * libm::cos(a) + dx * libm::cos(a).signum(),
                            r * libm::sin(a) + dy * libm::sin(a).signum(),
                        ]
                    })
                    .collect()
            }
        };
        let (s, c) = libm::sincos(self.angle.to_radians());
        let turn = |p: P| {
            [
                self.at[0] + p[0] * c - p[1] * s,
                self.at[1] + p[0] * s + p[1] * c,
            ]
        };
        local.into_iter().map(turn).collect()
    }
}

/// A run of copper of one width, or a silkscreen line.
#[derive(Clone, Debug)]
pub struct Track {
    pub from: P,
    pub to: P,
    pub width: f64,
    pub layer: String,
    pub net: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Fill {
    pub edge: Vec<P>,
    pub layer: String,
    pub net: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Print {
    /// As the design writes it, such as `R1`.
    pub reference: String,
    /// As a scene names it, unique on the board.
    pub name: String,
    pub value: String,
    /// The footprint's name with no library, such as `R_0805_2012Metric`.
    pub shape: String,
    pub under: bool,
}

/// The colours a board is drawn in, as sRGB hex.
#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub body: &'static str,
    pub copper: &'static str,
}

#[derive(Clone, Debug)]
pub struct Board {
    pub title: String,
    /// Where it comes from, for its summary.
    pub from: String,
    /// Counterclockwise from above, in mm, about the board's middle.
    pub outline: Vec<P>,
    pub thickness: f64,
    pub pads: Vec<Pad>,
    pub tracks: Vec<Track>,
    /// Each via's place and width.
    pub vias: Vec<(P, f64, Option<String>)>,
    pub fills: Vec<Fill>,
    /// Lines printed on it, on layer `F` or `B`.
    pub silk: Vec<Track>,
    /// Drills with no pad, such as mounting holes, with their width.
    pub drills: Vec<(P, f64)>,
    pub prints: Vec<Print>,
    /// The pads each piece of copper joins, by name.
    pub strips: Vec<Vec<String>>,
    pub look: Look,
}

pub(crate) fn far(a: P, b: P) -> f64 {
    libm::hypot(a[0] - b[0], a[1] - b[1])
}

/// How far `p` is from the segment `a` to `b`.
pub(crate) fn off(p: P, a: P, b: P) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let long = dx * dx + dy * dy;
    let t = if long == 0.0 {
        0.0
    } else {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / long).clamp(0.0, 1.0)
    };
    far(p, [a[0] + t * dx, a[1] + t * dy])
}

pub(crate) fn inside(p: P, edge: &[P]) -> bool {
    let mut odd = false;
    for (k, a) in edge.iter().enumerate() {
        let b = edge[(k + 1) % edge.len()];
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < (b[0] - a[0]) * (p[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            odd = !odd;
        }
    }
    odd
}
