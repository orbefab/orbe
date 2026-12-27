//! Where the current of each net goes: through each jumper, along each breadboard strip and into
//! each leg.
//!
//! The engine solves the current that enters each part at each net. A net's wires join its parts'
//! pins, and a wire that is the only link between two sides of its net carries what the parts on
//! one side take. That holds for every link of a net that is a tree. Links that close a loop
//! share a current by their resistance, which no file states, so none of them gets a number.

use std::collections::{BTreeMap, BTreeSet};

use orbe_engine::Entering;
use orbe_engine::name::Name;
use orbe_scene::{OwnGround, RefMap, View};
use serde::Serialize;

use crate::built::pins_of;

/// The kinds that take no current while both pins are on one net. A motor's coil may still carry
/// some, so it is not one.
const IDLE_WHEN_BYPASSED: [&str; 4] = ["resistor", "diode", "led", "switch"];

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

/// One link of the scene that carries current, positive from the first of `ends` to the second.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Link {
    pub(crate) kind: LinkKind,
    /// Pin refs. A leg and a pin end at the part itself, such as `@led1`.
    pub(crate) ends: [String; 2],
    /// Its place among the view's jumpers, for a wire.
    pub(crate) jumper: Option<usize>,
    /// The engine net it is on.
    pub(crate) net: String,
    /// The currents whose sum it carries. `None` where how much of it goes this way is not known.
    pub(crate) sum: Option<Vec<Entering>>,
}

/// Places joined into one, by name.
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

    /// The one place of every pin `name` reaches, through a part's labels.
    fn place(&mut self, view: &View, name: &str) -> usize {
        let pins = pins_of(view, name);
        let first = self.id(pins.first().map_or(name, String::as_str));
        for pin in pins.iter().skip(1) {
            let other = self.id(pin);
            self.join(first, other);
        }
        first
    }
}

/// The links as the edges of a graph.
struct Graph {
    edges: Vec<[usize; 2]>,
    /// By node, each edge there and the node at its other end.
    around: BTreeMap<usize, Vec<(usize, usize)>>,
}

impl Graph {
    fn new(edges: Vec<[usize; 2]>) -> Graph {
        let mut around: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for (k, &[a, b]) in edges.iter().enumerate() {
            around.entry(a).or_default().push((k, b));
            around.entry(b).or_default().push((k, a));
        }
        Graph { edges, around }
    }

    /// The nodes `from` reaches without the edge `cut`.
    fn reach(&self, from: usize, cut: Option<usize>) -> BTreeSet<usize> {
        let mut seen = BTreeSet::from([from]);
        let mut left = vec![from];
        while let Some(at) = left.pop() {
            for &(edge, there) in self.around.get(&at).into_iter().flatten() {
                if Some(edge) != cut && seen.insert(there) {
                    left.push(there);
                }
            }
        }
        seen
    }

    /// The nodes on the two sides of edge `k` once it is cut, or `None` when another way joins
    /// them.
    fn sides(&self, k: usize) -> Option<[BTreeSet<usize>; 2]> {
        let [a, b] = self.edges[k];
        let near = self.reach(a, Some(k));
        (!near.contains(&b)).then(|| [near, self.reach(b, Some(k))])
    }
}

/// Every link of the scene that some part's current can take. The engine holds each of
/// `own_grounds` on the scene's ground, and no current passes between them. `at_pins` is
/// [`orbe_engine::Session::at_pins`].
pub(crate) fn links(
    view: &View,
    refs: &RefMap,
    own_grounds: &[OwnGround],
    at_pins: impl Fn(&Name) -> Vec<(&'static str, Option<Vec<Entering>>)>,
) -> Vec<Link> {
    let mut nodes = Nodes::default();
    let boards: BTreeMap<&str, &[Vec<String>]> = (view.instances.iter())
        .filter_map(|instance| {
            let part = view.parts.get(&instance.part)?;
            (!part.strips.is_empty()).then_some((instance.name.as_str(), part.strips.as_slice()))
        })
        .collect();
    let on_board =
        |name: &str| (name.split_once('.')).is_some_and(|(top, _)| boards.contains_key(top));

    let mut found: Vec<(LinkKind, [String; 2], Option<usize>)> = Vec::new();
    let mut edges: Vec<[usize; 2]> = Vec::new();
    let mut holes: BTreeSet<&str> = BTreeSet::new();
    let mut on_part: BTreeSet<&str> = BTreeSet::new();
    let mut jumpers = 0..;
    for wire in &view.wires {
        let ends = [0, 1].map(|k| nodes.place(view, &wire.ends[k]));
        for end in &wire.ends {
            match on_board(end) {
                true => holes.insert(end),
                false => wire.kind == "jumper" && on_part.insert(end),
            };
        }
        let [a, b] = &wire.ends;
        match wire.kind.as_str() {
            "jumper" => {
                found.push((LinkKind::Wire, wire.ends.clone(), jumpers.next()));
                edges.push(ends);
            }
            // The first of a contact's ends is the leg, and the current goes into the part.
            "contact" if on_board(b) => {
                let part = a.split('.').next().unwrap_or(a).to_string();
                found.push((LinkKind::Leg, [b.clone(), part], None));
                edges.push([ends[1], ends[0]]);
            }
            _ => nodes.join(ends[0], ends[1]),
        }
    }
    for (board, strips) in &boards {
        for strip in *strips {
            let used: Vec<String> = (strip.iter())
                .map(|hole| format!("{board}.{hole}"))
                .filter(|hole| holes.contains(hole.as_str()))
                .collect();
            for pair in used.windows(2) {
                let ends = [0, 1].map(|k| nodes.place(view, &pair[k]));
                found.push((LinkKind::Strip, [0, 1].map(|k| pair[k].clone()), None));
                edges.push(ends);
            }
        }
    }

    // Each engine part's current enters at its own pins. Pins of one net whose shares are not
    // known are one place, which takes what the others leave.
    let mut enters: Vec<(&str, usize, Vec<Entering>)> = Vec::new();
    for (path, part) in &refs.parts {
        for engine in &part.engine {
            let nets: BTreeSet<&String> = engine.pins.values().collect();
            let bypassed = nets.len() == 1 && engine.pins.len() == 2;
            if bypassed && IDLE_WHEN_BYPASSED.contains(&engine.kind.as_str()) {
                continue;
            }
            let Ok(name) = Name::new(&engine.name) else {
                continue;
            };
            let pins: Vec<(&String, usize, Option<Vec<Entering>>)> = (at_pins(&name).into_iter())
                .filter_map(|(pin, sum)| {
                    let own = engine.own_pins.get(pin)?;
                    let net = engine.pins.get(pin)?;
                    Some((net, nodes.id(&format!("{path}.{own}")), sum))
                })
                .collect();
            let mut shared: BTreeMap<&str, usize> = BTreeMap::new();
            for (net, id, sum) in &pins {
                if let Some(sum) = sum {
                    enters.push((net, *id, sum.clone()));
                } else if let Some(&first) = shared.get(net.as_str()) {
                    nodes.join(first, *id);
                } else if let Ok(on) = Name::new(net) {
                    shared.insert(net, *id);
                    // The part's whole current on the net, less what enters at its known pins.
                    let mut rest = vec![Entering {
                        part: name.clone(),
                        net: on,
                        sign: 1.0,
                    }];
                    for known in pins.iter().filter(|(at, ..)| at == net) {
                        rest.extend(signed(known.2.iter().flatten(), -1.0));
                    }
                    enters.push((net, *id, rest));
                }
            }
        }
    }
    // By place, its net and what the parts there take.
    let mut takes: BTreeMap<usize, (&str, Vec<Entering>)> = BTreeMap::new();
    for (net, id, sum) in enters {
        let at = takes.entry(nodes.root(id)).or_insert((net, Vec::new()));
        at.1.extend(sum);
    }

    let graph = Graph::new((edges.iter().map(|ends| ends.map(|id| nodes.root(id)))).collect());
    // A net with a used pin the links do not reach is joined in a way they miss, so how its
    // current splits is not known.
    let mut on: BTreeMap<&str, BTreeSet<usize>> = BTreeMap::new();
    for (path, part) in &refs.parts {
        for (pin, net) in &part.pins {
            let pin = format!("{path}.{pin}");
            if let (Some(net), Some(&id)) = (net, nodes.ids.get(&pin)) {
                let own = own_grounds.iter().find(|own| own.holds(&pin));
                on.entry(own.map_or(net, |own| &own.name))
                    .or_default()
                    .insert(nodes.root(id));
            }
        }
    }
    let apart: BTreeSet<usize> = (on.into_values())
        .filter(|ids| (ids.first()).is_some_and(|&id| !ids.is_subset(&graph.reach(id, None))))
        .flatten()
        .collect();
    let net_at = |ids: &BTreeSet<usize>| -> Option<String> {
        (ids.iter().find_map(|id| takes.get(id))).map(|(net, _)| (*net).to_string())
    };
    let taken = |side: &BTreeSet<usize>, sign: f64| -> Vec<Entering> {
        let sums = side.iter().filter_map(|id| takes.get(id));
        signed(sums.flat_map(|(_, sum)| sum), sign).collect()
    };
    let legs: Vec<usize> = (found.iter().zip(&graph.edges))
        .filter(|((kind, ..), _)| *kind == LinkKind::Leg)
        .map(|(_, &[_, part])| part)
        .collect();
    let mut out: Vec<Link> = Vec::new();
    for (k, (kind, ends, jumper)) in found.into_iter().enumerate() {
        // A net no simulated part is on carries nothing to say.
        let all = graph.reach(graph.edges[k][0], None);
        let Some(net) = net_at(&all) else {
            continue;
        };
        let sum = (graph.sides(k))
            .filter(|_| apart.is_disjoint(&all))
            .map(|[near, far]| {
                let (near, far) = (taken(&near, -1.0), taken(&far, 1.0));
                // Both give the same current. A side with no part takes nothing.
                if near.len() < far.len() { near } else { far }
            });
        out.push(Link {
            kind,
            ends: ends.map(|end| format!("@{end}")),
            jumper,
            net,
            sum,
        });
    }
    let on_part: Vec<(&str, usize)> = (on_part.into_iter())
        .map(|end| {
            let id = nodes.place(view, end);
            (end, nodes.root(id))
        })
        .collect();
    for &(end, id) in &on_part {
        let all = graph.reach(id, None);
        let Some(net) = net_at(&all) else {
            continue;
        };
        let part = end.split('.').next().unwrap_or(end);
        out.push(Link {
            kind: LinkKind::Pin,
            ends: [format!("@{end}"), format!("@{part}")],
            jumper: None,
            sum: match (on_part.iter().map(|(_, at)| at).chain(&legs))
                .filter(|&&at| at == id)
                .count()
            {
                1 => (apart.is_disjoint(&all)).then(|| taken(&BTreeSet::from([id]), 1.0)),
                // The part takes its current at several pins and legs, each what its own wires
                // or hole bring.
                _ => brought(&out, &format!("@{end}")),
            },
            net,
        });
    }
    out
}

/// `sum`, times `sign`.
fn signed<'a>(
    sum: impl IntoIterator<Item = &'a Entering>,
    sign: f64,
) -> impl Iterator<Item = Entering> {
    sum.into_iter().map(move |entering| Entering {
        sign: sign * entering.sign,
        ..entering.clone()
    })
}

/// What the wires in `links` bring to the pin `end`. `None` where one of them has no number.
fn brought(links: &[Link], end: &str) -> Option<Vec<Entering>> {
    let mut sum = Vec::new();
    for link in links.iter().filter(|link| link.kind == LinkKind::Wire) {
        for (at, sign) in link.ends.iter().zip([-1.0, 1.0]) {
            if at == end {
                sum.extend(signed(link.sum.as_ref()?, sign));
            }
        }
    }
    Some(sum)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A link that is the only way across has two sides, and each link of a loop has none.
    #[test]
    fn a_loop_has_no_current_of_its_own() {
        let graph = Graph::new(vec![[0, 1], [1, 2], [2, 3], [3, 1]]);
        let sides = [BTreeSet::from([0]), BTreeSet::from([1, 2, 3])];
        assert_eq!(graph.sides(0), Some(sides));
        assert!((1..4).all(|k| graph.sides(k).is_none()));
        // Two wires between the same two places are a loop too.
        let pair = Graph::new(vec![[0, 1], [1, 0]]);
        assert!((0..2).all(|k| pair.sides(k).is_none()));
    }
}
