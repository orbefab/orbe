//! Reads placements, curves and surfaces from their records, in millimetres.

use crate::bspline::{Implied, Knots, SplineCurve, SplineSurface};
use crate::curve::{Curve, Tolerance, follow};
use crate::math::{Frame, Placement, V3, v3};
use crate::part21::{File, Id, Val};
use crate::surface::{Shape, Surface};

/// The units of the numbers in one part of the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Units {
    /// Millimetres in one length.
    pub length: f64,
    /// Radians in one angle.
    pub angle: f64,
}

/// A surface and whether its outward side was turned over on the way in.
pub struct Oriented {
    pub surface: Surface,
    pub turned: bool,
}

/// The furthest a point may be and the longest a length, a thousand kilometres. Beyond it a
/// number is broken, and products of such numbers no longer compute.
const FAR: f64 = 1e9;
/// Curves may rest on curves, but not for ever.
const MAX_DEPTH: u32 = 12;

pub struct Geometry<'a> {
    pub file: &'a File<'a>,
    pub units: Units,
}

fn arg(args: &[Val], i: usize) -> Val {
    args.get(i).copied().unwrap_or(Val::Null)
}

impl Geometry<'_> {
    fn arg_id(&self, id: Id, i: usize) -> Option<Id> {
        self.file.id(arg(self.file.args(id), i))
    }

    fn length(&self, id: Id, i: usize) -> Option<f64> {
        let n = self.file.num(arg(self.file.args(id), i))? * self.units.length;
        (n.abs() < FAR).then_some(n)
    }

    fn triple(&self, v: Val) -> Option<V3> {
        let l = self.file.list(v);
        let n = |i: usize| l.get(i).map_or(Some(0.0), |v| self.file.num(*v));
        (l.len() >= 2).then_some(v3(n(0)?, n(1)?, n(2)?))
    }

    pub fn point(&self, id: Id) -> Option<V3> {
        let p = match self.file.kind(id) {
            "CARTESIAN_POINT" => self.triple(arg(self.file.args(id), 1)),
            "VERTEX_POINT" => return self.point(self.arg_id(id, 1)?),
            _ => self
                .file
                .part(id, "CARTESIAN_POINT")
                .and_then(|a| self.triple(arg(a, a.len().checked_sub(1)?))),
        }? * self.units.length;
        (p.len() < FAR).then_some(p)
    }

    fn direction(&self, id: Id) -> Option<V3> {
        (self.file.kind(id) == "DIRECTION")
            .then(|| self.triple(arg(self.file.args(id), 1)))?
            .filter(|d| d.len() < FAR)
    }

    pub fn frame(&self, id: Id) -> Option<Frame> {
        let o = self.point(self.arg_id(id, 1)?)?;
        let dir = |i| self.arg_id(id, i).and_then(|d| self.direction(d));
        match self.file.kind(id) {
            "AXIS2_PLACEMENT_3D" => Some(Frame::new(o, dir(2), dir(3))),
            "AXIS1_PLACEMENT" => Some(Frame::new(o, dir(2), None)),
            _ => None,
        }
    }

    /// A placement, which may also scale or mirror.
    pub fn placement(&self, id: Id) -> Option<Placement> {
        if let Some(f) = self.frame(id) {
            return Some(f.into());
        }
        // The attributes come after the record's name, however it is written.
        let args = match self.file.part(id, "CARTESIAN_TRANSFORMATION_OPERATOR_3D") {
            Some(a) if self.file.kind(id).is_empty() => {
                let base = self.file.part(id, "CARTESIAN_TRANSFORMATION_OPERATOR")?;
                let mut all = base[base.len().saturating_sub(4)..].to_vec();
                all.push(arg(a, 0));
                all
            }
            Some(a) => a[a.len().checked_sub(5)?..].to_vec(),
            None => return None,
        };
        let dir = |i: usize| self.file.id(arg(&args, i)).and_then(|d| self.direction(d));
        let o = self.point(self.file.id(arg(&args, 2))?)?;
        let k = self.file.num(arg(&args, 3)).unwrap_or(1.0);
        if !(1e-6..1e6).contains(&k) {
            return None;
        }
        let f = Frame::new(o, dir(4), dir(0));
        let y = match dir(1) {
            Some(y) if y.dot(f.y) < 0.0 => -f.y,
            _ => f.y,
        };
        Some(Placement {
            x: f.x * k,
            y: y * k,
            z: f.z * k,
            o,
        })
    }

    fn points(&self, v: Val) -> Option<Vec<V3>> {
        let list = self.file.list(v);
        let out: Vec<V3> = self.file.ids_of(v).filter_map(|p| self.point(p)).collect();
        (out.len() == list.len()).then_some(out)
    }

    /// The knots a record without its own ones means.
    fn implied(&self, id: Id) -> Option<Implied> {
        self.file.part_names(id).find_map(|n| {
            if n.starts_with("BEZIER_") {
                Some(Implied::Bezier)
            } else if n.starts_with("QUASI_UNIFORM_") {
                Some(Implied::Clamped)
            } else if n.starts_with("UNIFORM_") {
                Some(Implied::Uniform)
            } else {
                None
            }
        })
    }

    fn spline_curve(&self, id: Id) -> Option<SplineCurve> {
        let f = self.file;
        let simple = !f.kind(id).is_empty();
        let args = if simple {
            f.args(id).get(1..)?
        } else {
            f.part(id, "B_SPLINE_CURVE")?
        };
        let degree = f.num(arg(args, 0))? as usize;
        let points = self.points(arg(args, 1))?;
        let own = if simple {
            args.get(5..)
        } else {
            f.part(id, "B_SPLINE_CURVE_WITH_KNOTS")
        };
        let knots = match own {
            Some(k) if k.len() >= 2 => {
                Knots::spelled(degree, &f.nums(k[0]), &f.nums(k[1]), points.len())?
            }
            _ => Knots::implied(self.implied(id)?, degree, points.len())?,
        };
        let weights = f
            .part(id, "RATIONAL_B_SPLINE_CURVE")
            .map(|w| f.nums(arg(w, 0)));
        SplineCurve::new(knots, &points, weights.as_deref())
    }

    pub fn curve(&self, id: Id) -> Option<Curve> {
        self.curve_at(id, 0)
    }

    fn curve_at(&self, id: Id, depth: u32) -> Option<Curve> {
        if depth > MAX_DEPTH {
            return None;
        }
        let f = self.file;
        match f.kind(id) {
            "LINE" => {
                let o = self.point(self.arg_id(id, 1)?)?;
                let vector = self.arg_id(id, 2)?;
                let d = self.direction(self.arg_id(vector, 1)?)?.unit()?;
                Some(Curve::Line { o, d })
            }
            "CIRCLE" => {
                let r = self.length(id, 2).filter(|r| *r > 0.0)?;
                let f = self.frame(self.arg_id(id, 1)?)?;
                Some(Curve::Ellipse { f, a: r, b: r })
            }
            "ELLIPSE" | "HYPERBOLA" => {
                let a = self.length(id, 2).filter(|r| *r > 0.0)?;
                let b = self.length(id, 3).filter(|r| *r > 0.0)?;
                let frame = self.frame(self.arg_id(id, 1)?)?;
                Some(if f.kind(id) == "ELLIPSE" {
                    Curve::Ellipse { f: frame, a, b }
                } else {
                    Curve::Hyperbola { f: frame, a, b }
                })
            }
            "PARABOLA" => Some(Curve::Parabola {
                f: self.frame(self.arg_id(id, 1)?)?,
                focal: self.length(id, 2).filter(|r| *r != 0.0)?,
            }),
            "POLYLINE" => {
                let mut p = self.points(arg(f.args(id), 1))?;
                p.dedup();
                (p.len() > 1).then_some(Curve::Polyline(p))
            }
            "SURFACE_CURVE" | "SEAM_CURVE" | "INTERSECTION_CURVE" | "TRIMMED_CURVE" => {
                self.curve_at(self.arg_id(id, 1)?, depth + 1)
            }
            "COMPOSITE_CURVE" => self.composite(id, depth),
            _ => {
                // A record of several parts may be a surface curve over a plain one.
                if let Some(a) = f
                    .part(id, "SURFACE_CURVE")
                    .filter(|_| f.kind(id).is_empty())
                {
                    return self.curve_at(f.id(arg(a, 0))?, depth + 1);
                }
                self.spline_curve(id).map(|c| Curve::Spline(Box::new(c)))
            }
        }
    }

    /// Where a trimmed curve starts and ends on the curve below, in its own direction.
    fn trims(&self, id: Id, c: &Curve) -> Option<(f64, f64)> {
        let args = self.file.args(id);
        let at = |i: usize| {
            let list = self.file.list(arg(args, i));
            let point = list
                .iter()
                .find_map(|v| self.point(self.file.id(*v)?))
                .map(|p| c.nearest(p));
            let given = || {
                let n = list.iter().find_map(|v| self.file.num(*v))?;
                Some(match c {
                    Curve::Ellipse { .. } => n * self.units.angle,
                    Curve::Line { .. } => n * self.units.length,
                    _ => n,
                })
            };
            point.or_else(given)
        };
        let (a, b) = (at(2)?, at(3)?);
        Some(span(c, a, b, self.file.flag(arg(args, 4))))
    }

    /// A chain of curves, as straight pieces fine enough not to be seen.
    fn composite(&self, id: Id, depth: u32) -> Option<Curve> {
        let f = self.file;
        let mut out: Vec<V3> = Vec::new();
        for s in f.ids_of(arg(f.args(id), 1)) {
            let forward = f.flag(arg(f.args(s), 1));
            let inner = self.arg_id(s, 2)?;
            let c = self.curve_at(inner, depth + 1)?;
            let (a, b) = if f.kind(inner) == "TRIMMED_CURVE" {
                self.trims(inner, &c)?
            } else {
                c.domain()?
            };
            let (a, b) = if forward { (a, b) } else { (b, a) };
            let tol = Tolerance {
                chord: 0.002,
                angle: 0.1,
            };
            let t = follow(&|t| c.eval(t), &c.breaks(a, b), tol, 5000);
            out.extend(t.into_iter().map(|t| c.eval(t).0));
        }
        out.dedup_by(|a, b| a.dist(*b) < 1e-9);
        (out.len() > 1).then_some(Curve::Polyline(out))
    }

    pub fn surface(&self, id: Id) -> Option<Oriented> {
        let mut s = self.surface_at(id, 0)?;
        s.surface.prepare();
        Some(s)
    }

    fn surface_at(&self, id: Id, depth: u32) -> Option<Oriented> {
        if depth > MAX_DEPTH {
            return None;
        }
        let f = self.file;
        let plain = |f: Frame, shape: Shape| {
            Some(Oriented {
                surface: Surface::new(f, shape),
                turned: false,
            })
        };
        let placed = || self.frame(self.arg_id(id, 1)?);
        let radius = |i| self.length(id, i).filter(|r| *r >= 0.0);
        match f.kind(id) {
            "PLANE" => plain(placed()?, Shape::Plane),
            "CYLINDRICAL_SURFACE" => plain(
                placed()?,
                Shape::Cylinder {
                    r: radius(2).filter(|r| *r > 0.0)?,
                },
            ),
            "CONICAL_SURFACE" => {
                let angle = f.num(arg(f.args(id), 3))? * self.units.angle;
                let slope = libm::tan(angle);
                let shape = Shape::Cone {
                    r: radius(2)?,
                    slope,
                };
                (slope.abs() < 1e6).then(|| plain(placed()?, shape))?
            }
            "SPHERICAL_SURFACE" => plain(
                placed()?,
                Shape::Sphere {
                    r: radius(2).filter(|r| *r > 0.0)?,
                },
            ),
            "DEGENERATE_TOROIDAL_SURFACE" if radius(3)? > radius(2)? => {
                let outer = f.flag(arg(f.args(id), 4));
                Some(Oriented {
                    surface: Surface::sheet(placed()?, radius(2)?, radius(3)?, outer),
                    // The file's way round has the inner sheet face the axis.
                    turned: !outer,
                })
            }
            "TOROIDAL_SURFACE" | "DEGENERATE_TOROIDAL_SURFACE" => plain(
                placed()?,
                Shape::Torus {
                    big: radius(2)?,
                    small: radius(3).filter(|r| *r > 0.0)?,
                },
            ),
            "SURFACE_OF_LINEAR_EXTRUSION" => {
                let c = self.curve_at(self.arg_id(id, 1)?, 0)?;
                let d = self.direction(self.arg_id(self.arg_id(id, 2)?, 1)?)?;
                extrude(c, d.unit()?)
            }
            "SURFACE_OF_REVOLUTION" => {
                let c = self.curve_at(self.arg_id(id, 1)?, 0)?;
                revolve(c, self.frame(self.arg_id(id, 2)?)?)
            }
            "OFFSET_SURFACE" => {
                let base = self.surface_at(self.arg_id(id, 1)?, depth + 1)?;
                let by = self.length(id, 2)?;
                let by = if base.turned { -by } else { by };
                Some(Oriented {
                    turned: base.turned,
                    surface: offset(base.surface, by),
                })
            }
            "RECTANGULAR_TRIMMED_SURFACE" | "CURVE_BOUNDED_SURFACE" => {
                self.surface_at(self.arg_id(id, 1)?, depth + 1)
            }
            _ => self.spline_surface(id),
        }
    }

    fn spline_surface(&self, id: Id) -> Option<Oriented> {
        let f = self.file;
        let simple = !f.kind(id).is_empty();
        let args = if simple {
            f.args(id).get(1..)?
        } else {
            f.part(id, "B_SPLINE_SURFACE")?
        };
        let (du, dv) = (f.num(arg(args, 0))? as usize, f.num(arg(args, 1))? as usize);
        let rows = f.list(arg(args, 2));
        let nv = f.list(*rows.first()?).len();
        let mut points = Vec::new();
        for r in rows {
            let row = self.points(*r)?;
            if row.len() != nv {
                return None;
            }
            points.extend(row);
        }
        let own = if simple {
            args.get(7..)
        } else {
            f.part(id, "B_SPLINE_SURFACE_WITH_KNOTS")
        };
        let (u, v) = match own {
            Some(k) if k.len() >= 4 => (
                Knots::spelled(du, &f.nums(k[0]), &f.nums(k[2]), rows.len())?,
                Knots::spelled(dv, &f.nums(k[1]), &f.nums(k[3]), nv)?,
            ),
            _ => {
                let kind = self.implied(id)?;
                (
                    Knots::implied(kind, du, rows.len())?,
                    Knots::implied(kind, dv, nv)?,
                )
            }
        };
        let weights: Option<Vec<f64>> = f
            .part(id, "RATIONAL_B_SPLINE_SURFACE")
            .map(|w| f.list(arg(w, 0)).iter().flat_map(|r| f.nums(*r)).collect());
        let s = SplineSurface::new(u, v, &points, weights.as_deref())?;
        Some(Oriented {
            surface: Surface::new(Frame::WORLD, Shape::Spline(Box::new(s))),
            turned: false,
        })
    }
}

/// The two values with the second one after the first in the given direction, round a closed
/// curve where needed. Two alike mean the whole way round.
pub fn span(c: &Curve, a: f64, b: f64, forward: bool) -> (f64, f64) {
    let Some(p) = c.period() else {
        return (a, b);
    };
    let way = if forward { b - a } else { a - b };
    let mut d = way.rem_euclid(p);
    if d < 1e-9 * p || d > p * (1.0 - 1e-9) {
        d = p;
    }
    (a, if forward { a + d } else { a - d })
}

fn offset(base: Surface, by: f64) -> Surface {
    // A plain surface moved outward is one of its kind.
    let shape = match base.shape {
        Shape::Plane => {
            let mut f = base.f;
            f.o = f.o + f.z * by;
            return Surface::new(f, Shape::Plane);
        }
        Shape::Cylinder { r } if r + by > 0.0 => Shape::Cylinder { r: r + by },
        Shape::Sphere { r } if r + by > 0.0 => Shape::Sphere { r: r + by },
        Shape::Torus { big, small } if base.period[1].is_some() && small + by > 0.0 => {
            Shape::Torus {
                big,
                small: small + by,
            }
        }
        _ => {
            return Surface::new(
                base.f,
                Shape::Offset {
                    base: Box::new(base),
                    by,
                },
            );
        }
    };
    Surface::new(base.f, shape)
}

/// Whether `plain` faces against `slow` at the place where `slow` has `(u, v)`.
fn against(slow: &Surface, plain: &Surface, u: f64, v: f64) -> bool {
    let p = slow.eval(u, v).0;
    match (slow.normal([u, v]), plain.normal(plain.place(p, None))) {
        (Some(a), Some(b)) => a.dot(b) < 0.0,
        _ => false,
    }
}

/// A curve moved along a direction. Lines and circles give planes and cylinders.
fn extrude(c: Curve, d: V3) -> Option<Oriented> {
    let slow = Surface::new(Frame::WORLD, Shape::Extrusion { c: c.clone(), d });
    let plain = match &c {
        Curve::Line { o, d: along } => {
            let n = along.cross(d);
            (n.len() > 1e-9)
                .then(|| Surface::new(Frame::new(*o, Some(n), Some(*along)), Shape::Plane))
        }
        Curve::Ellipse { f, a, b } if (a - b).abs() < 1e-9 * a && f.z.cross(d).len() < 1e-9 => {
            Some(Surface::new(*f, Shape::Cylinder { r: *a }))
        }
        _ => None,
    };
    Some(simpler(slow, plain, 0.4, 0.0))
}

fn simpler(slow: Surface, plain: Option<Surface>, u: f64, v: f64) -> Oriented {
    match plain {
        Some(surface) => Oriented {
            turned: against(&slow, &surface, u, v),
            surface,
        },
        None => Oriented {
            surface: slow,
            turned: false,
        },
    }
}

/// A curve turned about the frame's z. Lines and circles in a plane through it give cylinders,
/// cones, planes, spheres and tori.
fn revolve(c: Curve, f: Frame) -> Option<Oriented> {
    let slow = Surface::new(f, Shape::Revolution { c: c.clone() });
    let mut at = 0.4;
    let plain = match &c {
        Curve::Line { o, d } => {
            let l = f.local(*o);
            let k = v3(d.dot(f.x), d.dot(f.y), d.dot(f.z));
            let ring = libm::hypot(l.x, l.y);
            // How far the line is from lying in a plane through the axis.
            let skew = l.x * k.y - l.y * k.x;
            // Both sides of the axis would show, so look where the line is off it.
            at = if ring > 1e-6 { 0.0 } else { 1.0 };
            if skew.abs() > 1e-9 {
                None
            } else if k.z.abs() < 1e-9 {
                let mut p = f;
                p.o = f.o + f.z * l.z;
                Some(Surface::new(p, Shape::Plane))
            } else {
                let dir = if ring > 1e-9 {
                    (k.x * l.x + k.y * l.y) / ring
                } else {
                    libm::hypot(k.x, k.y)
                };
                let slope = dir / k.z;
                let mut p = f;
                p.o = f.o + f.z * l.z;
                Some(if slope.abs() < 1e-9 {
                    Surface::new(p, Shape::Cylinder { r: ring })
                } else {
                    Surface::new(p, Shape::Cone { r: ring, slope })
                })
            }
        }
        Curve::Ellipse { f: g, a, b } if (a - b).abs() < 1e-9 * a => {
            let l = f.local(g.o);
            let ring = libm::hypot(l.x, l.y);
            let mut p = f;
            p.o = f.o + f.z * l.z;
            let level = g.z.dot(f.z).abs() < 1e-9;
            let flat = (g.o - p.o).dot(g.z).abs() < 1e-7;
            if !(level && flat) {
                None
            } else if ring < 1e-7 {
                Some(Surface::new(p, Shape::Sphere { r: *a }))
            } else if ring > *a {
                Some(Surface::new(
                    p,
                    Shape::Torus {
                        big: ring,
                        small: *a,
                    },
                ))
            } else {
                None
            }
        }
        _ => None,
    };
    Some(simpler(slow, plain, 0.3, at))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::part21::parse;

    const DATA: &str = "ISO-10303-21;DATA;
#1=CARTESIAN_POINT('',(1.,2.,3.));#2=DIRECTION('',(0.,0.,2.));#3=DIRECTION('',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('',#1,#2,#3);#5=AXIS2_PLACEMENT_3D('',#1,$,$);#6=CIRCLE('',#4,2.);
#7=TRIMMED_CURVE('',#6,(PARAMETER_VALUE(0.)),(PARAMETER_VALUE(90.)),.T.,.PARAMETER.);
#8=COMPOSITE_CURVE_SEGMENT(.CONTINUOUS.,.F.,#7);#9=COMPOSITE_CURVE('',(#8),.F.);
#10=AXIS1_PLACEMENT('',#1,#3);#11=VECTOR('',#3,1.);#12=CARTESIAN_POINT('',(0.,5.,3.));
#13=LINE('',#12,#11);#14=SURFACE_OF_REVOLUTION('',#13,#10);
#15=(BOUNDED_CURVE()B_SPLINE_CURVE(2,(#1,#12,#1),.UNSPECIFIED.,.F.,.F.)QUASI_UNIFORM_CURVE()
CURVE()GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_CURVE((1.,2.,1.))REPRESENTATION_ITEM(''));
#16=CARTESIAN_TRANSFORMATION_OPERATOR_3D('','',#3,$,#1,2.,#2);
#17=OFFSET_SURFACE('',#14,.5,.F.);#18=SURFACE_CURVE('',#18,(),.CURVE_3D.);
ENDSEC;";

    #[test]
    fn reads_records_in_their_units() {
        let f = parse(DATA.as_bytes(), 10_000).unwrap();
        let g = Geometry {
            file: &f,
            units: Units {
                length: 10.0,
                angle: crate::math::PI / 180.0,
            },
        };
        let id = |n: u64| f.ids().find(|i| f.number(*i) == n).unwrap();
        assert_eq!(g.point(id(1)).unwrap(), v3(10.0, 20.0, 30.0));
        assert_eq!(g.frame(id(5)).unwrap().z, v3(0.0, 0.0, 1.0));
        let Some(Curve::Polyline(p)) = g.curve(id(9)) else {
            panic!()
        };
        // The segment runs backwards, from the quarter's end to its start.
        assert!(p[0].dist(v3(10.0, 40.0, 30.0)) < 1e-9);
        assert!(p[p.len() - 1].dist(v3(30.0, 20.0, 30.0)) < 1e-9);
        let s = g.surface(id(14)).unwrap();
        assert!(matches!(s.surface.shape, Shape::Cylinder { r } if (r - 30.0).abs() < 1e-9));
        let s = g.surface(id(17)).unwrap();
        let r = if s.turned { 25.0 } else { 35.0 };
        assert!(matches!(s.surface.shape, Shape::Cylinder { r: q } if (r - q).abs() < 1e-9));
        assert!(matches!(g.curve(id(15)), Some(Curve::Spline(c)) if c.closed));
        let t = g.placement(id(16)).unwrap();
        assert_eq!(t.point(v3(1.0, 0.0, 1.0)), v3(12.0, 20.0, 32.0));
        assert!(g.curve(id(18)).is_none());
    }
}
