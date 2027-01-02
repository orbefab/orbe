use orbe_model::{Drive, Time};

use crate::active::{self, Core};
use crate::chip::{self, HBridge, Relay};
use crate::diagnostic::{Diagnostic, InputKind, InputLevel};
use crate::edges::{Line, pull_of};
use crate::finite::Finite;
use crate::mna::Solution;
use crate::name::{Name, Ref};
use crate::near::{Approach, Limit, Near};
use crate::netlist::{Chip, Contact, Model, NetId, Netlist, PartId, Threshold};
use crate::newton::Side;
use crate::observe::Columns;
use crate::passive::ChangeoverSwitch;
use crate::topology::{find, own_grounds, unite};
use crate::watch::Reads;

/// Margin inside `VIL`/`VIH` so exact boundary voltages count as valid low/high, not indeterminate.
const BAND_MARGIN_V: f64 = 1e-6;

/// How long a driven logic input stays inside its guaranteed band, within [`BAND_HOLD_SHARE`]
/// of its supply, before it warns `chip.input_level`: 100 ns. An edge crosses the band in a few
/// nanoseconds, and a bus whose pull-up takes longer is outside its own sheet. A level a
/// firmware holds for a bit at any clock it can reach lasts longer.
pub(crate) const BAND_HOLD_PS: u64 = 100_000;

/// The share of its supply a held level stays within.
const BAND_HOLD_SHARE: f64 = 0.01;

/// A held level counts when an edge of at least this share of the supply ends it within
/// [`BAND_HOLD_PS`].
const BAND_EDGE_SHARE: f64 = 0.1;

/// A held level counts once it holds this long, 10 ms, within [`BAND_LONG_SHARE`] of its
/// supply, whatever ends it. A reset's RC creeps further than that, unless its time constant
/// is longer than about 2 s.
const BAND_LONG_PS: u64 = 10_000_000_000;

/// The share of its supply a level held for [`BAND_LONG_PS`] stays within.
const BAND_LONG_SHARE: f64 = 0.001;

/// How long a pin rests low before its train of timed highs is over: 50 us, the shortest reset of
/// a pixel's sheet. A break inside a train, such as an interrupt's, is shorter.
const TRAIN_REST_PS: u64 = 50_000_000;

/// The share of its driver's own level a high comes to when the line is fast enough for it.
const TRAIN_REACHED: f64 = 0.95;

/// The supply a band check starts at on a chip that rates no minimum.
const BAND_FLOOR_V: f64 = 1.0;

/// How long a pin floats without a break, at most, before it warns `chip.floating_input`: 50 ms.
/// A contact on the move leaves its net open, and that is no wiring mistake. The slowest is a
/// slide switch under a slow hand, 100 ms over 2 mm of travel with about half of it between the
/// contacts. A small relay's sheet allows it 10 ms.
pub const FLOAT_HOLD_PS: u64 = 50_000_000_000;

/// One logic input whose threshold gives where a typical part switches, so its guaranteed
/// `VIL` to `VIH` is checked.
#[derive(Clone, Debug)]
pub(crate) struct Band {
    pub(crate) pin: &'static str,
    pub(crate) net: NetId,
    pub(crate) vcc: NetId,
    pub(crate) gnd: NetId,
    /// The guaranteed `VIL` and `VIH`, then the typical falling and rising switch points, as
    /// fractions of the supply or, when `volts`, in volts over ground.
    pub(crate) low: f64,
    pub(crate) high: f64,
    pub(crate) fall: f64,
    pub(crate) rise: f64,
    pub(crate) volts: bool,
    /// How long a level stays inside the band before it counts, [`BAND_HOLD_PS`] but on an input
    /// that cannot notice a level so short.
    pub(crate) hold: u64,
    /// The shortest high of a 1, on an input that reads a bit by the length of its high.
    pub(crate) one: Option<u64>,
    /// What it is to an SPI bus, and that bus's `CS`, active low, and `SCLK`.
    pub(crate) bus: Option<(Pace, [NetId; 2])>,
}

impl Band {
    /// A band for each of `pins`, empty when `threshold` gives no typical switch point, as on a
    /// card whose limits are the typical points themselves.
    pub(crate) fn of<const N: usize>(
        pins: [(&'static str, NetId); N],
        vcc: NetId,
        gnd: NetId,
        threshold: &Threshold,
        volts: bool,
    ) -> Vec<Band> {
        let Some((low, high)) = threshold.guaranteed() else {
            return Vec::new();
        };
        pins.into_iter()
            .map(|(pin, net)| Band {
                pin,
                net,
                vcc,
                gnd,
                low,
                high,
                fall: threshold.fall(),
                rise: threshold.rise(),
                volts,
                hold: BAND_HOLD_PS,
                one: None,
                bus: None,
            })
            .collect()
    }

    /// `[low, high, fall, rise]` in volts over ground at `supply`.
    pub(crate) fn volts_at(&self, supply: f64) -> [f64; 4] {
        let scale = if self.volts { 1.0 } else { supply };
        [self.low, self.high, self.fall, self.rise].map(|x| x * scale)
    }
}

/// The digital inputs a firmware reads while nothing drives them, and driven logic inputs held
/// in the band between their guaranteed `VIL` and `VIH`.
///
/// A chip's port pin leaks to its supply and its ground, so its net always has a DC path to
/// ground and `net.floating` never names it. With that leakage left out, the level of an input
/// whose pull-up is off and whose net reaches no supply is whatever the leakage and the noise
/// leave there: the firmware reads either level. Whether a pin is an input with its pull-up off,
/// and whether the firmware reads it, are known only while it runs, so each accepted step
/// checks them.
#[derive(Clone)]
pub(crate) struct Inputs {
    candidates: Vec<Candidate>,
    /// [`Drivers::key`] of the last step, which each candidate's `loose` goes by.
    key: Vec<(Drive, bool)>,
    /// Logic inputs monitored for driven voltages held in `(VIL, VIH)`.
    bands: Vec<Watched>,
    found: Vec<Diagnostic>,
}

/// Which nets something holds at a level, from the circuit's DC paths, its closed contacts and
/// its ports' drives.
///
/// A net is driven when a source, a resistor, a closed contact or a port that drives joins it to
/// a rail. A port that is off only leaks, so a net it alone holds is undriven, as an MCU's pin
/// is during its reset. A junction, such as an LED to ground, carries nothing below its forward
/// voltage, so a net whose only path to a rail runs through one is undriven while an off port
/// sits on it. With no off port on it, such a net counts as driven, as before.
#[derive(Clone)]
pub(crate) struct Drivers {
    /// The static graph's union-find: every part's DC paths, but an active chip's, which its
    /// drives stand in for, a capacitor's, and those a contact makes or breaks.
    joined: Vec<usize>,
    /// The same without a junction's paths.
    level: Vec<usize>,
    contacts: Vec<ContactPair>,
    /// The line of each net a chip reads pulses on.
    pulses: Vec<Line>,
}

/// Two nets a switch or a relay joins while its contact between them is closed.
#[derive(Clone, Copy)]
struct ContactPair {
    ends: [NetId; 2],
    by: Moves,
}

/// What moves a contact.
#[derive(Clone, Copy)]
enum Moves {
    /// The switch's own schedule.
    Switch(PartId),
    /// The coil of the relay in `slot` of the passive chips. The pair is closed while the relay
    /// is `when`.
    Relay { slot: usize, when: Contact },
    /// The slider of the changeover switch. The pair is closed while its `com` meets `pin`.
    Slider { id: PartId, pin: usize },
}

impl ContactPair {
    fn closed(&self, now: &Moment<'_>) -> bool {
        match self.by {
            Moves::Switch(id) => {
                let Model::Switch(switch) = &now.netlist.part(id).model else {
                    unreachable!("a switch's part is a switch");
                };
                let contact = match now.side {
                    Side::Before => switch.schedule.before(now.at),
                    Side::After => switch.schedule.after(now.at),
                };
                *contact == Contact::Closed
            }
            Moves::Relay { slot, when } => {
                let chip::State::Relay(state) = now.chips[slot] else {
                    unreachable!("a relay's slot holds a relay's state");
                };
                state.contact == when
            }
            Moves::Slider { id, pin } => {
                let Model::ChangeoverSwitch(switch) = &now.netlist.part(id).model else {
                    unreachable!("a slider's part is a changeover switch");
                };
                *now.side.read(&switch.joined, now.at) == Some(pin)
            }
        }
    }
}

/// A circuit at one time, with the contacts on its `side`, the drives `cores` hold and the
/// passive chips in the states `chips`, in slot order.
#[derive(Clone, Copy)]
pub(crate) struct Moment<'a> {
    pub(crate) at: Time,
    pub(crate) side: Side,
    pub(crate) netlist: &'a Netlist,
    pub(crate) actives: &'a [active::Chip],
    pub(crate) cores: &'a [active::Core],
    pub(crate) chips: &'a [chip::State],
}

impl Drivers {
    /// `passives` holds the part of each passive chip, in slot order.
    pub(crate) fn new(netlist: &Netlist, actives: &[active::Chip], passives: &[PartId]) -> Drivers {
        let mut joined: Vec<usize> = (0..netlist.nets().len()).collect();
        // A circuit apart from the scene's ground has its own, which holds its nets as well.
        for net in own_grounds(netlist) {
            unite(&mut joined, 0, net.index());
        }
        let mut level = joined.clone();
        let mut contacts = Vec::new();
        let is_active = |id: PartId| actives.iter().any(|chip| chip.part == Some(id));
        for (id, part) in netlist.parts() {
            let pins = part.model.pins();
            let junction = part.model.conduction() == crate::netlist::Conduction::Passes;
            let mut unite_dc_paths = |model: &Model| {
                for &(left, right) in model.dc_paths() {
                    let (a, b) = (pins[left].index(), pins[right].index());
                    unite(&mut joined, a, b);
                    if !junction {
                        unite(&mut level, a, b);
                    }
                }
            };
            match &part.model {
                Model::Switch(switch) => contacts.push(ContactPair {
                    ends: switch.pins,
                    by: Moves::Switch(id),
                }),
                Model::ChangeoverSwitch(switch) => {
                    let com = switch.pins[ChangeoverSwitch::COM];
                    contacts.extend([ChangeoverSwitch::A, ChangeoverSwitch::B].map(|pin| {
                        ContactPair {
                            ends: [com, switch.pins[pin]],
                            by: Moves::Slider { id, pin },
                        }
                    }));
                }
                // Its coil joins its ends in either state.
                Model::Relay(relay) => {
                    let pin = |k: usize| relay.pins[k];
                    for graph in [&mut joined, &mut level] {
                        let [a, b] = [Relay::COIL_A, Relay::COIL_B].map(|k| pin(k).index());
                        unite(graph, a, b);
                    }
                    let slot = (passives.iter().position(|&part| part == id))
                        .expect("a relay is a passive chip");
                    contacts.extend(
                        [(Relay::NO, Contact::Closed), (Relay::NC, Contact::Open)].map(
                            |(k, when)| ContactPair {
                                ends: [pin(Relay::COM), pin(k)],
                                by: Moves::Relay { slot, when },
                            },
                        ),
                    );
                }
                Model::Capacitor(_) => {}
                Model::Chip(chip) => match chip {
                    Chip::Max7219(_) => {
                        debug_assert!(is_active(id));
                    }
                    Chip::Atmega328p(_)
                    | Chip::SpiReplay(_)
                    | Chip::St7789(_)
                    | Chip::Ili9341(_)
                    | Chip::Gc9a01(_)
                    | Chip::St77916(_)
                    | Chip::Co5300(_)
                    | Chip::SdCard(_)
                    | Chip::Ssd1306(_)
                    | Chip::Sh1106(_)
                    | Chip::Hd44780I2c(_)
                    | Chip::Hd44780(_)
                    | Chip::Cst816(_)
                    | Chip::Cst9217(_)
                    | Chip::Dht22(_)
                    | Chip::Ds18b20(_)
                    | Chip::HcSr501(_)
                    | Chip::Bmp280(_)
                    | Chip::Bme280(_)
                    | Chip::Mpu6050(_)
                    | Chip::Qmi8658(_)
                    | Chip::Axp2101(_)
                    | Chip::Ds3231(_)
                    | Chip::Hx711(_)
                    | Chip::IrReceiver(_)
                    | Chip::IrRemote(_)
                    | Chip::Neo6m(_)
                    | Chip::Hc595(_)
                    | Chip::Ahct125(_)
                    | Chip::HcSr04(_)
                    | Chip::Ws2812(_)
                    | Chip::PulsesReplay(_)
                    | Chip::Esp32(_)
                    | Chip::Esp32s3(_)
                    | Chip::Sg90(_)
                    | Chip::QuadratureEncoder(_)
                    | Chip::DetentKnob(_) => {
                        debug_assert!(is_active(id));
                    }
                    #[cfg(any(test, feature = "test-live"))]
                    Chip::TestLive(_) => {
                        debug_assert!(is_active(id));
                    }
                    Chip::Ne555(_) => {
                        debug_assert!(!is_active(id));
                        unite_dc_paths(&part.model);
                    }
                },
                model => {
                    debug_assert!(!is_active(id));
                    unite_dc_paths(model);
                }
            }
        }
        let mut pulses = Vec::new();
        if actives.iter().any(|chip| chip.takes.pulses.is_some()) {
            let lines = crate::active::route::NetLines::new(netlist);
            let nets = actives.iter().filter_map(|chip| chip.takes.pulses);
            pulses.extend(nets.map(|net| Line::new(netlist, actives, &lines, net)));
        }
        Drivers {
            joined,
            level,
            contacts,
            pulses,
        }
    }

    /// Whether a part with no contact and no drive of its own, such as a resistor, joins `net`
    /// to ground, or to `or` when given.
    pub(crate) fn always_held(&self, net: NetId, or: Option<NetId>) -> bool {
        reaches(&mut self.joined.clone(), net, or)
    }

    /// The outputs of `chip` whose pin a sketch can read floating: each one on a net with another
    /// part that no part always holds.
    pub(crate) fn may_float(&self, netlist: &Netlist, chip: &active::Chip) -> Vec<usize> {
        let Some(id) = chip.part else {
            return Vec::new();
        };
        let mut joined = self.joined.clone();
        let shared = |net: NetId| {
            (netlist.parts()).any(|(other, part)| other != id && part.model.pins().contains(&net))
        };
        (chip.outputs.iter().enumerate())
            .filter(|(_, out)| !reaches(&mut joined, out.pin, None) && shared(out.pin))
            .map(|(output, _)| output)
            .collect()
    }

    /// Whether each contact of the netlist is closed, in part order.
    pub(crate) fn closed<'a>(&'a self, now: Moment<'a>) -> impl Iterator<Item = bool> + 'a {
        self.contacts.iter().map(move |pair| pair.closed(&now))
    }

    /// All that [`Self::state`] depends on: each output's drive and pull-down, by active chip, then
    /// each contact.
    fn key<'a>(&'a self, now: Moment<'a>) -> impl Iterator<Item = (Drive, bool)> + 'a {
        let outputs = now.actives.iter().zip(now.cores).flat_map(|(chip, core)| {
            (chip.outputs.iter().zip(core.drive()).enumerate())
                .map(|(n, (out, &drive))| (drive, out.pull_down.is_some() && core.pulls_down(n)))
        });
        outputs.chain(self.closed(now).map(|closed| (Drive::Off, closed)))
    }

    /// Whether each net of `nets` reaches ground, or the net it comes with, through a part, a
    /// closed contact or an output's drive or pull. A chip `released` names has no power, and
    /// its pins hold their nets near its ground through its own protection.
    pub(crate) fn held(
        &self,
        now: &Moment<'_>,
        released: impl Fn(usize) -> bool,
        nets: impl Iterator<Item = (NetId, Option<NetId>)>,
    ) -> Vec<bool> {
        let [mut joined, _] = self.at(now);
        let chips = now.actives.iter().enumerate();
        for (_, chip) in chips.filter(|&(k, _)| released(k)) {
            for out in &chip.outputs {
                unite(&mut joined, out.pin.index(), out.gnd.index());
            }
        }
        nets.map(|(net, or)| reaches(&mut joined, net, or))
            .collect()
    }

    /// The two graphs, with the closed contacts and the drives.
    fn at(&self, now: &Moment<'_>) -> [Vec<usize>; 2] {
        let mut graphs = [self.joined.clone(), self.level.clone()];
        for pair in self.contacts.iter().filter(|pair| pair.closed(now)) {
            let [a, b] = pair.ends;
            for graph in &mut graphs {
                unite(graph, a.index(), b.index());
            }
        }
        for (chip, core) in now.actives.iter().zip(now.cores) {
            for (n, (out, &drive)) in chip.outputs.iter().zip(core.drive()).enumerate() {
                let mut join = |a: NetId, b: NetId| {
                    for graph in &mut graphs {
                        unite(graph, a.index(), b.index());
                    }
                };
                if out.pull_down.is_some() && core.pulls_down(n) {
                    join(out.pin, out.gnd);
                }
                match drive {
                    Drive::High | Drive::PullUp => join(out.pin, out.vcc),
                    Drive::Low => join(out.pin, out.gnd),
                    Drive::Off => {}
                }
            }
        }
        graphs
    }

    /// Which nets something holds at a level.
    fn state(&self, now: &Moment<'_>) -> DrivenAt {
        let [mut joined, mut level] = self.at(now);
        let ground = find(&mut joined, 0);
        let level_ground = find(&mut level, 0);
        let mut leaking = Vec::new();
        for (chip, core) in now.actives.iter().zip(now.cores) {
            for (n, (out, &drive)) in chip.outputs.iter().zip(core.drive()).enumerate() {
                let pulled = out.pull_down.is_some() && core.pulls_down(n);
                if drive == Drive::Off && !pulled {
                    leaking.push(find(&mut level, out.pin.index()));
                }
            }
        }
        DrivenAt {
            joined,
            level,
            ground,
            level_ground,
            leaking,
        }
    }

    /// The watches of `watches` that read against their guaranteed band: each one whose net
    /// nothing holds at a level, and each on a line of pulses an output pulls low. Empty when no
    /// watch has a guaranteed band.
    pub(crate) fn undriven(
        &self,
        now: &Moment<'_>,
        watches: &crate::watch::Watches,
    ) -> crate::watch::Undriven {
        let banded: Vec<(usize, NetId)> = watches.guaranteed_nets().collect();
        if banded.is_empty() {
            return crate::watch::Undriven::default();
        }
        let mut state = None;
        let mut undriven = vec![Reads::Typical; watches.len()];
        for (k, net) in banded {
            // An output that drives the line answers for it, so a strip's edges copy no graph.
            let line = self.pulses.iter().find(|line| line.net == net);
            let drives = |drive| line.is_some_and(|line| line.driven(now.cores, drive));
            undriven[k] = if drives(Drive::High) {
                Reads::Typical
            } else if drives(Drive::Low) {
                Reads::Falling
            } else if state.get_or_insert_with(|| self.state(now)).driven(net) {
                Reads::Typical
            } else {
                Reads::Band
            };
        }
        crate::watch::Undriven(undriven)
    }
}

/// Whether `joined` joins `net` to ground, or to `or` when given.
fn reaches(joined: &mut [usize], net: NetId, or: Option<NetId>) -> bool {
    let root = find(joined, net.index());
    root == find(joined, 0) || or.is_some_and(|or| root == find(joined, or.index()))
}

/// [`Drivers`] at one time: the graphs with that time's contacts and drives.
struct DrivenAt {
    joined: Vec<usize>,
    level: Vec<usize>,
    ground: usize,
    level_ground: usize,
    /// The root in `level` of each net an off port leaks into, so an off port makes only its
    /// own net's junction-free group undriven, not every net that reaches ground.
    leaking: Vec<usize>,
}

impl DrivenAt {
    /// Whether any DC path, a junction's included, joins `net` to ground.
    fn reaches_ground(&mut self, net: usize) -> bool {
        find(&mut self.joined, net) == self.ground
    }

    /// Whether something holds `net` at a level, as [`Drivers`] says.
    fn driven(&mut self, net: NetId) -> bool {
        let root = find(&mut self.level, net.index());
        if root == self.level_ground {
            return true;
        }
        find(&mut self.joined, net.index()) == self.ground && !self.leaking.contains(&root)
    }
}

/// [`Drivers::undriven`] kept for the drives and contacts it was found with, so a run asks again
/// only when one of them changes.
#[derive(Clone, Default)]
pub(crate) struct UndrivenMemo {
    /// [`Drivers::key`] of that time.
    key: Vec<(Drive, bool)>,
    found: crate::watch::Undriven,
    valid: bool,
}

impl UndrivenMemo {
    /// [`Drivers::undriven`] for `circuit` at `now`.
    pub(crate) fn get(
        &mut self,
        circuit: &crate::newton::Circuit,
        now: Moment<'_>,
    ) -> &crate::watch::Undriven {
        if circuit.watches.guaranteed_nets().next().is_none() {
            return crate::watch::Undriven::NONE;
        }
        if !self.valid || !circuit.drivers.key(now).eq(self.key.iter().copied()) {
            self.found = circuit.drivers.undriven(&now, &circuit.watches);
            self.key.clear();
            self.key.extend(circuit.drivers.key(now));
            self.valid = true;
        }
        &self.found
    }
}

/// A level a logic input holds inside its band.
#[derive(Clone, Copy)]
struct Held {
    /// The level, over the chip's ground.
    anchor: f64,
    /// When the pin came to it, and its last sample there.
    since: Time,
    last: Time,
    /// Whether every sample since stayed within [`BAND_LONG_SHARE`] of the supply.
    still: bool,
    /// Whether something drove the pin's net when it came to the level. A pin a port leaves
    /// off, such as an MCU's during its reset, sits where leakage leaves it, and the edge that
    /// ends that hold is the port turning on.
    driven: bool,
}

/// A logic input's band check and its closest held approach to `VIL` or `VIH` from outside.
#[derive(Clone)]
struct Watched {
    pin: Ref,
    band: Band,
    vcc: usize,
    gnd: usize,
    col: usize,
    /// The supply the check runs at and above: the chip's rated minimum on `vcc`, or
    /// [`BAND_FLOOR_V`].
    floor: f64,
    /// The level the pin holds inside the band, while it holds it.
    held: Option<Held>,
    warned: bool,
    high: Approach,
    low: Approach,
    /// Its line in [`Drivers::pulses`].
    line: Option<usize>,
    train: Train,
    paced: Option<Paced>,
}

/// What a part takes from an input of its SPI bus, and so when the level there counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pace {
    /// `SCLK`: each level it is driven to, by the time it is driven back.
    Clock,
    /// The data: at each rise of `SCLK`.
    Data,
    /// `CS`, active low: a low, at each rise of `SCLK`. A late release may drop bits that are no
    /// byte yet, so it says nothing.
    Select,
    /// `DC`: at the last bit of each byte.
    Byte,
}

/// An input a clock paces, on a bus that keeps its edges, and a `CS` or `DC` beside records.
///
/// A line too slow for its clock holds no level either. What counts is what the typical part
/// misses, so a slow line it reads right says nothing.
#[derive(Clone)]
struct Paced {
    pace: Pace,
    line: Line,
    /// The columns of `CS` and `SCLK`, and the nets of their lines.
    bus: [usize; 2],
    nets: [Vec<NetId>; 2],
    /// Whether `CS` reads low and `SCLK` high.
    selected: bool,
    clock: bool,
    /// The bits of a byte so far.
    bits: u8,
    /// The last step's end: the level the line was driven to, its volts over the chip's ground, and
    /// when. And whether a record ended there that took it.
    last: Option<(bool, f64, Time)>,
    taken: bool,
}

impl Paced {
    /// The step that ends at `at` in `row`. Returns the level the part missed, if one, and when.
    fn sample(
        &mut self,
        at: Time,
        row: &[Finite],
        cores: &[Core],
        v: f64,
        [gnd, fall, rise]: [f64; 3],
    ) -> Option<(InputKind, f64, Time)> {
        let [cs, sclk] = self.bus.map(|column| row[column].get() - gnd);
        let rose = !std::mem::replace(&mut self.clock, sclk > rise) && self.clock;
        self.selected = cs <= fall;
        self.bits = match (self.selected, rose) {
            (false, _) => 0,
            (true, true) => self.bits % 8 + 1,
            (true, false) => self.bits,
        };
        let high = self.line.driven(cores, Drive::High);
        let now = (high || self.line.driven(cores, Drive::Low)).then_some((high, v, at));
        let last = std::mem::replace(&mut self.last, now);
        let counts = match self.pace {
            _ if std::mem::take(&mut self.taken) => last,
            Pace::Clock => last.filter(|last| self.selected && last.0 != high),
            Pace::Data => now.filter(|_| self.selected && rose),
            Pace::Select => now.filter(|_| rose),
            Pace::Byte => now.filter(|_| rose && self.bits == 8),
        };
        match counts? {
            (true, volts, when) if volts <= rise && self.pace != Pace::Select => {
                Some((InputKind::Rise, volts, when))
            }
            (false, volts, when) if volts > fall => Some((InputKind::Fall, volts, when)),
            _ => None,
        }
    }
}

/// The highs a pin drives onto an input that reads a bit by the length of its high, since the pin
/// last rested low.
///
/// A line that charges slower than its bits come holds no level, and what the input reads off it
/// goes by where that one part switches. So a train warns when none of its highs reached the
/// guaranteed high or came near the level its driver takes the line to, [`TRAIN_REACHED`] of it.
/// One of its highs must be a 1's length, since a line that is fast enough for a 1 may cut a 0
/// short and still read right.
#[derive(Clone, Copy, Default)]
struct Train {
    /// Since when the pin drives high, and since when it no longer does.
    high: Option<Time>,
    low: Option<Time>,
    /// Whether one of its highs was as long as a 1.
    long: bool,
    /// The level the driver takes the line to, over the chip's ground.
    level: f64,
    /// The highest the line came to, over the chip's ground, and when.
    peak: Option<(f64, Time)>,
}

impl Train {
    /// The step `[from, at]`, which ends with the line at `v` and which the pin spends `driven`
    /// high or not. `level` is asked once a train. Returns the peak of a train that is over when
    /// it came short of its driver's level.
    fn sample(
        &mut self,
        [from, at]: [Time; 2],
        v: f64,
        driven: bool,
        one: u64,
        level: impl FnOnce() -> f64,
    ) -> Option<(f64, Time)> {
        if driven {
            self.high.get_or_insert(from);
            self.low = None;
            if self.peak.is_none() {
                self.level = level();
            }
            if self.peak.is_none_or(|(peak, _)| v > peak) {
                self.peak = Some((v, at));
            }
            return None;
        }
        if let Some(high) = self.high.take() {
            self.long |= from.as_ps() - high.as_ps() >= one;
            self.low = Some(from);
        }
        self.low
            .filter(|low| at.as_ps() - low.as_ps() >= TRAIN_REST_PS)?;
        let train = std::mem::take(self);
        (train.peak).filter(|&(peak, _)| train.long && peak < TRAIN_REACHED * train.level)
    }
}

/// An output of an active chip whose net holds another part's pin and reaches ground only
/// through a switch or an active chip.
#[derive(Clone)]
struct Candidate {
    active: usize,
    output: usize,
    pin: Ref,
    net: NetId,
    /// Whether the pin floats, read or not.
    loose: bool,
    /// While the pin floats, when it came to.
    since: Option<Time>,
    /// The first step of that float where its firmware had read it.
    read: Option<Time>,
    /// Whether its chip boots for longer than [`FLOAT_HOLD_PS`], as `Mcu::boots_long` says.
    boots_long: bool,
}

/// Each chip input pin a typical part switches on and `chip.input_level` watches, as its
/// part's name and the pin, such as `matrix__u1` and `DIN`. A pin whose card gives no typical
/// switch point has no band, so it is not listed.
pub fn banded_pins(netlist: &Netlist) -> Vec<(String, &'static str)> {
    netlist
        .parts()
        .filter_map(|(_, part)| match &part.model {
            Model::Chip(chip) => Some((part, crate::chip::input_bands(chip))),
            Model::HBridge(bridge) => Some((part, bridge.input_bands())),
            _ => None,
        })
        .flat_map(|(part, bands)| {
            bands
                .into_iter()
                .map(move |band| (part.name.as_str().to_string(), band.pin))
        })
        .collect()
}

/// Each chip output pin, by its part's name and its package pin: the pins a chip's kind
/// drives, such as a buffer's `Y1`. A chip whose ratings name no outputs lists none.
pub fn output_pins(netlist: &Netlist) -> Vec<(String, &'static str)> {
    netlist
        .parts()
        .filter_map(|(_, part)| match &part.model {
            Model::Chip(chip) => Some((part, crate::chip::pin_ratings(chip)?.outputs)),
            Model::HBridge(_) => Some((part, HBridge::OUTPUTS.map(|k| HBridge::PINS[k]).into())),
            _ => None,
        })
        .flat_map(|(part, outputs)| {
            outputs
                .into_iter()
                .map(move |pin| (part.name.as_str().to_string(), pin))
        })
        .collect()
}

impl Inputs {
    pub(crate) fn new(
        netlist: &Netlist,
        actives: &[active::Chip],
        drivers: &Drivers,
        columns: &Columns,
    ) -> Inputs {
        let mut bands_out = Vec::new();
        let lines = crate::active::route::NetLines::new(netlist);
        for (_, part) in netlist.parts() {
            let (bands, mins) = match &part.model {
                Model::Chip(chip) => (
                    crate::chip::input_bands(chip),
                    crate::chip::pin_ratings(chip)
                        .map(|rated| rated.supply_mins)
                        .unwrap_or_default(),
                ),
                Model::HBridge(bridge) => (bridge.input_bands(), bridge.supply_mins()),
                _ => continue,
            };
            if bands.is_empty() {
                continue;
            }
            for band in bands {
                let floor = mins
                    .iter()
                    .filter(|min| min.net == band.vcc && min.gnd == band.gnd)
                    .map(|min| min.min)
                    .fold(BAND_FLOOR_V, f64::max);
                bands_out.push(Watched {
                    pin: Ref::Pin(part.name.clone(), Name::new(band.pin).expect("a pin name")),
                    vcc: columns.net(band.vcc),
                    gnd: columns.net(band.gnd),
                    col: columns.net(band.net),
                    line: (drivers.pulses.iter()).position(|line| line.net == band.net),
                    floor,
                    paced: band.bus.map(|(pace, bus)| Paced {
                        pace,
                        line: Line::new(netlist, actives, &lines, band.net),
                        bus: bus.map(|net| columns.net(net)),
                        nets: bus.map(|net| lines.line(net).to_vec()),
                        selected: false,
                        clock: true,
                        bits: 0,
                        last: None,
                        taken: false,
                    }),
                    band,
                    held: None,
                    warned: false,
                    high: Approach::default(),
                    low: Approach::default(),
                    train: Train::default(),
                });
            }
        }
        let bands = bands_out;
        let mut candidates = Vec::new();
        for (active, chip) in actives.iter().enumerate() {
            let Some(id) = chip.part else { continue };
            let part = netlist.part(id);
            for output in drivers.may_float(netlist, chip) {
                let net = chip.outputs[output].pin;
                let name = part
                    .model
                    .pin_names()
                    .iter()
                    .zip(part.model.pins())
                    .find(|&(_, &pin)| pin == net)
                    .map(|(&name, _)| name)
                    .expect("an output is on one of its chip's pins");
                candidates.push(Candidate {
                    active,
                    output,
                    pin: Ref::Pin(part.name.clone(), Name::new(name).expect("a pin name")),
                    net,
                    loose: false,
                    since: None,
                    read: None,
                    boots_long: matches!(&chip.core, Core::Mcu(mcu) if mcu.boots_long()),
                });
            }
        }
        Inputs {
            candidates,
            key: Vec::new(),
            bands,
            found: Vec::new(),
        }
    }

    /// Notes an SPI record on `nets` that ended at the last sample, whose bytes no edge shows. A
    /// record's own `CS` moves no pad.
    pub(crate) fn recorded_spi(&mut self, nets: &crate::link::SpiNets) {
        for paced in self.bands.iter_mut().filter_map(|w| w.paced.as_mut()) {
            let on = |k: usize, net: Option<NetId>| net.is_some_and(|n| paced.nets[k].contains(&n));
            paced.taken |= on(1, nets.sclk)
                && match paced.pace {
                    Pace::Clock | Pace::Data => false,
                    Pace::Select => nets.cs.is_none(),
                    Pace::Byte => on(0, nets.cs) || nets.cs.is_none() && paced.selected,
                };
        }
    }

    /// Checks the accepted step at `at`, solved with the drives `cores` hold. `read(k, output)`
    /// is when active chip `k`'s firmware first read that output's pin since its drive last
    /// turned off, from a copy of its core that has run at least to `at`. While the drive is
    /// off at `at`, that stretch holds `at`, so a read at or before `at` was taken with the pin
    /// floating as it is now: a read under the pull-up, or before a pull-up came and went,
    /// does not count. A candidate floats while its drive is off, it does not pull down, and its
    /// net reaches ground through neither a closed contact nor another output's drive or
    /// pull-down. It warns once, when it has floated longer than [`FLOAT_HOLD_PS`] without a
    /// break and its firmware has read it, and names the first time in that float it was read,
    /// whatever step that is in. A pin of a chip that `Mcu::boots_long` names counts from that step.
    ///
    /// Also checks each powered chip's driven logic inputs with a guaranteed band: an input
    /// that holds a level strictly inside `(VIL, VIH)`, within [`BAND_HOLD_SHARE`] of its
    /// supply, for at least its [`Band::hold`], warns `chip.input_level` once per pin, when an
    /// edge of at least [`BAND_EDGE_SHARE`] of the supply ends the hold within
    /// [`BAND_HOLD_PS`], or the hold lasts [`BAND_LONG_PS`] within [`BAND_LONG_SHARE`]. `rows`
    /// gives the step's rows, which say whether a level one sample sees held there before it,
    /// and whether the edge that ended one was fast. A chip is powered at its rated minimum
    /// supply. A level counts only when something drove the pin's net as it came to it, as
    /// [`Drivers`] says, so a net only an off port's leakage holds, such as an MCU's pin during
    /// its reset, does not warn, and one a source, a resistor or another port holds does,
    /// whatever an MCU input on it does. An input that reads a bit by the length of its high also
    /// warns as [`Train`] says, with `x` the step's solution, and one a clock paces as [`Paced`]
    /// says. A driven input outside the band feeds its near mark.
    pub(crate) fn sample(
        &mut self,
        now: &Moment<'_>,
        row: &[Finite],
        x: &Solution,
        drivers: &Drivers,
        read: impl Fn(usize, usize) -> Option<Time>,
        rows: &mut dyn crate::ratings::locate::StepRows,
    ) {
        let Moment {
            at,
            netlist,
            actives,
            cores,
            ..
        } = *now;
        let mut state: Option<DrivenAt> = None;
        if !self.candidates.is_empty() && !drivers.key(*now).eq(self.key.iter().copied()) {
            self.key.clear();
            self.key.extend(drivers.key(*now));
            for candidate in &mut self.candidates {
                let core = &cores[candidate.active];
                let output = &actives[candidate.active].outputs[candidate.output];
                let pulled_down = output.pull_down.is_some() && core.pulls_down(candidate.output);
                candidate.loose = core.drive()[candidate.output] == Drive::Off
                    && !pulled_down
                    && !state
                        .get_or_insert_with(|| drivers.state(now))
                        .reaches_ground(candidate.net.index());
            }
        }
        let found = &mut self.found;
        self.candidates.retain_mut(|candidate| {
            if !candidate.loose {
                candidate.since = None;
                candidate.read = None;
                return true;
            }
            // The contacts and drives of a step hold from its start.
            let since = *candidate.since.get_or_insert(rows.start());
            if candidate.read.is_none() {
                let first = read(candidate.active, candidate.output);
                candidate.read = first
                    .filter(|&first| first <= at)
                    .map(|first| first.max(since));
            }
            let Some(first) = candidate.read else {
                return true;
            };
            // No sketch can hold a pin while its chip boots, so a long boot is no part of the float.
            let from = if candidate.boots_long {
                since.max(first)
            } else {
                since
            };
            if at.as_ps() - from.as_ps() <= FLOAT_HOLD_PS {
                return true;
            }
            let output = &actives[candidate.active].outputs[candidate.output];
            found.push(Diagnostic::ChipFloatingInput {
                pin: candidate.pin.clone(),
                net: Ref::Net(netlist.net_name(candidate.net).clone()),
                at: first,
                pull_up: output.pull_up.is_some(),
            });
            false
        });
        for idx in 0..self.bands.len() {
            let watched = &self.bands[idx];
            let v_gnd = row[watched.gnd].get();
            let supply = row[watched.vcc].get() - v_gnd;
            if supply < watched.floor - BAND_MARGIN_V {
                let watched = &mut self.bands[idx];
                watched.held = None;
                watched.high.break_span();
                watched.low.break_span();
                watched.train = Train::default();
                (watched.paced.iter_mut())
                    .for_each(|paced| (paced.last, paced.clock) = (None, true));
                continue;
            }
            let [low, high, fall, rise] = watched.band.volts_at(supply);
            let v = row[watched.col].get() - v_gnd;
            let inside = v > low + BAND_MARGIN_V && v < high - BAND_MARGIN_V;
            let flat = BAND_HOLD_SHARE * supply;
            let net = watched.band.net;
            // A level held inside the band ends here. It counts when a fast edge ends it, a
            // move of at least [`BAND_EDGE_SHARE`] of the supply within [`BAND_HOLD_PS`], as a
            // driver makes. A slow edge, such as a reset's RC on a soft power-up, creeps away.
            let mut found: Option<(f64, Time)> = None;
            if let Some(Held {
                anchor,
                since,
                last,
                driven,
                ..
            }) = self.bands[idx].held
                && (v - anchor).abs() > flat
            {
                let held = driven
                    && last.as_ps().saturating_sub(since.as_ps()) >= self.bands[idx].band.hold;
                let jump = (v - anchor).abs() >= BAND_EDGE_SHARE * supply;
                // The edge is fast when the level still held 100 ns before this sample, or had
                // already moved by the edge's share 100 ns into the step, as a port's edge does
                // where the step starts.
                let mut fast = || {
                    let (col, gnd) = (self.bands[idx].col, self.bands[idx].gnd);
                    let level = |row: &[Finite]| row[col].get() - row[gnd].get();
                    let back = Time::from_ps(at.as_ps().saturating_sub(BAND_HOLD_PS));
                    if back <= rows.start()
                        || rows
                            .row(back)
                            .is_some_and(|earlier| (level(earlier) - anchor).abs() <= flat)
                    {
                        return true;
                    }
                    let early = Time::from_ps(rows.start().as_ps() + BAND_HOLD_PS);
                    early < at
                        && rows.row(early).is_some_and(|row| {
                            (level(row) - anchor).abs() >= BAND_EDGE_SHARE * supply
                        })
                };
                if held && jump && !self.bands[idx].warned && fast() {
                    found = Some((anchor, last));
                }
                self.bands[idx].held = None;
            }
            let watched = &mut self.bands[idx];
            let mut kind = InputKind::Held;
            let mut under_high = false;
            let falls_short = |line: &Line| line.drives_up_to(actives, cores, x) - v_gnd <= high;
            if let (Some(one), Some(line)) = (watched.band.one, watched.line)
                && !watched.warned
                && found.is_none()
            {
                let line = &drivers.pulses[line];
                let level = || {
                    let pull = pull_of(line, at, netlist, actives, cores, Some(x));
                    pull.map_or(0.0, |pull| pull.volts - v_gnd)
                };
                let driven = line.driven(cores, Drive::High);
                found = (watched
                    .train
                    .sample([rows.start(), at], v, driven, one, level))
                .filter(|&(peak, _)| peak < high - BAND_MARGIN_V);
                if found.is_some() {
                    kind = InputKind::Train;
                    under_high = falls_short(line);
                }
            }
            if let Some(paced) = &mut watched.paced
                && !watched.warned
                && let Some((missed, volts, when)) =
                    paced.sample(at, row, cores, v, [v_gnd, fall, rise])
            {
                kind = missed;
                under_high = falls_short(&paced.line);
                found = Some((volts, when));
            }
            if inside && !self.bands[idx].warned {
                let watched = &mut self.bands[idx];
                watched.high.break_span();
                watched.low.break_span();
                match &mut watched.held {
                    Some(held) => {
                        held.last = at;
                        held.still &= (v - held.anchor).abs() <= BAND_LONG_SHARE * supply;
                        if found.is_none()
                            && held.still
                            && held.driven
                            && at.as_ps().saturating_sub(held.since.as_ps()) >= BAND_LONG_PS
                        {
                            found = Some((held.anchor, at));
                        }
                    }
                    None => {
                        // A level a driver sets for one long step, such as a clock's high
                        // half, has one sample. The row a hold earlier inside the step says
                        // whether it held there.
                        let back = Time::from_ps(at.as_ps().saturating_sub(watched.band.hold));
                        let (col, gnd) = (watched.col, watched.gnd);
                        let held_back = back > rows.start()
                            && rows.row(back).is_some_and(|earlier| {
                                let earlier_v = earlier[col].get() - earlier[gnd].get();
                                (earlier_v - v).abs() <= flat
                            });
                        let since = if held_back { back } else { at };
                        let driven = state.get_or_insert_with(|| drivers.state(now)).driven(net);
                        self.bands[idx].held = Some(Held {
                            anchor: v,
                            since,
                            last: at,
                            still: true,
                            driven,
                        });
                    }
                }
            } else if !inside {
                let margin = if v >= high { v - high } else { low - v };
                // Only a level something drives can be near. A pin a port leaves off sits
                // where leakage leaves it.
                let driven = margin > crate::near::NEAR_SHARE * supply
                    || state.get_or_insert_with(|| drivers.state(now)).driven(net);
                let watched = &mut self.bands[idx];
                if !driven {
                    watched.high.break_span();
                    watched.low.break_span();
                } else if v >= high {
                    watched.high.sample(at, v, high, margin, supply);
                    watched.low.break_span();
                } else {
                    watched.low.sample(at, v, low, margin, supply);
                    watched.high.break_span();
                }
            }
            if let Some((volts, when)) = found {
                let watched = &mut self.bands[idx];
                watched.warned = true;
                watched.held = None;
                self.found
                    .push(Diagnostic::ChipInputLevel(Box::new(InputLevel {
                        pin: watched.pin.clone(),
                        at: when,
                        volts,
                        kind,
                        under_high,
                        low,
                        high,
                        fall,
                        rise,
                    })));
            }
        }
    }

    /// Each driven logic input that held within the near band of its guaranteed `VIL` or `VIH`
    /// from outside it, through the last sample.
    pub(crate) fn near(&self) -> Vec<Near> {
        self.bands
            .iter()
            .flat_map(|watched| {
                [
                    watched.high.near(Limit::LogicHigh, (&watched.pin, None)),
                    watched.low.near(Limit::LogicLow, (&watched.pin, None)),
                ]
            })
            .flatten()
            .collect()
    }

    /// One `chip.floating_input` per pin that stayed floating and one `chip.input_level` per logic
    /// input held in its guaranteed band, through the last sample.
    pub(crate) fn findings(&self) -> &[Diagnostic] {
        &self.found
    }
}
