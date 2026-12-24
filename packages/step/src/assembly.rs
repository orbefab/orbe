//! The tree of parts: which shapes a file holds and where each one sits.

use std::collections::{BTreeMap, BTreeSet};

use crate::body::{BodyRecords, build, tessellated};
use crate::face::FaceMesh;
use crate::geometry::{Geometry, Units};
use crate::math::Placement;
use crate::part21::{File, Id, Val};
use crate::style::{Colour, colours};
use crate::{Body, Error, Face, Model, Node, Options, Shape};

/// How deep parts may sit inside parts.
const MAX_DEPTH: usize = 200;
/// How many warnings are kept word for word.
const MAX_WARNINGS: usize = 200;

fn arg(args: &[Val], i: usize) -> Val {
    args.get(i).copied().unwrap_or(Val::Null)
}

/// One use of a part inside another.
#[derive(Clone, Debug)]
struct Use {
    child: Id,
    name: String,
    placement: Placement,
}

/// Something in a representation: a solid or shell, or another representation placed in it.
#[derive(Clone, Debug)]
enum Item {
    Body(Id),
    Placed {
        inner: Id,
        placement: Placement,
        colour: Option<Colour>,
    },
}

struct Reader<'a> {
    f: &'a File<'a>,
    options: &'a Options,
    colours: BTreeMap<Id, Colour>,
    /// The units each representation counts in.
    units: BTreeMap<Id, Units>,
    /// Representations that stand for the same shape.
    same: BTreeMap<Id, Vec<Id>>,
    /// Representations placed inside others without a part of their own.
    placed: BTreeMap<Id, Vec<Item>>,
    /// The representations of each part.
    parts: BTreeMap<Id, Vec<Id>>,
    uses: BTreeMap<Id, Vec<Use>>,
    model: Model,
    /// The shape made for each representation or part.
    made: BTreeMap<Id, Option<usize>>,
    triangles: usize,
    /// Parts and representations gone into so far, with or without a shape.
    visits: usize,
}

pub fn read(f: &File<'_>, options: &Options) -> Result<Model, Error> {
    let mut r = Reader {
        f,
        options,
        colours: colours(f),
        units: BTreeMap::new(),
        same: BTreeMap::new(),
        placed: BTreeMap::new(),
        parts: BTreeMap::new(),
        uses: BTreeMap::new(),
        model: Model::default(),
        made: BTreeMap::new(),
        triangles: 0,
        visits: 0,
    };
    r.index();
    r.tree()?;
    let mut m = r.model;
    if m.warnings.len() > MAX_WARNINGS {
        let more = m.warnings.len() - MAX_WARNINGS;
        m.warnings.truncate(MAX_WARNINGS);
        m.warnings.push(format!("and {more} more"));
    }
    if m.nodes.is_empty() {
        return Err(Error::NoShape(m.warnings));
    }
    Ok(m)
}

impl Reader<'_> {
    fn geometry(&self, rep: Id) -> Geometry<'_> {
        Geometry {
            file: self.f,
            units: self.units.get(&rep).copied().unwrap_or(Units {
                length: 1.0,
                angle: 1.0,
            }),
        }
    }

    fn arg_id(&self, id: Id, i: usize) -> Option<Id> {
        self.f.id(arg(self.f.args(id), i))
    }

    /// Goes over the file once and notes how its records hang together.
    fn index(&mut self) {
        let f = self.f;
        let mut definitions: BTreeMap<Id, Id> = BTreeMap::new();
        let mut occurrences: Vec<(Id, Id, Id, String)> = Vec::new();
        let mut placings: BTreeMap<Id, Id> = BTreeMap::new();
        let mut shapes: Vec<(Id, Id)> = Vec::new();
        let mut links: Vec<Id> = Vec::new();
        for id in f.ids() {
            let args = f.args(id);
            let kind = f.kind(id);
            match kind {
                "PRODUCT_DEFINITION_SHAPE" => {
                    if let Some(of) = f.id(arg(args, 2)) {
                        definitions.insert(id, of);
                    }
                }
                "SHAPE_DEFINITION_REPRESENTATION" => {
                    if let (Some(d), Some(r)) = (f.id(arg(args, 0)), f.id(arg(args, 1))) {
                        shapes.push((d, r));
                    }
                }
                "NEXT_ASSEMBLY_USAGE_OCCURRENCE" => {
                    if let (Some(p), Some(c)) = (f.id(arg(args, 3)), f.id(arg(args, 4))) {
                        let name = [1, 5, 0]
                            .map(|i| f.text(arg(args, i)))
                            .into_iter()
                            .find(|n| !n.trim().is_empty())
                            .unwrap_or_default();
                        occurrences.push((id, p, c, name));
                    }
                }
                "CONTEXT_DEPENDENT_SHAPE_REPRESENTATION" => {
                    if let (Some(rel), Some(shape)) = (f.id(arg(args, 0)), f.id(arg(args, 1))) {
                        placings.insert(shape, rel);
                    }
                }
                "SHAPE_REPRESENTATION_RELATIONSHIP" => links.push(id),
                "" if f.part(id, "SHAPE_REPRESENTATION_RELATIONSHIP").is_some() => links.push(id),
                _ => {}
            }
            if kind.ends_with("REPRESENTATION") && args.len() == 3 {
                self.units
                    .extend(f.id(arg(args, 2)).map(|c| (id, units(f, c))));
            } else if kind.is_empty()
                && let Some(a) = f.part(id, "REPRESENTATION")
            {
                self.units
                    .extend(f.id(arg(a, 2)).map(|c| (id, units(f, c))));
            }
        }
        for (shape, rep) in shapes {
            if let Some(of) = definitions.get(&shape) {
                self.parts.entry(*of).or_default().push(rep);
            }
        }
        // Which relationship places which use of a part.
        let by_use: BTreeMap<Id, Id> = placings
            .iter()
            .filter_map(|(shape, rel)| Some((*definitions.get(shape)?, *rel)))
            .collect();
        let used: BTreeSet<Id> = by_use.values().copied().collect();
        for (id, parent, child, name) in occurrences {
            let placement = by_use
                .get(&id)
                .and_then(|rel| self.transform(*rel, self.parts.get(&child)))
                .map_or(Placement::IDENTITY, |t| t.1);
            self.uses.entry(parent).or_default().push(Use {
                child,
                name,
                placement,
            });
        }
        for id in links {
            if used.contains(&id) {
                continue;
            }
            let args = match f.part(id, "REPRESENTATION_RELATIONSHIP") {
                Some(a) => a,
                None => f.args(id),
            };
            let (Some(a), Some(b)) = (f.id(arg(args, 2)), f.id(arg(args, 3))) else {
                continue;
            };
            match self.transform(id, None) {
                Some((inner, placement)) if !placement.is_identity() => {
                    let outer = if inner == a { b } else { a };
                    self.placed.entry(outer).or_default().push(Item::Placed {
                        inner,
                        placement,
                        colour: None,
                    });
                }
                _ => {
                    self.same.entry(a).or_default().push(b);
                    self.same.entry(b).or_default().push(a);
                }
            }
        }
    }

    /// The representation a relationship places and its placement in the other one. `child` are
    /// the representations of the part placed, when that is known.
    fn transform(&self, id: Id, child: Option<&Vec<Id>>) -> Option<(Id, Placement)> {
        let f = self.f;
        let args = f.part(id, "REPRESENTATION_RELATIONSHIP")?;
        let op = f.id(arg(
            f.part(id, "REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION")?,
            0,
        ))?;
        let (first, second) = (f.id(arg(args, 2))?, f.id(arg(args, 3))?);
        let (i, j) = match f.kind(op) {
            "ITEM_DEFINED_TRANSFORMATION" => (self.arg_id(op, 2)?, self.arg_id(op, 3)?),
            _ => {
                let p = self.geometry(second).placement(op)?;
                return Some((first, p));
            }
        };
        let from = self.geometry(first).placement(i)?;
        let to = self.geometry(second).placement(j)?;
        // The part placed is the first one, unless the file has it the other way round.
        let swapped = child.is_some_and(|c| c.contains(&second) && !c.contains(&first));
        if swapped {
            Some((second, from.after(&to.inverse()?)))
        } else {
            Some((first, to.after(&from.inverse()?)))
        }
    }

    fn items(&self, rep: Id) -> Vec<Item> {
        let f = self.f;
        let args = match f.part(rep, "REPRESENTATION") {
            Some(a) => a,
            None => f.args(rep),
        };
        let mut out = Vec::new();
        for id in f.ids_of(arg(args, 1)) {
            match f.kind(id) {
                "MAPPED_ITEM" => {
                    let place = || {
                        let map = self.arg_id(id, 1)?;
                        let inner = self.arg_id(map, 1)?;
                        let from = self.geometry(inner).placement(self.arg_id(map, 0)?)?;
                        let to = self.geometry(rep).placement(self.arg_id(id, 2)?)?;
                        Some(Item::Placed {
                            inner,
                            placement: to.after(&from.inverse()?),
                            colour: self.colours.get(&id).copied(),
                        })
                    };
                    out.extend(place());
                }
                "MANIFOLD_SOLID_BREP"
                | "FACETED_BREP"
                | "BREP_WITH_VOIDS"
                | "SHELL_BASED_SURFACE_MODEL"
                | "FACE_BASED_SURFACE_MODEL"
                | "OPEN_SHELL"
                | "CLOSED_SHELL"
                | "ORIENTED_CLOSED_SHELL"
                | "ORIENTED_OPEN_SHELL"
                | "CONNECTED_FACE_SET"
                | "ADVANCED_FACE"
                | "FACE_SURFACE"
                | "TESSELLATED_SOLID"
                | "TESSELLATED_SHELL"
                | "" => out.push(Item::Body(id)),
                _ => {}
            }
        }
        if let Some(p) = self.placed.get(&rep) {
            out.extend(p.iter().cloned());
        }
        out
    }

    /// The faces below a record, each with whether it is turned over.
    fn faces(&self, id: Id, turned: bool, depth: u32, out: &mut BodyRecords) {
        let f = self.f;
        if depth > 8 {
            return;
        }
        let args = f.args(id);
        let kind = f.kind(id);
        match kind {
            "ADVANCED_FACE" | "FACE_SURFACE" => out.faces.push((id, turned)),
            "ORIENTED_FACE" | "ORIENTED_CLOSED_SHELL" | "ORIENTED_OPEN_SHELL" => {
                if let Some(inner) = f.id(arg(args, 2)) {
                    let same = f.flag(arg(args, 3));
                    self.faces(inner, turned ^ !same, depth + 1, out);
                }
            }
            "MANIFOLD_SOLID_BREP" | "FACETED_BREP" | "BREP_WITH_VOIDS" => {
                out.solid = true;
                if let Some(shell) = f.id(arg(args, 1)) {
                    self.faces(shell, turned, depth + 1, out);
                }
                for void in f.ids_of(arg(args, 2)) {
                    out.hollows.push(out.faces.len());
                    self.faces(void, turned, depth + 1, out);
                }
            }
            "" => {
                for part in ["MANIFOLD_SOLID_BREP", "BREP_WITH_VOIDS"] {
                    if let Some(a) = f.part(id, part) {
                        out.solid = true;
                        for v in a {
                            for s in f.id(*v).into_iter().chain(f.ids_of(*v)) {
                                if !out.faces.is_empty() {
                                    out.hollows.push(out.faces.len());
                                }
                                self.faces(s, turned, depth + 1, out);
                            }
                        }
                    }
                }
            }
            _ => {
                for inner in f.ids_of(arg(args, 1)) {
                    self.faces(inner, turned, depth + 1, out);
                }
            }
        }
    }

    /// Meshes one solid or shell. `None` when it holds no faces.
    fn body(&mut self, rep: Id, id: Id, default: Option<Colour>) -> Result<Option<Body>, Error> {
        let f = self.f;
        let kind = f.kind(id);
        let args = f.args(id);
        let own = self.colours.get(&id).copied();
        let g = self.geometry(rep);
        let mut warnings = Vec::new();
        let mut shells = BTreeMap::new();
        let (mesh, solid) = if kind.starts_with("TESSELLATED_") {
            // A copy of an exact shape in the same file adds nothing.
            if f.id(arg(args, 2)).is_some() {
                return Ok(None);
            }
            let solid = kind == "TESSELLATED_SOLID";
            let faces: Vec<Id> = f.ids_of(arg(args, 1)).collect();
            (tessellated(&g, &faces, solid), solid)
        } else {
            let mut records = BodyRecords::default();
            self.faces(id, false, 0, &mut records);
            if records.faces.is_empty() {
                return Ok(None);
            }
            // A shell's own colour holds for its faces.
            for shell in args
                .iter()
                .flat_map(|v| f.id(*v).into_iter().chain(f.ids_of(*v)))
            {
                if let Some(c) = self.colours.get(&shell) {
                    let mut own = BodyRecords::default();
                    self.faces(shell, false, 0, &mut own);
                    shells.extend(own.faces.iter().map(|x| (x.0, *c)));
                }
            }
            let mut triangles = self.triangles;
            let m = build(&g, &records, self.options, &mut warnings, &mut triangles)?;
            self.triangles = triangles;
            (m, records.solid)
        };
        self.model.warnings.append(&mut warnings);
        let open_edges = mesh.open_edges();
        let faces = mesh
            .faces
            .into_iter()
            .map(|(face, mesh): (Id, FaceMesh)| Face {
                number: f.number(face),
                colour: self
                    .colours
                    .get(&face)
                    .or_else(|| shells.get(&face))
                    .copied()
                    .or(own)
                    .or(default),
                mesh,
            })
            .collect();
        Ok(Some(Body {
            name: f.text(arg(args, 0)),
            points: mesh.points,
            faces,
            solid,
            open_edges,
        }))
    }

    /// Every representation that stands for the same shape as these.
    fn alike(&self, reps: &[Id]) -> Vec<Id> {
        let owned: BTreeSet<Id> = self.parts.values().flatten().copied().collect();
        let mut out = reps.to_vec();
        let mut i = 0;
        while i < out.len() {
            for next in self.same.get(&out[i]).into_iter().flatten() {
                // Another part's own shape is no part of this one.
                if !out.contains(next) && !owned.contains(next) {
                    out.push(*next);
                }
            }
            i += 1;
        }
        out
    }

    /// Adds what these representations hold: one shape for their bodies, and a node for each
    /// representation placed in them. `key` names the shape for the next use.
    fn contents(
        &mut self,
        key: Id,
        reps: &[Id],
        name: &str,
        depth: usize,
    ) -> Result<(Option<usize>, Vec<usize>), Error> {
        self.visit()?;
        let reps = self.alike(reps);
        let mut nodes = Vec::new();
        let mut bodies = Vec::new();
        let known = self.made.get(&key).copied();
        let mut seen = BTreeSet::new();
        for rep in &reps {
            let colour = self.colours.get(rep).copied();
            for item in self.items(*rep) {
                match item {
                    Item::Body(id) => {
                        if known.is_none() && seen.insert(id) {
                            bodies.extend(self.body(*rep, id, colour)?);
                        }
                    }
                    Item::Placed {
                        inner,
                        placement,
                        colour,
                    } => {
                        if depth > MAX_DEPTH {
                            return Err(Error::TooBig("parts nest too deep".into()));
                        }
                        let label = self.f.text(arg(self.f.args(inner), 0));
                        let (shape, children) =
                            self.contents(inner, &[inner], &label, depth + 1)?;
                        if shape.is_some() || !children.is_empty() {
                            nodes.push(self.node(Node {
                                name: label,
                                placement,
                                shape,
                                children,
                                colour,
                            })?);
                        }
                    }
                }
            }
        }
        let shape = match known {
            Some(s) => s,
            None => {
                let s = (!bodies.is_empty()).then(|| {
                    self.model.shapes.push(Shape {
                        name: name.to_string(),
                        bodies,
                    });
                    self.model.shapes.len() - 1
                });
                self.made.insert(key, s);
                s
            }
        };
        Ok((shape, nodes))
    }

    /// Counts one more part gone into. Parts without a shape make no node, and a few records can
    /// nest them without end.
    fn visit(&mut self) -> Result<(), Error> {
        self.visits += 1;
        if self.visits > self.options.max_nodes.saturating_mul(4) {
            return Err(Error::TooBig(format!(
                "the file nests more than {} parts",
                self.options.max_nodes.saturating_mul(4)
            )));
        }
        Ok(())
    }

    fn node(&mut self, n: Node) -> Result<usize, Error> {
        // Placements that scale can multiply beyond any number.
        if !n.placement.det().is_finite() {
            return Err(Error::TooBig("a part is scaled beyond any size".into()));
        }
        if self.model.nodes.len() >= self.options.max_nodes {
            return Err(Error::TooBig(format!(
                "the file places more than {} parts",
                self.options.max_nodes
            )));
        }
        self.model.nodes.push(n);
        Ok(self.model.nodes.len() - 1)
    }

    /// A part's name: its product's, or the product's number.
    fn part_name(&self, part: Id) -> String {
        let product = || {
            let formation = self.arg_id(part, 2)?;
            self.arg_id(formation, 2)
        };
        let Some(p) = product() else {
            return String::new();
        };
        let args = self.f.args(p);
        [1, 0]
            .map(|i| self.f.text(arg(args, i)))
            .into_iter()
            .find(|n| !n.trim().is_empty())
            .unwrap_or_default()
    }

    /// Adds a part with all that sits in it. Nothing when it holds no shape at all.
    fn part(
        &mut self,
        id: Id,
        occurrence: Option<&Use>,
        path: &mut Vec<Id>,
    ) -> Result<Option<usize>, Error> {
        if path.contains(&id) {
            return Err(Error::Loop(self.part_name(id)));
        }
        if path.len() > MAX_DEPTH {
            return Err(Error::TooBig("parts nest too deep".into()));
        }
        path.push(id);
        let name = self.part_name(id);
        let reps = self.parts.get(&id).cloned().unwrap_or_default();
        let (shape, mut children) = self.contents(id, &reps, &name, 0)?;
        for u in self.uses.get(&id).cloned().unwrap_or_default() {
            children.extend(self.part(u.child, Some(&u), path)?);
        }
        path.pop();
        if shape.is_none() && children.is_empty() {
            return Ok(None);
        }
        let node = Node {
            name: if name.is_empty() {
                occurrence.map(|u| u.name.clone()).unwrap_or_default()
            } else {
                name
            },
            placement: occurrence.map_or(Placement::IDENTITY, |u| u.placement),
            shape,
            children,
            colour: None,
        };
        self.node(node).map(Some)
    }

    fn tree(&mut self) -> Result<(), Error> {
        let inside: BTreeSet<Id> = self.uses.values().flatten().map(|u| u.child).collect();
        let mut tops: BTreeSet<Id> = self.parts.keys().copied().collect();
        tops.extend(self.uses.keys().copied());
        let roots: Vec<Id> = tops.difference(&inside).copied().collect();
        if roots.is_empty()
            && let Some(first) = tops.first()
        {
            return Err(Error::Loop(self.part_name(*first)));
        }
        for id in roots {
            let n = self.part(id, None, &mut Vec::new())?;
            self.model.roots.extend(n);
        }
        if self.model.nodes.is_empty() {
            self.loose()?;
        }
        Ok(())
    }

    /// Shapes of a file that names no parts.
    fn loose(&mut self) -> Result<(), Error> {
        let reps: Vec<Id> = self.units.keys().copied().collect();
        let mut mapped = BTreeSet::new();
        for rep in &reps {
            for item in self.items(*rep) {
                if let Item::Placed { inner, .. } = item {
                    mapped.insert(inner);
                }
            }
        }
        let mut done = BTreeSet::new();
        for rep in reps {
            if mapped.contains(&rep) || done.contains(&rep) {
                continue;
            }
            done.extend(self.alike(&[rep]));
            let name = self.f.text(arg(self.f.args(rep), 0));
            let (shape, children) = self.contents(rep, &[rep], &name, 0)?;
            if shape.is_some() || !children.is_empty() {
                let n = self.node(Node {
                    name,
                    placement: Placement::IDENTITY,
                    shape,
                    children,
                    colour: None,
                })?;
                self.model.roots.push(n);
            }
        }
        Ok(())
    }
}

/// How many millimetres or radians one unit is.
fn units(f: &File<'_>, context: Id) -> Units {
    let mut out = Units {
        length: 1.0,
        angle: 1.0,
    };
    let list = f
        .part(context, "GLOBAL_UNIT_ASSIGNED_CONTEXT")
        .map_or(Val::Null, |a| arg(a, 0));
    for u in f.ids_of(list) {
        if f.part(u, "LENGTH_UNIT").is_some() {
            out.length = unit(f, u, 0).map_or(1.0, |m| m * 1000.0);
        } else if f.part(u, "PLANE_ANGLE_UNIT").is_some() {
            out.angle = unit(f, u, 0).unwrap_or(1.0);
        }
    }
    out
}

/// One unit in metres or radians.
fn unit(f: &File<'_>, id: Id, depth: u32) -> Option<f64> {
    if depth > 6 {
        return None;
    }
    if let Some(si) = f.part(id, "SI_UNIT") {
        let prefix = si.len().checked_sub(2).map_or("", |i| f.choice(si[i]));
        let k = match prefix {
            "KILO" => 1e3,
            "DECI" => 1e-1,
            "CENTI" => 1e-2,
            "MILLI" => 1e-3,
            "MICRO" => 1e-6,
            "NANO" => 1e-9,
            _ => 1.0,
        };
        return Some(k);
    }
    // An inch is 25.4 of some other unit.
    let factor = f.id(arg(f.part(id, "CONVERSION_BASED_UNIT")?, 1))?;
    let args = f
        .part(factor, "MEASURE_WITH_UNIT")
        .unwrap_or_else(|| f.args(factor));
    let n = f.num(arg(args, 0))?;
    let k = n * unit(f, f.id(arg(args, 1))?, depth + 1)?;
    (k > 0.0 && k.is_finite()).then_some(k)
}
