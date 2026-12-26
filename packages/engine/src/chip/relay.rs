//! A relay as its coil and an SPDT contact that follows the coil current with hysteresis. The
//! contact moves at the located crossing, with no armature travel and no bounce.

use crate::diagnostic::Diagnostic;
use crate::diagnostic::ValueRule;
use crate::netlist::Contact;
use crate::netlist::NetId;
use crate::netlist::Rating;
use crate::netlist::Value;
use crate::netlist::json::AMPERE;
use crate::netlist::json::PinMap;
use crate::netlist::json::WireRating;
use crate::netlist::json::WireValue;
use crate::netlist::json::resolve_limit;
use crate::netlist::json::resolve_pins;
use crate::netlist::json::resolve_rating;
use crate::netlist::json::resolve_value;
use serde::Deserialize;

use crate::logic::Level;

use orbe_model::Time;

use crate::element::{self, Observed, OwnedCapacitor, OwnedInductor, TWO_PIN, Update};
use crate::mna::{Node, Probe, Stamp, Unknowns};
use crate::name::Quantity;
use crate::netlist::json::ParseCtx;
use crate::netlist::{Conduction, Kind};
use crate::newton::{History, Side};
use crate::watch::{Signal, Watch};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct State {
    pub(crate) contact: Contact,
}

/// The operating point closes it when the coil starts above pull-in.
pub(crate) const POWER_ON: State = State {
    contact: Contact::Open,
};

pub(crate) const SIGNALS: [&str; 1] = ["contact"];

/// `coil_a` through the coil resistance to internal node 0, then the inductance to `coil_b`.
pub(crate) fn coil(relay: &Relay) -> OwnedInductor {
    element::coil(
        relay.pins[Relay::COIL_B],
        relay.inductance.si.get(),
        relay.coil_resistance.si.get(),
    )
}

/// One watch per polarity of the coil current, read across the coil resistance from `coil_a`
/// to internal node `x`, which carries the inductor's current exactly. Each rises above
/// pull-in and falls at drop-out or below.
pub(crate) fn watches(relay: &Relay, x: Node) -> Vec<Watch> {
    let g = 1.0 / relay.coil_resistance.si.get();
    let a = Node::from(relay.pins[Relay::COIL_A]);
    let current = |sign: f64, offset: f64| Signal {
        terms: vec![(a, sign * g), (x, -sign * g)],
        offset,
    };
    let (pull_in, drop_out) = (
        relay.pull_in_current.si.get(),
        relay.drop_out_current.si.get(),
    );
    [1.0, -1.0]
        .map(|sign| Watch {
            rise: current(sign, pull_in),
            fall: current(sign, drop_out),
            gate: None,
            guaranteed: None,
        })
        .to_vec()
}

pub(crate) fn stamp(relay: &Relay, state: State, stamp: &mut Stamp<'_>) {
    let pin = |k: usize| relay.pins[k];
    element::stamp_coil(stamp, pin(Relay::COIL_A), coil(relay));
    let on = 1.0 / relay.on_resistance.si.get();
    let off = match stamp.conditions.history {
        History::Leaky => 0.0,
        _ => 1.0 / relay.off_resistance.si.get(),
    };
    let (no, nc) = match state.contact {
        Contact::Closed => (on, off),
        Contact::Open => (off, on),
    };
    stamp.conductance(pin(Relay::COM), pin(Relay::NO), no);
    stamp.conductance(pin(Relay::COM), pin(Relay::NC), nc);
}

/// Closed while either polarity's watch is high. Level-sensitive.
pub(crate) fn react(levels: &[bool]) -> State {
    let contact = if levels.iter().any(|&high| high) {
        Contact::Closed
    } else {
        Contact::Open
    };
    State { contact }
}

/// Ampere from `com` into `no` and into `nc`, whose contact sits `volts` under `com`, as
/// [`stamp`] stamps each. The open one passes only its leakage.
pub(crate) fn contact_current(relay: &Relay, state: State, pin: usize, volts: f64) -> f64 {
    let closed = match state.contact {
        Contact::Closed => Relay::NO,
        Contact::Open => Relay::NC,
    };
    let resistance = if pin == closed {
        &relay.on_resistance
    } else {
        &relay.off_resistance
    };
    volts / resistance.si.get()
}

pub(crate) fn levels(state: State) -> [Level; 1] {
    [Level::from_bool(state.contact == Contact::Closed)]
}

/// A coil and an SPDT contact. The coil is `coil_a` through `coil_resistance`, then
/// `inductance` to `coil_b`, as an `Inductor`. `com` meets `no` through `on_resistance` while
/// the contact is closed, and `nc` while it is open. Each other pair takes `off_resistance`. The
/// contact closes when the coil current's magnitude rises above `pull_in_current` and opens when
/// it falls to `drop_out_current` or below.
#[derive(Clone, Debug, PartialEq)]
pub struct Relay {
    /// Nets of pins `coil_a`, `coil_b`, `com`, `no`, `nc`.
    pub pins: [NetId; 5],
    /// Henry, greater than 0.
    pub inductance: Value,
    /// Ohm, greater than 0.
    pub coil_resistance: Value,
    /// Ampere, greater than 0 and above `drop_out_current`.
    pub pull_in_current: Value,
    /// Ampere, greater than 0.
    pub drop_out_current: Value,
    /// Ohm, greater than 0.
    pub on_resistance: Value,
    /// Ohm, greater than 0.
    pub off_resistance: Value,
    /// Ampere on the coil. `None` when the part states no coil-current rating.
    pub max_current: Option<Rating>,
    /// Watt on the coil. `None` when the part states no coil-power rating.
    pub max_power: Option<Rating>,
    /// Ampere through the closed contact. `None` when the part states no contact current.
    pub max_contact_current: Option<Rating>,
    /// Volt either way between `com` and an open contact. `None` when the part states no contact
    /// voltage.
    pub max_contact_voltage: Option<Value>,
}

impl Relay {
    pub const PINS: [&'static str; 5] = ["coil_a", "coil_b", "com", "no", "nc"];
    pub const COIL_A: usize = 0;
    pub const COIL_B: usize = 1;
    pub const COM: usize = 2;
    pub const NO: usize = 3;
    pub const NC: usize = 4;
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireRelay {
    pub(crate) name: String,
    pins: PinMap,
    inductance: WireValue,
    coil_resistance: WireValue,
    pull_in_current: WireValue,
    drop_out_current: WireValue,
    on_resistance: WireValue,
    off_resistance: WireValue,
    #[serde(default)]
    ratings: WireRelayRatings,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct WireRelayRatings {
    #[serde(default)]
    current: Option<WireRating>,
    #[serde(default)]
    power: Option<WireRating>,
    #[serde(default)]
    contact_current: Option<WireRating>,
    #[serde(default)]
    contact_voltage: Option<WireValue>,
}

pub(crate) fn resolve_relay(ctx: ParseCtx<'_>, wire: WireRelay) -> Option<Relay> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Relay::PINS, &wire.pins.0, nets, out);
    let mut positive =
        |field: &'static str, unit, value| resolve_value(part_ref, field, unit, true, value, out);
    let inductance = positive("inductance", "H", wire.inductance);
    let coil_resistance = positive("coil_resistance", "ohm", wire.coil_resistance);
    let pull_in_current = positive("pull_in_current", AMPERE, wire.pull_in_current);
    let drop_out_current = positive("drop_out_current", AMPERE, wire.drop_out_current);
    let on_resistance = positive("on_resistance", "ohm", wire.on_resistance);
    let off_resistance = positive("off_resistance", "ohm", wire.off_resistance);
    let max_current = resolve_rating(
        part_ref,
        "ratings.current",
        AMPERE,
        wire.ratings.current,
        out,
    );
    let max_power = resolve_rating(part_ref, "ratings.power", "W", wire.ratings.power, out);
    let max_contact_current = resolve_rating(
        part_ref,
        "ratings.contact_current",
        AMPERE,
        wire.ratings.contact_current,
        out,
    );
    let max_contact_voltage = resolve_limit(
        part_ref,
        "ratings.contact_voltage",
        "V",
        wire.ratings.contact_voltage,
        out,
    );
    if let (Some(pull), Some(drop)) = (&pull_in_current, &drop_out_current)
        && drop.si.get() >= pull.si.get()
    {
        out.push(Diagnostic::NetlistValue {
            part: part_ref.clone(),
            field: "drop_out_current".into(),
            value: drop.si.get(),
            rule: ValueRule::Hysteresis,
        });
        return None;
    }
    Some(Relay {
        pins: pins?,
        inductance: inductance?,
        coil_resistance: coil_resistance?,
        pull_in_current: pull_in_current?,
        drop_out_current: drop_out_current?,
        on_resistance: on_resistance?,
        off_resistance: off_resistance?,
        max_current: max_current?,
        max_power: max_power?,
        max_contact_current: max_contact_current?,
        max_contact_voltage: max_contact_voltage?,
    })
}

impl Kind for Relay {
    fn pins(&self) -> &[NetId] {
        &self.pins
    }
    fn unknowns(&self) -> Unknowns {
        Unknowns {
            internal_nodes: 1,
            branches: 1,
            ..Unknowns::default()
        }
    }
    fn charges(&self) -> Vec<OwnedCapacitor> {
        Vec::new()
    }
    fn inductors(&self) -> Vec<OwnedInductor> {
        vec![coil(self)]
    }
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        crate::chip::stamp(crate::chip::Passive::Relay(self), *stamp.chip(), stamp);
    }
    fn reads_iterate(&self) -> bool {
        false
    }
    fn initial(&self, _out: &mut [f64]) {}
    fn update(&self, _probe: &Probe<'_>, _prior: &[f64], _next: &mut [f64]) -> Update {
        Update::default()
    }
    /// Its coil's ends, and `com` to `no` and to `nc` in either state.
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        &[
            (Relay::COIL_A, Relay::COIL_B),
            (Relay::COM, Relay::NO),
            (Relay::COM, Relay::NC),
        ]
    }
    /// Its coil's.
    fn quantities(&self) -> &'static [Quantity] {
        TWO_PIN
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        (
            self.max_current
                .as_ref()
                .map(|rating| (Quantity::I, rating)),
            self.max_power.as_ref(),
        )
    }
    fn observe(&self, probe: &Probe<'_>, _at: Time, _side: Side) -> Option<Observed> {
        let coil = [self.pins[Relay::COIL_A], self.pins[Relay::COIL_B]];
        Some(Observed::two_pin(coil, probe.branch(0), probe))
    }
    /// `com` meets `no` and `nc` the way a switch meets its pins. The coil does not.
    fn conduction(&self) -> Conduction {
        Conduction::Contacts(&[(Relay::COM, Relay::NO), (Relay::COM, Relay::NC)])
    }
}

#[cfg(test)]
mod tests {
    use crate::logic::Level;
    use crate::name::Ref;
    use crate::run_folder::Results;

    const MS: u64 = 1_000_000_000;
    const PULL_IN: f64 = 0.05357142857142857;
    const DROP_OUT: f64 = 0.007142857142857143;

    /// A relay `k1` with a 70 ohm coil of `henry` from `vin` to `gnd`, `com` on `com`, `no`
    /// and `nc` each to `gnd` through 1 kohm, and `vin` taking each `(t_ps, volts)` from 0 V.
    fn run(
        henry: f64,
        com_volts: f64,
        levels: &[(u64, f64)],
        stop_ps: u64,
        step_ps: u64,
    ) -> Results {
        let value = |v: f64, unit: &str| format!(r#"{{ "value": {v:?}, "unit": "{unit}" }}"#);
        let events: Vec<String> = levels
            .iter()
            .map(|&(at, volts)| format!(r#"{{ "t_ps": {at}, "level": {} }}"#, value(volts, "V")))
            .collect();
        let resistor = |name: &str, a: &str| {
            format!(
                r#"{{ "name": "{name}", "kind": "resistor", "pins": {{ "a": "{a}", "b": "gnd" }},
                  "resistance": {}, "ratings": {{ "power": null }} }}"#,
                value(1000.0, "ohm")
            )
        };
        let json = format!(
            r#"{{
              "version": 1,
              "seed": 0,
              "analysis": {{ "transient": {{ "stop_ps": {stop_ps}, "max_step_ps": {step_ps}, "grid_ps": {step_ps} }} }},
              "ground": "gnd",
              "nets": ["gnd", "vin", "com", "no", "nc"],
              "parts": [
                {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "com", "n": "gnd" }},
                  "voltage": {} }},
                {{ "name": "v2", "kind": "voltage_source", "pins": {{ "p": "vin", "n": "gnd" }},
                  "voltage": {{ "kind": "steps", "initial": {}, "events": [{}] }} }},
                {{ "name": "k1", "kind": "relay",
                  "pins": {{ "coil_a": "vin", "coil_b": "gnd", "com": "com", "no": "no", "nc": "nc" }},
                  "inductance": {}, "coil_resistance": {}, "pull_in_current": {},
                  "drop_out_current": {}, "on_resistance": {}, "off_resistance": {} }},
                {}, {}
              ]
            }}"#,
            value(com_volts, "V"),
            value(0.0, "V"),
            events.join(", "),
            value(henry, "H"),
            value(70.0, "ohm"),
            value(PULL_IN, "A"),
            value(DROP_OUT, "A"),
            value(0.1, "ohm"),
            value(1e8, "ohm"),
            resistor("rno", "no"),
            resistor("rnc", "nc"),
        );
        let netlist = crate::netlist::parse(json.as_bytes()).expect("the netlist parses");
        let results = crate::simulate(&netlist);
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        results
    }

    /// Each change of the contact, in time order.
    fn contact_edges(results: &Results) -> Vec<(u64, Level)> {
        let logic = results.trace().unwrap().logic().unwrap();
        let signal: Ref = "#k1.logic.contact".parse().unwrap();
        let index = logic.signals().iter().position(|s| *s == signal).unwrap();
        logic
            .changes()
            .iter()
            .filter(|change| change.signal == index)
            .map(|change| (change.at.as_ps(), change.level))
            .collect()
    }

    fn column<'r>(results: &'r Results, reference: &str) -> &'r [f64] {
        let trace = results.trace().unwrap();
        let reference: Ref = reference.parse().unwrap();
        let index = trace
            .columns()
            .iter()
            .position(|r| *r == reference)
            .unwrap();
        trace.column(index)
    }

    fn row(results: &Results, t_ps: u64) -> usize {
        let trace = results.trace().unwrap();
        trace.time().iter().position(|t| t.as_ps() == t_ps).unwrap()
    }

    /// Picoseconds after a step at which a coil current heading from `from` to `to` with time
    /// constant `tau` crosses `level`.
    fn crossing(tau: f64, from: f64, to: f64, level: f64) -> f64 {
        tau * libm::log((from - to) / (level - to)) * 1e12
    }

    /// A 1 mH coil behind 70 ohm, a 14 us time constant, settles inside each 1 ms level. The
    /// contact closes at the located crossing of pull-in and opens at the crossing of drop-out,
    /// for a current of either sign, once each, with no travel time and no bounce. Levels between
    /// the two keep the contact as it was, and `no` or `nc` carries the supply at once.
    #[test]
    fn the_contact_moves_at_the_pull_in_and_drop_out_crossings() {
        let volts = [3.0, 4.0, 1.0, 0.4, 3.0, -4.0, -1.0, 0.0];
        let levels: Vec<(u64, f64)> = (1..).map(|k| k * MS).zip(volts).collect();
        let results = run(1e-3, 5.0, &levels, 9 * MS, 10_000_000);
        let tau = 1e-3 / 70.0;
        let amps = |k: usize| volts[k] / 70.0;
        let want = [
            (2, crossing(tau, amps(0), amps(1), PULL_IN), Level::High),
            (4, crossing(tau, amps(2), amps(3), DROP_OUT), Level::Low),
            (6, crossing(tau, amps(4), amps(5), -PULL_IN), Level::High),
            (8, crossing(tau, amps(6), 0.0, -DROP_OUT), Level::Low),
        ];
        let got = contact_edges(&results);
        assert_eq!(got.len(), want.len(), "{got:?}");
        for (&(at, level), (step, after, want_level)) in got.iter().zip(want) {
            let want_at = (step * MS) as f64 + after;
            assert_eq!(level, want_level, "{got:?}");
            assert!(
                (at as f64 - want_at).abs() <= 1e-3 * tau * 1e12,
                "{at} ps vs the closed form's {want_at} ps"
            );
        }
        // 5 V across 0.1 ohm and 1 kohm.
        let closed = 5.0 * 1000.0 / 1000.1;
        let (no, nc) = (column(&results, "#net.no"), column(&results, "#net.nc"));
        for (t_us, want_no, want_nc) in [
            (1_500, 0.0, closed),
            (2_500, closed, 0.0),
            (3_500, closed, 0.0),
            (4_500, 0.0, closed),
            (6_500, closed, 0.0),
            (8_500, 0.0, closed),
        ] {
            let k = row(&results, t_us * 1_000_000);
            assert!((no[k] - want_no).abs() < 1e-3, "no at {t_us} us: {}", no[k]);
            assert!((nc[k] - want_nc).abs() < 1e-3, "nc at {t_us} us: {}", nc[k]);
        }
    }

    /// 5 V onto 0.505 H behind 70 ohm at 1 ms, then 0 V at 30 ms. The coil current rises and
    /// falls with L/R = 7.2 ms, every row within 1e-4 of its swing of the closed form, and the
    /// contact closes and opens where that current crosses pull-in and drop-out.
    #[test]
    fn the_coil_current_rises_with_its_l_over_r_and_moves_the_contact() {
        let (tau, top, on, off) = (0.505 / 70.0, 5.0 / 70.0, 1e9, 30e9);
        let rise = |ps: f64| top * (1.0 - libm::exp(-(ps - on) * 1e-12 / tau));
        let closed_form = |ps: f64| {
            if ps <= on {
                0.0
            } else if ps <= off {
                rise(ps)
            } else {
                rise(off) * libm::exp(-(ps - off) * 1e-12 / tau)
            }
        };
        let results = run(0.505, 0.0, &[(MS, 5.0), (30 * MS, 0.0)], 50 * MS, MS);
        let trace = results.trace().unwrap();
        let current = column(&results, "#k1.i");
        let swing = current.iter().copied().fold(f64::NEG_INFINITY, f64::max)
            - current.iter().copied().fold(f64::INFINITY, f64::min);
        let worst = trace
            .time()
            .iter()
            .zip(current)
            .map(|(at, i)| (i - closed_form(at.as_ps() as f64)).abs() / swing)
            .fold(0.0f64, f64::max);
        assert!(worst <= 1e-4, "{worst:e} of the swing");
        let want = [
            on + crossing(tau, 0.0, top, PULL_IN),
            off + crossing(tau, rise(off), 0.0, DROP_OUT),
        ];
        let got = contact_edges(&results);
        assert_eq!(got.len(), 2, "{got:?}");
        for (&(at, _), want) in got.iter().zip(want) {
            assert!(
                (at as f64 - want).abs() <= 1e-3 * tau * 1e12,
                "{at} ps vs {want} ps"
            );
        }
    }
}
