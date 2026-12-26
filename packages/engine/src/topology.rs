use std::collections::{BTreeSet, VecDeque};

use crate::netlist::{Chip, Conduction, Model, NetId, Netlist, PartId};

use crate::diagnostic::Diagnostic;
use crate::element;
use crate::mna::{Layout, Node};
use crate::name::{Name, Ref};

mod power;

pub use power::{Lack, OpenPower, SplitGround, open_power, split_grounds};

/// A `net.floating` warning for each net with no DC path to ground, found from the netlist
/// alone, before any solve. A net the netlist's `open` lists is left out.
pub fn floating_nets(netlist: &Netlist) -> Vec<Diagnostic> {
    let count = netlist.nets().len();
    let mut parent: Vec<usize> = (0..count).collect();
    for (_, part) in netlist.parts() {
        let pins = part.model.pins();
        for &(left, right) in part.model.dc_paths() {
            unite(&mut parent, pins[left].index(), pins[right].index());
        }
    }
    let ground = find(&mut parent, 0);
    let mut out = Vec::new();
    for (id, name) in netlist.nets() {
        if find(&mut parent, id.index()) != ground && !netlist.is_open(id) {
            out.push(Diagnostic::NetFloating {
                net: Ref::Net(name.clone()),
            });
        }
    }
    out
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
/// and from `in` to `out` through its reverse diode, after which it crosses no resistor over
/// 10 ohm, since a pull-up on a dead module's own rail powers no board,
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
        // A net, and whether the walk goes on from it by low resistance alone, as it does from a
        // regulator's reverse diode on.
        let mut seen = BTreeSet::new();
        let mut order = Vec::new();
        let mut queue = VecDeque::new();
        for &net in starts {
            if !ground(net) && seen.insert((net, input)) {
                queue.push_back((net, input));
            }
        }
        while let Some((net, low)) = queue.pop_front() {
            order.push(net);
            if input && signal[net] {
                continue;
            }
            for way in &ways.upstream[net] {
                let next = (way.to, low || way.back);
                if !(low && way.ohm > INPUT_OHM) && !ground(way.to) && seen.insert(next) {
                    queue.push_back(next);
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
    /// The same ways from their other end, but for the one back through a regulator. A supply
    /// reversed on `in` pulls `out` down with it, never the other way round.
    downstream: Vec<Vec<Way>>,
    /// The `p` net of each source, with its scene part.
    sources: Vec<(usize, usize)>,
    /// The `n` net of each source, with its scene part.
    returns: Vec<(usize, usize)>,
}

#[derive(Clone)]
struct Way {
    to: usize,
    /// The resistance the step crosses, infinite through an LED.
    ohm: f64,
    /// It is a resistor, a coil or a diode, which a GPIO feeds or sinks a part through.
    passive: bool,
    /// It goes back through a regulator's diode.
    back: bool,
    /// The scene part it is in.
    top: usize,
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
        for (_, part) in netlist.parts() {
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
            let way = |to, ohm| Way {
                to,
                ohm,
                passive,
                back: false,
                top,
            };
            let mut one = |from: usize, to: usize, ohm: f64| {
                let [from, to] = [from, to].map(|pin| nets[pin]);
                upstream[from].push(way(to, ohm));
                downstream[to].push(way(from, ohm));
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
                    both(1, 2, ohm);
                }
                Model::Nmos(_) | Model::Pmos(_) => both(0, 2, 0.0),
                Model::Relay(_) => {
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
                Model::LinearRegulator(regulator) => {
                    one(1, 0, 0.0);
                    if regulator.reverse_diode.is_some() {
                        let back = way(nets[1], 0.0);
                        upstream[nets[0]].push(Way { back: true, ..back });
                    }
                }
                // In_p, in_n, out, vcc, gnd.
                Model::OpAmp(_) => {
                    one(2, 3, 0.0);
                    one(4, 2, 0.0);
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

/// Ohm. A fuse or a shunt is under this, and a load is over it.
const METAL_OHM: f64 = 1.0;

/// The steady supply wired backwards to `pin`, its minus side to `pin` and its plus side to `gnd`,
/// through nothing but coils, resistance up to [`METAL_OHM`] and a cell's own. A diode, a
/// transistor or a switch on the way may keep it out.
pub(crate) fn backward_source(netlist: &Netlist, pin: NetId, gnd: NetId) -> Option<PartId> {
    let cells: BTreeSet<&str> = (netlist.parts())
        .filter(|(_, part)| matches!(part.model, Model::VoltageSource(_)))
        .map(|(_, part)| scene_part(&part.name))
        .collect();
    // A net, and the source the walk crossed to it, from minus to plus.
    let mut stack = vec![(pin, None)];
    let mut seen = BTreeSet::from([(pin, false)]);
    while let Some((net, source)) = stack.pop() {
        if net == gnd {
            if source.is_some() {
                return source;
            }
            continue;
        }
        for (id, part) in netlist.parts() {
            let ([a, b], crossed) = match &part.model {
                Model::VoltageSource(cell)
                    if (cell.voltage.as_steps())
                        .is_some_and(|v| v.events.is_empty() && v.initial.si.get() > 0.0) =>
                {
                    (cell.pins, Some(id))
                }
                Model::Inductor(coil) => (coil.pins, None),
                Model::Resistor(resistor)
                    if resistor.resistance.fixed().is_some_and(|r| {
                        let cell = cells.contains(scene_part(&part.name));
                        r.si.get() <= if cell { INPUT_OHM } else { METAL_OHM }
                    }) =>
                {
                    (resistor.pins, None)
                }
                _ => continue,
            };
            let to = if net == b { a } else { b };
            let joined = net == b || (net == a && crossed.is_none());
            let source = source.or(crossed);
            if joined && seen.insert((to, source.is_some())) {
                stack.push((to, source));
            }
        }
    }
    None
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
fn firmware_supply(chip: &Chip) -> Option<Vec<(&'static str, NetId)>> {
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
