//! Which scene parts have a supply or a ground no wire brings in, from the netlist alone.
//!
//! [`scene_part`] says which engine parts make up a scene part. A part here is a scene part.

use std::collections::{BTreeMap, BTreeSet};

use crate::netlist::{Model, NetId, Netlist};
use crate::ratings::power_pins;

use super::{Ways, find, firmware_supply, scene_part, unite, unsupplied_chips};

/// A scene part with a supply or a ground pin no wire feeds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenPower {
    /// The scene part's name.
    pub part: String,
    /// The nets of its own pins that would feed each supply of its no source reaches. Any one of
    /// a set feeds that supply.
    pub supplies: BTreeSet<BTreeSet<NetId>>,
    /// The nets of its own ground pins, none of which reaches ground.
    pub grounds: BTreeSet<NetId>,
}

/// Two circuits that share a signal and no ground.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitGround {
    /// A scene part with a chip, on one supply.
    pub part: String,
    /// The net of its ground pin.
    pub ground: NetId,
    /// The net of its signal pin that reaches the other circuit.
    pub signal: NetId,
    /// The source that powers the other circuit.
    pub source: String,
    /// The net that source returns to.
    pub back: NetId,
}

/// One supply of a part.
struct Supply {
    top: usize,
    /// The nets of its pins, any one of which feeds it.
    nets: Vec<usize>,
    /// Nets another supply may feed in its place, as a board's rail behind its own regulator.
    others: Vec<usize>,
}

/// The netlist by scene part, each numbered by its place in `tops`.
struct Parts<'a> {
    tops: Vec<&'a str>,
    ways: Ways,
    supplies: Vec<Supply>,
    /// The nets of each part's ground pins.
    grounds: Vec<BTreeSet<usize>>,
    /// The parts that run firmware.
    firmware: BTreeSet<usize>,
    /// Each net a chip has a pin on, but for its ground, with the chip's part. Of a part that
    /// runs firmware, each is a pin that may feed or sink another part.
    chips: Vec<(usize, usize)>,
    /// The nets a chip's signal pin is on and no supply pin or regulator's output.
    signal: Vec<bool>,
}

impl<'a> Parts<'a> {
    fn new(netlist: &'a Netlist, names: impl Iterator<Item = &'a str>) -> Parts<'a> {
        let mut tops: Vec<&str> = names.collect();
        tops.extend(netlist.parts().map(|(_, part)| scene_part(&part.name)));
        tops.sort_unstable();
        tops.dedup();
        let number = |name: &str| {
            tops.binary_search(&name)
                .expect("every scene part is listed")
        };
        let mut supplies: Vec<Supply> = Vec::new();
        let mut grounds: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); tops.len()];
        let mut firmware = BTreeSet::new();
        let mut chips: Vec<(usize, usize)> = Vec::new();
        let mut rails: Vec<usize> = Vec::new();
        for (_, part) in netlist.parts() {
            let top = number(scene_part(&part.name));
            let power = power_pins(&part.model);
            if let Model::Chip(chip) = &part.model {
                if firmware_supply(chip).is_some() {
                    firmware.insert(top);
                }
                let ground = power.as_ref().map(|power| power.ground);
                let nets = part.model.pins().iter().filter(|&&net| Some(net) != ground);
                chips.extend(nets.map(|net| (net.index(), top)));
            }
            let others: Vec<usize> = match &part.model {
                Model::LinearRegulator(reg) => vec![reg.pins[1].index()],
                _ => Vec::new(),
            };
            rails.extend(&others);
            let Some(power) = power else { continue };
            grounds[top].insert(power.ground.index());
            supplies.extend(power.supplies.into_iter().map(|(_, net, _)| Supply {
                top,
                nets: vec![net.index()],
                others: others.clone(),
            }));
        }
        for (name, module) in netlist.modules() {
            let top = number(name.as_str());
            grounds[top].extend(module.ground.map(NetId::index));
            supplies.extend(module.supplies.iter().map(|rails| Supply {
                top,
                nets: rails.iter().map(|(_, net)| net.index()).collect(),
                others: Vec::new(),
            }));
        }
        rails.extend(supplies.iter().flat_map(|supply| &supply.nets));
        let mut signal = vec![false; netlist.nets().len()];
        for &(net, _) in &chips {
            signal[net] = true;
        }
        for net in rails {
            signal[net] = false;
        }
        Parts {
            ways: Ways::new(netlist, number),
            tops,
            supplies,
            grounds,
            firmware,
            chips,
            signal,
        }
    }

    fn number(&self, name: &str) -> usize {
        self.tops
            .binary_search(&name)
            .expect("every scene part is listed")
    }

    fn supplies_of(&self, top: usize) -> impl Iterator<Item = &Supply> {
        self.supplies.iter().filter(move |supply| supply.top == top)
    }

    /// The nets a walk upstream from `starts` reaches, never ground. Inside `top` it crosses each
    /// way that is no weak resistance. Outside it crosses each way in a part `through` lets it
    /// cross, and from then on a net that only holds a signal ends it, so a pull-up or a button
    /// on a signal is no way in.
    fn upstream(
        &self,
        starts: impl Iterator<Item = usize>,
        top: usize,
        through: impl Fn(usize) -> bool,
    ) -> Vec<bool> {
        let ground = NetId::GROUND.index();
        let mut seen = vec![[false; 2]; self.signal.len()];
        let mut stack: Vec<(usize, bool)> = starts
            .filter(|&net| net != ground)
            .map(|net| (net, false))
            .collect();
        while let Some((net, outside)) = stack.pop() {
            if std::mem::replace(&mut seen[net][usize::from(outside)], true) {
                continue;
            }
            for way in &self.ways.upstream[net] {
                let inside = way.top == top;
                let outside = outside || !inside;
                let crosses = if inside { !way.weak } else { through(way.top) };
                if crosses && way.to != ground && !(outside && self.signal[way.to]) {
                    stack.push((way.to, outside));
                }
            }
        }
        seen.into_iter().map(|seen| seen[0] || seen[1]).collect()
    }

    /// Each net the ways of no weak resistance join to `start` inside `top`, either way round.
    fn joined_inside(&self, top: usize, start: usize) -> BTreeSet<usize> {
        let mut seen = BTreeSet::from([start]);
        let mut stack = vec![start];
        while let Some(net) = stack.pop() {
            let ways = self.ways.upstream[net]
                .iter()
                .chain(&self.ways.downstream[net]);
            for way in ways.filter(|way| way.top == top && !way.weak) {
                if seen.insert(way.to) {
                    stack.push(way.to);
                }
            }
        }
        seen
    }

    /// The part's own source feeds every supply it has, as a board's own charger does.
    fn feeds_itself(&self, top: usize) -> bool {
        self.supplies_of(top).next().is_some()
            && self.supplies_of(top).all(|supply| {
                let reached = self.upstream(supply.nets.iter().copied(), top, |_| false);
                let mut sources = self.ways.sources.iter();
                sources.any(|&(net, of)| of == top && reached[net])
            })
    }
}

/// Each scene part whose supply or ground is not wired. `pins` holds each scene part's own pins'
/// nets by its name. `unknown` holds the nets a part with no engine model sits on, which may feed
/// or ground anything.
///
/// What counts is a way in from outside the part. A walk goes upstream from each supply pin as
/// [`unsupplied_chips`] does. Inside the part it crosses no resistor over 10 ohm, so its own
/// pull-ups on a shared bus feed nothing. A pin of a chip that runs firmware feeds the net it is
/// on, as a GPIO wired to a sensor's supply does, and never through a pull-up or a button. A supply that
/// needs no pin of the part, as one its own source feeds, is left out, and so is a board that
/// runs firmware, which has `scene.no_supply`.
///
/// A walk goes downstream from each ground pin, to ground or to the return of a source. It
/// crosses no resistor over 10 ohm, no trimmer and no LED, since a load from a loose ground rail
/// to a supply grounds nothing. One such pin grounds the part, and so does a GPIO on the net
/// itself. A net the scene calls ground grounds nothing on its own, with no other part on it.
/// A part its own source feeds needs no ground wire, and a firmware chip with no supply gives
/// `scene.no_supply` alone.
///
/// A source of a steady voltage with no supply of its own, such as a battery, and one of its two
/// ends on no other part is named too, unless a part is already named for that side. One whose
/// voltage steps is a signal's.
pub fn open_power(
    netlist: &Netlist,
    pins: &BTreeMap<String, BTreeSet<NetId>>,
    unknown: &BTreeSet<NetId>,
) -> Vec<OpenPower> {
    let parts = Parts::new(netlist, pins.keys().map(String::as_str));
    let count = netlist.nets().len();
    let ground = NetId::GROUND.index();
    let unknown: BTreeSet<usize> = unknown.iter().map(|net| net.index()).collect();
    let mut own: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); parts.tops.len()];
    // The parts on each net, by their own pins or by an engine part's, which a plug that mates
    // with a socket inside a board reaches.
    let mut on: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); count];
    for (name, nets) in pins {
        let top = parts.number(name);
        for net in nets {
            own[top].insert(net.index());
            on[net.index()].insert(top);
        }
    }
    for (_, part) in netlist.parts() {
        for net in part.model.pins() {
            on[net.index()].insert(parts.number(scene_part(&part.name)));
        }
    }
    let shared = |top: usize, net: usize| {
        on[net].iter().any(|&other| other != top) || unknown.contains(&net)
    };

    // The nets of the part's own pins that would feed a supply.
    let inputs = |supply: &Supply| -> BTreeSet<usize> {
        let reached = parts.upstream(supply.nets.iter().copied(), supply.top, |_| false);
        let own = own[supply.top].iter().copied();
        own.filter(|&net| reached[net]).collect()
    };
    let fed = |supply: &Supply, powered: &[bool]| {
        let starts = supply.nets.iter().chain(&supply.others).copied();
        if starts.clone().any(|net| net == ground) {
            return true;
        }
        let reached = parts.upstream(starts, supply.top, |top| powered[top]);
        let source =
            |&(net, top): &(usize, usize)| reached[net] && (top == supply.top || powered[top]);
        let chip = |&(net, top): &(usize, usize)| {
            reached[net] && top != supply.top && parts.firmware.contains(&top)
        };
        parts.ways.sources.iter().any(source)
            || parts.chips.iter().any(chip)
            || unknown.iter().any(|&net| reached[net])
            || inputs(supply).is_empty()
    };
    let mut powered: Vec<bool> = (0..parts.tops.len())
        .map(|top| parts.firmware.contains(&top) || parts.supplies_of(top).next().is_none())
        .collect();
    settle(&mut powered, |top, powered| {
        parts.supplies_of(top).all(|supply| fed(supply, powered))
    });

    let unsupplied: BTreeSet<usize> = unsupplied_chips(netlist)
        .iter()
        .map(|chip| parts.number(scene_part(&netlist.part(chip.part).name)))
        .collect();
    let grounds: Vec<BTreeSet<usize>> = (parts.grounds.iter().zip(&own))
        .map(|(grounds, own)| grounds & own)
        .collect();
    let mut grounded: Vec<bool> = (0..parts.tops.len())
        .map(|top| grounds[top].is_empty() || unsupplied.contains(&top) || parts.feeds_itself(top))
        .collect();
    settle(&mut grounded, |top, grounded| {
        grounds[top].iter().any(|&start| {
            let sinks = |&(net, of): &(usize, usize)| {
                net == start && of != top && grounded[of] && parts.firmware.contains(&of)
            };
            if parts.chips.iter().any(sinks) {
                return true;
            }
            let mut seen = BTreeSet::from([start]);
            let mut stack = vec![start];
            while let Some(net) = stack.pop() {
                let back = |&(back, of): &(usize, usize)| back == net && of != top && grounded[of];
                if (net == ground && (net != start || shared(top, net)))
                    || unknown.contains(&net)
                    || parts.ways.returns.iter().any(back)
                {
                    return true;
                }
                for way in parts.ways.downstream[net].iter().filter(|way| !way.weak) {
                    if seen.insert(way.to) {
                        stack.push(way.to);
                    }
                }
            }
            false
        })
    });

    let ids: Vec<NetId> = netlist.nets().map(|(id, _)| id).collect();
    let named = |nets: BTreeSet<usize>| -> BTreeSet<NetId> {
        nets.into_iter().map(|net| ids[net]).collect()
    };
    let mut open: Vec<OpenPower> = (0..parts.tops.len())
        .map(|top| OpenPower {
            part: parts.tops[top].to_string(),
            supplies: (parts.supplies_of(top))
                .filter(|supply| !powered[top] && !fed(supply, &powered))
                .map(|supply| named(inputs(supply)))
                .collect(),
            grounds: if grounded[top] {
                BTreeSet::new()
            } else {
                named(grounds[top].clone())
            },
        })
        .collect();
    let no_supply = !unsupplied.is_empty() || open.iter().any(|part| !part.supplies.is_empty());
    let no_ground = open.iter().any(|part| !part.grounds.is_empty());
    for (_, part) in netlist.parts() {
        let Model::VoltageSource(source) = &part.model else {
            continue;
        };
        let top = parts.number(scene_part(&part.name));
        if !source.voltage.is_steady() || parts.supplies_of(top).next().is_some() {
            continue;
        }
        let [p, n] = source.pins.map(NetId::index);
        let ends = [p, n].map(|net| &parts.joined_inside(top, net) & &own[top]);
        let lone =
            |end: &BTreeSet<usize>| !end.is_empty() && !end.iter().any(|&net| shared(top, net));
        let wired = |end: &BTreeSet<usize>| end.iter().any(|&net| shared(top, net));
        let [plus, minus] = ends;
        if lone(&plus) && wired(&minus) && !no_supply {
            open[top].supplies.insert(named(plus));
        } else if lone(&minus) && wired(&plus) && !no_ground {
            open[top].grounds.extend(named(minus));
        }
    }
    open.retain(|part| !part.supplies.is_empty() || !part.grounds.is_empty());
    open
}

/// Sets each `false` of `known` that `holds`, given those set so far, until none is left to set.
fn settle(known: &mut [bool], holds: impl Fn(usize, &[bool]) -> bool) {
    loop {
        let more: Vec<usize> = (0..known.len())
            .filter(|&top| !known[top] && holds(top, known))
            .collect();
        if more.is_empty() {
            return;
        }
        for top in more {
            known[top] = true;
        }
    }
}

/// Each pair of supplies whose circuits share a signal and no ground, as a servo on its own
/// battery that a board on USB drives. The signal's current has no way back.
///
/// A chip's signal pin reaches the other circuit when a chip there has a signal pin on its net,
/// or when it ends at one of that circuit's rails through resistors, junctions or a gate. Two
/// circuits are one when a wire, a small resistance, a diode, a transistor or a source joins
/// them, or when a GPIO sinks a part's ground. So a relay's contacts, or two boards that
/// talk by radio, share nothing. `unknown` holds the nets a part with no engine model sits on,
/// which may join anything.
pub fn split_grounds(netlist: &Netlist, unknown: &BTreeSet<NetId>) -> Vec<SplitGround> {
    let parts = Parts::new(netlist, std::iter::empty());
    let count = netlist.nets().len();
    let mut circuit: Vec<usize> = (0..count).collect();
    for (net, ways) in parts.ways.upstream.iter().enumerate() {
        for way in ways.iter().filter(|way| !way.weak) {
            unite(&mut circuit, net, way.to);
        }
    }
    for (&(p, _), &(n, _)) in parts.ways.sources.iter().zip(&parts.ways.returns) {
        unite(&mut circuit, p, n);
    }
    for pair in Vec::from_iter(unknown).windows(2) {
        unite(&mut circuit, pair[0].index(), pair[1].index());
    }
    let gpios = (parts.chips.iter()).filter(|(_, top)| parts.firmware.contains(top));
    for &(net, top) in gpios {
        let sunk = |(of, grounds): (usize, &BTreeSet<usize>)| of != top && grounds.contains(&net);
        if parts.grounds.iter().enumerate().any(sunk) {
            for &ground in &parts.grounds[top] {
                unite(&mut circuit, ground, net);
            }
        }
    }
    let circuit: Vec<usize> = (0..count).map(|net| find(&mut circuit, net)).collect();

    // Each circuit's source, by its net's number.
    let mut sources: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for &(n, top) in &parts.ways.returns {
        if parts.supplies_of(top).next().is_none() || parts.feeds_itself(top) {
            sources.entry(circuit[n]).or_insert((top, n));
        }
    }
    // What a signal goes through: every way but a chip's, a source's and a relay's isolation.
    let mut through: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (_, part) in netlist.parts() {
        let gate: &[(usize, usize)] = match &part.model {
            Model::Chip(_) | Model::VoltageSource(_) | Model::CurrentSource(_) => continue,
            // Pins in `PINS` order: drain, gate, source.
            Model::Nmos(_) | Model::Pmos(_) => &[(1, 2)],
            _ => &[],
        };
        let nets = part.model.pins();
        for &(a, b) in part.model.dc_paths().iter().chain(gate) {
            through[nets[a].index()].push(nets[b].index());
            through[nets[b].index()].push(nets[a].index());
        }
    }

    let ids: Vec<NetId> = netlist.nets().map(|(id, _)| id).collect();
    let mut order: Vec<(usize, usize)> = parts.chips.clone();
    order.sort_by_key(|&(net, top)| (!parts.firmware.contains(&top), top, net));
    order.dedup();
    let mut told: BTreeSet<[usize; 2]> = BTreeSet::new();
    let mut split = Vec::new();
    for (signal, top) in order {
        let Some(&ground) = parts.grounds[top].iter().next() else {
            continue;
        };
        let home = circuit[ground];
        if !parts.signal[signal] || !sources.contains_key(&home) {
            continue;
        }
        let mut away: BTreeSet<usize> = (parts.chips.iter())
            .filter(|&&(net, of)| net == signal && of != top)
            .filter_map(|&(_, of)| parts.grounds[of].iter().next())
            .map(|&ground| circuit[ground])
            .collect();
        let mut seen = BTreeSet::from([signal]);
        let mut stack = vec![signal];
        while let Some(net) = stack.pop() {
            if sources.contains_key(&circuit[net]) {
                away.insert(circuit[net]);
                continue;
            }
            stack.extend(through[net].iter().filter(|&&next| seen.insert(next)));
        }
        for other in away {
            let Some(&(source, back)) = sources.get(&other).filter(|_| other != home) else {
                continue;
            };
            if told.insert([home.min(other), home.max(other)]) {
                split.push(SplitGround {
                    part: parts.tops[top].to_string(),
                    ground: ids[ground],
                    signal: ids[signal],
                    source: parts.tops[source].to_string(),
                    back: ids[back],
                });
            }
        }
    }
    split
}
