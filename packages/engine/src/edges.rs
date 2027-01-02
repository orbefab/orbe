//! The edge check: whether each logic line's edges are fast enough for the bus they carry,
//! checked outside the solver from the line's drive, its load and the scene's wiring.
//!
//! The solver models no pin or wire capacitance, so an edge it runs lands at once. A real line
//! takes time to cross its taker's threshold: through the resistance that drives it, into the
//! capacitance of every chip pin on it and of the wiring. The check judges only the lines of a
//! clocked bus. A clock line, such as an SPI target's `SCK`, is held to its own edges. A data
//! line, such as that target's `SDI`, is held to its clock's, since it only needs to settle while
//! its clock holds it.
//!
//! An I2C line, the clock or data line of a chip's I2C target bus, such as a BMP280's `SCK` and
//! `SDI`, or a chip pin named `SCL` and the `SDA` beside it, is held to the I2C specification's
//! rise time for the mode its clock runs in, [`I2cMode`]. Its rise from 0.3 to 0.7 of a step,
//! [`RISE_30_70`] times its resistance and capacitance, is held to 1000 ns up to 100 kHz, 300 ns up
//! to 400 kHz and 120 ns up to 1 MHz. Every other clocked line, and an I2C line whose clock runs
//! past 1 MHz, takes [`TO_THRESHOLD`] times its resistance and capacitance to 0.7 of a step,
//! against a quarter of the shortest time between edges of its clock.
//!
//! A chip names a line by its pin, a signal it reads or a pin of a chip that runs, such as a
//! display's `SCLK` that takes records. A line no chip names a clock or a data line of one is not
//! judged, such as a 1-Wire line, whose taker samples long after its shortest pulse, a
//! single-wire data line, a latch or a parallel bus. The coverage list names each such pin the
//! maker wires that `TIMED` names, and each data pin with no clock beside it on its chip, so a
//! run says it did not check it.
//!
//! At each edge a chip's input sees, the check solves the line's resistors and the stages of
//! the chip outputs on it, as their drive stands then, for the resistance from the edge's net
//! to its sources. It counts the edge only when that network holds the net where the run has
//! it, so a line a switch or an analog source moves is not judged by a network that does not
//! move it. A line is judged only from the edge after a chip output on it first drives a level,
//! so a button's pull-up alone is not a bus, and neither is a pin's pull-up at power-on. A reset
//! or a lost supply lets a line go at any moment of its clock, so its edges don't count from there
//! until the chip's program drives it again. An edge no chip output drives, on a line that is not
//! I2C, counts only if its clock's next edge comes before it has settled. So an open-drain clock
//! with a weak pull-up warns, and the one rise of a pin with its pull-up on after `SPI.end()` does
//! not.
//!
//! Each chip on a line counts its pin's capacitance as the netlist's `pin_capacitance` gives it
//! from the part's card, the typical value where its sheet gives one, or else [`PIN_FARADS`].
//! The wiring is the netlist's `wiring` for the net, which
//! the scene reader writes from its wires and breadboard strips. When the netlist has a
//! `wiring`, the check judges only the nets it names, the ones the maker wires, so a line inside
//! one part's design, such as a module's own daisy chain, is that part's to get right. A line
//! whose slowest edge passes but would fail with [`LONG_WIRING`] times its wiring is near: it passes only because
//! its wires are short. A line whose slowest edge fails warns `net.slow_edge` once.

use orbe_model::{Drive, Time};

use crate::active::route::{NetLines, gauss};
use crate::active::{Chip, Core};
use crate::diagnostic::{Diagnostic, SlowEdge};
use crate::mna::Solution;
use crate::name::{Name, Ref};
use crate::near::{Limit, Near};
use crate::netlist::{Model, NetId, Netlist, PartId};
use crate::newton::Side;

/// Farad, the capacitance the check counts for a chip pin whose card gives none. 10 pF is the
/// most the I2C specification (UM10204, Rev. 7.0, Table 10, `Ci`) and most CMOS logic sheets allow, so it
/// is an estimate that errs toward a slower edge.
pub const PIN_FARADS: f64 = 10e-12;

/// The time an RC line takes to 0.7 of a step, in time constants: ln(1 / 0.3).
pub const TO_THRESHOLD: f64 = 1.204;

/// The time an RC line takes from 0.3 to 0.7 of a step, in time constants: ln(0.7 / 0.3). The
/// I2C specification measures a line's rise time between these levels.
pub const RISE_30_70: f64 = 0.847;

/// A clock this share faster than a mode's top speed still counts as that mode, so a clock set
/// to 400 kHz that the chip's divider lands a little over is not taken for a faster mode.
pub(crate) const CLOCK_SLACK: f64 = 0.01;

/// A mode of the I2C bus, by the fastest its `SCL` runs and the longest a line may take to rise,
/// from 0.3 to 0.7 of the supply, from the I2C-bus specification and user manual, NXP UM10204,
/// Rev. 7.0, 1 October 2021, Table 11, `fSCL` and `tr`, page 44, with its levels in Figure 38.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum I2cMode {
    /// Standard-mode: up to 100 kHz, a rise of at most 1000 ns.
    Standard,
    /// Fast-mode: up to 400 kHz, a rise of at most 300 ns.
    Fast,
    /// Fast-mode Plus: up to 1 MHz, a rise of at most 120 ns.
    FastPlus,
}

impl I2cMode {
    /// Every mode, slowest first.
    pub const ALL: [I2cMode; 3] = [I2cMode::Standard, I2cMode::Fast, I2cMode::FastPlus];

    /// Hertz, the fastest its clock runs.
    pub fn max_hz(self) -> f64 {
        match self {
            I2cMode::Standard => 100e3,
            I2cMode::Fast => 400e3,
            I2cMode::FastPlus => 1e6,
        }
    }

    /// Second, the longest a line may take to rise from 0.3 to 0.7 of the supply.
    pub fn rise(self) -> f64 {
        match self {
            I2cMode::Standard => 1000e-9,
            I2cMode::Fast => 300e-9,
            I2cMode::FastPlus => 120e-9,
        }
    }

    /// Its name and clock as the specification gives them, such as `Fast-mode, up to 400 kHz`.
    pub fn name(self) -> &'static str {
        match self {
            I2cMode::Standard => "Standard-mode, up to 100 kHz",
            I2cMode::Fast => "Fast-mode, up to 400 kHz",
            I2cMode::FastPlus => "Fast-mode Plus, up to 1 MHz",
        }
    }

    /// The slowest mode a clock of `hz` fits, or `None` past Fast-mode Plus.
    pub fn of_clock(hz: f64) -> Option<I2cMode> {
        (I2cMode::ALL.into_iter()).find(|mode| hz <= mode.max_hz() * (1.0 + CLOCK_SLACK))
    }

    /// The mode whose rise limit is `seconds`.
    pub fn of_rise(seconds: f64) -> Option<I2cMode> {
        (I2cMode::ALL.into_iter()).find(|mode| (mode.rise() - seconds).abs() < 1e-12)
    }

    /// The next slower mode, which allows a longer rise.
    pub fn slower(self) -> Option<I2cMode> {
        match self {
            I2cMode::Standard => None,
            I2cMode::Fast => Some(I2cMode::Standard),
            I2cMode::FastPlus => Some(I2cMode::Fast),
        }
    }

    /// Its name in a diagnostic's `data`, such as `i2c_fast_mode`.
    pub fn key(self) -> &'static str {
        match self {
            I2cMode::Standard => "i2c_standard_mode",
            I2cMode::Fast => "i2c_fast_mode",
            I2cMode::FastPlus => "i2c_fast_mode_plus",
        }
    }
}

/// What a line's slowest edge is held to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdgeRule {
    /// Its time to 0.7 of a step, against a quarter of the shortest gap of its clock.
    QuarterGap,
    /// Its rise from 0.3 to 0.7 of a step, against the I2C specification's for the mode.
    I2c(I2cMode),
}

impl EdgeRule {
    /// Every rule, the I2C modes slowest first.
    pub const ALL: [EdgeRule; 4] = [
        EdgeRule::QuarterGap,
        EdgeRule::I2c(I2cMode::Standard),
        EdgeRule::I2c(I2cMode::Fast),
        EdgeRule::I2c(I2cMode::FastPlus),
    ];

    /// Time constants of the edge's time it judges.
    pub fn time_constants(self) -> f64 {
        match self {
            EdgeRule::QuarterGap => TO_THRESHOLD,
            EdgeRule::I2c(_) => RISE_30_70,
        }
    }

    /// Its name in a diagnostic's `data`, such as `quarter_gap`.
    pub fn key(self) -> &'static str {
        match self {
            EdgeRule::QuarterGap => "quarter_gap",
            EdgeRule::I2c(mode) => mode.key(),
        }
    }

    /// What allows the limit, after "the 300 ns", such as `rise the I2C specification allows in
    /// Fast-mode, up to 400 kHz (NXP UM10204, Table 11)`.
    pub fn allows(self) -> String {
        match self {
            EdgeRule::QuarterGap => "a quarter of its clock's shortest gap allows".to_string(),
            EdgeRule::I2c(mode) => format!(
                "rise the I2C specification allows in {} (NXP UM10204, Table 11)",
                mode.name()
            ),
        }
    }
}

/// A line's limit: the longest its edge may take, in seconds, and the rule that sets it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct EdgeLimit {
    seconds: f64,
    rule: EdgeRule,
}

/// How many times its wiring a line that passes may not take before it fails, and still read
/// clean. One that fails with this much is near.
pub const LONG_WIRING: f64 = 2.0;

/// Whether [`quickest`] allows the line of `net` a clock whose shortest gap is `shortest` seconds.
pub(crate) fn settles(
    netlist: &Netlist,
    lines: &NetLines,
    net: NetId,
    drive: f64,
    shortest: f64,
) -> bool {
    quickest(netlist, lines, net, drive).is_some_and(|gap| gap <= shortest)
}

/// Second, the shortest gap a clock may have for every net of the line of `net` the check would
/// judge to pass it with room, for a line that may run as records, whose edges the check then
/// never sees. Each net the maker wires, off the fixed rails, is held to a quarter of that gap,
/// with [`LONG_WIRING`] times its wiring, so the edges would neither warn nor be near. `None`
/// where a resistor on the line has no fixed value. Its resistance is at most `drive`, the weaker stage of the pin on `net` that
/// drives the line, plus the line's resistors between `net` and it, as a network with nothing
/// else on it, since a path to a rail or to a load only lowers it. Its capacitance counts a
/// pin of each chip on it, and each capacitor on the line in full, which is at least what slows
/// this net.
pub(crate) fn quickest(netlist: &Netlist, lines: &NetLines, net: NetId, drive: f64) -> Option<f64> {
    let line = lines.line(net);
    let n = line.len();
    let index = |n: NetId| line.binary_search(&n).ok();
    let mut g = vec![0.0; n * n];
    let mut loads = 0.0;
    for (_, part) in netlist.parts() {
        if let Model::Capacitor(capacitor) = &part.model
            && capacitor.pins.iter().any(|&pin| index(pin).is_some())
        {
            loads += capacitor.capacitance.si.get();
        }
        let Model::Resistor(resistor) = &part.model else {
            continue;
        };
        let (Some(a), Some(b)) = (index(resistor.pins[0]), index(resistor.pins[1])) else {
            continue;
        };
        let crate::world::Param::Fixed(value) = &resistor.resistance else {
            return None;
        };
        let s = 1.0 / value.si.get();
        g[a * n + a] += s;
        g[b * n + b] += s;
        g[a * n + b] -= s;
        g[b * n + a] -= s;
    }
    // The driving net held at 0 V, and a gigaohm on each net so a net no resistor joins solves.
    let source = index(net).expect("a net is on its own line");
    for k in 0..n {
        g[k * n + k] += 1e-9;
        if k != source {
            g[source * n + k] = 0.0;
            g[k * n + source] = 0.0;
        }
    }
    g[source * n + source] = 1.0;
    let gaps = (0..n)
        .filter(|&k| !lines.fixed(line[k]) && netlist.wired(line[k]))
        .map(|k| {
            let at = line[k];
            // With a unit current into the net, its voltage is its resistance to the driving net.
            let between = if k == source {
                0.0
            } else {
                let (mut g, mut r) = (g.clone(), vec![0.0; n]);
                r[k] = 1.0;
                gauss(&mut g, &mut r, n);
                r[k]
            };
            let pins: f64 = netlist
                .parts()
                .filter(|(_, part)| {
                    matches!(part.model, Model::Chip(_)) && part.model.pins().contains(&at)
                })
                .map(|(id, _)| netlist.pin_farads(id).unwrap_or(PIN_FARADS))
                .sum();
            let farads = pins + loads + LONG_WIRING * netlist.wiring(at);
            4.0 * TO_THRESHOLD * (drive + between) * farads
        });
    Some(gaps.fold(0.0, f64::max))
}

/// A chip's data pin and the clock pin that clocks it, by pin name. A data pin in [`BESIDE`]
/// is a clocked line only on a chip with that clock pin.
const CLOCKED: [(&str, &str); 10] = [
    ("SDA", "SCL"),
    ("SDI", "SCK"),
    ("SDO", "SCK"),
    ("DIN", "CLK"),
    ("SER", "SRCLK"),
    ("DIN", "SCLK"),
    ("D0", "SCLK"),
    ("D1", "SCLK"),
    ("D2", "SCLK"),
    ("D3", "SCLK"),
];

/// Data pins a QSPI panel clocks on its `SCLK`, whose names a parallel bus such as an
/// HD44780's also uses. Each is a clocked data pin only on a chip that also has the clock pin
/// [`CLOCKED`] pairs it with.
const BESIDE: [&str; 4] = ["D0", "D1", "D2", "D3"];

/// Pins a chip reads by their timing rather than on a clock's edges: a 1-Wire line, a
/// single-wire sensor's data line, and a latch. The check does not judge them, and the coverage
/// list names each one the maker wires.
const TIMED: [&str; 4] = ["DQ", "DATA", "RCLK", "LOAD"];

/// Whether `pin` is a clocked data pin by name on a chip whose pins are `pins`.
fn is_data_pin(pin: &str, pins: &[&str]) -> bool {
    clocks_of(pin).any(|clock| !BESIDE.contains(&pin) || pins.contains(&clock))
}

/// Whether `pin` is a clock pin by name.
fn is_clock_pin(pin: &str) -> bool {
    CLOCKED.iter().any(|(_, clock)| *clock == pin)
}

/// The clock pins that may clock data pin `pin`, by name.
fn clocks_of(pin: &str) -> impl Iterator<Item = &'static str> + '_ {
    (CLOCKED.iter())
        .filter(move |(data, _)| *data == pin)
        .map(|(_, clock)| *clock)
}

/// The share of the line's highest source voltage within which the solved network must hold
/// the net where the run has it, for the edge to count.
const EXPLAINED: f64 = 0.1;

/// One chip output on a line.
#[derive(Clone, Copy, Debug)]
struct OnLine {
    chip: usize,
    output: usize,
}

/// A net and what holds it: the nets its resistors join it to, itself among them, in index
/// order, and the chip outputs and the resistors on those.
#[derive(Clone, Debug)]
pub(crate) struct Line {
    pub(crate) net: NetId,
    nets: Vec<NetId>,
    outputs: Vec<OnLine>,
    resistors: Vec<PartId>,
}

/// What a [`Line`]'s resistors and outputs do to its net.
pub(crate) struct Pull {
    /// The resistance from the net to its sources, and the level they take it to.
    ohms: f64,
    pub(crate) volts: f64,
    /// The highest source voltage, without its sign.
    highest: f64,
    /// Whether a chip output drives a level.
    driven: bool,
}

impl Line {
    pub(crate) fn new(netlist: &Netlist, chips: &[Chip], lines: &NetLines, net: NetId) -> Line {
        let nets: Vec<NetId> = lines.line(net).to_vec();
        let on_line = |n: NetId| nets.binary_search(&n).is_ok();
        let mut outputs = Vec::new();
        for (chip, active) in chips.iter().enumerate() {
            for (output, stage) in active.outputs.iter().enumerate() {
                if on_line(stage.pin) {
                    outputs.push(OnLine { chip, output });
                }
            }
        }
        let resistors = netlist
            .parts()
            .filter_map(|(id, part)| match &part.model {
                Model::Resistor(r) if r.pins.iter().any(|&p| on_line(p)) => Some(id),
                _ => None,
            })
            .collect();
        Line {
            net,
            nets,
            outputs,
            resistors,
        }
    }

    /// Whether an output on it drives `drive`.
    pub(crate) fn driven(&self, cores: &[Core], drive: Drive) -> bool {
        (self.outputs.iter()).any(|on| cores[on.chip].drive()[on.output] == drive)
    }

    /// The highest level, in volts, that the outputs on it can drive high off their supplies in
    /// `x`. Only the ones that drive a level count, or each one while none does.
    pub(crate) fn drives_up_to(&self, chips: &[Chip], cores: &[Core], x: &Solution) -> f64 {
        let highest = |counts: &dyn Fn(Drive) -> bool| {
            (self.outputs.iter())
                .filter(|on| counts(cores[on.chip].drive()[on.output]))
                .map(|on| {
                    let output = &chips[on.chip].outputs[on.output];
                    x.voltage(output.vcc) - output.high.drop
                })
                .reduce(f64::max)
        };
        highest(&|drive| matches!(drive, Drive::High | Drive::Low))
            .or_else(|| highest(&|_| true))
            .expect("a line that was driven has an output")
    }
}

/// A watched net: one a chip reads a logic signal on.
#[derive(Clone, Debug)]
struct Watched {
    name: Name,
    /// Farad of its chip pins: each part's in `parts`, as its card gives it or [`PIN_FARADS`].
    pins: f64,
    /// The chips with a pin on it.
    parts: Vec<PartId>,
    /// Farad of its wiring.
    wiring: f64,
    /// The watched net its clock is on, when a chip names it a data line.
    clock: Option<usize>,
    /// Whether a chip names it a clock line.
    is_clock: bool,
    /// Whether a chip names it an I2C clock, `SCL`.
    i2c: bool,
    line: Line,
    /// The shortest time between two edges of one of its signals.
    shortest: Option<u64>,
    /// The shortest time across three edges of one of its signals, one clock period.
    period: Option<u64>,
    /// The highest resistance an edge on it counted, and when.
    worst: Option<(f64, Time)>,
    /// The last edge no chip output drove, on a line that is not I2C, and its resistance, until the
    /// next edge of the line's clock.
    loose: Option<(f64, Time)>,
    /// Whether a chip output on its line has driven a level at one of its edges.
    driven: bool,
    /// Whether an I2C bus has run on it as records, which move no pad.
    recorded: bool,
    warned: bool,
}

impl Watched {
    /// Farad, its pins and `wiring` times its wiring.
    fn farads(&self, wiring: f64) -> f64 {
        self.pins + wiring * self.wiring
    }

    /// Whether a reset or a lost supply made its line's chips let it go: a program has driven it,
    /// and none has since its chip's last reset.
    fn let_go(&self, cores: &[Core]) -> bool {
        let mut drove = false;
        for on in &self.line.outputs {
            if let Some(Core::Mcu(mcu)) = cores.get(on.chip) {
                if mcu.drove_since_reset(on.output) {
                    return false;
                }
                drove |= self.recorded || mcu.drove(on.output);
            }
        }
        drove
    }
}

/// A line the check does not judge: a chip's pin on a watched net that no bus clock paces.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Unjudged {
    pub(crate) part: PartId,
    pub(crate) pin: Name,
    pub(crate) net: NetId,
}

/// The edge check of a run.
#[derive(Clone, Debug, Default)]
pub(crate) struct Edges {
    watched: Vec<Watched>,
    unjudged: Vec<Unjudged>,
    /// The watched net of each chip signal, by signal.
    of_signal: Vec<Option<usize>>,
    /// When each signal last changed.
    last: Vec<Option<Time>>,
    /// The time between each signal's last two edges, once the line is driven.
    last_gap: Vec<Option<u64>>,
    findings: Vec<Diagnostic>,
}

impl Edges {
    /// The check for `signals`, the chip signals a run records, in their order.
    pub(crate) fn new(netlist: &Netlist, chips: &[Chip], signals: &[Ref]) -> Edges {
        let lines = NetLines::new(netlist);
        let net_of = |r: &Ref| -> Option<(PartId, NetId)> {
            let Ref::Logic(part, pin) = r else {
                return None;
            };
            let id = netlist.part_id(part)?;
            let model = &netlist.part(id).model;
            let k = (model.pin_names().iter()).position(|&name| name == pin.as_str())?;
            Some((id, *model.pins().get(k)?))
        };
        let on: Vec<Option<(PartId, NetId)>> = signals.iter().map(net_of).collect();
        let mut watched: Vec<Watched> = Vec::new();
        let mut of_signal = Vec::with_capacity(signals.len());
        for signal in &on {
            let Some((_, net)) = *signal else {
                of_signal.push(None);
                continue;
            };
            if lines.fixed(net) || !netlist.wired(net) {
                of_signal.push(None);
                continue;
            }
            let index = match watched.iter().position(|w| w.line.net == net) {
                Some(index) => index,
                None => {
                    watched.push(Self::watch(netlist, chips, &lines, &on, net));
                    watched.len() - 1
                }
            };
            of_signal.push(Some(index));
        }
        // Each chip pin on a watched net, by its part and its name: a signal's, and each pin of
        // a chip that runs, such as a display's clock that only takes records.
        let mut named: Vec<(PartId, &str, usize)> = Vec::new();
        for (k, signal) in signals.iter().enumerate() {
            if let (Ref::Logic(_, pin), Some((part, _)), Some(index)) =
                (signal, on[k], of_signal[k])
            {
                named.push((part, pin.as_str(), index));
            }
        }
        for part in chips.iter().filter_map(|chip| chip.part) {
            let model = &netlist.part(part).model;
            for (name, net) in model.pin_names().iter().zip(model.pins()) {
                if let Some(index) = watched.iter().position(|w| w.line.net == *net) {
                    named.push((part, name, index));
                }
            }
        }
        named.sort_unstable();
        named.dedup();
        for &(part, _, index) in &named {
            let parts = &mut watched[index].parts;
            if !parts.contains(&part) {
                parts.push(part);
            }
        }
        for line in &mut watched {
            line.pins = (line.parts.iter())
                .map(|&part| netlist.pin_farads(part).unwrap_or(PIN_FARADS))
                .sum();
        }
        // A clock pin's line is held to its own edges, and a data pin's to its chip's clock's.
        for &(part, pin, index) in &named {
            if is_clock_pin(pin) {
                watched[index].is_clock = true;
            }
            if pin == "SCL" {
                watched[index].i2c = true;
            }
            let clock = named.iter().find_map(|&(other, clock, at)| {
                (other == part && at != index && clocks_of(pin).any(|c| c == clock)).then_some(at)
            });
            if clock.is_some() {
                watched[index].clock = clock;
            }
        }
        // An I2C target's bus, by the watches its engine reads as SCL and SDA, whatever its
        // chip names the pins, such as a BMP280's `SCK` and `SDI`.
        for chip in chips {
            let (Some(part), Some(bus)) = (chip.part, chip.core.i2c_bus()) else {
                continue;
            };
            let line_of = |watch: usize| {
                let (pin, _) = chip.signals.iter().find(|(_, w)| *w == watch)?;
                (named.iter()).find_map(|&(p, n, index)| (p == part && n == *pin).then_some(index))
            };
            let (Some(scl), Some(sda)) = (line_of(bus.scl), line_of(bus.sda)) else {
                continue;
            };
            watched[scl].is_clock = true;
            watched[scl].i2c = true;
            if sda != scl {
                watched[sda].clock = Some(scl);
            }
        }
        let mut unjudged: Vec<Unjudged> = Vec::new();
        for &(part, pin, index) in &named {
            let line = &watched[index];
            let pins = netlist.part(part).model.pin_names();
            let timed = TIMED.contains(&pin) || is_data_pin(pin, pins);
            if timed && !line.is_clock && line.clock.is_none() {
                unjudged.push(Unjudged {
                    part,
                    pin: Name::new(pin).expect("a pin name is a name"),
                    net: line.line.net,
                });
            }
        }
        Edges {
            last: vec![None; signals.len()],
            last_gap: vec![None; signals.len()],
            watched,
            unjudged,
            of_signal,
            findings: Vec::new(),
        }
    }

    /// Each chip pin on a wired line that no bus clock paces, which the check does not judge,
    /// such as a 1-Wire line or a latch.
    pub(crate) fn unjudged(&self) -> &[Unjudged] {
        &self.unjudged
    }

    /// `net`, with `signals` each signal's part and net. Each part with an output or a signal
    /// on it counts one pin.
    fn watch(
        netlist: &Netlist,
        chips: &[Chip],
        lines: &NetLines,
        signals: &[Option<(PartId, NetId)>],
        net: NetId,
    ) -> Watched {
        let mut parts: Vec<PartId> = (signals.iter().flatten())
            .filter(|(_, on)| *on == net)
            .map(|(part, _)| *part)
            .collect();
        for active in chips {
            for stage in &active.outputs {
                if stage.pin == net
                    && let Some(part) = active.part
                {
                    parts.push(part);
                }
            }
        }
        parts.sort_unstable();
        parts.dedup();
        Watched {
            name: netlist.net_name(net).clone(),
            pins: 0.0,
            parts,
            wiring: netlist.wiring(net),
            clock: None,
            is_clock: false,
            i2c: false,
            line: Line::new(netlist, chips, lines, net),
            shortest: None,
            period: None,
            worst: None,
            loose: None,
            driven: false,
            recorded: false,
            warned: false,
        }
    }

    /// Notes the signals that changed at the accepted step at `at`, `x` its solution and
    /// `cores` each active chip's core there.
    pub(crate) fn changed(
        &mut self,
        at: Time,
        changed: &[usize],
        netlist: &Netlist,
        chips: &[Chip],
        cores: &[Core],
        x: &Solution,
    ) {
        for &signal in changed {
            let Some(index) = self.of_signal.get(signal).copied().flatten() else {
                continue;
            };
            if self.watched[index].let_go(cores) {
                (self.last[signal], self.last_gap[signal]) = (None, None);
                continue;
            }
            let drive = drive_of(
                &self.watched[index].line,
                at,
                netlist,
                chips,
                cores,
                Some(x),
            );
            self.edge(signal, index, at, drive);
        }
    }

    /// Ohm, the released network of each of an I2C bus's `lines`, as `cores` hold it at `at`.
    pub(crate) fn released(
        &self,
        lines: [NetId; 2],
        at: Time,
        netlist: &Netlist,
        chips: &[Chip],
        cores: &[Core],
    ) -> [Option<f64>; 2] {
        lines.map(|net| {
            let watched = self.watched.iter().find(|w| w.line.net == net)?;
            drive_of(&watched.line, at, netlist, chips, cores, None).map(|(ohms, _)| ohms)
        })
    }

    /// Notes the edges an I2C bus that runs as records would have made on its lines `scl` and
    /// `sda`, as each signal on those lines would have changed. A rise is the line's
    /// [`Edges::released`] network, `rises`, since no pad moves while it runs as records. A fall
    /// is driven, through the lowest low of a chip output on the line, which is less than a rise's
    /// resistance, so it never sets the line's slowest edge.
    pub(crate) fn recorded<'a>(
        &mut self,
        edges: impl Iterator<Item = &'a orbe_mcu::I2cEdge>,
        [scl, sda]: [NetId; 2],
        rises: [Option<f64>; 2],
        chips: &[Chip],
        cores: &[Core],
    ) {
        let lines = [scl, sda].map(|net| {
            let k = usize::from(net != scl);
            let index = self.watched.iter().position(|w| w.line.net == net)?;
            let watched = &mut self.watched[index];
            watched.recorded = true;
            let low = (watched.line.outputs.iter())
                .map(|on| {
                    let ohms = chips[on.chip].outputs[on.output].low.resistance;
                    let core = cores.get(on.chip);
                    core.map_or(ohms, |core| core.weakened(on.output, ohms))
                })
                .fold(f64::INFINITY, f64::min);
            let fall = rises[k].map(|ohms| (1.0 / (1.0 / ohms + 1.0 / low), true));
            let drives = [fall, rises[k].map(|ohms| (ohms, false))];
            let signals: Vec<usize> = (0..self.of_signal.len())
                .filter(|&signal| self.of_signal[signal] == Some(index))
                .collect();
            Some((index, drives, signals))
        });
        let mut changes = Vec::new();
        for edge in edges {
            let Some((index, drives, signals)) = &lines[usize::from(!edge.scl)] else {
                continue;
            };
            let drive = drives[usize::from(edge.high)];
            changes.extend((signals.iter()).map(|&signal| (edge.at, signal, *index, drive)));
        }
        // Both lines may move at once. The pins show those by signal too.
        changes.sort_by_key(|&(at, signal, ..)| (at, signal));
        for (at, signal, index, drive) in changes {
            self.edge(signal, index, at, drive);
        }
    }

    /// Notes a record an SPI peripheral sent on `nets` to a part that shifts its bits in on edges
    /// too, such as a MAX7219, so its lines are held to what the edges would have shown. The clock
    /// has one each `half`, and its first gap ends at `at`. No pad moves for a record, so each line
    /// it drives takes the resistance its pad drives it with then.
    pub(crate) fn recorded_spi(
        &mut self,
        nets: &crate::link::SpiNets,
        half: Time,
        at: Time,
        netlist: &Netlist,
        chips: &[Chip],
        cores: &[Core],
    ) {
        let Some(sclk) = nets.sclk else {
            return;
        };
        // A display or an SD card takes no edges, and its lines are held to the levels it reads.
        let driven = |w: &Watched| {
            (w.line.outputs.iter()).any(|on| chips[on.chip].outputs[on.output].pin == sclk)
        };
        let shifts = |net: NetId| {
            let mut spi = chips.iter().filter_map(|chip| chip.takes.spi);
            spi.any(|target| target.shifts.is_some() && target.sclk == net)
        };
        if !self.watched.iter().any(|w| driven(w) && shifts(w.line.net)) {
            return;
        }
        let lines = |net: NetId| net == sclk || nets.data.contains(&Some(net));
        for watched in &mut self.watched {
            let mut outputs = watched.line.outputs.iter();
            if !outputs.any(|on| lines(chips[on.chip].outputs[on.output].pin)) {
                continue;
            }
            if let Some((ohms, true)) = drive_of(&watched.line, at, netlist, chips, cores, None)
                && watched.worst.is_none_or(|(worst, _)| ohms > worst)
            {
                watched.worst = Some((ohms, at));
            }
        }
        self.recorded_gap(sclk, half, at, chips);
    }

    /// Notes the shortest gap, `gap`, between two edges of the clock of a bit-banged bus that
    /// runs as records, on the line of `sclk`, whose record shows it from `at`. No pad moves
    /// while it runs as records, so each clock on that line and each data line it clocks is
    /// held to that gap as it would be on the edges, and counts as a line a chip output drove,
    /// as the edges the record holds would have shown.
    pub(crate) fn recorded_gap(&mut self, sclk: NetId, gap: Time, at: Time, chips: &[Chip]) {
        for index in 0..self.watched.len() {
            let watched = &self.watched[index];
            let on = watched.line.net == sclk
                || (watched.line.outputs.iter())
                    .any(|on| chips[on.chip].outputs[on.output].pin == sclk);
            if !watched.is_clock || !on {
                continue;
            }
            self.settle(index, Time::from_ps(at.as_ps().saturating_sub(gap.as_ps())));
            let gap = gap.as_ps();
            let watched = &mut self.watched[index];
            watched.shortest = Some(watched.shortest.map_or(gap, |s| s.min(gap)));
            watched.driven = true;
            self.check(index, at);
            for other in 0..self.watched.len() {
                if self.watched[other].clock == Some(index) {
                    self.watched[other].driven = true;
                    self.check(other, at);
                }
            }
        }
    }

    /// Notes signal `signal`, on the watched net at `index`, changing at `at`, with `drive` the
    /// resistance from the net to its sources then and whether a chip output drives a level.
    fn edge(&mut self, signal: usize, index: usize, at: Time, drive: Option<(f64, bool)>) {
        // An edge before a chip output first drives the line, such as a pin's pull-up at
        // power-on before the firmware makes it an output, is no edge of a bus.
        let was_driven = self.watched[index].driven;
        if was_driven
            && let Some(last) = self.last[signal]
            && at > last
        {
            let gap = at.as_ps() - last.as_ps();
            let watched = &mut self.watched[index];
            watched.shortest = Some(watched.shortest.map_or(gap, |s| s.min(gap)));
            if let Some(before) = self.last_gap[signal] {
                let period = before + gap;
                watched.period = Some(watched.period.map_or(period, |p| p.min(period)));
            }
            self.last_gap[signal] = Some(gap);
        }
        self.last[signal] = Some(at);
        self.settle(index, at);
        let i2c = self.i2c(index);
        let watched = &mut self.watched[index];
        if let Some((ohms, driven)) = drive {
            watched.driven |= driven;
            if was_driven && !driven && !i2c {
                watched.loose = Some((ohms, at));
            } else if was_driven && watched.worst.is_none_or(|(worst, _)| ohms > worst) {
                watched.worst = Some((ohms, at));
            }
        }
        self.check(index, at);
        for other in 0..self.watched.len() {
            if self.watched[other].clock == Some(index) {
                self.check(other, at);
            }
        }
    }

    /// Whether the watched net at `index` is a line of an I2C bus.
    fn i2c(&self, index: usize) -> bool {
        let clock = self.watched[index].clock.unwrap_or(index);
        self.watched[clock].i2c
    }

    /// The watched net at `index` has an edge at `at`. Where that is a clock's, each loose edge
    /// before it on the clock and on its data lines counts if it had not settled by then, with
    /// [`LONG_WIRING`] times its wiring. A data line's own edge ends its loose one.
    fn settle(&mut self, index: usize, at: Time) {
        let is_clock = self.watched[index].is_clock;
        for (k, watched) in self.watched.iter_mut().enumerate() {
            if k != index && !(is_clock && watched.clock == Some(index)) {
                continue;
            }
            let Some((ohms, from)) = watched.loose.take_if(|loose| loose.1 < at) else {
                continue;
            };
            let gap = at.as_ps().saturating_sub(from.as_ps()) as f64 * 1e-12;
            let slow = TO_THRESHOLD * ohms * watched.farads(LONG_WIRING) > gap / 4.0;
            if is_clock && slow && watched.worst.is_none_or(|(worst, _)| ohms > worst) {
                watched.worst = Some((ohms, from));
            }
        }
    }

    /// The limit the watched net at `index` is held to, or `None` when it carries no clocked
    /// bus or its clock has not yet shown its speed. An I2C line takes its mode's rise time once
    /// its clock has run a period, and any other line a quarter of its clock's shortest gap.
    fn limit(&self, index: usize) -> Option<EdgeLimit> {
        let watched = &self.watched[index];
        let clock = match watched.clock {
            Some(clock) => &self.watched[clock],
            None if watched.is_clock => watched,
            None => return None,
        };
        if clock.i2c {
            let period = clock.period? as f64 * 1e-12;
            if let Some(mode) = I2cMode::of_clock(1.0 / period) {
                return Some(EdgeLimit {
                    seconds: mode.rise(),
                    rule: EdgeRule::I2c(mode),
                });
            }
        }
        Some(EdgeLimit {
            seconds: clock.shortest? as f64 * 1e-12 / 4.0,
            rule: EdgeRule::QuarterGap,
        })
    }

    /// Warns once when the watched net at `index` fails, at `at`.
    fn check(&mut self, index: usize, at: Time) {
        let Some(limit) = self.limit(index) else {
            return;
        };
        let watched = &self.watched[index];
        let Some((ohms, _)) = watched.worst.filter(|_| watched.driven && !watched.warned) else {
            return;
        };
        let seconds = limit.rule.time_constants() * ohms * watched.farads(1.0);
        if seconds <= limit.seconds {
            return;
        }
        self.findings
            .push(Diagnostic::NetSlowEdge(Box::new(SlowEdge {
                net: Ref::Net(watched.name.clone()),
                at,
                seconds,
                limit: limit.seconds,
                rule: limit.rule,
                ohms,
                farads: watched.farads(1.0),
                wiring: watched.wiring,
            })));
        self.watched[index].warned = true;
    }

    /// Each `net.slow_edge` so far.
    pub(crate) fn findings(&self) -> &[Diagnostic] {
        &self.findings
    }

    /// Each line that passes but would fail with [`LONG_WIRING`] times its wiring.
    pub(crate) fn near(&self) -> Vec<Near> {
        (0..self.watched.len())
            .filter_map(|index| {
                let watched = &self.watched[index];
                let limit = self.limit(index)?;
                let (ohms, at) = watched
                    .worst
                    .filter(|_| watched.driven && !watched.warned)?;
                let k = limit.rule.time_constants();
                let seconds = k * ohms * watched.farads(1.0);
                let long = k * ohms * watched.farads(LONG_WIRING);
                let value = limit.seconds;
                let kind = match limit.rule {
                    EdgeRule::QuarterGap => Limit::Edge,
                    EdgeRule::I2c(_) => Limit::I2cRise,
                };
                (seconds <= value && long > value).then(|| Near {
                    limit: kind,
                    subject: Ref::Net(watched.name.clone()),
                    over: None,
                    reading: seconds,
                    value,
                    share: (value - seconds) / value,
                    at,
                })
            })
            .collect()
    }
}

/// The resistance from `line`'s net to its sources at `at`, and whether a chip
/// output drives a level there, or `None` when that network does not hold the net where `x`
/// has it, such as when a switch or an analog source moves it. With no `x` the network is taken
/// to hold the net, for an edge no pad made.
fn drive_of(
    line: &Line,
    at: Time,
    netlist: &Netlist,
    chips: &[Chip],
    cores: &[Core],
    x: Option<&Solution>,
) -> Option<(f64, bool)> {
    let pull = pull_of(line, at, netlist, chips, cores, x)?;
    let held = x.is_none_or(|x| {
        (pull.volts - x.voltage(line.net)).abs() <= EXPLAINED * pull.highest.max(1.0)
    });
    held.then_some((pull.ohms, pull.driven))
}

/// Where the drives of `cores` and the resistors on `line` take its net at `at`, with every other
/// net where `x` has it. `None` when nothing holds it.
pub(crate) fn pull_of(
    line: &Line,
    at: Time,
    netlist: &Netlist,
    chips: &[Chip],
    cores: &[Core],
    x: Option<&Solution>,
) -> Option<Pull> {
    let volts = |net: NetId| x.map_or(0.0, |x| x.voltage(net));
    let nets = &line.nets;
    let n = nets.len();
    let index = |net: NetId| nets.binary_search(&net).ok();
    let mut g = vec![0.0; n * n];
    let mut b = vec![0.0; n];
    let mut highest: f64 = 0.0;
    let mut to = |g: &mut [f64], b: &mut [f64], i: usize, ohms: f64, volts: f64| {
        g[i * n + i] += 1.0 / ohms;
        b[i] += volts / ohms;
        highest = highest.max(volts.abs());
    };
    let mut driven = false;
    for on in &line.outputs {
        let output = &chips[on.chip].outputs[on.output];
        let Some(i) = index(output.pin) else {
            continue;
        };
        let (vcc, gnd) = (volts(output.vcc), volts(output.gnd));
        match cores
            .get(on.chip)
            .and_then(|core| core.drive().get(on.output))
        {
            Some(Drive::High) => {
                driven = true;
                to(
                    &mut g,
                    &mut b,
                    i,
                    cores[on.chip].weakened(on.output, output.high.resistance),
                    vcc - output.high.drop,
                );
            }
            Some(Drive::Low) => {
                driven = true;
                to(
                    &mut g,
                    &mut b,
                    i,
                    cores[on.chip].weakened(on.output, output.low.resistance),
                    gnd + output.low.drop,
                );
            }
            Some(Drive::PullUp) => {
                if let Some(ohms) = output.pull_up {
                    to(&mut g, &mut b, i, ohms, vcc);
                }
            }
            Some(Drive::Off) | None => {}
        }
    }
    for &id in &line.resistors {
        let Model::Resistor(resistor) = &netlist.part(id).model else {
            continue;
        };
        let ohms = resistor.resistance.read(Side::Before, at);
        match (index(resistor.pins[0]), index(resistor.pins[1])) {
            (Some(i), Some(j)) if i != j => {
                g[i * n + i] += 1.0 / ohms;
                g[j * n + j] += 1.0 / ohms;
                g[i * n + j] -= 1.0 / ohms;
                g[j * n + i] -= 1.0 / ohms;
            }
            (Some(i), None) => to(&mut g, &mut b, i, ohms, volts(resistor.pins[1])),
            (None, Some(j)) => to(&mut g, &mut b, j, ohms, volts(resistor.pins[0])),
            _ => {}
        }
    }
    let k = index(line.net)?;
    let mut unit = vec![0.0; n];
    unit[k] = 1.0;
    let mut solve = g.clone();
    gauss(&mut solve, &mut unit, n);
    gauss(&mut g, &mut b, n);
    let (ohms, volts) = (unit[k], b[k]);
    (ohms.is_finite() && ohms > 0.0 && volts.is_finite()).then_some(Pull {
        ohms,
        volts,
        highest,
        driven,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_near_its_limit_with_twice_its_wiring_is_near() {
        let mut edges = Edges {
            watched: vec![Watched {
                name: Name::new("sda").unwrap(),
                pins: 20e-12,
                parts: Vec::new(),
                wiring: 90e-12,
                clock: None,
                is_clock: true,
                i2c: false,
                line: Line {
                    net: NetId::GROUND,
                    nets: vec![NetId::GROUND],
                    outputs: Vec::new(),
                    resistors: Vec::new(),
                },
                shortest: Some(5_000_000),
                period: Some(10_000_000),
                worst: Some((4_000.0, Time::ZERO)),
                loose: None,
                driven: true,
                recorded: false,
                warned: false,
            }],
            ..Edges::default()
        };
        // 1.204 * 4 kohm * 110 pF = 530 ns, under 1.25 us; with 200 pF of wiring, 1.06 us.
        assert!(edges.near().is_empty());
        edges.watched[0].wiring = 140e-12;
        // 1.204 * 4 kohm * 160 pF = 771 ns; with 300 pF, 1.44 us, past 1.25 us.
        let near = edges.near();
        assert_eq!(near.len(), 1);
        assert_eq!(near[0].limit, Limit::Edge);
        assert!((near[0].value - 1.25e-6).abs() < 1e-15);
        edges.check(0, Time::ZERO);
        assert!(edges.findings().is_empty());
        edges.watched[0].wiring = 300e-12;
        edges.check(0, Time::ZERO);
        assert_eq!(edges.findings().len(), 1);
        assert!(
            edges.near().is_empty(),
            "a line that warned is not near too"
        );
        edges.watched[0].warned = false;
        edges.watched[0].is_clock = false;
        assert!(
            edges.near().is_empty(),
            "a line that is no clock and has none is not judged"
        );
    }

    /// A clock through 45 kohm into 20 pF takes 1.08 us to 0.7 of a step, and 1.9 us with twice its
    /// wiring.
    #[test]
    fn an_edge_no_output_drives_counts_only_where_the_clock_goes_on_before_it_settles() {
        let warns = |rest: u64, records: bool| {
            let line = |clock| Watched {
                name: Name::new("line").unwrap(),
                pins: 5e-12,
                parts: Vec::new(),
                wiring: 15e-12,
                clock,
                is_clock: clock.is_none(),
                i2c: false,
                line: Line {
                    net: NetId::GROUND,
                    nets: vec![NetId::GROUND],
                    outputs: Vec::new(),
                    resistors: Vec::new(),
                },
                shortest: None,
                period: None,
                worst: None,
                loose: None,
                driven: false,
                recorded: false,
                warned: false,
            };
            let mut edges = Edges {
                watched: vec![line(None), line(Some(0))],
                last: vec![None; 2],
                last_gap: vec![None; 2],
                ..Edges::default()
            };
            let mut at = 0;
            let mut edge = |line: usize, after: u64, drive| {
                at += after;
                edges.edge(line, line, Time::from_ps(at), Some(drive));
            };
            let (hard, loose) = ((25.0, true), (45_000.0, false));
            for _ in 0..3 {
                edge(1, 0, hard);
                edge(0, 125_000, hard);
            }
            // Both lines rest on their pull-ups, and the clock goes on after `rest`.
            edge(1, 0, loose);
            edge(0, 125_000, loose);
            if records {
                // The first gap of the clock a record carries ends one gap after its first edge.
                let end = Time::from_ps(at + rest + 125_000);
                edges.recorded_gap(NetId::GROUND, Time::from_ps(125_000), end, &[]);
            } else {
                edge(0, rest, hard);
            }
            let found = edges.findings();
            let limit =
                |d: &Diagnostic| matches!(d, Diagnostic::NetSlowEdge(e) if e.limit == 31.25e-9);
            assert!(found.iter().all(limit), "{found:?}");
            found.len()
        };
        for records in [false, true] {
            let rested = warns(1_000_000_000, records);
            assert_eq!(rested, 1, "the data line rose 125 ns before the clock did");
            assert_eq!(
                warns(125_000, records),
                2,
                "an open drain with a weak pull-up"
            );
        }
    }

    #[test]
    fn an_i2c_line_is_held_to_its_mode_s_rise_time() {
        let mut edges = Edges {
            watched: vec![Watched {
                name: Name::new("scl").unwrap(),
                pins: 20e-12,
                parts: Vec::new(),
                wiring: 37e-12,
                clock: None,
                is_clock: true,
                i2c: true,
                line: Line {
                    net: NetId::GROUND,
                    nets: vec![NetId::GROUND],
                    outputs: Vec::new(),
                    resistors: Vec::new(),
                },
                // An AVR's 400 kHz clock: 1124 ns high, 1376 ns low.
                shortest: Some(1_124_000),
                period: Some(2_500_000),
                worst: Some((4_153.0, Time::ZERO)),
                loose: None,
                driven: true,
                recorded: false,
                warned: false,
            }],
            ..Edges::default()
        };
        // 0.847 * 4153 ohm * 57 pF = 201 ns of Fast-mode's 300 ns, and 331 ns with twice its
        // wiring, so near. A quarter of the 1124 ns gap, 281 ns, would have failed 1.204 RC,
        // 285 ns.
        let near = edges.near();
        assert_eq!(near.len(), 1, "{near:?}");
        assert_eq!(near[0].limit, Limit::I2cRise);
        assert!((near[0].value - 300e-9).abs() < 1e-15);
        assert!((near[0].reading - 0.847 * 4153.0 * 57e-12).abs() < 1e-15);
        edges.check(0, Time::ZERO);
        assert!(edges.findings().is_empty());
        // 100 kHz is Standard-mode, 1000 ns: 201 ns, and 331 ns with twice its wiring, is clean.
        edges.watched[0].period = Some(10_000_000);
        assert!(edges.near().is_empty());
        // Past 1 MHz no mode fits, and the line takes the quarter-gap rule.
        edges.watched[0].period = Some(900_000);
        edges.watched[0].shortest = Some(400_000);
        edges.check(0, Time::ZERO);
        let Diagnostic::NetSlowEdge(edge) = &edges.findings()[0] else {
            panic!("{:?}", edges.findings());
        };
        assert_eq!(edge.rule, EdgeRule::QuarterGap);
        assert!((edge.limit - 100e-9).abs() < 1e-15);
    }

    #[test]
    fn a_clock_takes_the_slowest_mode_it_fits() {
        assert_eq!(I2cMode::of_clock(100e3), Some(I2cMode::Standard));
        assert_eq!(I2cMode::of_clock(100.5e3), Some(I2cMode::Standard));
        assert_eq!(I2cMode::of_clock(102e3), Some(I2cMode::Fast));
        assert_eq!(I2cMode::of_clock(400e3), Some(I2cMode::Fast));
        assert_eq!(I2cMode::of_clock(1e6), Some(I2cMode::FastPlus));
        assert_eq!(I2cMode::of_clock(1.1e6), None);
        for mode in I2cMode::ALL {
            assert_eq!(I2cMode::of_rise(mode.rise()), Some(mode));
        }
    }

    #[test]
    fn a_parallel_bus_s_d0_is_no_clocked_data_pin() {
        assert!(is_data_pin("D0", &["SCLK", "D0", "D1", "CS"]));
        assert!(!is_data_pin("D0", &["RS", "E", "D0", "D7"]));
        assert!(is_data_pin("SDA", &["SDA"]));
        assert!(!is_data_pin("E", &["RS", "E"]));
    }
}
