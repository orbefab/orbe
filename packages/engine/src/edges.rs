//! The edge check: whether each logic line's edges are fast enough for the bus they carry,
//! checked outside the solver from the line's drive, its load and the scene's wiring.
//!
//! The solver models no pin or wire capacitance, so an edge it runs lands at once. A real line
//! takes time to cross its taker's threshold: through the resistance that drives it, into the
//! capacitance of every chip pin on it and of the wiring. That time, to 0.7 of a step, is
//! [`TO_THRESHOLD`] times that resistance and capacitance. It matters when it is longer than a
//! quarter of the shortest time between edges of the line's clock. The check judges only the
//! lines of a clocked bus. A clock line, such as an I2C target's `SCL`, is held to its own
//! edges. A data line, such as that target's `SDA`, is held to its clock's, since it only needs
//! to settle while its clock holds it. A chip names a line by its pin, a signal it reads or a pin
//! of a chip that runs, such as a display's `SCLK` that takes records. A line no chip names a
//! clock or a data line of one is not judged: a 1-Wire line, whose taker samples long after its
//! shortest pulse, a single-wire data line, or a latch. The coverage list names each such pin
//! the maker wires, so a run says it did not check it.
//!
//! At each edge a chip's input sees, the check solves the line's resistors and the stages of
//! the chip outputs on it, as their drive stands then, for the resistance from the edge's net
//! to its sources. It counts the edge only when that network holds the net where the run has
//! it, so a line a switch or an analog source moves is not judged by a network that does not
//! move it. A line is judged only from the edge after a chip output on it first drives a level,
//! so a button's pull-up alone is not a bus, and neither is a pin's pull-up at power-on.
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
/// most the I2C specification (UM10204, Table 9, `Ci`) and most CMOS logic sheets allow, so it
/// is an estimate that errs toward a slower edge.
pub const PIN_FARADS: f64 = 10e-12;

/// The time an RC line takes to 0.7 of a step, in time constants: ln(1 / 0.3).
pub const TO_THRESHOLD: f64 = 1.204;

/// How many times its wiring a line that passes may not take before it fails, and still read
/// clean. One that fails with this much is near.
pub const LONG_WIRING: f64 = 2.0;

/// A chip's data pin and the clock pin that clocks it, by pin name.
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

/// Pins a chip reads by their timing rather than on a clock's edges: a 1-Wire line, a
/// single-wire sensor's data line, and a latch. The check does not judge them, and the coverage
/// list names each one the maker wires.
const TIMED: [&str; 4] = ["DQ", "DATA", "RCLK", "LOAD"];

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

/// A watched net: one a chip reads a logic signal on.
#[derive(Clone, Debug)]
struct Watched {
    net: NetId,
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
    /// The nets its resistors join it to, itself among them, in index order.
    line: Vec<NetId>,
    outputs: Vec<OnLine>,
    resistors: Vec<PartId>,
    /// The shortest time between two edges of one of its signals, and when it ended.
    shortest: Option<u64>,
    /// The highest resistance an edge on it counted, and when.
    worst: Option<(f64, Time)>,
    /// Whether a chip output on its line has driven a level at one of its edges.
    driven: bool,
    warned: bool,
}

impl Watched {
    /// Farad, its pins and `wiring` times its wiring.
    fn farads(&self, wiring: f64) -> f64 {
        self.pins + wiring * self.wiring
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
            let index = match watched.iter().position(|w| w.net == net) {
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
                if let Some(index) = watched.iter().position(|w| w.net == *net) {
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
            let clock = named.iter().find_map(|&(other, clock, at)| {
                (other == part && at != index && clocks_of(pin).any(|c| c == clock)).then_some(at)
            });
            if clock.is_some() {
                watched[index].clock = clock;
            }
        }
        let mut unjudged: Vec<Unjudged> = Vec::new();
        for &(part, pin, index) in &named {
            let line = &watched[index];
            let timed = TIMED.contains(&pin) || clocks_of(pin).next().is_some();
            if timed && !line.is_clock && line.clock.is_none() {
                unjudged.push(Unjudged {
                    part,
                    pin: Name::new(pin).expect("a pin name is a name"),
                    net: line.net,
                });
            }
        }
        Edges {
            last: vec![None; signals.len()],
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
        let line: Vec<NetId> = lines.line(net).to_vec();
        let on_line = |n: NetId| line.binary_search(&n).is_ok();
        let mut outputs = Vec::new();
        let mut parts: Vec<PartId> = (signals.iter().flatten())
            .filter(|(_, on)| *on == net)
            .map(|(part, _)| *part)
            .collect();
        for (chip, active) in chips.iter().enumerate() {
            for (output, stage) in active.outputs.iter().enumerate() {
                if on_line(stage.pin) {
                    outputs.push(OnLine { chip, output });
                }
                if stage.pin == net
                    && let Some(part) = active.part
                {
                    parts.push(part);
                }
            }
        }
        parts.sort_unstable();
        parts.dedup();
        let resistors = netlist
            .parts()
            .filter_map(|(id, part)| match &part.model {
                Model::Resistor(r) if r.pins.iter().any(|&p| on_line(p)) => Some(id),
                _ => None,
            })
            .collect();
        Watched {
            net,
            name: netlist.net_name(net).clone(),
            pins: 0.0,
            parts,
            wiring: netlist.wiring(net),
            clock: None,
            is_clock: false,
            line,
            outputs,
            resistors,
            shortest: None,
            worst: None,
            driven: false,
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
            // An edge before a chip output first drives the line, such as a pin's pull-up at
            // power-on before the firmware makes it an output, is no edge of a bus.
            let was_driven = self.watched[index].driven;
            if was_driven
                && let Some(last) = self.last[signal]
                && at > last
            {
                let gap = at.as_ps() - last.as_ps();
                let shortest = &mut self.watched[index].shortest;
                *shortest = Some(shortest.map_or(gap, |s| s.min(gap)));
            }
            self.last[signal] = Some(at);
            let watched = &mut self.watched[index];
            if let Some((ohms, driven)) = drive_of(watched, at, netlist, chips, cores, x) {
                watched.driven |= driven;
                if was_driven && watched.worst.is_none_or(|(worst, _)| ohms > worst) {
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
    }

    /// Second, a quarter of the shortest gap the watched net at `index` is held to, or `None`
    /// when it carries no clocked bus or its clock has not yet had two edges.
    fn limit(&self, index: usize) -> Option<f64> {
        let watched = &self.watched[index];
        let gap = match watched.clock {
            Some(clock) => self.watched[clock].shortest,
            None if watched.is_clock => watched.shortest,
            None => None,
        }?;
        Some(gap as f64 * 1e-12 / 4.0)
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
        let seconds = TO_THRESHOLD * ohms * watched.farads(1.0);
        if seconds <= limit {
            return;
        }
        self.findings
            .push(Diagnostic::NetSlowEdge(Box::new(SlowEdge {
                net: Ref::Net(watched.name.clone()),
                at,
                seconds,
                limit,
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
                let seconds = TO_THRESHOLD * ohms * watched.farads(1.0);
                let long = TO_THRESHOLD * ohms * watched.farads(LONG_WIRING);
                (seconds <= limit && long > limit).then(|| Near {
                    limit: Limit::Edge,
                    subject: Ref::Net(watched.name.clone()),
                    reading: seconds,
                    value: limit,
                    share: (limit - seconds) / limit,
                    at,
                })
            })
            .collect()
    }
}

/// The resistance from `watched`'s net to the sources of its line at `at`, and whether a chip
/// output drives a level there, or `None` when that network does not hold the net where `x`
/// has it, such as when a switch or an analog source moves it.
fn drive_of(
    watched: &Watched,
    at: Time,
    netlist: &Netlist,
    chips: &[Chip],
    cores: &[Core],
    x: &Solution,
) -> Option<(f64, bool)> {
    let nets = &watched.line;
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
    for on in &watched.outputs {
        let output = &chips[on.chip].outputs[on.output];
        let Some(i) = index(output.pin) else {
            continue;
        };
        let (vcc, gnd) = (x.voltage(output.vcc), x.voltage(output.gnd));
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
                    output.high.resistance,
                    vcc - output.high.drop,
                );
            }
            Some(Drive::Low) => {
                driven = true;
                to(
                    &mut g,
                    &mut b,
                    i,
                    output.low.resistance,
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
    for &id in &watched.resistors {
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
            (Some(i), None) => to(&mut g, &mut b, i, ohms, x.voltage(resistor.pins[1])),
            (None, Some(j)) => to(&mut g, &mut b, j, ohms, x.voltage(resistor.pins[0])),
            _ => {}
        }
    }
    let k = index(watched.net)?;
    let mut unit = vec![0.0; n];
    unit[k] = 1.0;
    let mut solve = g.clone();
    gauss(&mut solve, &mut unit, n);
    gauss(&mut g, &mut b, n);
    let (ohms, volts) = (unit[k], b[k]);
    let held = (volts - x.voltage(watched.net)).abs() <= EXPLAINED * highest.max(1.0);
    (ohms.is_finite() && ohms > 0.0 && volts.is_finite() && held).then_some((ohms, driven))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_near_its_limit_with_twice_its_wiring_is_near() {
        let mut edges = Edges {
            watched: vec![Watched {
                net: NetId::GROUND,
                name: Name::new("sda").unwrap(),
                pins: 20e-12,
                parts: Vec::new(),
                wiring: 90e-12,
                clock: None,
                is_clock: true,
                line: vec![NetId::GROUND],
                outputs: Vec::new(),
                resistors: Vec::new(),
                shortest: Some(5_000_000),
                worst: Some((4_000.0, Time::ZERO)),
                driven: true,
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
}
