use std::collections::{BTreeSet, VecDeque};

use crate::netlist::{Chip, Conduction, Model, NetId, Netlist, PartId};

use crate::diagnostic::Diagnostic;
use crate::element;
use crate::mna::{Layout, Node};
use crate::name::Ref;
use crate::ratings::power_pins;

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
/// and an op-amp from `out` to `vcc`. A wire or contact is already one net. The walk never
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
    unsupplied(netlist, |model| match model {
        Model::Chip(chip) => vec![firmware_supply(chip).unwrap_or_default()],
        _ => Vec::new(),
    })
}

/// The output net of a regulator, which another supply may feed in its place.
fn regulated(model: &Model) -> Option<NetId> {
    match model {
        Model::LinearRegulator(reg) => Some(reg.pins[1]),
        _ => None,
    }
}

/// Each supply pin no source reaches, of every part that has one, as [`unsupplied_chips`] looks
/// for one. A regulator whose output another supply feeds needs none, as a board's own regulator
/// while USB powers the board.
pub fn unpowered_parts(netlist: &Netlist) -> Vec<Unsupplied> {
    unsupplied(netlist, |model| {
        let supplies = power_pins(model).map_or_else(Vec::new, |power| power.supplies);
        supplies
            .into_iter()
            .map(|(name, net, _)| vec![(name, net)])
            .collect()
    })
}

/// A part whose ground pin reaches ground through no part but itself.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ungrounded {
    pub part: PartId,
    /// Its ground net.
    pub net: NetId,
}

/// Each part with a supply whose ground pin has no DC path to ground but through its own pins.
/// A chip's output sinks its current into its ground pin, so a chip with no ground wire still
/// finds a way through the loads on its outputs, and no net of it reads as floating. A path
/// through another chip's output counts once that chip is grounded, as a sensor's ground on a
/// board's low GPIO is.
pub fn ungrounded_parts(netlist: &Netlist) -> Vec<Ungrounded> {
    let mut parent: Vec<usize> = (0..netlist.nets().len()).collect();
    let join = |parent: &mut [usize], model: &Model| {
        let pins = model.pins();
        for &(left, right) in model.dc_paths() {
            unite(parent, pins[left].index(), pins[right].index());
        }
    };
    let mut left = Vec::new();
    for (id, part) in netlist.parts() {
        match power_pins(&part.model) {
            Some(power) => left.push(Ungrounded {
                part: id,
                net: power.ground,
            }),
            None => join(&mut parent, &part.model),
        }
    }
    loop {
        let ground = find(&mut parent, NetId::GROUND.index());
        let (grounded, rest): (Vec<_>, Vec<_>) = left
            .into_iter()
            .partition(|chip| find(&mut parent, chip.net.index()) == ground);
        if grounded.is_empty() {
            return rest;
        }
        for chip in grounded {
            join(&mut parent, &netlist.part(chip.part).model);
        }
        left = rest;
    }
}

/// Each group of supply pins `supplies` names that no source reaches, by part.
fn unsupplied(
    netlist: &Netlist,
    supplies: impl Fn(&Model) -> Vec<Vec<(&'static str, NetId)>>,
) -> Vec<Unsupplied> {
    let count = netlist.nets().len();
    // Each net's upstream neighbours, and whether the step crosses a resistance too large to
    // be a supply's input.
    let mut upstream: Vec<Vec<(usize, bool)>> = vec![Vec::new(); count];
    let mut fed = vec![false; count];
    let mut signal = vec![false; count];
    let mut chips = Vec::new();
    for (id, part) in netlist.parts() {
        let groups = supplies(&part.model);
        chips.extend(
            groups
                .into_iter()
                .filter(|group| !group.is_empty())
                .map(|group| (id, group)),
        );
        let nets: Vec<usize> = part.model.pins().iter().map(|net| net.index()).collect();
        let mut one =
            |from: usize, to: usize, weak: bool| upstream[nets[from]].push((nets[to], weak));
        let mut both = |a: usize, b: usize, weak: bool| {
            one(a, b, weak);
            one(b, a, weak);
        };
        match &part.model {
            Model::VoltageSource(_) | Model::CurrentSource(_) => fed[nets[0]] = true,
            Model::Resistor(resistor) => {
                let weak = resistor
                    .resistance
                    .fixed()
                    .is_none_or(|ohm| ohm.si.get() > INPUT_OHM);
                both(0, 1, weak);
            }
            Model::Inductor(_) | Model::Switch(_) | Model::Zener(_) | Model::DcMotor(_) => {
                both(0, 1, false)
            }
            Model::Potentiometer(_) => {
                both(0, 1, true);
                both(1, 2, true);
            }
            Model::Nmos(_) | Model::Pmos(_) => both(0, 2, false),
            Model::Relay(_) => {
                if let Conduction::Contacts(pairs) = part.model.conduction() {
                    for &(a, b) in pairs {
                        both(a, b, false);
                    }
                }
            }
            // Pins in `PINS` order: collector, base, emitter.
            Model::Npn(_) => one(2, 0, false),
            Model::Pnp(_) => one(0, 2, false),
            // Anode, cathode.
            Model::Diode(_) | Model::Led(_) => one(1, 0, false),
            // In, out, gnd.
            Model::LinearRegulator(_) => one(1, 0, false),
            // In_p, in_n, out, vcc, gnd.
            Model::OpAmp(_) => one(2, 3, false),
            Model::Chip(chip) => {
                if let Some(supply) = firmware_supply(chip) {
                    let own: BTreeSet<usize> = supply.iter().map(|(_, net)| net.index()).collect();
                    for &net in &nets {
                        if !own.contains(&net) {
                            signal[net] = true;
                        }
                    }
                }
            }
            Model::Capacitor(_) | Model::AnalogTempSensor(_) => {}
        }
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
            for &(next, weak) in &upstream[net] {
                if !(input && weak) && !ground(next) && !seen[next] {
                    seen[next] = true;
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
            let output = regulated(&netlist.part(part).model).map(NetId::index);
            let powered: Vec<usize> = starts.iter().copied().chain(output).collect();
            if walk(&powered, false).iter().any(|&net| fed[net]) {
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

/// The supply pins of a chip that runs firmware, with their nets. `None` for any other chip.
fn firmware_supply(chip: &Chip) -> Option<Vec<(&'static str, NetId)>> {
    match chip {
        Chip::Atmega328p(mcu) => Some(mcu.supply_pins()),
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
