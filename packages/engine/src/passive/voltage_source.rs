use crate::netlist::Rating;
use crate::netlist::json::WireRating;
use orbe_model::Time;
use serde::Deserialize;

use crate::chip::{sigmoid, softplus};
use crate::diagnostic::{Diagnostic, SupplyLoad};
use crate::element::{Observed, OwnedCapacitor, OwnedInductor, StoreEnd, TWO_PIN, Update};
use crate::mna::{Node, Probe, Stamp, Unknowns};
use crate::name::Quantity;
use crate::name::{Name, Ref};
use crate::netlist::json::waveform::{VOLT, VOLTAGE, WireWaveform, resolve_waveform};
use crate::netlist::json::{
    ParseCtx, PinMap, WireValue, resolve_limit, resolve_pins, resolve_rating,
};
use crate::netlist::{
    Conduction, Kind, LevelField, NetId, Schedule, Serial, SerialField, Value, Waveform,
};
use crate::newton::{RELTOL, Side, VNTOL, current_settled};

use super::Capacitor;
use super::capacitor::stamp_capacitor;

/// Voltage source, with an optional series resistance. With none, `V(p) - V(n) = voltage`.
/// With one, `V(p) - V(n) = voltage + series_resistance * i`, where `i` enters `p` and leaves `n`.
/// Only parse builds one, so `p` and `n` are on two nets.
#[derive(Clone, Debug, PartialEq)]
pub struct VoltageSource {
    /// Nets of pins `p`, `n`.
    pub pins: [NetId; 2],
    /// Volt. Any finite value.
    pub voltage: Waveform,
    /// Ohm, greater than 0. Output/series resistance in series with `voltage`. `None` is an ideal
    /// voltage source.
    pub series_resistance: Option<Value>,
    /// Ampere, greater than 0. The current out of `p` that the source holds under a heavier load,
    /// while its voltage falls, as a USB port's power switch does. `None` gives any current.
    pub current_limit: Option<Value>,
    /// Farad, greater than 0. The limit takes time to act: the current past it first charges this
    /// capacitance, and the source's voltage falls by the charge over it. `None` acts at once.
    pub limit_capacitance: Option<Value>,
    /// The capacitor across `p` and `n` that the supply holds inside. Its current is not the
    /// source's, so no quantity or rating counts it.
    pub output_capacitor: Option<Capacitor>,
    /// Ampere, greater than 0: the most the supply delivers, which bounds `i`. `None` when the
    /// part has no `ratings` object or its `current` is `null`.
    pub max_current: Option<Rating>,
}

impl VoltageSource {
    pub const PINS: [&'static str; 2] = ["p", "n"];

    /// The branch whose current the limit holds, after the capacitors'.
    fn limit_branch(&self) -> usize {
        usize::from(self.output_capacitor.is_some()) + usize::from(self.limit_capacitance.is_some())
    }

    /// The branch that carries all of `i`: the limit's and what `limit_capacitance` takes.
    fn branch(&self) -> usize {
        self.limit_branch() + usize::from(self.limit_capacitance.is_some())
    }

    /// `limit_capacitance`, from the node between the source and its limit to `n`. It reads 0 V
    /// there until the limit acts, where one at `p` would read the rounding of the source's volts.
    fn lag(&self) -> Option<OwnedCapacitor> {
        let k = usize::from(self.output_capacitor.is_some());
        (self.limit_capacitance.as_ref()).map(|farad| OwnedCapacitor {
            k,
            ends: [StoreEnd::Internal(k), StoreEnd::Net(self.pins[1])],
            farad: farad.si.get(),
        })
    }

    /// How far `V(p) - V(n)` sits over `voltage` at `i` into `p`, and its slope in ohm.
    fn rise(&self, i: f64) -> (f64, f64) {
        let rs = self.series_resistance.as_ref().map_or(0.0, |r| r.si.get());
        let Some(limit) = &self.current_limit else {
            return (rs * i, rs);
        };
        let limit = limit.si.get();
        let knee = LIMIT_KNEE * limit;
        let slope = LIMIT_VOLTS / limit;
        let over = (-i - limit) / knee;
        (
            rs * i - slope * knee * softplus(over),
            rs + slope * sigmoid(over),
        )
    }
}

/// What the current `i` into `p` does to a source that is to hold `level` and holds `v`.
pub(crate) fn supply_load(level: f64, v: f64, i: f64) -> SupplyLoad {
    if i > 0.0 {
        SupplyLoad::PushedBack
    } else if v > level * (1.0 - SUPPLY_SAG) {
        SupplyLoad::Holds
    } else {
        SupplyLoad::AtLimit
    }
}

/// How far a supply's voltage falls before it is too low, as a share of it: USB 2.0, Table 7-7,
/// lets a high-power port's 5 V fall to 4.75 V.
const SUPPLY_SAG: f64 = 0.05;
/// The current limit's knee, as a share of the limit.
const LIMIT_KNEE: f64 = 1e-3;
/// Volt. The source's voltage falls by this for each further limit's worth of current, so a short
/// across 5 V draws 1% over the limit.
const LIMIT_VOLTS: f64 = 500.0;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireVoltageSource {
    pub(crate) name: String,
    pins: PinMap,
    voltage: WireWaveform,
    /// Absent on an ideal voltage source.
    #[serde(default)]
    series_resistance: Option<WireValue>,
    /// Absent on a source that gives any current.
    #[serde(default)]
    current_limit: Option<WireValue>,
    #[serde(default)]
    limit_capacitance: Option<WireValue>,
    #[serde(default)]
    output_capacitor: Option<WireOutputCapacitor>,
    /// Optional, so a source written before sources had ratings keeps its meaning.
    #[serde(default)]
    ratings: Option<WireVoltageSourceRatings>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireOutputCapacitor {
    capacitance: WireValue,
    series_resistance: WireValue,
}

/// The key is required, and `null` leaves the source unrated.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireVoltageSourceRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    current: Option<WireRating>,
}

pub(crate) fn resolve_voltage_source(
    ctx: ParseCtx<'_>,
    wire: WireVoltageSource,
) -> Option<VoltageSource> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let WireVoltageSource {
        pins,
        voltage,
        series_resistance,
        current_limit,
        limit_capacitance,
        output_capacitor,
        ratings,
        ..
    } = wire;

    let pins = resolve_pins(name, VoltageSource::PINS, &pins.0, nets, out).and_then(|pins| {
        if pins[0] != pins[1] {
            return Some(pins);
        }
        // Both pins on one net make the source's branch row zero, which no solve can take.
        let (net, _) = nets
            .iter()
            .find(|&(_, &id)| id == pins[0])
            .expect("a resolved pin's net is named");
        out.push(Diagnostic::NetShort {
            part: part_ref.clone(),
            net: Ref::Net(Name::new(net).expect("a resolved net name")),
        });
        None
    });
    let voltage = resolve_waveform(part_ref, &VOLTAGE, voltage, out);
    let mut positive =
        |field: &'static str, unit, value| resolve_limit(part_ref, field, unit, value, out);
    let series_resistance = positive("series_resistance", "ohm", series_resistance);
    let current_limit = positive("current_limit", "A", current_limit);
    let limit_capacitance = positive("limit_capacitance", "F", limit_capacitance);
    let (farad, esr) = output_capacitor.map_or((None, None), |capacitor| {
        (
            Some(capacitor.capacitance),
            Some(capacitor.series_resistance),
        )
    });
    let farad = positive("output_capacitor.capacitance", "F", farad);
    let esr = positive("output_capacitor.series_resistance", "ohm", esr);
    let max_current = match ratings {
        None => Some(None),
        Some(ratings) => resolve_rating(part_ref, "ratings.current", "A", ratings.current, out),
    };
    let (pins, esr) = (pins?, esr?);
    Some(VoltageSource {
        pins,
        voltage: voltage?,
        series_resistance: series_resistance?,
        current_limit: current_limit?,
        limit_capacitance: limit_capacitance?,
        output_capacitor: farad?.map(|capacitance| Capacitor {
            pins,
            capacitance,
            initial: None,
            reverse_voltage: None,
            series_resistance: esr,
        }),
        max_current: max_current?,
    })
}

impl Kind for VoltageSource {
    fn pins(&self) -> &[NetId] {
        &self.pins
    }
    fn unknowns(&self) -> Unknowns {
        Unknowns {
            internal_nodes: self.limit_branch(),
            branches: 1 + self.branch(),
            shared: usize::from(self.limit_capacitance.is_some()),
            ..Unknowns::default()
        }
    }
    fn charges(&self) -> Vec<OwnedCapacitor> {
        let mut charges = (self.output_capacitor.as_ref()).map_or_else(Vec::new, Kind::charges);
        charges.extend(self.lag());
        charges
    }
    fn inductors(&self) -> Vec<OwnedInductor> {
        Vec::new()
    }
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        if let Some(capacitor) = &self.output_capacitor {
            capacitor.stamp(stamp);
        }
        let volts = stamp.conditions.level(&self.voltage);
        let volts = volts * stamp.conditions.source_scale;
        let [p, n] = self.pins.map(Node::from);
        let branch = self.limit_branch();
        // The limit runs from the source's far end to `n`. One that acts at once is the source.
        let (from, volts) = match self.lag() {
            None => (p, volts),
            Some(lag) => {
                let inner = stamp.internal(lag.k);
                stamp_capacitor(stamp, lag.k, lag.ends, lag.farad, None);
                stamp.branch_current(p, inner, self.branch());
                stamp.branch_row(p, inner, self.branch(), 0.0, 1.0, volts);
                (inner, 0.0)
            }
        };
        // A straight line has no use for the last current, which a linear circuit may lack.
        let i = match self.current_limit {
            None => 0.0,
            Some(_) => stamp.prior().branch(branch),
        };
        let (rise, ohm) = self.rise(i);
        stamp.branch_current(from, n, branch);
        stamp.branch_row(from, n, branch, -ohm, 1.0, volts + (rise - ohm * i));
    }
    fn reads_iterate(&self) -> bool {
        self.current_limit.is_some()
    }
    fn initial(&self, _out: &mut [f64]) {}
    /// A step whose current crossed the limit's knee left the line it was solved on. The check of
    /// how far the current moved sees that, but for a current shared with `limit_capacitance`,
    /// whose law is checked here.
    fn update(&self, probe: &Probe<'_>, _prior: &[f64], _next: &mut [f64]) -> Update {
        let Some(lag) = self.lag() else {
            return Update::default();
        };
        let volts = probe.internal(lag.k) - probe.v(self.pins[1]);
        let (rise, _) = self.rise(probe.branch(self.limit_branch()));
        Update {
            limited: false,
            mismatch: (volts - rise).abs() / (RELTOL * volts.abs().max(rise.abs()) + VNTOL),
            settled: false,
        }
    }
    fn stamp_settled(
        &self,
        before: &Probe<'_>,
        after: &Probe<'_>,
        _prior: &[f64],
        _next: &[f64],
    ) -> bool {
        let [old, new] = [before, after].map(|probe| probe.branch(self.limit_branch()));
        // Under the limit the law is a straight line, so the stamp stands however far the current
        // moved.
        let ((was, slope), (now, ohm)) = (self.rise(old), self.rise(new));
        current_settled(old, new)
            || (now - (was + slope * (new - old))).abs() <= 1e-12 * now.abs() + 1e-14
                && (ohm - slope).abs() <= 1e-12 * ohm.abs().max(slope.abs()) + 1e-12
    }
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        &[(0, 1)]
    }
    fn quantities(&self) -> &'static [Quantity] {
        TWO_PIN
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        (self.max_current.as_ref().map(|v| (Quantity::I, v)), None)
    }
    fn observe(&self, probe: &Probe<'_>, _at: Time, _side: Side) -> Option<Observed> {
        Some(Observed::two_pin(
            self.pins,
            probe.branch(self.branch()),
            probe,
        ))
    }
    fn conduction(&self) -> Conduction {
        Conduction::Fixes
    }
    fn next_change_after(&self, at: Time) -> Option<Time> {
        self.voltage.next_change_after(at)
    }
    fn level(&self, field: &str) -> Option<LevelField<'_>> {
        if field != "voltage" {
            return None;
        }
        let schedule = self.voltage.as_steps()?;
        Some(LevelField {
            schedule,
            field: "voltage",
            unit: VOLT,
        })
    }
    fn level_mut(&mut self, field: &str) -> Option<&mut Schedule<Value>> {
        (field == "voltage")
            .then(|| self.voltage.steps_mut())
            .flatten()
    }
    fn has_level(&self) -> bool {
        self.voltage.as_steps().is_some()
    }
    fn serial(&self) -> Option<SerialField<'_>> {
        let waveform = self.voltage.as_serial()?;
        Some(SerialField {
            waveform,
            field: "voltage",
        })
    }
    fn serial_mut(&mut self) -> Option<&mut Serial> {
        self.voltage.serial_mut()
    }
}

#[cfg(test)]
mod series_resistance {
    use crate::diagnostic::{Diagnostic, ValueRule};
    use crate::name::Ref;
    use crate::run_folder::Results;

    fn op_of(json: &str) -> Results {
        let netlist = crate::netlist::parse(json.as_bytes()).expect("the netlist parses");
        let results = crate::simulate(&netlist);
        assert!(
            results.observations().op().is_some(),
            "{:?}",
            results.diagnostics()
        );
        results
    }

    fn quantity(results: &Results, reference: &str) -> f64 {
        let op = results.observations().op().expect("an operating point");
        op.values[&reference.parse::<Ref>().unwrap()].get()
    }

    #[test]
    fn series_resistance_divides_voltage_when_sourcing_and_sinking() {
        // Source 5 V behind 300 ohm into a 700 ohm load to ground: V(out) = 3.5 V, i = -5 mA.
        let sourcing = op_of(
            r#"{
              "version": 1,
              "seed": 0,
              "analysis": { "op": {} },
              "ground": "gnd",
              "nets": ["gnd", "out"],
              "parts": [
                { "name": "v1", "kind": "voltage_source", "pins": { "p": "out", "n": "gnd" },
                  "voltage": { "value": 5.0, "unit": "V" },
                  "series_resistance": { "value": 300.0, "unit": "ohm" } },
                { "name": "rl", "kind": "resistor", "pins": { "a": "out", "b": "gnd" },
                  "resistance": { "value": 700.0, "unit": "ohm" },
                  "ratings": { "power": null } }
              ]
            }"#,
        );
        let v_out = quantity(&sourcing, "#net.out");
        let i_v1 = quantity(&sourcing, "#v1.i");
        let v_v1 = quantity(&sourcing, "#v1.v");
        let p_v1 = quantity(&sourcing, "#v1.p");
        // Node gmin (1e-12 S) shunts `out` by 3.5 V * 1e-12 S * (300 || 700) = 7.35e-10 V.
        assert!((v_out - 3.5).abs() < 1e-8, "v_out={v_out}");
        assert!((v_v1 - 3.5).abs() < 1e-8, "v_v1={v_v1}");
        assert!((i_v1 + 0.005).abs() < 1e-10, "i_v1={i_v1}");
        assert!((p_v1 - v_v1 * i_v1).abs() < 1e-14, "p_v1={p_v1}");

        // Rail-referenced 0 V source (like an idle-high DTR from VCC) behind 300 ohm pulled
        // through 100 ohm to ground: V(dtr) = 5 * 100 / 400 = 1.25 V, i = -12.5 mA.
        let rail_ref = op_of(
            r#"{
              "version": 1,
              "seed": 0,
              "analysis": { "op": {} },
              "ground": "gnd",
              "nets": ["gnd", "vcc", "dtr"],
              "parts": [
                { "name": "vcc", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
                  "voltage": { "value": 5.0, "unit": "V" } },
                { "name": "dtr", "kind": "voltage_source", "pins": { "p": "dtr", "n": "vcc" },
                  "voltage": { "kind": "steps", "initial": { "value": 0.0, "unit": "V" }, "events": [] },
                  "series_resistance": { "value": 300.0, "unit": "ohm" } },
                { "name": "rl", "kind": "resistor", "pins": { "a": "dtr", "b": "gnd" },
                  "resistance": { "value": 100.0, "unit": "ohm" },
                  "ratings": { "power": null } }
              ]
            }"#,
        );
        let v_dtr = quantity(&rail_ref, "#net.dtr");
        let i_dtr = quantity(&rail_ref, "#dtr.i");
        assert!((v_dtr - 1.25).abs() < 1e-8, "v_dtr={v_dtr}");
        assert!((i_dtr + 0.0125).abs() < 1e-10, "i_dtr={i_dtr}");

        // Sinking: 0 V source behind 300 ohm pulled up to 5 V via 700 ohm -> V(out) = 1.5 V, i = +5 mA.
        let sinking = op_of(
            r#"{
              "version": 1,
              "seed": 0,
              "analysis": { "op": {} },
              "ground": "gnd",
              "nets": ["gnd", "vcc", "out"],
              "parts": [
                { "name": "vcc", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
                  "voltage": { "value": 5.0, "unit": "V" } },
                { "name": "v1", "kind": "voltage_source", "pins": { "p": "out", "n": "gnd" },
                  "voltage": { "value": 0.0, "unit": "V" },
                  "series_resistance": { "value": 300.0, "unit": "ohm" } },
                { "name": "ru", "kind": "resistor", "pins": { "a": "vcc", "b": "out" },
                  "resistance": { "value": 700.0, "unit": "ohm" },
                  "ratings": { "power": null } }
              ]
            }"#,
        );
        let v_sink = quantity(&sinking, "#net.out");
        let i_sink = quantity(&sinking, "#v1.i");
        assert!((v_sink - 1.5).abs() < 1e-8, "v_sink={v_sink}");
        assert!((i_sink - 0.005).abs() < 1e-10, "i_sink={i_sink}");
    }

    #[test]
    fn series_resistance_sets_the_rc_time_constant_in_transient() {
        // 5 V behind 300 ohm into 100 nF (tau = 30 us), stepping from 0 V to 5 V at t = 1 us.
        let json = r#"{
          "version": 1,
          "seed": 0,
          "analysis": { "transient": { "stop_ps": 61000000, "max_step_ps": 1000000, "grid_ps": 1000000 } },
          "ground": "gnd",
          "nets": ["gnd", "out"],
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "out", "n": "gnd" },
              "voltage": {
                "kind": "steps",
                "initial": { "value": 0.0, "unit": "V" },
                "events": [{ "t_ps": 1000000, "level": { "value": 5.0, "unit": "V" } }]
              },
              "series_resistance": { "value": 300.0, "unit": "ohm" } },
            { "name": "c1", "kind": "capacitor", "pins": { "a": "out", "b": "gnd" },
              "capacitance": { "value": 1e-7, "unit": "F" },
              "initial": null }
          ]
        }"#;
        let netlist = crate::netlist::parse(json.as_bytes()).expect("the netlist parses");
        let results = crate::simulate(&netlist);
        let trace = results.trace().expect("a transient trace");
        let target = "#net.out".parse::<Ref>().unwrap();
        let col = trace
            .columns()
            .iter()
            .position(|c| c == &target)
            .expect("net column");
        // At t = 31 us (1 tau = 30 us after the step), V(out) = 5 * (1 - 1/e).
        let row = trace
            .time()
            .iter()
            .position(|t| t.as_ps() == 31_000_000)
            .expect("row at 31 us");
        let got = trace.column(col)[row];
        let want = 5.0 * (1.0 - libm::exp(-1.0));
        assert!(
            (got - want).abs() < 1e-4,
            "at 1 tau: got {got} V against {want} V"
        );
    }

    #[test]
    fn non_positive_or_wrong_unit_series_resistance_is_refused() {
        let zero = r#"{
          "version": 1,
          "seed": 0,
          "analysis": { "op": {} },
          "ground": "gnd",
          "nets": ["gnd", "a"],
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "a", "n": "gnd" },
              "voltage": { "value": 5.0, "unit": "V" },
              "series_resistance": { "value": 0.0, "unit": "ohm" } }
          ]
        }"#;
        let err = crate::netlist::parse(zero.as_bytes()).unwrap_err();
        assert!(
            matches!(
                err.as_slice(),
                [Diagnostic::NetlistValue {
                    field,
                    rule: ValueRule::Positive,
                    ..
                }] if field == "series_resistance"
            ),
            "{err:?}"
        );

        let wrong_unit = r#"{
          "version": 1,
          "seed": 0,
          "analysis": { "op": {} },
          "ground": "gnd",
          "nets": ["gnd", "a"],
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "a", "n": "gnd" },
              "voltage": { "value": 5.0, "unit": "V" },
              "series_resistance": { "value": 300.0, "unit": "V" } }
          ]
        }"#;
        let err = crate::netlist::parse(wrong_unit.as_bytes()).unwrap_err();
        assert!(
            matches!(
                err.as_slice(),
                [Diagnostic::NetlistUnit { field, .. }] if field == "series_resistance"
            ),
            "{err:?}"
        );
    }
}
