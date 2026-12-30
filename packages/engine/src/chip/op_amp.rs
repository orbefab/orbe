use crate::netlist::Rating;
use orbe_model::Time;
use serde::Deserialize;

use crate::diagnostic::ValueRule;
use crate::element::{Observed, OwnedCapacitor, OwnedInductor, StoreEnd, Update};
use crate::mna::{Node, Probe, Stamp, Unknowns};
use crate::name::Quantity;
use crate::netlist::json::{
    ParseCtx, PinMap, WireValue, bounded, resolve_limit, resolve_pins, resolve_value,
};
use crate::netlist::{Conduction, Kind, NetId, Value};
use crate::newton::{RELTOL, Side, VNTOL};

use super::{sigmoid, softplus};
use crate::passive::capacitor::stamp_capacitor;

/// The integrator's capacitance, farad. The slew current and the transconductance scale with
/// it, so its size moves no answer. It is large enough that Newton's current floor stays far
/// below its truncation tolerance at a 10 ms step.
const C_INT: f64 = 1e-9;
/// How far past each rail the integrator may run before its clamp, volt.
const OVERRUN: f64 = 0.1;
const CLAMP_KNEE: f64 = 0.01;
/// The clamp's conductance per farad of `C_INT`, so its time constant does not move with it.
const CLAMP_SIEMENS: f64 = 1e7;
/// The output's swing knee, volt.
const SWING_KNEE: f64 = 1e-3;
/// The current limit's knee as a share of the limit.
const LIMIT_FRACTION: f64 = 1e-3;
/// The current limit's slope past its knee times the limit, volt.
const LIMIT_HEADROOM: f64 = 500.0;
/// The output current over which the supply share moves from `gnd` to `vcc`, ampere.
const SPLIT_A: f64 = 1e-6;
/// The bias current turns off above `vcc` less this, volt. A constant of the law, not
/// `input_headroom`.
const INPUT_HEADROOM: f64 = 0.8;
const INPUT_KNEE: f64 = 0.05;
/// The supply at which the supply conductance draws `supply_current`, volt.
const SUPPLY_NOMINAL: f64 = 5.0;
/// How far the integrator moves past mid-supply to turn an open collector on or off, volt.
const SINK_KNEE: f64 = 0.05;
/// An open collector sinks nothing while its supply is under this, volt.
const SINK_SUPPLY: f64 = 1.0;

const IN_P: usize = 0;
const IN_N: usize = 1;
const OUT: usize = 2;
const VCC: usize = 3;
const GND: usize = 4;

/// One op-amp channel, a behavioural element with one pole. Internal node 0 is an integrator
/// with `C_INT` to `gnd`, branch 0 is that capacitor, and branch 1 is the output's current.
/// A dual part maps one channel per body.
///
/// A transconductance with a tanh limit charges the integrator, so the slew rate is
/// `slew_rate` and the unity-gain frequency is `gain_bandwidth`. A resistor to mid-supply sets
/// the DC gain to `open_loop_gain`, and a soft clamp holds the integrator within `OVERRUN` of
/// each rail. The output is a voltage law of the integrator, smoothly clamped to the swing,
/// less `output_resistance` times the output current, less a current limit. It sources from
/// `vcc` and sinks to `gnd`. A bias current leaves each input, drawn from `vcc`, and turns off
/// as the input nears `vcc`. A conductance from `vcc` to `gnd` draws `supply_current` at 5 V.
/// Every current enters and leaves at a pin. `docs/engine/netlist.md` gives the law.
#[derive(Clone, Debug, PartialEq)]
pub struct OpAmp {
    /// Nets of pins `in_p`, `in_n`, `out`, `vcc`, `gnd`.
    pub pins: [NetId; 5],
    /// Hz, greater than 0. The unity-gain frequency.
    pub gain_bandwidth: Value,
    /// V/s, greater than 0. Rising and falling.
    pub slew_rate: Value,
    /// Unit `1`, greater than 0. The DC gain with no load.
    pub open_loop_gain: Value,
    /// Ampere, at least 0. Leaves each input.
    pub input_bias_current: Value,
    /// Volt, at least 0. How far below `vcc` the output stops with no load.
    pub swing_high: Value,
    /// Volt, at least 0. How far above `gnd` the output stops with no load.
    pub swing_low: Value,
    /// Ohm, greater than 0. The output's fall per ampere it sources, and rise per ampere it sinks.
    pub output_resistance: Value,
    /// Ampere, greater than 0. The output current the limit holds, sourcing and sinking.
    pub short_circuit_current: Value,
    /// Ampere, at least 0. One channel's supply current at a 5 V supply.
    pub supply_current: Value,
    /// Volt, at least 0. The top of the input range is `V(vcc) - input_headroom`, and
    /// `inputs_in_range` says which inputs past it are `rating.voltage`. Zero gives the range no
    /// top. The differential stage does not read it.
    pub input_headroom: Value,
    /// Which inputs must sit in the input range for the output to be the comparison.
    pub inputs_in_range: InputsInRange,
    /// The output only sinks, as a comparator's open collector does. The swings are then unread.
    pub open_collector: bool,
    /// Ohm, greater than 0. Joins the two inputs. `None` leaves them apart.
    pub differential_resistance: Option<Value>,
    /// Ohm, greater than 0. Joins each input to `gnd`. `None` leaves them apart.
    pub common_mode_resistance: Option<Value>,
    /// Volt, greater than 0. `V(vcc) - V(gnd)` above this warns `rating.voltage`. `None` when
    /// the part rates none.
    pub max_supply: Option<Value>,
    /// Volt, greater than 0. `V(vcc) - V(gnd)` below this (and above the unpowered floor) warns
    /// `rating.supply_low`. `None` when the part rates none.
    pub min_supply: Option<Value>,
    /// Volt, at least 0. An input more than this below `gnd` warns `rating.voltage`. `None`
    /// when the part rates none.
    pub input_below_gnd: Option<Value>,
    /// Volt, greater than 0. An input more than this above `gnd` warns `rating.voltage`,
    /// whatever `vcc` is. `None` when the part rates none.
    pub max_input: Option<Value>,
}

/// Which inputs an op-amp's sheet asks to stay in the input range for its output to be the
/// comparison.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InputsInRange {
    /// Both, so each input past the top warns.
    #[default]
    Both,
    /// One is enough, so the pair warns once both are past the top.
    One,
}

impl OpAmp {
    pub const PINS: [&'static str; 5] = ["in_p", "in_n", "out", "vcc", "gnd"];

    /// `in_p` and `in_n`, then `vcc` and `gnd`. The common-mode window reads these.
    pub(crate) fn common_mode(&self) -> ([(&'static str, NetId); 2], NetId, NetId) {
        (
            [("in_p", self.pins[IN_P]), ("in_n", self.pins[IN_N])],
            self.pins[VCC],
            self.pins[GND],
        )
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireOpAmp {
    pub(crate) name: String,
    pins: PinMap,
    gain_bandwidth: WireValue,
    slew_rate: WireValue,
    open_loop_gain: WireValue,
    input_bias_current: WireValue,
    swing_high: WireValue,
    swing_low: WireValue,
    output_resistance: WireValue,
    short_circuit_current: WireValue,
    supply_current: WireValue,
    input_headroom: WireValue,
    #[serde(default)]
    inputs_in_range: InputsInRange,
    /// Absent on an output that also sources.
    #[serde(default)]
    open_collector: bool,
    /// Absent, as `common_mode_resistance` is, on a part whose sheet gives none.
    #[serde(default)]
    differential_resistance: Option<WireValue>,
    #[serde(default)]
    common_mode_resistance: Option<WireValue>,
    /// Absent on an op-amp written before it had voltage ratings.
    #[serde(default)]
    ratings: Option<WireOpAmpRatings>,
}

/// Each key is optional, and an absent one rates nothing.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireOpAmpRatings {
    #[serde(default)]
    supply_voltage: Option<WireValue>,
    #[serde(default)]
    supply_min: Option<WireValue>,
    #[serde(default)]
    input_below_gnd: Option<WireValue>,
    #[serde(default)]
    input_voltage: Option<WireValue>,
}

pub(crate) fn resolve_op_amp(ctx: ParseCtx<'_>, wire: WireOpAmp) -> Option<OpAmp> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, OpAmp::PINS, &wire.pins.0, nets, out);
    let mut positive =
        |field: &'static str, unit, value| resolve_value(part_ref, field, unit, true, value, out);
    let gain_bandwidth = positive("gain_bandwidth", "Hz", wire.gain_bandwidth);
    let slew_rate = positive("slew_rate", "V/s", wire.slew_rate);
    let open_loop_gain = positive("open_loop_gain", "1", wire.open_loop_gain);
    let short_circuit_current = positive("short_circuit_current", "A", wire.short_circuit_current);
    let output_resistance = positive("output_resistance", "ohm", wire.output_resistance);
    let mut non_negative = |field: &'static str, unit, value| {
        bounded(
            part_ref,
            field,
            unit,
            value,
            |number| (number < 0.0).then_some(ValueRule::NonNegative),
            out,
        )
    };
    let input_bias_current = non_negative("input_bias_current", "A", wire.input_bias_current);
    let swing_high = non_negative("swing_high", "V", wire.swing_high);
    let swing_low = non_negative("swing_low", "V", wire.swing_low);
    let supply_current = non_negative("supply_current", "A", wire.supply_current);
    let input_headroom = non_negative("input_headroom", "V", wire.input_headroom);
    let (supply_voltage, supply_min, input_below_gnd, input_voltage) =
        wire.ratings.map_or((None, None, None, None), |r| {
            (
                r.supply_voltage,
                r.supply_min,
                r.input_below_gnd,
                r.input_voltage,
            )
        });
    let input_below_gnd = match input_below_gnd {
        None => Some(None),
        Some(value) => non_negative("ratings.input_below_gnd", "V", value).map(Some),
    };
    let mut ohms = |field, value| resolve_limit(part_ref, field, "ohm", value, out);
    let differential_resistance = ohms("differential_resistance", wire.differential_resistance);
    let common_mode_resistance = ohms("common_mode_resistance", wire.common_mode_resistance);
    let max_supply = resolve_limit(part_ref, "ratings.supply_voltage", "V", supply_voltage, out);
    let min_supply = resolve_limit(part_ref, "ratings.supply_min", "V", supply_min, out);
    let max_input = resolve_limit(part_ref, "ratings.input_voltage", "V", input_voltage, out);
    Some(OpAmp {
        pins: pins?,
        gain_bandwidth: gain_bandwidth?,
        slew_rate: slew_rate?,
        open_loop_gain: open_loop_gain?,
        input_bias_current: input_bias_current?,
        swing_high: swing_high?,
        swing_low: swing_low?,
        output_resistance: output_resistance?,
        short_circuit_current: short_circuit_current?,
        supply_current: supply_current?,
        input_headroom: input_headroom?,
        inputs_in_range: wire.inputs_in_range,
        open_collector: wire.open_collector,
        differential_resistance: differential_resistance?,
        common_mode_resistance: common_mode_resistance?,
        max_supply: max_supply?,
        min_supply: min_supply?,
        input_below_gnd: input_below_gnd?,
        max_input: max_input?,
    })
}

/// The headroom of an input's transistor to linearise at next, after `last`. Past the knee its
/// current falls by `e` each `INPUT_KNEE`, so a step there is cut, as a junction's is.
fn limit_room(room: f64, last: f64) -> f64 {
    let step = 4.0 * INPUT_KNEE;
    let floor = last.min(0.0) - step;
    if room < floor {
        floor
    } else if last < 0.0 && room > step {
        step
    } else {
        room
    }
}

/// The output law at integrator voltage `u`, supply `s` and output current `i`, all from
/// `gnd`, with its slopes.
struct Output {
    vo: f64,
    du: f64,
    ds: f64,
    di: f64,
}

fn output(op: &OpAmp, u: f64, s: f64, i: f64) -> Output {
    let lo = op.swing_low.si.get();
    let hi = s - op.swing_high.si.get();
    let k = SWING_KNEE;
    let t = lo + k * softplus((u - lo) / k) - k * softplus((u - hi) / k);
    let (drop, di) = output_drop(op, i);
    Output {
        vo: t - drop,
        du: sigmoid((u - lo) / k) - sigmoid((u - hi) / k),
        ds: sigmoid((u - hi) / k),
        di,
    }
}

/// How far the output falls at output current `i`, with the limit past it, and the output's slope.
fn output_drop(op: &OpAmp, i: f64) -> (f64, f64) {
    let ro = op.output_resistance.si.get();
    let isc = op.short_circuit_current.si.get();
    let d = LIMIT_FRACTION * isc;
    let rl = LIMIT_HEADROOM / isc;
    let over = (i - isc) / d;
    let under = (-i - isc) / d;
    (
        ro * i + rl * d * softplus(over) - rl * d * softplus(under),
        -ro - rl * sigmoid(over) - rl * sigmoid(under),
    )
}

/// How far an open collector is on, 0 to 1, with its slopes. It is on with the integrator below
/// mid-supply.
fn sink(u: f64, s: f64) -> (f64, f64, f64) {
    let low = sigmoid((s / 2.0 - u) / SINK_KNEE);
    let fed = sigmoid((s - SINK_SUPPLY) / SINK_KNEE);
    let q = low * fed;
    let du = -q * (1.0 - low) / SINK_KNEE;
    (q, du, -du / 2.0 + q * (1.0 - fed) / SINK_KNEE)
}

/// A current `i0 + sum(c * (V(node) - V0(node)))` from `from` through the part to `to`,
/// linearised at the prior solution.
fn flow(stamp: &mut Stamp<'_>, from: Node, to: Node, i0: f64, terms: &[(Node, f64, f64)]) {
    let mut constant = i0;
    for &(node, c, v0) in terms {
        stamp.add(from, node, c);
        stamp.add(to, node, -c);
        constant -= c * v0;
    }
    stamp.current(from, to, constant);
}

impl Kind for OpAmp {
    fn pins(&self) -> &[NetId] {
        &self.pins
    }
    fn unknowns(&self) -> Unknowns {
        Unknowns {
            internal_nodes: 1,
            bare_internal: true,
            branches: 2,
            junctions: 2,
            ..Unknowns::default()
        }
    }
    fn charges(&self) -> Vec<OwnedCapacitor> {
        vec![OwnedCapacitor {
            k: 0,
            ends: [StoreEnd::Internal(0), StoreEnd::Net(self.pins[GND])],
            farad: C_INT,
        }]
    }
    fn inductors(&self) -> Vec<OwnedInductor> {
        Vec::new()
    }
    /// Every nonlinear term is linearised at the last solution.
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        let pin = |k: usize| Node::from(self.pins[k]);
        let (inp, inn, out, vcc, gnd) = (pin(IN_P), pin(IN_N), pin(OUT), pin(VCC), pin(GND));
        let x = stamp.internal(0);
        stamp_capacitor(
            stamp,
            0,
            [StoreEnd::Internal(0), StoreEnd::Net(self.pins[GND])],
            C_INT,
            None,
        );

        let (vp, vn, vx, vs, vg, vo, i_prev) = {
            let prior = stamp.prior();
            let v = |n: Node| prior.v(n);
            let vo = v(out) - v(gnd);
            (v(inp), v(inn), v(x), v(vcc), v(gnd), vo, prior.branch(1))
        };
        let u = vx - vg;
        let s = vs - vg;

        stamp.conductance(vcc, gnd, self.supply_current.si.get() / SUPPLY_NOMINAL);

        let ib = self.input_bias_current.si.get();
        for (k, input) in [inp, inn].into_iter().enumerate() {
            // Linearised at the limited headroom of the input's transistor.
            let room = stamp.junction(k);
            let on = sigmoid(room / INPUT_KNEE);
            let slope = ib * on * (1.0 - on) / INPUT_KNEE;
            stamp.conductance(vcc, input, slope);
            stamp.current(vcc, input, ib * on - slope * (room + INPUT_HEADROOM));
        }

        if let Some(ohm) = &self.differential_resistance {
            stamp.conductance(inp, inn, 1.0 / ohm.si.get());
        }
        if let Some(ohm) = &self.common_mode_resistance {
            stamp.conductance(inp, gnd, 1.0 / ohm.si.get());
            stamp.conductance(inn, gnd, 1.0 / ohm.si.get());
        }
        let is = self.slew_rate.si.get() * C_INT;
        let gm = 2.0 * std::f64::consts::PI * self.gain_bandwidth.si.get() * C_INT;
        let r = self.open_loop_gain.si.get() / gm;
        let th = libm::tanh(gm * (vp - vn) / is);
        let g = gm * (1.0 - th * th);
        flow(stamp, gnd, x, is * th, &[(inp, g, vp), (inn, -g, vn)]);
        flow(
            stamp,
            x,
            gnd,
            (u - s / 2.0) / r,
            &[(x, 1.0 / r, vx), (vcc, -0.5 / r, vs), (gnd, -0.5 / r, vg)],
        );
        let siemens = CLAMP_SIEMENS * C_INT;
        let top = (u - s - OVERRUN) / CLAMP_KNEE;
        let bottom = (-OVERRUN - u) / CLAMP_KNEE;
        let clamp = siemens * CLAMP_KNEE * (softplus(top) - softplus(bottom));
        let du = siemens * (sigmoid(top) + sigmoid(bottom));
        let ds = -siemens * sigmoid(top);
        flow(
            stamp,
            x,
            gnd,
            clamp,
            &[(x, du, vx), (vcc, ds, vs), (gnd, -du - ds, vg)],
        );

        let row = Node::Row(stamp.layout.branch_row(stamp.part, 1));
        if self.open_collector {
            // `q * vo = -drop(i)`, so an output that is off carries nothing at any voltage.
            let (q, du, ds) = sink(u, s);
            let (drop, di) = output_drop(self, i_prev);
            let (du, ds) = (du * vo, ds * vo);
            stamp.branch_row(out, gnd, 1, -di, q, du * u + ds * s - drop - di * i_prev);
            stamp.add(row, x, du);
            stamp.add(row, vcc, ds);
            stamp.add(row, gnd, -du - ds);
            stamp.add(gnd, row, 1.0);
            stamp.add(out, row, -1.0);
            return;
        }
        let law = output(self, u, s, i_prev);
        stamp.branch_row(
            out,
            gnd,
            1,
            -law.di,
            1.0,
            law.vo - law.du * u - law.ds * s - law.di * i_prev,
        );
        stamp.add(row, x, -law.du);
        stamp.add(row, vcc, -law.ds);
        stamp.add(row, gnd, law.du + law.ds);

        let share = sigmoid(i_prev / SPLIT_A);
        let w = i_prev * share;
        let dw = share + i_prev / SPLIT_A * share * (1.0 - share);
        stamp.add(vcc, row, dw);
        stamp.add(gnd, row, 1.0 - dw);
        stamp.add(out, row, -1.0);
        stamp.current(vcc, gnd, w - dw * i_prev);
    }
    fn reads_iterate(&self) -> bool {
        true
    }
    fn initial(&self, out: &mut [f64]) {
        out.fill(1.0);
    }
    /// The output row is a voltage, so the check uses the voltage tolerance, as the
    /// regulator's does.
    fn update(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) -> Update {
        let pin = |k: usize| probe.v(self.pins[k]);
        let mut limited = false;
        for (k, input) in [IN_P, IN_N].into_iter().enumerate() {
            let room = pin(VCC) - pin(input) - INPUT_HEADROOM;
            next[k] = limit_room(room, prior[k]);
            limited |= next[k] != room;
        }
        let u = probe.internal(0) - pin(GND);
        let s = pin(VCC) - pin(GND);
        let vo = pin(OUT) - pin(GND);
        let (vo, law) = if self.open_collector {
            (sink(u, s).0 * vo, -output_drop(self, probe.branch(1)).0)
        } else {
            (vo, output(self, u, s, probe.branch(1)).vo)
        };
        let finite = vo.is_finite() && law.is_finite();
        let scale = RELTOL * vo.abs().max(law.abs()) + VNTOL;
        Update {
            limited,
            mismatch: if finite {
                (vo - law).abs() / scale
            } else {
                f64::INFINITY
            },
            settled: false,
        }
    }
    fn linearise(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) {
        let vcc = probe.v(self.pins[VCC]);
        for (k, input) in [IN_P, IN_N].into_iter().enumerate() {
            let room = vcc - probe.v(self.pins[input]) - INPUT_HEADROOM;
            next[k] = limit_room(room, prior[k]);
        }
    }
    fn stamp_settled(
        &self,
        before: &Probe<'_>,
        after: &Probe<'_>,
        prior: &[f64],
        next: &[f64],
    ) -> bool {
        if !(prior.iter().zip(next)).all(|(&a, &b)| crate::newton::voltage_settled(a, b)) {
            return false;
        }
        let read = |probe: &Probe<'_>| {
            let vg = probe.v(self.pins[GND]);
            let vp = probe.v(self.pins[IN_P]);
            let vn = probe.v(self.pins[IN_N]);
            let vx = probe.internal(0);
            let vs = probe.v(self.pins[VCC]);
            // Only an open collector's row reads the output's voltage.
            let vo = if self.open_collector {
                probe.v(self.pins[OUT]) - vg
            } else {
                0.0
            };
            (
                (vg, vo),
                vp - vn,
                vp - vg,
                vn - vg,
                vx - vg,
                vs - vg,
                probe.branch(1),
            )
        };
        let ((g0, o0), d0, p0, n0, u0, s0, i0) = read(before);
        let ((g1, o1), d1, p1, n1, u1, s1, i1) = read(after);
        crate::newton::voltage_settled(g0, g1)
            && crate::newton::voltage_settled(o0, o1)
            && crate::newton::voltage_settled(d0, d1)
            && crate::newton::voltage_settled(p0, p1)
            && crate::newton::voltage_settled(n0, n1)
            && crate::newton::voltage_settled(u0, u1)
            && crate::newton::voltage_settled(s0, s1)
            && crate::newton::current_settled(i0, i1)
    }
    /// `out` reaches `vcc` and `gnd`, an open collector's only `gnd`, and the supply conductance
    /// joins those two. An input carries only its bias current.
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        if self.open_collector {
            &[(OUT, GND), (VCC, GND)]
        } else {
            &[(OUT, VCC), (OUT, GND), (VCC, GND)]
        }
    }
    fn quantities(&self) -> &'static [Quantity] {
        &[]
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        (None, None)
    }
    fn observe(&self, _probe: &Probe<'_>, _at: Time, _side: Side) -> Option<Observed> {
        None
    }
    fn conduction(&self) -> Conduction {
        Conduction::Other
    }
}

#[cfg(test)]
mod tests {
    use crate::name::Ref;

    const NS: u64 = 1_000;
    const US: u64 = 1_000 * NS;
    /// The follower's gain-bandwidth, Hz, and slew rate, V/s.
    const GBW: f64 = 1e6;
    const SLEW: f64 = 1e6;

    /// An op-amp follower on 5 V with no load, `inp` stepping from 2.5 V to `to` at 1 us. Each
    /// grid row's time and `out`, over 20 us on a 10 ns grid.
    fn follower(to: f64) -> Vec<(u64, f64)> {
        let value = |v: f64, unit: &str| format!(r#"{{ "value": {v:?}, "unit": "{unit}" }}"#);
        let json = format!(
            r#"{{
              "version": 1,
              "seed": 0,
              "analysis": {{ "transient": {{ "stop_ps": {}, "max_step_ps": {}, "grid_ps": {} }} }},
              "ground": "gnd",
              "nets": ["gnd", "vcc", "inp", "out"],
              "parts": [
                {{ "name": "vs", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }},
                  "voltage": {} }},
                {{ "name": "vp", "kind": "voltage_source", "pins": {{ "p": "inp", "n": "gnd" }},
                  "voltage": {{ "kind": "steps", "initial": {},
                               "events": [{{ "t_ps": {}, "level": {} }}] }} }},
                {{ "name": "u1", "kind": "op_amp", "input_headroom": {},
                  "pins": {{ "in_p": "inp", "in_n": "out", "out": "out", "vcc": "vcc", "gnd": "gnd" }},
                  "gain_bandwidth": {}, "slew_rate": {}, "open_loop_gain": {},
                  "input_bias_current": {}, "swing_high": {}, "swing_low": {},
                  "output_resistance": {}, "short_circuit_current": {}, "supply_current": {} }}
              ]
            }}"#,
            20 * US,
            10 * NS,
            10 * NS,
            value(5.0, "V"),
            value(2.5, "V"),
            US,
            value(to, "V"),
            value(0.0, "V"),
            value(GBW, "Hz"),
            value(SLEW, "V/s"),
            value(1e5, "1"),
            value(1.5e-8, "A"),
            value(0.0025, "V"),
            value(0.051, "V"),
            value(30.0, "ohm"),
            value(0.04, "A"),
            value(1.05e-4, "A"),
        );
        let netlist = crate::netlist::parse(json.as_bytes()).expect("the netlist parses");
        let results = crate::simulate(&netlist);
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        let trace = results.trace().unwrap();
        let out: Ref = "#net.out".parse().unwrap();
        let index = trace.columns().iter().position(|r| *r == out).unwrap();
        trace
            .time()
            .iter()
            .map(|t| t.as_ps())
            .zip(trace.column(index).iter().copied())
            .collect()
    }

    /// With no bias current, 1 V on one input and 0 V on the other, the first draws 1 V over the
    /// resistance between them and over its own to ground.
    #[test]
    fn the_input_resistances_load_an_input() {
        let value = |v: f64, unit: &str| format!(r#"{{ "value": {v:?}, "unit": "{unit}" }}"#);
        let json = format!(
            r#"{{ "version": 1, "seed": 0, "analysis": {{ "op": {{}} }}, "ground": "gnd",
              "nets": ["gnd", "vcc", "inp", "out"],
              "parts": [
                {{ "name": "vs", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }}, "voltage": {} }},
                {{ "name": "vp", "kind": "voltage_source", "pins": {{ "p": "inp", "n": "gnd" }}, "voltage": {} }},
                {{ "name": "u1", "kind": "op_amp", "input_headroom": {},
                  "pins": {{ "in_p": "inp", "in_n": "gnd", "out": "out", "vcc": "vcc", "gnd": "gnd" }},
                  "gain_bandwidth": {}, "slew_rate": {}, "open_loop_gain": {},
                  "input_bias_current": {}, "swing_high": {}, "swing_low": {},
                  "output_resistance": {}, "short_circuit_current": {}, "supply_current": {},
                  "differential_resistance": {}, "common_mode_resistance": {} }} ] }}"#,
            value(5.0, "V"),
            value(1.0, "V"),
            value(1.5, "V"),
            value(GBW, "Hz"),
            value(SLEW, "V/s"),
            value(1e5, "1"),
            value(0.0, "A"),
            value(1.5, "V"),
            value(0.005, "V"),
            value(30.0, "ohm"),
            value(0.04, "A"),
            value(1.05e-4, "A"),
            value(1e7, "ohm"),
            value(4e7, "ohm"),
        );
        let netlist = crate::netlist::parse(json.as_bytes()).expect("the netlist parses");
        let results = crate::simulate(&netlist);
        let op = results.observations().op().expect("an operating point");
        let i = op.values[&"#vp.i".parse::<Ref>().unwrap()].get();
        assert!((i + 1.25e-7).abs() < 1e-10, "{i}");
    }

    /// A 10 mV step is far inside the slew limit, so the follower's output closes on it as one
    /// pole at the gain-bandwidth: tau = 1 / (2 pi GBW), 159 ns, and 63 % of the step there.
    #[test]
    fn a_small_step_follows_one_pole_at_the_gain_bandwidth() {
        let rows = follower(2.51);
        let tau_ps = 1e12 / (2.0 * core::f64::consts::PI * GBW);
        let start = rows.iter().find(|&&(t, _)| t == US).unwrap().1;
        assert!((start - 2.5).abs() < 1e-3, "{start}");
        let mut checked = 0;
        for &(t, v) in rows
            .iter()
            .filter(|&&(t, _)| t > US && t <= US + 1_000 * NS)
        {
            let share = (v - start) / (2.51 - start);
            let want = 1.0 - libm::exp(-((t - US) as f64) / tau_ps);
            assert!(
                (share - want).abs() < 0.02,
                "{} ns after the step: {share} of it, one pole gives {want}",
                (t - US) / NS
            );
            checked += 1;
        }
        assert!(checked >= 50, "{checked}");
    }

    /// A comparator on `supply` with 0.1 V between its inputs, `in_p` the higher when `high`, and
    /// 10 kohm from `out` up to `pull`. Its `out` and the current its supply gives.
    fn comparator(supply: f64, pull: f64, ohm: f64, high: bool) -> (f64, f64) {
        let (p, n) = if high { (1.1, 1.0) } else { (1.0, 1.1) };
        let json = format!(
            r#"{{ "version": 1, "seed": 0, "analysis": {{ "op": {{}} }}, "ground": "gnd",
              "nets": ["gnd", "vcc", "pull", "p", "n", "out"],
              "parts": [
                {{ "name": "vs", "kind": "voltage_source", "pins": {{ "p": "vcc", "n": "gnd" }}, "voltage": {{ "value": {supply:?}, "unit": "V" }} }},
                {{ "name": "vu", "kind": "voltage_source", "pins": {{ "p": "pull", "n": "gnd" }}, "voltage": {{ "value": {pull:?}, "unit": "V" }} }},
                {{ "name": "vp", "kind": "voltage_source", "pins": {{ "p": "p", "n": "gnd" }}, "voltage": {{ "value": {p:?}, "unit": "V" }} }},
                {{ "name": "vn", "kind": "voltage_source", "pins": {{ "p": "n", "n": "gnd" }}, "voltage": {{ "value": {n:?}, "unit": "V" }} }},
                {{ "name": "r1", "kind": "resistor", "pins": {{ "a": "pull", "b": "out" }}, "resistance": {{ "value": {ohm:?}, "unit": "ohm" }}, "ratings": {{ "power": null }} }},
                {{ "name": "u1", "kind": "op_amp", "open_collector": true,
                  "pins": {{ "in_p": "p", "in_n": "n", "out": "out", "vcc": "vcc", "gnd": "gnd" }},
                  "gain_bandwidth": {{ "value": 1e8, "unit": "Hz" }}, "slew_rate": {{ "value": 2e6, "unit": "V/s" }},
                  "open_loop_gain": {{ "value": 2e5, "unit": "1" }}, "input_bias_current": {{ "value": 0.0, "unit": "A" }},
                  "swing_high": {{ "value": 0.0, "unit": "V" }}, "swing_low": {{ "value": 0.0, "unit": "V" }},
                  "output_resistance": {{ "value": 32.5, "unit": "ohm" }}, "short_circuit_current": {{ "value": 0.016, "unit": "A" }},
                  "supply_current": {{ "value": 0.0, "unit": "A" }}, "input_headroom": {{ "value": 0.0, "unit": "V" }} }} ] }}"#,
        );
        let netlist = crate::netlist::parse(json.as_bytes()).expect("the netlist parses");
        let results = crate::simulate(&netlist);
        let op = results.observations().op().expect("an operating point");
        let read = |name: &str| op.values[&name.parse::<Ref>().unwrap()].get();
        (read("#net.out"), read("#vs.i"))
    }

    /// Low is `output_resistance` to `gnd`, and high is the pull-up alone, even above the supply.
    /// Neither takes a current from the supply.
    #[test]
    fn an_open_collector_only_sinks() {
        for (supply, pull) in [(5.0, 5.0), (3.3, 5.0), (3.3, 3.3)] {
            let (low, from_supply) = comparator(supply, pull, 1e3, false);
            let want = pull * 32.5 / 1032.5;
            assert!((low - want).abs() < 1e-3, "{supply} V: {low}, not {want}");
            assert!(from_supply.abs() < 1e-6, "{from_supply}");
            let (high, from_supply) = comparator(supply, pull, 1e4, true);
            assert!((high - pull).abs() < 1e-3, "{supply} V: {high}");
            assert!(from_supply.abs() < 1e-6, "{from_supply}");
        }
    }

    #[test]
    fn an_open_collector_holds_its_current_limit() {
        let (out, _) = comparator(5.0, 5.0, 100.0, false);
        assert!((out - (5.0 - 0.016 * 100.0)).abs() < 0.05, "{out}");
    }

    #[test]
    fn an_open_collector_without_a_supply_sinks_nothing() {
        for high in [false, true] {
            let (out, _) = comparator(0.0, 5.0, 1e4, high);
            assert!((out - 5.0).abs() < 1e-3, "{out}");
        }
    }
}
