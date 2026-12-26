//! Where the current of each net goes: through each jumper, along each breadboard strip and into
//! each leg.
//!
//! The engine solves the current that enters each part at each net. A net's wires join its parts'
//! pins, and a wire that is the only link between two sides of its net carries what the parts on
//! one side take. That holds for every link of a net that is a tree. Links that close a loop
//! share a current by their resistance, which no file states, so they are listed with no current.

use std::collections::{BTreeMap, BTreeSet};

use orbe_engine::Entering;
use orbe_engine::name::Name;
use orbe_scene::{RefMap, View};
use serde::Serialize;

use crate::built::pins_of;

/// The kinds that take no current once nothing is across them. A motor's coil may still carry
/// some, so it is not one.
const IDLE_WHEN_SHORTED: [&str; 3] = ["resistor", "diode", "led"];

/// What a link is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub(crate) enum LinkKind {
    /// A jumper wire.
    Wire,
    /// The metal inside a breadboard, between two used holes of one strip.
    Strip,
    /// A part's leg in a hole.
    Leg,
    /// Where a wire meets a part's own pin, from the pin into the part.
    Pin,
}

/// One link of the scene that carries current. Its current is positive from the first of `ends`
/// to the second.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
pub(crate) struct Link {
    pub(crate) kind: LinkKind,
    /// Pin refs. A leg and a pin end at the part itself, such as `@led1`.
    #[cfg_attr(test, schemars(with = "[crate::Ref; 2]"))]
    pub(crate) ends: [String; 2],
    /// It is one of several ways round a loop of its net, so how much of the current takes it is
    /// not known, and no frame gives it one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub(crate) shared: bool,
    /// The engine net it is on.
    #[serde(skip)]
    pub(crate) net: Option<String>,
    /// The currents whose sum it carries. Empty for one that is not known.
    #[serde(skip)]
    pub(crate) sum: Vec<Entering>,
}

#[derive(Default)]
struct Nodes {
    ids: BTreeMap<String, usize>,
    up: Vec<usize>,
}

impl Nodes {
    fn id(&mut self, name: &str) -> usize {
        let next = self.up.len();
        let id = *self.ids.entry(name.to_string()).or_insert(next);
        if id == next {
            self.up.push(id);
        }
        id
    }

    fn root(&self, mut id: usize) -> usize {
        while self.up[id] != id {
            id = self.up[id];
        }
        id
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.root(a), self.root(b));
        self.up[a.max(b)] = a.min(b);
    }
}

/// Every link of the scene that some part's current can take.
pub(crate) fn links(view: &View, refs: &RefMap) -> Vec<Link> {
    let mut nodes = Nodes::default();
    // A label is every pin it names.
    let pins = |name: &str| -> Vec<String> {
        let found = pins_of(view, name);
        match found.is_empty() {
            true => vec![name.to_string()],
            false => found,
        }
    };
    let node = |nodes: &mut Nodes, name: &str| -> usize {
        let pins = pins(name);
        let first = nodes.id(&pins[0]);
        for pin in &pins[1..] {
            let other = nodes.id(pin);
            nodes.join(first, other);
        }
        first
    };
    let boards: BTreeMap<&str, &[Vec<String>]> = (view.instances.iter())
        .filter_map(|instance| {
            let part = view.parts.get(&instance.part)?;
            (!part.strips.is_empty()).then_some((instance.name.as_str(), part.strips.as_slice()))
        })
        .collect();
    let on_board =
        |name: &str| (name.split_once('.')).is_some_and(|(top, _)| boards.contains_key(top));
    let top = |name: &str| name.split('.').next().unwrap_or(name).to_string();

    let mut links: Vec<(LinkKind, [String; 2], [usize; 2])> = Vec::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    let mut on_part: BTreeSet<String> = BTreeSet::new();
    for wire in &view.wires {
        let ids = [0, 1].map(|k| node(&mut nodes, &wire.ends[k]));
        for end in wire.ends.iter().filter(|end| on_board(end)) {
            used.insert(end.clone());
        }
        match wire.kind.as_str() {
            // The first of a contact's ends is the leg, and the current goes into the part.
            "contact" if on_board(&wire.ends[1]) => links.push((
                LinkKind::Leg,
                [wire.ends[1].clone(), wire.ends[0].clone()],
                [ids[1], ids[0]],
            )),
            // A jumper inside a part is that part's own.
            "jumper" => {
                on_part.extend(wire.ends.iter().filter(|end| !on_board(end)).cloned());
                links.push((LinkKind::Wire, wire.ends.clone(), ids));
            }
            _ => nodes.join(ids[0], ids[1]),
        }
    }
    for (board, strips) in &boards {
        for strip in *strips {
            let holes: Vec<String> = (strip.iter())
                .map(|hole| format!("{board}.{hole}"))
                .filter(|hole| used.contains(hole))
                .collect();
            for pair in holes.windows(2) {
                let ids = [0, 1].map(|k| node(&mut nodes, &pair[k]));
                links.push((LinkKind::Strip, [pair[0].clone(), pair[1].clone()], ids));
            }
        }
    }

    // Each engine part's current enters at the pins of its own part that are on that net. Pins
    // of one part on one net share it, so they are one place.
    let mut enters: BTreeMap<(String, String), usize> = BTreeMap::new();
    for (path, part) in &refs.parts {
        for engine in &part.engine {
            let nets: BTreeSet<&String> = engine.pins.values().collect();
            // Both legs on one net put no voltage across such a part, so none takes it.
            if nets.len() == 1
                && engine.pins.len() == 2
                && IDLE_WHEN_SHORTED.contains(&&*engine.kind)
            {
                continue;
            }
            for net in nets {
                let ids: Vec<usize> = (part.pins.iter())
                    .filter(|(_, on)| on.as_deref() == Some(net.as_str()))
                    .map(|(pin, _)| node(&mut nodes, &format!("{path}.{pin}")))
                    .collect();
                let Some(&first) = ids.first() else { continue };
                for &other in &ids[1..] {
                    nodes.join(first, other);
                }
                enters.insert((engine.name.clone(), net.clone()), first);
            }
        }
    }
    let nets: BTreeMap<usize, String> = (enters.iter())
        .map(|((_, net), &id)| (nodes.root(id), net.clone()))
        .collect();
    let mut takes: BTreeMap<usize, Vec<Entering>> = BTreeMap::new();
    for ((part, net), &id) in &enters {
        let (Ok(part), Ok(net)) = (Name::new(part), Name::new(net)) else {
            continue;
        };
        takes.entry(nodes.root(id)).or_default().push(Entering {
            part,
            net,
            sign: 1.0,
        });
    }

    let edges: Vec<[usize; 2]> = links
        .iter()
        .map(|(_, _, ids)| ids.map(|id| nodes.root(id)))
        .collect();
    let split = splits(&edges);
    // A net whose parts the links above don't join in one piece is joined in a way they miss, so
    // none of its links' currents are known.
    let mut apart: BTreeSet<&String> = BTreeSet::new();
    let mut piece_of: BTreeMap<&String, usize> = BTreeMap::new();
    for (&id, net) in &nets {
        let piece = reach(&edges, id, None).into_iter().min().unwrap_or(id);
        if *piece_of.entry(net).or_insert(piece) != piece {
            apart.insert(net);
        }
    }
    let mut out: Vec<Link> = Vec::new();
    for (k, (kind, ends, _)) in links.into_iter().enumerate() {
        let sum = split[k].as_ref().map(|(near, far)| {
            let side = |side: &[usize], sign: f64| -> Vec<Entering> {
                (side.iter().filter_map(|id| takes.get(id)).flatten())
                    .map(|entering| Entering {
                        sign,
                        ..entering.clone()
                    })
                    .collect()
            };
            let (near, far) = (side(near, -1.0), side(far, 1.0));
            // A side with no part takes nothing, and neither does the wire to it.
            if near.len() < far.len() { near } else { far }
        });
        let net = split[k].as_ref().map_or_else(
            || nets_near(&edges, edges[k][0], &nets),
            |(near, far)| near.iter().chain(far).find_map(|id| nets.get(id)).cloned(),
        );
        let Some(net) = net else {
            continue;
        };
        let sum = sum.filter(|_| !apart.contains(&net));
        let ends = ends.map(|end| format!("@{end}"));
        out.push(Link {
            kind,
            ends,
            shared: sum.is_none(),
            net: Some(net),
            sum: sum.unwrap_or_default(),
        });
    }
    for end in on_part {
        let id = node(&mut nodes, &end);
        let id = nodes.root(id);
        let (Some(sum), Some(net)) = (takes.get(&id), nets.get(&id)) else {
            continue;
        };
        out.push(Link {
            kind: LinkKind::Pin,
            ends: [format!("@{end}"), format!("@{}", top(&end))],
            shared: false,
            net: Some(net.clone()),
            sum: sum.clone(),
        });
    }
    out
}

/// A net of any node `from` reaches.
fn nets_near(edges: &[[usize; 2]], from: usize, nets: &BTreeMap<usize, String>) -> Option<String> {
    reach(edges, from, None)
        .iter()
        .find_map(|id| nets.get(id))
        .cloned()
}

/// The nodes `from` reaches without the edge `cut`.
fn reach(edges: &[[usize; 2]], from: usize, cut: Option<usize>) -> Vec<usize> {
    let mut seen = vec![from];
    let mut next = 0;
    while let Some(&at) = seen.get(next) {
        next += 1;
        for (k, &[a, b]) in edges.iter().enumerate() {
            if Some(k) == cut {
                continue;
            }
            for (here, there) in [(a, b), (b, a)] {
                if here == at && !seen.contains(&there) {
                    seen.push(there);
                }
            }
        }
    }
    seen
}

type Sides = (Vec<usize>, Vec<usize>);

/// For each edge, the nodes on its two sides once it is cut, or `None` when another way joins
/// them.
fn splits(edges: &[[usize; 2]]) -> Vec<Option<Sides>> {
    (edges.iter().enumerate())
        .map(|(k, &[a, b])| {
            let near = reach(edges, a, Some(k));
            (!near.contains(&b)).then(|| (near, reach(edges, b, Some(k))))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link that is the only way across has two sides, and each link of a loop has none.
    #[test]
    fn a_loop_has_no_current_of_its_own() {
        let tail = [0, 1];
        let ring = [[1, 2], [2, 3], [3, 1]];
        let edges = [&[tail][..], &ring].concat();
        let split = splits(&edges);
        assert_eq!(split[0], Some((vec![0], vec![1, 2, 3])));
        assert!(split[1..].iter().all(Option::is_none));
        // Two wires between the same two places are a loop too.
        assert!(splits(&[[0, 1], [1, 0]]).iter().all(Option::is_none));
    }
}
