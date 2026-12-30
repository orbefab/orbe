use std::collections::{BTreeSet, VecDeque};

use crate::netlist::{Chip, Conduction, Model, NetId, Netlist, PartId};

use crate::chip::{HBridge, Relay};
use crate::diagnostic::Diagnostic;
use crate::element;
use crate::mna::{Layout, Node};
use crate::name::{Name, Ref};

mod power;

pub use power::{Gap, Lack, OpenPower, SplitGround, open_power, split_grounds};

/// A `net.floating` warning for each net with no DC path to ground, found from the netlist
/// alone, before any solve. A net the netlist's `open` lists is left out, and so is each net of
/// a circuit that [`own_grounds`] gives its own ground.
pub fn floating_nets(netlist: &Netlist) -> Vec<Diagnostic> {
    let mut joined = dc_joined(netlist, None);
    for net in own_grounds(netlist) {
        unite(&mut joined, 0, net.index());
    }
    let ground = find(&mut joined, 0);
    let mut out = Vec::new();
    for (id, name) in netlist.nets() {
        if find(&mut joined, id.index()) != ground && !netlist.is_open(id) {
            out.push(Diagnostic::NetFloating {
                net: Ref::Net(name.clone()),
            });
        }
    }
    out
}

/// The nets that DC paths join, without those of `skip`, as a union-find.
fn dc_joined(netlist: &Netlist, skip: Option<PartId>) -> Vec<usize> {
    let mut joined: Vec<usize> = (0..netlist.nets().len()).collect();
    for (_, part) in netlist.parts().filter(|&(id, _)| Some(id) != skip) {
        let pins = part.model.pins();
        for &(left, right) in part.model.dc_paths() {
            unite(&mut joined, pins[left].index(), pins[right].index());
        }
    }
    joined
}

/// The nets of a part's pins, a relay's coil apart from its contacts, since it passes nothing to
/// them.
fn isolated_sides(model: &Model) -> [&[NetId]; 2] {
    let pins = model.pins();
    match model {
        Model::Relay(_) => pins.split_at(Relay::COM).into(),
        _ => [pins, &[]],
    }
}

/// The net each complete circuit apart from the scene's ground returns to, which stands for its
/// ground, such as the minus side of a battery whose load a relay switches.
///
/// It is complete when its DC paths lead from a voltage source's one end to its other without
/// that source. It is apart when no part joins it to ground or to another source's circuit, in
/// any way, such as a gate, a capacitor or a chip's input. A relay's contacts are no such join
/// with its coil. A servo on its own battery with its signal on a board is not apart, and lacks
/// a wire between the grounds.
pub(crate) fn own_grounds(netlist: &Netlist) -> Vec<NetId> {
    let mut joined = dc_joined(netlist, None);
    let ground = find(&mut joined, 0);
    let sources: Vec<(PartId, [NetId; 2])> = (netlist.parts())
        .filter_map(|(id, part)| match &part.model {
            Model::VoltageSource(source) => Some((id, source.pins)),
            _ => None,
        })
        .filter(|(_, [_, n])| find(&mut joined, n.index()) != ground)
        .collect();
    if sources.is_empty() {
        return Vec::new();
    }
    let mut linked: Vec<usize> = (0..netlist.nets().len()).collect();
    for (_, part) in netlist.parts() {
        for side in isolated_sides(&part.model) {
            for pair in side.windows(2) {
                unite(&mut linked, pair[0].index(), pair[1].index());
            }
        }
    }
    let mut own: Vec<NetId> = Vec::new();
    for &(id, [p, n]) in &sources {
        let group = find(&mut linked, n.index());
        let circuit = find(&mut joined, n.index());
        let apart = group != find(&mut linked, 0)
            && sources.iter().all(|(_, [_, other])| {
                find(&mut linked, other.index()) != group
                    || find(&mut joined, other.index()) == circuit
            });
        let told = own
            .iter()
            .any(|net| find(&mut joined, net.index()) == circuit);
        let mut without = dc_joined(netlist, Some(id));
        if apart && !told && find(&mut without, p.index()) == find(&mut without, n.index()) {
            own.push(n);
        }
    }
    own
}

/// The warnings a netlist gets before any solve: `net.floating` for each net with no DC path
/// to ground, then `scene.no_supply` for each chip that runs firmware and reaches no source.
pub(crate) fn static_warnings(netlist: &Netlist) -> Vec<Diagnostic> {
    let mut out = floating_nets(netlist);
    out.extend(
        unsupplied_chips(netlist)
            .into_iter()
            .map(|chip| Diagnostic::NoSupply {
                part: Ref::Part(netlist.part(chip.part).name.clone()),
                pins: chip.pins,
            }),
    );
    out
}

/// Ohm. A resistor above this is a pull-up or a load, not the way a supply comes in, so a
/// chip's list of inputs stops there. A fuse, at a fraction of an ohm, stays on the way.
const INPUT_OHM: f64 = 10.0;
/// The smallest resistor a signal is pulled up through. A pull-up is no supply.
const PULL_UP_OHM: f64 = 1e3;

/// A part whose supply pins no source reaches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unsupplied {
    pub part: PartId,
    /// Its supply pins, as its kind names them, such as `VCC` and `AVCC`.
    pub pins: Vec<&'static str>,
    /// The nets a source would feed it from, nearest first: its supply nets, then each net a
    /// path upstream of them reaches through no resistor over 10 ohm. A net that holds another
    /// pin of a firmware chip is a signal and is left out, as is what lies past it.
    pub feeds: Vec<NetId>,
}

/// Each chip that runs firmware whose supply pins reach no source, from the netlist alone.
///
/// A source is a part that supplies energy: a voltage source, which a battery, a supply and a
/// USB host are, or a current source. It feeds its `p` net, since its `n` may sit on a rail
/// it only follows, as a USB-serial chip's TX does. The walk starts at the supply pins and
/// goes upstream, the way the supply's current comes, through each part that can carry it:
/// a resistor, a potentiometer, an inductor, a switch open or closed, a relay's contacts, a
/// MOSFET either way, a BJT from emitter to collector (an NPN) or back (a PNP), a diode or
/// an LED from cathode to anode, a Zener either way, a linear regulator from `out` to `in`,
/// and an op-amp from `gnd` to `out` and from `out` to `vcc`. A wire or contact is already one net. The walk never
/// enters ground. It never crosses a chip's pins either: a chip fed only through a signal
/// pin's protection diode is not supplied, since the engine leaves the diodes out and its
/// supply stays near 0 V. On the Nano with its socket's source removed, the AA pack of
/// `nano-aa-pack` reaches only A0, through its divider, so A0 sits at 2.99 V and the 5V rail at
/// 0.3 mV. A walk through chip pins would also reach the CH340's TX source through the 1k into
/// D0, and call every board supplied.
///
/// The supply pins are the ones a kind's model draws from, `VCC` and `AVCC` on the ATmega328P
/// and `VCC`, which joins every power pin, on the ESP32-S3.
pub fn unsupplied_chips(netlist: &Netlist) -> Vec<Unsupplied> {
    let count = netlist.nets().len();
    let ways = Ways::new(netlist, |_| 0);
    let mut fed = vec![false; count];
    for &(net, _) in &ways.sources {
        fed[net] = true;
    }
    let mut signal = vec![false; count];
    let mut chips = Vec::new();
    for (id, part) in netlist.parts() {
        let Model::Chip(chip) = &part.model else {
            continue;
        };
        let Some(supply) = firmware_supply(chip).filter(|supply| !supply.is_empty()) else {
            continue;
        };
        let own: BTreeSet<usize> = supply.iter().map(|(_, net)| net.index()).collect();
        for net in part.model.pins() {
            if !own.contains(&net.index()) {
                signal[net.index()] = true;
            }
        }
        chips.push((id, supply));
    }
    let ids: Vec<NetId> = netlist.nets().map(|(id, _)| id).collect();
    let ground = |net: usize| ids[net].is_ground();
    // The nets a walk from `starts` reaches, nearest first. With `input`, it crosses no
    // resistance too large for a supply's input and goes no further than a signal net.
    let walk = |starts: &[usize], input: bool| -> Vec<usize> {
        let mut seen = vec![false; count];
        let mut order = Vec::new();
        let mut queue = VecDeque::new();
        for &net in starts {
            if !ground(net) && !seen[net] {
                seen[net] = true;
                queue.push_back(net);
            }
        }
        while let Some(net) = queue.pop_front() {
            order.push(net);
            if input && signal[net] {
                continue;
            }
            for way in &ways.upstream[net] {
                if !(input && way.ohm > INPUT_OHM) && !ground(way.to) && !seen[way.to] {
                    seen[way.to] = true;
                    queue.push_back(way.to);
                }
            }
        }
        order
    };
    chips
        .into_iter()
        .filter_map(|(part, supply)| {
            let starts: Vec<usize> = supply.iter().map(|(_, net)| net.index()).collect();
            if walk(&starts, false).iter().any(|&net| fed[net]) {
                return None;
            }
            let feeds = walk(&starts, true)
                .into_iter()
                .filter(|&net| !signal[net])
                .map(|net| ids[net])
                .collect();
            Some(Unsupplied {
                part,
                pins: supply.iter().map(|(name, _)| *name).collect(),
                feeds,
            })
        })
        .collect()
}

/// The ways a supply's current comes to each net, and the sources it comes from.
struct Ways {
    /// Each net's upstream neighbours.
    upstream: Vec<Vec<Way>>,
    /// The same ways from their other end.
    downstream: Vec<Vec<Way>>,
    /// The `p` net of each source, with its scene part.
    sources: Vec<(usize, usize)>,
    /// The `n` net of each source, with its scene part.
    returns: Vec<(usize, usize)>,
}

#[derive(Clone)]
struct Way {
    to: usize,
    /// The resistance the step crosses, infinite through an LED or a sensing element.
    ohm: f64,
    /// It is a resistor, a coil or a diode, which a GPIO feeds or sinks a part through.
    passive: bool,
    /// The scene part it is in.
    top: usize,
    /// The engine part, and its pins by their place, that the supply's current enters and leaves
    /// it at.
    part: PartId,
    pins: [usize; 2],
}

impl Ways {
    /// `top_of` numbers a scene part by its name.
    fn new(netlist: &Netlist, top_of: impl Fn(&str) -> usize) -> Ways {
        let mut ways = Ways {
            upstream: vec![Vec::new(); netlist.nets().len()],
            downstream: vec![Vec::new(); netlist.nets().len()],
            sources: Vec::new(),
            returns: Vec::new(),
        };
        for (id, part) in netlist.parts() {
            let top = top_of(scene_part(&part.name));
            let nets: Vec<usize> = part.model.pins().iter().map(|net| net.index()).collect();
            let Ways {
                upstream,
                downstream,
                ..
            } = &mut ways;
            let passive = matches!(
                part.model,
                Model::Resistor(_) | Model::Inductor(_) | Model::Diode(_)
            );
            let mut one = |from: usize, to: usize, ohm: f64| {
                let way = |net| Way {
                    to: net,
                    ohm,
                    passive,
                    top,
                    part: id,
                    pins: [to, from],
                };
                let [from, to] = [from, to].map(|pin| nets[pin]);
                upstream[from].push(way(to));
                downstream[to].push(way(from));
            };
            let mut both = |a: usize, b: usize, ohm: f64| {
                one(a, b, ohm);
                one(b, a, ohm);
            };
            match &part.model {
                Model::VoltageSource(_) | Model::CurrentSource(_) => {
                    ways.sources.push((nets[0], top));
                    ways.returns.push((nets[1], top));
                }
                Model::Resistor(resistor) => {
                    let fixed = resistor.resistance.fixed();
                    both(0, 1, fixed.map_or(f64::INFINITY, |ohm| ohm.si.get()));
                }
                Model::Inductor(_) | Model::Switch(_) | Model::Zener(_) | Model::DcMotor(_) => {
                    both(0, 1, 0.0)
                }
                Model::Potentiometer(pot) => {
                    let ohm = pot.resistance.si.get();
                    both(0, 1, ohm);
                    // A sensing element is open at rest, so it never brings a part its supply.
                    both(1, 2, pot.span.as_ref().map_or(ohm, |_| f64::INFINITY));
                }
                Model::Nmos(_) | Model::Pmos(_) => both(0, 2, 0.0),
                Model::Relay(_) | Model::ChangeoverSwitch(_) => {
                    if let Conduction::Contacts(pairs) = part.model.conduction() {
                        for &(a, b) in pairs {
                            both(a, b, 0.0);
                        }
                    }
                }
                // Pins in `PINS` order: collector, base, emitter.
                Model::Npn(_) => one(2, 0, 0.0),
                Model::Pnp(_) => one(0, 2, 0.0),
                // Anode, cathode.
                Model::Diode(_) => one(1, 0, 0.0),
                Model::Led(_) => one(1, 0, f64::INFINITY),
                // In, out, gnd.
                Model::LinearRegulator(_) => one(1, 0, 0.0),
                // In_p, in_n, out, vcc, gnd.
                Model::OpAmp(_) => {
                    one(2, 3, 0.0);
                    one(4, 2, 0.0);
                }
                Model::HBridge(_) => {
                    for out in HBridge::OUTPUTS {
                        one(out, HBridge::VS, 0.0);
                        one(HBridge::SENSE, out, 0.0);
                    }
                }
                Model::Chip(Chip::Axp2101(_)) => {
                    for (out, from) in crate::device::axp2101::FEEDS {
                        one(out, from, 0.0);
                    }
                }
                Model::Chip(Chip::Hx711(_)) => {
                    let (out, from) = crate::device::hx711::FEEDS;
                    one(out, from, 0.0);
                }
                // Its arms are far too large to bring a part its supply.
                Model::LoadCell(cell) => {
                    let ohm = cell.resistance.si.get();
                    for &(a, b) in part.model.dc_paths() {
                        both(a, b, ohm);
                    }
                }
                Model::Chip(_) | Model::Capacitor(_) | Model::AnalogTempSensor(_) => {}
            }
        }
        ways
    }
}

/// Whether a voltage source drives current out of `to`, through itself and into `from` by steps
/// under `ohm` each, as it does through a part whose current runs from `from` to `to`. A chip's
/// output is no source, and a current source holds its own current down.
pub(crate) fn loops_under(netlist: &Netlist, [from, to]: [NetId; 2], ohm: f64) -> bool {
    let ways = Ways::new(netlist, |_| 0);
    let mut sources = Vec::new();
    for (_, part) in netlist.parts() {
        if let Model::VoltageSource(source) = &part.model {
            let series = source.series_resistance.as_ref();
            if series.is_none_or(|series| series.si.get() < ohm) {
                sources.push(source.pins.map(|net| net.index()));
            }
        }
    }
    let ground: Vec<bool> = netlist.nets().map(|(id, _)| id.is_ground()).collect();
    // A net, and whether the walk came to it through a source.
    let start = (from.index(), false);
    let mut seen = BTreeSet::from([start]);
    let mut queue = VecDeque::from([start]);
    while let Some((net, fed)) = queue.pop_front() {
        if fed && net == to.index() {
            return true;
        }
        // Current into ground comes back out of it only through a source, except what a part on a
        // negative rail draws out of it, which starts there.
        let steps = (ways.upstream[net].iter())
            .filter(|way| way.ohm < ohm && (fed || !ground[net] || net == from.index()))
            .map(|way| (way.to, fed));
        let through = (sources.iter())
            .filter(|&&[p, _]| p == net)
            .map(|&[_, n]| (n, true));
        for next in steps.chain(through) {
            if seen.insert(next) {
                queue.push_back(next);
            }
        }
    }
    false
}

/// The ways a source's current may come to a net by.
pub(crate) struct Inflow {
    /// The nets a source feeds.
    pub(crate) sources: Vec<NetId>,
    pub(crate) steps: Vec<Inlet>,
}

/// One part on such a way, on or off, and its pins that the current enters and leaves it at.
pub(crate) struct Inlet {
    pub(crate) from: NetId,
    pub(crate) to: NetId,
    pub(crate) part: PartId,
    pub(crate) pins: [usize; 2],
}

/// The ways a source may feed `output` that do not pass `input`, through resistors under
/// [`PULL_UP_OHM`], as a supply on a regulator's output does. A chip's pin feeds nothing. `None`
/// when no source is on them.
pub(crate) fn feeds_past(netlist: &Netlist, input: NetId, output: NetId) -> Option<Inflow> {
    let ways = Ways::new(netlist, |_| 0);
    let ids: Vec<NetId> = netlist.nets().map(|(id, _)| id).collect();
    let mut seen = vec![output.index()];
    let mut inflow = Inflow {
        sources: Vec::new(),
        steps: Vec::new(),
    };
    let mut next = 0;
    while let Some(&net) = seen.get(next) {
        if ways.sources.iter().any(|&(fed, _)| fed == net) {
            inflow.sources.push(ids[net]);
        }
        for way in &ways.upstream[net] {
            let stop = way.to == input.index() || way.to == NetId::GROUND.index();
            if way.ohm >= PULL_UP_OHM || stop {
                continue;
            }
            inflow.steps.push(Inlet {
                from: ids[way.to],
                to: ids[net],
                part: way.part,
                pins: way.pins,
            });
            if !seen.contains(&way.to) {
                seen.push(way.to);
            }
        }
        next += 1;
    }
    (!inflow.sources.is_empty()).then_some(inflow)
}

/// What may feed each net of a netlist.
pub(crate) struct Feeds {
    /// Each net a source feeds through resistors of at most [`INPUT_OHM`] and regulators, and
    /// through any part of so little to a net that powers a chip or a regulator.
    pub(crate) supplies: Vec<NetId>,
    /// Each way from one net to another but a regulator.
    pub(crate) steps: Vec<(NetId, NetId, Step)>,
}

/// What one way crosses.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// A resistor of at least [`PULL_UP_OHM`].
    PullUp,
    /// A smaller resistor, or another part inside the module.
    Through,
    /// Any other part, on or off.
    Other,
}

/// What may feed the nets around the scene part `module`, where `powered` nets power a chip.
pub(crate) fn feeds(netlist: &Netlist, module: &str, powered: &BTreeSet<NetId>) -> Feeds {
    let ways = Ways::new(netlist, |_| 0);
    let ids: Vec<NetId> = netlist.nets().map(|(id, _)| id).collect();
    let spread = |mut fed: Vec<usize>, any: bool| {
        let mut next = 0;
        while let Some(&net) = fed.get(next) {
            for way in &ways.downstream[net] {
                let model = &netlist.part(way.part).model;
                let plain = matches!(model, Model::Resistor(_) | Model::LinearRegulator(_));
                let on = (any || plain) && way.ohm <= INPUT_OHM && !ids[way.to].is_ground();
                if on && !fed.contains(&way.to) {
                    fed.push(way.to);
                }
            }
            next += 1;
        }
        fed
    };
    let sources: Vec<usize> = ways.sources.iter().map(|&(net, _)| net).collect();
    let powers = |&net: &usize| {
        let into = |way: &Way| matches!(netlist.part(way.part).model, Model::LinearRegulator(_));
        powered.contains(&ids[net]) || ways.downstream[net].iter().any(into)
    };
    let behind = spread(sources.clone(), true).into_iter().filter(powers);
    let fed = spread(sources.into_iter().chain(behind).collect(), false);
    let mut steps = Vec::new();
    for (net, into) in ways.upstream.iter().enumerate() {
        for way in into.iter().filter(|way| !ids[way.to].is_ground()) {
            let part = netlist.part(way.part);
            let step = match &part.model {
                Model::LinearRegulator(_) => continue,
                Model::Resistor(resistor) if resistor.resistance.fixed().is_some() => {
                    if way.ohm >= PULL_UP_OHM {
                        Step::PullUp
                    } else {
                        Step::Through
                    }
                }
                _ if scene_part(&part.name) == module => Step::Through,
                _ => Step::Other,
            };
            steps.push((ids[way.to], ids[net], step));
        }
    }
    Feeds {
        supplies: fed.into_iter().map(|net| ids[net]).collect(),
        steps,
    }
}

/// Gives the nets that a net feeds inside a scene part, by the part's name, itself the first.
pub(crate) fn fed_inside(netlist: &Netlist) -> impl Fn(&str, NetId) -> Vec<NetId> {
    let tops: BTreeSet<String> = (netlist.parts())
        .map(|(_, part)| scene_part(&part.name).to_string())
        .collect();
    let tops: Vec<String> = tops.into_iter().collect();
    let number = move |name: &str| tops.binary_search_by(|top| top.as_str().cmp(name));
    let ways = Ways::new(netlist, |name| number(name).expect("a part's own name"));
    let ids: Vec<NetId> = netlist.nets().map(|(id, _)| id).collect();
    move |part, from| {
        let top = number(part);
        let mut fed = vec![from.index()];
        let mut next = 0;
        while let Some(&net) = fed.get(next) {
            for way in &ways.downstream[net] {
                let inside = top == Ok(way.top) && way.ohm <= INPUT_OHM;
                if inside && !ids[way.to].is_ground() && !fed.contains(&way.to) {
                    fed.push(way.to);
                }
            }
            next += 1;
        }
        fed.into_iter().map(|net| ids[net]).collect()
    }
}

/// The scene part an engine part belongs to: its name up to the first `__`, which joins a scene
/// part's name to those of the parts inside it.
pub(crate) fn scene_part(name: &Name) -> &str {
    let name = name.as_str();
    name.split_once("__").map_or(name, |(top, _)| top)
}

/// The supply pins of a chip that runs firmware, with their nets. `None` for any other chip.
pub(crate) fn firmware_supply(chip: &Chip) -> Option<Vec<(&'static str, NetId)>> {
    match chip {
        Chip::Atmega328p(mcu) => Some(mcu.supply_pins()),
        Chip::Esp32(mcu) => Some(mcu.supply_pins()),
        Chip::Esp32s3(mcu) => Some(mcu.supply_pins()),
        _ => None,
    }
}

/// Each voltage source with no series resistance whose terminals a loop of capacitances and
/// other such sources joins, in part order. A jump in its level moves a capacitance's voltage
/// at once, so the charge flows in no time. A restart solve's hold carries it in 1 fs, a
/// current no part carries.
pub(crate) fn sources_across_capacitance(netlist: &Netlist, layout: &Layout) -> Vec<PartId> {
    let ideal = |model: &Model| match model {
        Model::VoltageSource(source) if source.series_resistance.is_none() => {
            Some(source.pins.map(Node::from))
        }
        _ => None,
    };
    let index = |node: Node| match node {
        Node::Ground => layout.size(),
        Node::Row(row) => row,
    };
    let mut joins = Vec::new();
    for (id, part) in netlist.parts() {
        for cap in element::Device::charges(&part.model) {
            joins.push((id, cap.ends.map(|end| end.node(layout, id))));
        }
        if let Some(ends) = ideal(&part.model) {
            joins.push((id, ends));
        }
    }
    netlist
        .parts()
        .filter_map(|(source, part)| {
            let [p, n] = ideal(&part.model)?;
            let mut parent: Vec<usize> = (0..=layout.size()).collect();
            for &(_, [a, b]) in joins.iter().filter(|&&(id, _)| id != source) {
                unite(&mut parent, index(a), index(b));
            }
            (find(&mut parent, index(p)) == find(&mut parent, index(n))).then_some(source)
        })
        .collect()
}

pub(crate) fn find(parent: &mut [usize], mut index: usize) -> usize {
    let mut root = index;
    while parent[root] != root {
        root = parent[root];
    }
    while parent[index] != root {
        let next = parent[index];
        parent[index] = root;
        index = next;
    }
    root
}

pub(crate) fn unite(parent: &mut [usize], left: usize, right: usize) {
    let left = find(parent, left);
    let right = find(parent, right);
    if left != right {
        parent[right] = left;
    }
}
