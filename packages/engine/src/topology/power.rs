//! Which scene parts have a supply or a ground no wire brings in, from the netlist alone.
//!
//! [`scene_part`] says which engine parts make up a scene part. A part here is a scene part.
//!
//! What the wiring alone proves is [`OpenPower::certain`]. The rest is what a walk through the
//! wiring did not find, and a sound build may bring its power in a way the walk does not know.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use crate::netlist::{Model, NetId, Netlist};
use crate::ratings::power_pins;

use super::{
    INPUT_OHM, Way, Ways, find, firmware_supply, isolated_sides, scene_part, unite,
    unsupplied_chips,
};

/// Ohm. A resistance up to this outside a part feeds or grounds it, as a shunt or a filter does.
/// One above it is a pull-up, a divider or a load.
const FEED_OHM: f64 = 1000.0;

/// What a part lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Lack {
    Supply,
    Ground,
    /// A battery's other lead, at its plus side when `plus`.
    Lead {
        plus: bool,
    },
}

/// A supply, a ground or a battery lead of a scene part that nothing outside the part joins.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct OpenPower {
    /// The scene part's name.
    pub part: String,
    pub lack: Lack,
    /// The nets of its own pins that would do, any one of them.
    pub nets: BTreeSet<NetId>,
    /// Nothing outside the part is on `nets`, or nothing joins them to a source but parts that lack
    /// a supply themselves. Otherwise a walk found no way in, which may be wrong.
    pub certain: bool,
    /// Its ground pin sits on a net that feeds a part.
    pub on_supply: bool,
    /// The one scene part between a supply and `nets` that passes none on, such as a diode wired
    /// backwards, when `certain`. `None` when no part or more than one does.
    pub stopped_by: Option<String>,
    /// The [`Gap`]s that would bring a supply to `nets` if closed, by their places in the list.
    pub closes: Vec<usize>,
}

/// Two nets a part joins through `ohm` when a setting of it closes it, such as two solder pads.
/// It is open, so the netlist has no part there.
#[derive(Clone, Debug, PartialEq)]
pub struct Gap {
    pub ends: [NetId; 2],
    pub ohm: f64,
}

/// Two circuits that share a signal, with no way found between their grounds.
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
    /// The other circuit's part with a chip that the signal goes to, when it goes to one.
    pub to: Option<String>,
    /// Every way between the two circuits goes through one net, so no current comes back and the
    /// signal cannot arrive. Otherwise what goes out on one signal may come back on another.
    pub certain: bool,
}

/// One supply of a part.
struct Supply {
    top: usize,
    /// The nets of its own supply pins.
    nets: Vec<usize>,
    /// Nets another supply may feed in its place, as a regulator's output behind its own input.
    /// These satisfy the supply when fed, but are never named as missing inputs when unfed.
    others: Vec<usize>,
}

impl Supply {
    fn all_nets(&self) -> impl Iterator<Item = usize> + '_ {
        self.nets.iter().chain(&self.others).copied()
    }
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
    /// Each net a chip has a signal pin on, with the chip's part.
    signals: Vec<(usize, usize)>,
    /// The nets that feed a part: a source's, a supply pin's or a regulator's output.
    rail: Vec<bool>,
    /// The net each source returns to, with its part, but for a chip's own output that a source
    /// models over the chip's supply, as a serial bridge's `TXD`.
    returns: Vec<(usize, usize)>,
}

fn place(tops: &[&str], name: &str) -> usize {
    tops.binary_search(&name)
        .expect("every scene part is listed")
}

impl<'a> Parts<'a> {
    fn new(netlist: &'a Netlist, names: impl Iterator<Item = &'a str>) -> Parts<'a> {
        let mut tops: Vec<&str> = names.collect();
        tops.extend(netlist.parts().map(|(_, part)| scene_part(&part.name)));
        tops.sort_unstable();
        tops.dedup();
        let number = |name: &str| place(&tops, name);
        let ways = Ways::new(netlist, number);
        let mut supplies: Vec<Supply> = Vec::new();
        let mut grounds: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); tops.len()];
        let mut firmware = BTreeSet::new();
        let mut signals: Vec<(usize, usize)> = Vec::new();
        for (_, part) in netlist.parts() {
            let top = number(scene_part(&part.name));
            let power = power_pins(&part.model);
            if let Model::Chip(chip) = &part.model {
                let supply = firmware_supply(chip).unwrap_or_default();
                if !supply.is_empty() {
                    firmware.insert(top);
                }
                let nets = (part.model.pins().iter())
                    .filter(|net| supply.iter().all(|(_, own)| own != *net));
                signals.extend(nets.map(|net| (net.index(), top)));
            }
            let Some(power) = power else { continue };
            grounds[top].insert(power.ground.index());
            supplies.extend(power.supplies.into_iter().map(|(_, net, _)| {
                let others = match &part.model {
                    Model::LinearRegulator(reg) => vec![reg.pins[1].index()],
                    _ => Vec::new(),
                };
                Supply {
                    top,
                    nets: vec![net.index()],
                    others,
                }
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
        // A part's own rails and grounds hold no signal of its own.
        signals.retain(|&(net, top)| {
            let mut own = supplies.iter().filter(|supply| supply.top == top);
            !grounds[top].contains(&net) && !own.any(|supply| supply.all_nets().any(|n| n == net))
        });
        let mut rail = vec![false; netlist.nets().len()];
        let sources = ways.sources.iter().map(|&(net, _)| net);
        for net in (supplies.iter().flat_map(Supply::all_nets)).chain(sources) {
            rail[net] = true;
        }
        rail[NetId::GROUND.index()] = false;
        let output =
            |&(net, top): &(usize, usize)| rail[net] && supplies.iter().any(|s| s.top == top);
        let returns = (ways.returns.iter().copied())
            .filter(|end| !output(end))
            .collect();
        Parts {
            tops,
            ways,
            supplies,
            grounds,
            firmware,
            signals,
            rail,
            returns,
        }
    }

    fn number(&self, name: &str) -> usize {
        place(&self.tops, name)
    }

    fn supplies_of(&self, top: usize) -> impl Iterator<Item = &Supply> {
        self.supplies.iter().filter(move |supply| supply.top == top)
    }

    /// The nets a walk along `ways` reaches from `starts`. It ends at ground.
    fn walk(
        ways: &[Vec<Way>],
        starts: impl Iterator<Item = usize>,
        crosses: impl Fn(usize, &Way) -> bool,
    ) -> BTreeSet<usize> {
        let mut stack: Vec<usize> = starts.collect();
        let mut seen: BTreeSet<usize> = stack.iter().copied().collect();
        while let Some(net) = stack.pop() {
            if net == NetId::GROUND.index() {
                continue;
            }
            let next = ways[net].iter().filter(|way| crosses(net, way));
            stack.extend(next.map(|way| way.to).filter(|&to| seen.insert(to)));
        }
        seen
    }

    /// The nets upstream of `starts` in `top`, but for ground: inside `top` through up to `ohm`,
    /// and outside through [`FEED_OHM`] in each part `outside` allows.
    fn upstream_from(
        &self,
        starts: impl Iterator<Item = usize>,
        top: usize,
        ohm: f64,
        outside: impl Fn(usize) -> bool,
    ) -> BTreeSet<usize> {
        let mut nets = Self::walk(&self.ways.upstream, starts, |_, way| match way.top == top {
            true => way.ohm <= ohm,
            false => way.ohm <= FEED_OHM && outside(way.top),
        });
        nets.remove(&NetId::GROUND.index());
        nets
    }

    /// The nets upstream of `supply`'s own input pins.
    fn upstream(
        &self,
        supply: &Supply,
        ohm: f64,
        outside: impl Fn(usize) -> bool,
    ) -> BTreeSet<usize> {
        self.upstream_from(supply.nets.iter().copied(), supply.top, ohm, outside)
    }

    /// The nets upstream of `supply`'s input pins and any alternate rails (`others`) that can feed
    /// it in their place.
    fn upstream_all(
        &self,
        supply: &Supply,
        ohm: f64,
        outside: impl Fn(usize) -> bool,
    ) -> BTreeSet<usize> {
        self.upstream_from(supply.all_nets(), supply.top, ohm, outside)
    }

    /// The part's own source feeds every supply it has, as a board's own charger does.
    fn feeds_itself(&self, top: usize) -> bool {
        self.supplies_of(top).next().is_some()
            && self.supplies_of(top).all(|supply| {
                let reached = self.upstream_all(supply, INPUT_OHM, |_| false);
                let mut sources = self.ways.sources.iter();
                sources.any(|&(net, of)| of == top && reached.contains(&net))
            })
    }

    /// The firmware parts with a GPIO on one of `nets` of `top`, or behind small resistors, coils
    /// and diodes along `ways` that are in neither part.
    fn gpios(&self, ways: &[Vec<Way>], top: usize, nets: &BTreeSet<usize>) -> Vec<usize> {
        let others = self.firmware.iter().filter(|&&of| of != top);
        let joined = others.filter(|&&of| {
            let reached = Self::walk(ways, nets.iter().copied(), |_, way| {
                way.passive && way.top != top && way.top != of && way.ohm <= FEED_OHM
            });
            (self.signals.iter()).any(|&(net, chip)| chip == of && reached.contains(&net))
        });
        joined.copied().collect()
    }
}

/// Each supply and ground of a scene part that nothing brings in. `pins` holds each scene part's
/// own pins' nets by its name. `unknown` holds the nets a part with no engine model sits on,
/// which may feed or ground anything.
///
/// A supply is fed when a walk upstream from its pin, as [`unsupplied_chips`] goes, meets a
/// source. Inside the part the walk crosses no resistor over 10 ohm, so its own pull-ups on a
/// shared bus feed nothing, and outside none over [`FEED_OHM`]. A GPIO on the pin's net, or
/// behind a small resistor or a diode, feeds it too. A ground is grounded when a walk downstream
/// meets ground, the return of a source or a GPIO the same way. A net that feeds a part ends that
/// walk. A pin on the wrong end of a source is left to `rating.supply_reversed`.
///
/// A supply that needs no pin of the part, as one its own source feeds, is left out, and so is a
/// chip that runs firmware, which has `scene.no_supply`. A battery is a part whose sources hold a
/// steady voltage and that has no supply of its own. It is named when exactly one of its leads is
/// wired.
///
/// One of `gaps` would bring a supply when one end is on a net of the pin and the same walk from
/// the other end meets a source. The rail of a chip that has no supply itself is no source there.
pub fn open_power(
    netlist: &Netlist,
    pins: &BTreeMap<String, BTreeSet<NetId>>,
    unknown: &BTreeSet<NetId>,
    gaps: &[Gap],
) -> Vec<OpenPower> {
    let parts = Parts::new(netlist, pins.keys().map(String::as_str));
    let ways = &parts.ways;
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
    let shared = |top: usize, nets: &BTreeSet<usize>| {
        (nets & &own[top])
            .iter()
            .any(|net| on[*net].iter().any(|&other| other != top) || unknown.contains(net))
    };

    // A firmware chip with no supply says so itself, so what hangs from its rail is not named.
    let idle: BTreeSet<usize> = (unsupplied_chips(netlist).iter())
        .map(|chip| parts.number(scene_part(&netlist.part(chip.part).name)))
        .collect();
    let mut sources = ways.sources.clone();
    for supply in (parts.supplies.iter()).filter(|supply| idle.contains(&supply.top)) {
        sources.extend(supply.all_nets().map(|net| (net, supply.top)));
    }
    let ends = |ends: &[(usize, usize)], net: usize| ends.iter().any(|&(end, _)| end == net);
    // A supply pin on the far end of a source, which `rating.supply_reversed` judges.
    let swapped = |supply: &Supply| {
        let mut nets = supply.nets.iter().filter(|&&net| !ends(&ways.sources, net));
        nets.any(|&net| net == ground || ends(&parts.returns, net))
    };
    let inputs = |supply: &Supply, ohm| {
        let inside = parts.upstream(supply, ohm, |_| false);
        &inside & &own[supply.top]
    };

    let fed = |supply: &Supply, powered: &[bool]| {
        let pins = inputs(supply, INPUT_OHM);
        let alt_pins = &parts.upstream_all(supply, INPUT_OHM, |_| false) & &own[supply.top];
        if swapped(supply)
            || pins.is_empty()
            || !parts
                .gpios(&ways.upstream, supply.top, &alt_pins)
                .is_empty()
        {
            return true;
        }
        let reached = parts.upstream_all(supply, INPUT_OHM, |top| powered[top]);
        !reached.is_disjoint(&unknown)
            || (sources.iter())
                .any(|&(net, top)| reached.contains(&net) && (top == supply.top || powered[top]))
    };
    let mut powered: Vec<bool> = (0..parts.tops.len())
        .map(|top| parts.firmware.contains(&top) || parts.supplies_of(top).next().is_none())
        .collect();
    settle(&mut powered, |top, powered| {
        parts.supplies_of(top).all(|supply| fed(supply, powered))
    });

    // Every way a supply could come to a net at all, but for ground. A part with no supply of its
    // own is no supply to another, so its pull-ups and its chips' pins bring nothing. What only
    // passes a supply on inside it, such as a contact or a regulator, does.
    let whole = (netlist.parts())
        .filter(|(_, part)| powered[parts.number(scene_part(&part.name))])
        .flat_map(|(_, part)| {
            let through = Through::of(&part.model);
            (inlets_of(&part.model).into_iter()).map(move |(from, to)| (from, to, through))
        });
    let near = (ways.upstream.iter().enumerate())
        .flat_map(|(net, up)| up.iter().map(move |way| (net, way)))
        .filter(|(_, way)| way.ohm <= FEED_OHM)
        .map(|(net, way)| (way.to, net, Through::of(&netlist.part(way.part).model)));
    let mut inlets: Vec<Vec<(usize, Through)>> = vec![Vec::new(); count];
    let mut beside_ground: BTreeSet<usize> = BTreeSet::new();
    for (from, to, through) in whole.chain(near).filter(|&(from, to, _)| from != to) {
        if from == ground {
            beside_ground.insert(to);
        } else if to != ground {
            inlets[to].push((from, through));
        }
    }
    let live: BTreeSet<usize> = (sources.iter().chain(&ways.returns).map(|&(net, _)| net))
        .chain(unknown.iter().copied())
        .filter(|&net| net != ground)
        .collect();
    let dead = |net: usize| supply_side(&inlets, net).is_disjoint(&live);
    // The one part that would feed one of `nets` if it passed a supply on both ways. One that
    // lacks a supply itself is not to blame.
    let stopped_by = |nets: &BTreeSet<usize>| {
        let reached: BTreeSet<usize> = (nets.iter())
            .flat_map(|&net| supply_side(&inlets, net))
            .collect();
        let whole =
            (netlist.parts()).filter(|(_, part)| powered[parts.number(scene_part(&part.name))]);
        let stops = whole.filter(|(_, part)| {
            stopping_path(&part.model).is_some_and(|[a, b]| {
                let between = |near, far| reached.contains(&near) && !dead(far);
                between(a, b) || between(b, a)
            })
        });
        let names: BTreeSet<&str> = stops.map(|(_, part)| scene_part(&part.name)).collect();
        let one = names.first().filter(|_| names.len() == 1);
        one.map(|name| name.to_string())
    };

    let grounds: Vec<BTreeSet<usize>> = (parts.grounds.iter().zip(&own))
        .map(|(grounds, own)| grounds & own)
        .collect();
    let mut grounded: Vec<bool> = (0..parts.tops.len())
        .map(|top| grounds[top].is_empty() || idle.contains(&top) || parts.feeds_itself(top))
        .collect();
    settle(&mut grounded, |top, grounded| {
        let starts = grounds[top].iter().copied();
        let off_rail = starts.clone().filter(|&net| !parts.rail[net]).collect();
        let mut reached = Parts::walk(&ways.downstream, starts, |net, way| {
            !parts.rail[net] && way.ohm <= FEED_OHM
        });
        if grounds[top].contains(&ground) && !shared(top, &BTreeSet::from([ground])) {
            reached.remove(&ground);
        }
        reached.contains(&ground)
            || !reached.is_disjoint(&unknown)
            || !parts.gpios(&ways.downstream, top, &off_rail).is_empty()
            || (parts.returns.iter())
                .any(|&(net, of)| reached.contains(&net) && of != top && grounded[of])
    });

    // Every way a ground's return current could leave a net at all, the dual of `inlets`.
    let mut outlets: Vec<Vec<(usize, Through)>> = vec![Vec::new(); count];
    for (_, p) in netlist
        .parts()
        .filter(|(_, p)| grounded[parts.number(scene_part(&p.name))])
    {
        let t = Through::of(&p.model);
        for (a, b) in inlets_of(&p.model).into_iter().filter(|(a, b)| a != b) {
            outlets[a].push((b, t));
        }
    }
    for (net, down) in ways.downstream.iter().enumerate() {
        for w in down.iter().filter(|w| w.ohm <= FEED_OHM && w.to != net) {
            outlets[net].push((w.to, Through::of(&netlist.part(w.part).model)));
        }
    }
    let sinks: BTreeSet<usize> = std::iter::once(ground)
        .chain(
            parts
                .returns
                .iter()
                .filter(|&&(_, of)| grounded[of])
                .map(|&(n, _)| n),
        )
        .chain(unknown.iter().copied())
        .collect();

    let ids: Vec<NetId> = netlist.nets().map(|(id, _)| id).collect();
    let mut open: BTreeSet<OpenPower> = BTreeSet::new();
    let brings = |net: usize| {
        let reached = Parts::walk(&ways.upstream, std::iter::once(net), |_, way| {
            powered[way.top] && way.ohm <= FEED_OHM
        });
        (ways.sources.iter()).any(|&(net, top)| {
            net != ground && reached.contains(&net) && powered[top] && !idle.contains(&top)
        })
    };
    let closes = |nets: &BTreeSet<usize>| {
        let brings = |gap: &Gap| {
            let [a, b] = gap.ends.map(NetId::index);
            gap.ohm <= FEED_OHM
                && [(a, b), (b, a)]
                    .iter()
                    .any(|(here, there)| nets.contains(here) && brings(*there))
        };
        (gaps.iter().enumerate())
            .filter(|(_, gap)| brings(gap))
            .map(|(place, _)| place)
            .collect()
    };
    let mut name = |top: usize, lack: Lack, nets: BTreeSet<usize>, certain: bool| {
        open.insert(OpenPower {
            part: parts.tops[top].to_string(),
            lack,
            certain,
            on_supply: lack == Lack::Ground && nets.iter().any(|&net| parts.rail[net]),
            stopped_by: (certain && lack == Lack::Supply)
                .then(|| stopped_by(&nets))
                .flatten(),
            closes: match lack {
                Lack::Supply => closes(&nets),
                Lack::Ground | Lack::Lead { .. } => Vec::new(),
            },
            nets: nets.into_iter().map(|net| ids[net]).collect(),
        });
    };
    for supply in (parts.supplies.iter()).filter(|s| !powered[s.top] && !fed(s, &powered)) {
        let alone = !shared(supply.top, &inputs(supply, FEED_OHM));
        // Ground is the plus side of a part whose own ground pin sits on a negative supply.
        let on_ground = grounds[supply.top].contains(&ground);
        let certain = alone
            || supply.nets.iter().all(|&net| {
                let side = supply_side(&inlets, net);
                side.is_disjoint(&live) && (on_ground || side.is_disjoint(&beside_ground))
            });
        name(supply.top, Lack::Supply, inputs(supply, INPUT_OHM), certain);
    }
    for top in (0..parts.tops.len()).filter(|&top| !grounded[top]) {
        let alone = !shared(top, &grounds[top]);
        let certain = alone
            || grounds[top]
                .iter()
                .all(|&net| supply_side(&outlets, net).is_disjoint(&sinks));
        if alone || !parts.supplies_of(top).any(swapped) {
            name(top, Lack::Ground, grounds[top].clone(), certain);
        }
    }
    // The nets of each battery's ends, plus and minus.
    let mut leads: BTreeMap<usize, [BTreeSet<usize>; 2]> = BTreeMap::new();
    for (_, part) in netlist.parts() {
        let top = parts.number(scene_part(&part.name));
        if let Model::VoltageSource(source) = &part.model
            && source.voltage.is_steady()
            && parts.supplies_of(top).next().is_none()
        {
            // Through the resistance inside a cell.
            let inside = |_, way: &Way| way.top == top && way.ohm <= FEED_OHM;
            let [p, n] = source.pins.map(|net| [net.index()].into_iter());
            let ends = leads.entry(top).or_default();
            ends[0].extend(Parts::walk(&ways.downstream, p, inside));
            ends[1].extend(Parts::walk(&ways.upstream, n, inside));
        }
    }
    for (top, [plus, minus]) in leads {
        let ends = &(&plus | &minus) & &own[top];
        let (wired, loose): (BTreeSet<usize>, BTreeSet<usize>) =
            (ends.iter()).partition(|&&net| shared(top, &BTreeSet::from([net])));
        if wired.len() == 1 && !loose.is_empty() {
            let plus = wired.is_disjoint(&plus);
            name(top, Lack::Lead { plus }, loose, false);
        }
    }
    open.into_iter().collect()
}

/// How a supply comes through a part.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Through {
    Steady,
    /// Through a junction, which can also turn pulses into a supply.
    Rectifier,
    /// Through a capacitor, which passes pulses and no steady current. With a rectifier after it,
    /// it is a charge pump, which does feed a part.
    Capacitor,
}

impl Through {
    fn of(model: &Model) -> Through {
        match model {
            Model::Capacitor(_) => Through::Capacitor,
            Model::Diode(_) | Model::Led(_) | Model::Zener(_) => Through::Rectifier,
            Model::Npn(_) | Model::Pnp(_) | Model::Nmos(_) | Model::Pmos(_) => Through::Rectifier,
            _ => Through::Steady,
        }
    }
}

/// The ways a supply could come through a part, each from one net to another. It is any pin to
/// any other, but for a part known to pass none between two of its pins.
fn inlets_of(model: &Model) -> Vec<(usize, usize)> {
    let nets: Vec<usize> = model.pins().iter().map(|net| net.index()).collect();
    match model {
        // Anode, cathode.
        Model::Diode(_) | Model::Led(_) => vec![(nets[0], nets[1])],
        // Drain, gate, source.
        Model::Nmos(_) | Model::Pmos(_) => vec![(nets[0], nets[2]), (nets[2], nets[0])],
        // In, out, gnd.
        Model::LinearRegulator(reg) if reg.reverse_diode.is_none() => vec![(nets[0], nets[1])],
        _ => (isolated_sides(model).into_iter())
            .flat_map(|side| {
                side.iter()
                    .flat_map(move |a| side.iter().map(move |b| (a, b)))
            })
            .map(|(from, to)| (from.index(), to.index()))
            .collect(),
    }
}

/// The ends of the path through a part that a maker puts in a supply's way and that may pass none
/// on. A coil or a gate beside a contact or a channel is on no such path.
fn stopping_path(model: &Model) -> Option<[usize; 2]> {
    match model {
        // A regulator's pins are in, out and gnd.
        Model::Diode(_) | Model::Capacitor(_) | Model::LinearRegulator(_) => {
            let nets = model.pins();
            Some([nets[0].index(), nets[1].index()])
        }
        _ => None,
    }
}

/// The nets a supply could come to `net` from, itself among them.
fn supply_side(inlets: &[Vec<(usize, Through)>], net: usize) -> BTreeSet<usize> {
    // Each net with whether a rectifier lies between it and `net`.
    let mut seen = BTreeSet::from([(net, false)]);
    let mut stack = vec![(net, false)];
    while let Some((net, rectified)) = stack.pop() {
        let ways = inlets[net].iter();
        let ways = ways.filter(|(_, through)| rectified || *through != Through::Capacitor);
        let next = ways.map(|&(from, through)| (from, rectified || through == Through::Rectifier));
        stack.extend(next.filter(|&at| seen.insert(at)));
    }
    seen.into_iter().map(|(net, _)| net).collect()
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
/// A chip's signal pin reaches the other circuit when it ends at a signal pin of a chip there or
/// at one of that circuit's rails, straight or through resistors, junctions or a gate. Two
/// circuits are one when a wire, a resistance up to [`FEED_OHM`] outside a part with a chip, a
/// diode, a transistor or a source joins them, or when a GPIO sinks a part's ground. So a relay's
/// contacts, or two boards that talk by radio, share nothing. `unknown` holds the nets a part
/// with no engine model sits on, which may join anything.
pub fn split_grounds(netlist: &Netlist, unknown: &BTreeSet<NetId>) -> Vec<SplitGround> {
    let parts = Parts::new(netlist, std::iter::empty());
    let count = netlist.nets().len();
    let mut circuit: Vec<usize> = (0..count).collect();
    for (net, ways) in parts.ways.upstream.iter().enumerate() {
        for way in ways {
            let inside = parts.signals.iter().any(|&(_, top)| top == way.top);
            if way.ohm <= if inside { INPUT_OHM } else { FEED_OHM } {
                unite(&mut circuit, net, way.to);
            }
        }
    }
    for (&(p, _), &(n, _)) in parts.ways.sources.iter().zip(&parts.ways.returns) {
        unite(&mut circuit, p, n);
    }
    for pair in Vec::from_iter(unknown).windows(2) {
        unite(&mut circuit, pair[0].index(), pair[1].index());
    }
    for (top, grounds) in parts.grounds.iter().enumerate() {
        for of in parts.gpios(&parts.ways.downstream, top, grounds) {
            for pair in Vec::from_iter(grounds | &parts.grounds[of]).windows(2) {
                unite(&mut circuit, pair[0], pair[1]);
            }
        }
    }
    let circuit: Vec<usize> = (0..count).map(|net| find(&mut circuit, net)).collect();

    // Each circuit's source, by its net's number.
    let mut sources: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for &(n, top) in &parts.returns {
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
    let on_source = |net| parts.ways.sources.iter().any(|&(end, _)| end == net);
    let mut order: Vec<(usize, usize)> = (parts.signals.iter().copied())
        .filter(|&(net, _)| !parts.rail[net] || on_source(net))
        .collect();
    order.sort_by_key(|&(net, top)| (!parts.firmware.contains(&top), top, net));
    order.dedup();
    let mut told: BTreeSet<[usize; 2]> = BTreeSet::new();
    let mut split = Vec::new();
    for &(signal, top) in &order {
        let Some(&ground) = parts.grounds[top].iter().next() else {
            continue;
        };
        let home = circuit[ground];
        if !sources.contains_key(&home) {
            continue;
        }
        // Each circuit the signal reaches, with the part whose chip it goes to there.
        let mut away: BTreeMap<usize, Option<usize>> = BTreeMap::new();
        let mut seen = BTreeSet::from([signal]);
        let mut stack = vec![signal];
        while let Some(net) = stack.pop() {
            for &(_, of) in (order.iter()).filter(|&&(on, of)| on == net && of != top) {
                if let Some(&ground) = parts.grounds[of].iter().next() {
                    away.entry(circuit[ground]).or_default().get_or_insert(of);
                }
            }
            if sources.contains_key(&circuit[net]) {
                away.entry(circuit[net]).or_default();
                continue;
            }
            stack.extend(through[net].iter().filter(|&&next| seen.insert(next)));
        }
        for (other, to) in away {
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
                    to: to.map(|to| parts.tops[to].to_string()),
                    certain: meet_at_one_net(netlist, unknown, ground, back),
                });
            }
        }
    }
    split
}

/// Whether every way from net `a` to net `b`, through any part, goes through one net between
/// them. A relay's coil passes nothing to its contacts. `unknown` holds nets that anything may
/// join.
fn meet_at_one_net(netlist: &Netlist, unknown: &BTreeSet<NetId>, a: usize, b: usize) -> bool {
    let mut joins: Vec<Vec<usize>> = vec![unknown.iter().map(|net| net.index()).collect()];
    for (_, part) in netlist.parts() {
        let [side, other] = isolated_sides(&part.model);
        joins.extend([side, other].map(|side| side.iter().map(|net| net.index()).collect()));
    }
    let mut on: Vec<Vec<usize>> = vec![Vec::new(); netlist.nets().len()];
    for (join, nets) in joins.iter().enumerate() {
        nets.iter().for_each(|&net| on[net].push(join));
    }
    // The nets between `a` and `b` on a shortest way that stays off `without`.
    let way = |without: Option<usize>| -> Option<Vec<usize>> {
        let mut from: BTreeMap<usize, usize> = BTreeMap::from([(a, a)]);
        let mut queue = VecDeque::from([a]);
        while let Some(net) = queue.pop_front() {
            for &next in on[net].iter().flat_map(|&join| &joins[join]) {
                if Some(next) != without && !from.contains_key(&next) {
                    from.insert(next, net);
                    queue.push_back(next);
                }
            }
        }
        let back = std::iter::successors(from.get(&b).copied(), |net| from.get(net).copied());
        from.contains_key(&b)
            .then(|| back.take_while(|&net| net != a).collect())
    };
    way(None).is_some_and(|between| between.iter().any(|&net| way(Some(net)).is_none()))
}
