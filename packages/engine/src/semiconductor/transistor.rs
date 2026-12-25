use crate::diagnostic::Diagnostic;
use crate::diagnostic::ValueRule;
use crate::netlist::NetId;
use crate::netlist::Rating;
use crate::netlist::Value;
use crate::netlist::json::PinMap;
use crate::netlist::json::WireRating;
use crate::netlist::json::WireValue;
use crate::netlist::json::resolve_limit;
use crate::netlist::json::resolve_pins;
use crate::netlist::json::resolve_rating;
use crate::netlist::json::resolve_value;
use crate::semiconductor::junction_scale;
use serde::Deserialize;

use orbe_model::Time;

use crate::element::{Observed, OwnedCapacitor, OwnedInductor, StoreEnd, Update};
use crate::mna::{GMIN, Node, Probe, Stamp, Unknowns};
use crate::name::{Quantity, Ref};
use crate::netlist::json::ParseCtx;
use crate::netlist::{Conduction, Kind};
use crate::newton::Side;
use crate::passive::capacitor::stamp_capacitor;
use crate::semiconductor::junction::{Shockley, mismatch, pnjlim};

/// A `Bjt`'s kind. It sets the sign of every junction voltage and pin current.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Polarity {
    Npn,
    Pnp,
}

impl Polarity {
    fn sign(self) -> f64 {
        match self {
            Polarity::Npn => 1.0,
            Polarity::Pnp => -1.0,
        }
    }

    /// The internal node ngspice-42's default substrate junction joins to ground, through
    /// `GMIN`. It is vertical for an `npn` and lateral for a `pnp`.
    fn substrate(self) -> usize {
        match self {
            Polarity::Npn => C,
            Polarity::Pnp => B,
        }
    }
}

/// Internal nodes `c'`, `b'` and `e'`, behind `RC`, `RB` and `RE`.
const C: usize = 0;
const B: usize = 1;
const E: usize = 2;

/// Junction slots, in the `npn` frame.
const BE: usize = 0;
const BC: usize = 1;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Params {
    be: Shockley,
    bc: Shockley,
    bf: f64,
    br: f64,
    vaf: f64,
    /// `1 / IKF`, 0 for none.
    inv_ikf: f64,
}

/// The terminal currents in the `npn` frame at one bias, and their slopes on `vbe` and `vbc`.
#[derive(Debug)]
struct Point {
    ic: f64,
    ib: f64,
    ic_be: f64,
    ic_bc: f64,
    ib_be: f64,
    ib_bc: f64,
    /// Either exponent was clamped.
    capped: bool,
    /// The voltages evaluated. A clamp moves them.
    vbe: f64,
    vbc: f64,
}

impl Params {
    /// The ones `bjt` made when it was parsed.
    fn new(bjt: &Bjt) -> Params {
        bjt.params
    }

    /// From the model card's `IS`, `NF`, `NR`, `BF`, `BR`, `VAF` and `IKF`.
    fn of(
        is: &Value,
        nf: &Value,
        nr: &Value,
        bf: &Value,
        br: &Value,
        vaf: &Value,
        ikf: Option<&Value>,
    ) -> Params {
        let is = is.si.get();
        Params {
            be: Shockley::new(nf.si.get(), is),
            bc: Shockley::new(nr.si.get(), is),
            bf: bf.si.get(),
            br: br.si.get(),
            vaf: vaf.si.get(),
            inv_ikf: ikf.map_or(0.0, |ikf| 1.0 / ikf.si.get()),
        }
    }

    /// The `Bjt` equations at `vbe` and `vbc`, with `GMIN` across each junction. The
    /// transport current is divided by ngspice's base charge `qb = q1 * (1 + sqrt(1 + 4 *
    /// ibe / IKF)) / 2`, with `1 / q1` the Early factor, so above `IKF` the collector current
    /// grows as the square root of `ibe` and the gain falls as `BF / (1 + ic / IKF)`.
    fn point(&self, vbe: f64, vbc: f64) -> Point {
        let (ibe, gbe, be_capped, vbe) = self.be.evaluate(vbe);
        let (ibc, gbc, bc_capped, vbc) = self.bc.evaluate(vbc);
        let root = (1.0 + 4.0 * ibe * self.inv_ikf).max(0.0).sqrt();
        let knee = (1.0 + root) / 2.0;
        // The slope of `knee` on `vbe`. Zero where the root is clamped, as ngspice has it.
        let knee_be = if root > 0.0 {
            gbe * self.inv_ikf / root
        } else {
            0.0
        };
        let early = (1.0 - vbc / self.vaf) / knee;
        let transport = ibe - ibc;
        Point {
            ic: transport * early - ibc / self.br - GMIN * vbc,
            ib: ibe / self.bf + ibc / self.br + GMIN * (vbe + vbc),
            ic_be: gbe * early - transport * early * knee_be / knee,
            ic_bc: -gbc * early - transport / (self.vaf * knee) - gbc / self.br - GMIN,
            ib_be: gbe / self.bf + GMIN,
            ib_bc: gbc / self.br + GMIN,
            capped: be_capped || bc_capped,
            vbe,
            vbc,
        }
    }
}

/// `CJE` from `b'` to `e'`, then `CJC` from `b'` to `c'`, on branches 0 and 1.
fn capacitors(bjt: &Bjt) -> [OwnedCapacitor; 2] {
    let internal = |a, b| [StoreEnd::Internal(a), StoreEnd::Internal(b)];
    [
        OwnedCapacitor {
            k: 0,
            ends: internal(B, E),
            farad: bjt.base_emitter_capacitance.si.get(),
        },
        OwnedCapacitor {
            k: 1,
            ends: internal(B, C),
            farad: bjt.base_collector_capacitance.si.get(),
        },
    ]
}

pub(crate) fn charges(bjt: &Bjt) -> Vec<OwnedCapacitor> {
    capacitors(bjt).to_vec()
}

/// Each series resistance, the substrate's `GMIN`, the two junctions linearised at the voltages
/// `point` evaluated, and the two capacitors.
pub(crate) fn stamp(bjt: &Bjt, polarity: Polarity, stamp: &mut Stamp<'_>) {
    let params = Params::new(bjt);
    let [c, b, e] = bjt.pins;
    let (ci, bi, ei) = (stamp.internal(C), stamp.internal(B), stamp.internal(E));
    stamp.conductance(c, ci, 1.0 / bjt.collector_resistance.si.get());
    stamp.conductance(b, bi, 1.0 / bjt.base_resistance.si.get());
    stamp.conductance(e, ei, 1.0 / bjt.emitter_resistance.si.get());
    let substrate = stamp.internal(polarity.substrate());
    stamp.conductance(substrate, Node::Ground, GMIN);
    let p = params.point(stamp.junction(BE), stamp.junction(BC));
    let s = polarity.sign();
    // The current into `c'` or `b'` is `s * k + d_be * (V(b') - V(e')) + d_bc * (V(b') - V(c'))`.
    // The slopes are the `npn` frame's, because both voltage and current change sign.
    let collector = (
        ci,
        p.ic_be,
        p.ic_bc,
        p.ic - p.ic_be * p.vbe - p.ic_bc * p.vbc,
    );
    let base = (
        bi,
        p.ib_be,
        p.ib_bc,
        p.ib - p.ib_be * p.vbe - p.ib_bc * p.vbc,
    );
    for (row, d_be, d_bc, k) in [collector, base] {
        stamp.add(row, bi, d_be + d_bc);
        stamp.add(row, ei, -d_be);
        stamp.add(row, ci, -d_bc);
        stamp.add(ei, bi, -(d_be + d_bc));
        stamp.add(ei, ei, d_be);
        stamp.add(ei, ci, d_bc);
        stamp.current(row, ei, s * k);
    }
    for cap in capacitors(bjt) {
        stamp_capacitor(stamp, cap.k, cap.ends, cap.farad, None);
    }
}

/// `vbe` starts at its `vcrit` and `vbc` at 0.
pub(crate) fn initial(bjt: &Bjt, out: &mut [f64]) {
    out[BE] = Params::new(bjt).be.vcrit;
    out[BC] = 0.0;
}

/// Limits each junction against its own `vcrit`, and checks both terminal currents.
pub(crate) fn update(
    bjt: &Bjt,
    polarity: Polarity,
    probe: &Probe<'_>,
    prior: &[f64],
    next: &mut [f64],
) -> Update {
    let params = Params::new(bjt);
    let s = polarity.sign();
    let vb = probe.internal(B);
    let vbe = s * (vb - probe.internal(E));
    let vbc = s * (vb - probe.internal(C));
    let (be, be_limited) = pnjlim(vbe, prior[BE], params.be.nvt, params.be.vcrit);
    let (bc, bc_limited) = pnjlim(vbc, prior[BC], params.bc.nvt, params.bc.vcrit);
    next[BE] = be;
    next[BC] = bc;
    let old = params.point(prior[BE], prior[BC]);
    let new = params.point(vbe, vbc);
    let linear =
        |at: f64, d_be: f64, d_bc: f64| at + d_be * (vbe - old.vbe) + d_bc * (vbc - old.vbc);
    let collector = mismatch(linear(old.ic, old.ic_be, old.ic_bc), new.ic);
    let base = mismatch(linear(old.ib, old.ib_be, old.ib_bc), new.ib);
    Update {
        limited: be_limited || bc_limited || old.capped || new.capped,
        mismatch: collector.max(base),
    }
}

/// `ib`, `ic` and `p`. Each current enters its pin through its series resistance, so it
/// includes the capacitors' current.
pub(crate) fn observe(bjt: &Bjt, probe: &Probe<'_>) -> [f64; 3] {
    let [c, b, e] = bjt.pins.map(|pin| probe.v(pin));
    let ib = (b - probe.internal(B)) / bjt.base_resistance.si.get();
    let ic = (c - probe.internal(C)) / bjt.collector_resistance.si.get();
    [ib, ic, (c - e) * ic + (b - e) * ib]
}

/// Which square-law region `forward` is in. `vds` is non-negative there.
enum Region {
    Cutoff,
    Linear,
    Saturation,
}

fn region(vov: f64, vds: f64) -> Region {
    if vov <= 0.0 {
        Region::Cutoff
    } else if vds >= vov {
        Region::Saturation
    } else {
        Region::Linear
    }
}

/// Level-1 parameters. `vds < 0` is a terminal swap in `id`, then one `GMIN` from drain to source.
struct Level1 {
    kp: f64,
    vto: f64,
    lambda: f64,
}

impl Level1 {
    fn new(mosfet: &Mosfet) -> Level1 {
        Level1 {
            kp: mosfet.transconductance_parameter.si.get(),
            vto: mosfet.threshold_voltage.si.get(),
            lambda: mosfet.channel_length_modulation.si.get(),
        }
    }

    /// Drain current and its partials on `vgs` and `vds`, for `vds >= 0`, before `GMIN`.
    fn forward(&self, vgs: f64, vds: f64) -> (f64, f64, f64) {
        let vov = vgs - self.vto;
        match region(vov, vds) {
            Region::Cutoff => (0.0, 0.0, 0.0),
            Region::Saturation => {
                let half = self.kp * vov * vov / 2.0;
                let k = 1.0 + self.lambda * vds;
                (half * k, self.kp * vov * k, half * self.lambda)
            }
            Region::Linear => {
                let k = 1.0 + self.lambda * vds;
                let core = self.kp * vds * (vov - vds / 2.0);
                (
                    core * k,
                    self.kp * vds * k,
                    self.kp * (vov - vds) * k + core * self.lambda,
                )
            }
        }
    }

    /// Current into the drain, `gm = d/dvgs` and `gds = d/dvds`.
    ///
    /// ngspice-42's `mos1load` puts `CKTgmin` on the drain-bulk diode. With the bulk on the
    /// source and `is = 0` that diode is `GMIN` from drain to source, and the source-bulk term
    /// cancels. There is no internal node, so nothing else is added.
    fn id(&self, vgs: f64, vds: f64) -> (f64, f64, f64) {
        let (id, gm, gds) = if vds >= 0.0 {
            self.forward(vgs, vds)
        } else {
            let (f, gm_s, gds_s) = self.forward(vgs - vds, -vds);
            (-f, -gm_s, gm_s + gds_s)
        };
        (id + GMIN * vds, gm, gds + GMIN)
    }
}

/// Slots `vgs`, then `vds`.
const VGS: usize = 0;
const VDS: usize = 1;

/// `CGS` on branch 0, `CGD` on branch 1, `CDS` on branch 2. The branch current enters the first end.
fn mos_capacitors(mosfet: &Mosfet) -> [OwnedCapacitor; 3] {
    let [d, g, s] = mosfet.pins;
    let between = |k, a, b, farad| OwnedCapacitor {
        k,
        ends: [StoreEnd::Net(a), StoreEnd::Net(b)],
        farad,
    };
    [
        between(0, g, s, mosfet.gate_source_capacitance.si.get()),
        between(1, g, d, mosfet.gate_drain_capacitance.si.get()),
        between(2, d, s, mosfet.drain_source_capacitance.si.get()),
    ]
}

/// Writes the n-frame `vgs` and `vds` through, and checks the n-frame drain current.
///
/// A `pmos` stores `-(Vg - Vs)` and `-(Vd - Vs)`. No limiter. A pass that rebuilt `vds` as
/// `vgs - vgd` moved the last bit and never converged.
pub(crate) fn mos_update(
    mosfet: &Mosfet,
    channel: Channel,
    probe: &Probe<'_>,
    prior: &[f64],
    next: &mut [f64],
) -> Update {
    let model = Level1::new(mosfet);
    let sign = channel.sign();
    let vs = probe.v(mosfet.pins[2]);
    let vgs = sign * (probe.v(mosfet.pins[1]) - vs);
    let vds = sign * (probe.v(mosfet.pins[0]) - vs);
    next[VGS] = vgs;
    next[VDS] = vds;
    let (id, gm, gds) = model.id(prior[VGS], prior[VDS]);
    let linear = id + gm * (vgs - prior[VGS]) + gds * (vds - prior[VDS]);
    let (actual, _, _) = model.id(vgs, vds);
    Update {
        limited: false,
        mismatch: mismatch(linear, actual),
    }
}

#[cfg(test)]
mod tests {
    use crate::netlist::{self, Model, Netlist, PartId};
    use crate::semiconductor::{Junction, junction_scale};

    use crate::name::{Name, Ref};

    use super::*;
    use crate::mna::Solution;
    use crate::newton::Circuit;

    const IS: f64 = 8.095e-15;
    const BF: f64 = 173.2;
    const BR: f64 = 0.2704;
    const VAF: f64 = 100.0;
    const RB: f64 = 5.707;
    const RC: f64 = 1.531;
    const RE: f64 = 0.867;
    const CJE: f64 = 8e-12;
    const CJC: f64 = 4e-12;

    fn value(v: f64, unit: &str) -> String {
        format!(r#"{{ "value": {v:?}, "unit": "{unit}" }}"#)
    }

    /// `q1` with the `npn-led` example's values and `nr` for its reverse emission, its pins on
    /// `c`, `b` and `e`.
    fn q1_part(kind: &str, pins: [&str; 3], nr: f64) -> String {
        let [c, b, e] = pins;
        format!(
            r#"{{ "name": "q1", "kind": "{kind}",
                "pins": {{ "collector": "{c}", "base": "{b}", "emitter": "{e}" }},
                "saturation_current": {is}, "forward_beta": {bf}, "reverse_beta": {br},
                "forward_emission": {one}, "reverse_emission": {nr},
                "early_voltage": {vaf}, "base_resistance": {rb},
                "collector_resistance": {rc}, "emitter_resistance": {re},
                "base_emitter_capacitance": {cje}, "base_collector_capacitance": {cjc},
                "ratings": {{ "current": null, "power": null }} }}"#,
            is = value(IS, "A"),
            bf = value(BF, "1"),
            br = value(BR, "1"),
            one = value(1.0, "1"),
            nr = value(nr, "1"),
            vaf = value(VAF, "V"),
            rb = value(RB, "ohm"),
            rc = value(RC, "ohm"),
            re = value(RE, "ohm"),
            cje = value(CJE, "F"),
            cjc = value(CJC, "F"),
        )
    }

    /// `parts` on `nets` and ground.
    fn assemble(analysis: &str, nets: &[&str], parts: &[String]) -> Netlist {
        let mut nets: Vec<&str> = nets.iter().copied().filter(|net| *net != "gnd").collect();
        nets.sort_unstable();
        nets.dedup();
        let nets: Vec<String> = nets.iter().map(|net| format!("\"{net}\"")).collect();
        let json = format!(
            r#"{{ "version": 1, "seed": 0, "analysis": {analysis}, "ground": "gnd",
                "nets": ["gnd", {}], "parts": [{}] }}"#,
            nets.join(", "),
            parts.join(", ")
        );
        netlist::parse(json.as_bytes()).unwrap()
    }

    /// `q1` and a source from each of `sources` to ground.
    fn circuit(kind: &str, pins: [&str; 3], nr: f64, sources: &[(&str, f64)]) -> Netlist {
        let mut parts = vec![q1_part(kind, pins, nr)];
        for (net, volts) in sources {
            parts.push(format!(
                r#"{{ "name": "v_{net}", "kind": "voltage_source",
                    "pins": {{ "p": "{net}", "n": "gnd" }}, "voltage": {} }}"#,
                value(*volts, "V")
            ));
        }
        assemble(r#"{ "op": {} }"#, &pins, &parts)
    }

    fn q1(netlist: &Netlist) -> (PartId, &Bjt) {
        let id = netlist.part_id(&Name::new("q1").unwrap()).unwrap();
        let (_, part) = netlist.parts().nth(id.index()).unwrap();
        match &part.model {
            Model::Npn(Npn(bjt)) | Model::Pnp(Pnp(bjt)) => (id, bjt),
            other => panic!("{other:?}"),
        }
    }

    fn npn() -> Netlist {
        circuit("npn", ["c", "b", "gnd"], 1.0, &[])
    }

    /// Active, saturated, reverse active, cut off and in between, and each junction alone below
    /// `-3 * VT`.
    const BIASES: [(f64, f64); 14] = [
        (0.65, -5.0),
        (0.72, -0.2),
        (0.75, -1.0),
        (0.7, 0.6),
        (0.8, 0.7),
        (0.5, 0.65),
        (-0.5, 0.6),
        (0.3, 0.3),
        (0.6, 0.0),
        (0.0, 0.0),
        (0.0, -5.0),
        (-1.0, -10.0),
        (-0.13, 0.0),
        (0.0, -0.13),
    ];

    /// One junction's current at `IS`. The exponential down to `-3 * nvt`, and ngspice-42's
    /// `bjtload` cubic below it.
    fn law(v: f64, nvt: f64) -> f64 {
        if v >= -3.0 * nvt {
            IS * (libm::exp(v / nvt) - 1.0)
        } else {
            let arg = 3.0 * nvt / (v * std::f64::consts::E);
            -IS * (1.0 + arg * arg * arg)
        }
    }

    /// `ic` and `ib` of the closed form, with `NF` at 1 and `NR` at `nr`.
    fn closed_form(vbe: f64, vbc: f64, nr: f64) -> (f64, f64) {
        let ibe = law(vbe, Junction::VT);
        let ibc = law(vbc, nr * Junction::VT);
        (
            (ibe - ibc) * (1.0 - vbc / VAF) - ibc / BR - GMIN * vbc,
            ibe / BF + ibc / BR + GMIN * (vbe + vbc),
        )
    }

    #[test]
    fn currents_match_the_closed_form() {
        for nr in [1.0, 2.0] {
            let netlist = circuit("npn", ["c", "b", "gnd"], nr, &[]);
            let params = Params::new(q1(&netlist).1);
            for (vbe, vbc) in BIASES {
                let p = params.point(vbe, vbc);
                assert_eq!(
                    (p.ic, p.ib),
                    closed_form(vbe, vbc, nr),
                    "at vbe {vbe} V, vbc {vbc} V, nr {nr}"
                );
            }
        }
    }

    /// `point` at `vbe` and `vbc` against the closed form, at a bias where the cubic is at least
    /// 1e-3 away from the exponential, so the exponential would fail.
    fn follows_the_reverse_law(vbe: f64, vbc: f64, nr: f64, junction: f64, nvt: f64) {
        let netlist = circuit("npn", ["c", "b", "gnd"], nr, &[]);
        let p = Params::new(q1(&netlist).1).point(vbe, vbc);
        let exponential = IS * (libm::exp(junction / nvt) - 1.0);
        let cubic = law(junction, nvt);
        assert!(
            (cubic - exponential).abs() > 1e-3 * cubic.abs(),
            "at {junction} V the laws agree"
        );
        assert_eq!(
            (p.ic, p.ib),
            closed_form(vbe, vbc, nr),
            "at vbe {vbe} V, vbc {vbc} V, nr {nr}"
        );
    }

    /// `NR` is 2, so `-0.1 V` to `-0.13 V` are below `-3 * NF*VT` and above `-3 * NR*VT`. A
    /// junction on the other's emission coefficient fails here or in the next test.
    #[test]
    fn a_reversed_base_emitter_junction_follows_ngspice_below_three_nf_vt() {
        for vbe in [-0.1, -0.12, -0.13, -0.2] {
            follows_the_reverse_law(vbe, 0.0, 2.0, vbe, Junction::VT);
        }
    }

    #[test]
    fn a_reversed_base_collector_junction_follows_ngspice_below_three_nr_vt() {
        let nvt = 2.0 * Junction::VT;
        for vbc in [-0.2, -0.25, -0.3, -0.4] {
            follows_the_reverse_law(0.0, vbc, 2.0, vbc, nvt);
        }
    }

    /// `npn` with `forward_knee_current` at `ikf` amperes.
    fn npn_with_knee(ikf: f64) -> Netlist {
        let part = q1_part("npn", ["c", "b", "gnd"], 1.0).replacen(
            r#""kind": "npn","#,
            &format!(
                r#""kind": "npn", "forward_knee_current": {},"#,
                value(ikf, "A")
            ),
            1,
        );
        assemble(r#"{ "op": {} }"#, &["c", "b", "gnd"], &[part])
    }

    /// With `vbc` at 0 the gain is `BF / qb`, and `qb - 1` is `ic / IKF`, so the gain is
    /// `BF / (1 + ic / IKF)` at every current, as ngspice-42's high injection has it.
    #[test]
    fn above_the_knee_the_gain_falls_as_bf_over_one_plus_ic_over_ikf() {
        let ikf = 0.57;
        let params = Params::new(q1(&npn_with_knee(ikf)).1);
        for vbe in [0.6, 0.7, 0.75, 0.8, 0.85, 0.9] {
            let p = params.point(vbe, 0.0);
            let gain = p.ic / (p.ib - GMIN * vbe);
            let want = BF / (1.0 + p.ic / ikf);
            assert!(
                (gain / want - 1.0).abs() < 1e-9,
                "at vbe {vbe} V: {gain} vs {want}"
            );
        }
        let low = params.point(0.6, 0.0);
        assert!(
            (low.ic / low.ib / BF - 1.0).abs() < 1e-3,
            "{}",
            low.ic / low.ib
        );
    }

    #[test]
    fn partials_match_a_difference() {
        partials_match_a_difference_of(&npn());
        partials_match_a_difference_of(&npn_with_knee(0.05));
    }

    fn partials_match_a_difference_of(netlist: &Netlist) {
        let params = Params::new(q1(netlist).1);
        let h = 1e-6;
        for (vbe, vbc) in BIASES {
            let p = params.point(vbe, vbc);
            let slope = |current: fn(&Point) -> f64, dbe: f64, dbc: f64| {
                let up = current(&params.point(vbe + dbe, vbc + dbc));
                let down = current(&params.point(vbe - dbe, vbc - dbc));
                (up - down) / (2.0 * h)
            };
            let ic: fn(&Point) -> f64 = |p| p.ic;
            let ib: fn(&Point) -> f64 = |p| p.ib;
            // The difference rounds by about `EPSILON * |current| / h`.
            for (name, got, want, current) in [
                ("ic_be", p.ic_be, slope(ic, h, 0.0), p.ic),
                ("ic_bc", p.ic_bc, slope(ic, 0.0, h), p.ic),
                ("ib_be", p.ib_be, slope(ib, h, 0.0), p.ib),
                ("ib_bc", p.ib_bc, slope(ib, 0.0, h), p.ib),
            ] {
                let rounding = 4.0 * f64::EPSILON * current.abs() / h;
                assert!(
                    (got - want).abs() <= 1e-6 * want.abs() + rounding,
                    "{name} at vbe {vbe} V, vbc {vbc} V: {got} vs {want}"
                );
            }
        }
    }

    fn solved(netlist: &Netlist) -> [f64; 3] {
        let results = crate::simulate(netlist);
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        let op = results.observations().op().unwrap();
        ["#q1.ib", "#q1.ic", "#q1.p"].map(|key| op.values[&key.parse::<Ref>().unwrap()].get())
    }

    /// The substrate's `GMIN` is on `c'` in an `npn` and on `b'` in a `pnp`. So each current may
    /// differ by `GMIN` times the pin voltages, and `p` by that times `vc`, beside 1e-9 of each
    /// value for the different path Newton takes.
    #[test]
    fn pnp_is_npn_mirrored() {
        for (vb, vc) in [(0.75, 5.0), (0.8, 0.1)] {
            let bias = |kind, s: f64| {
                circuit(
                    kind,
                    ["c", "b", "gnd"],
                    1.0,
                    &[("b", s * vb), ("c", s * vc)],
                )
            };
            let [ib, ic, p] = solved(&bias("npn", 1.0));
            assert!(ic > 1e-3, "{ic}");
            let pnp = solved(&bias("pnp", -1.0));
            let leak = GMIN * (vb + vc);
            for ((got, want), slack) in
                pnp.into_iter()
                    .zip([-ib, -ic, p])
                    .zip([leak, leak, leak * vc])
            {
                assert!(
                    (got - want).abs() <= 1e-9 * want.abs() + slack,
                    "at {vb} V, {vc} V: {pnp:?} against {:?}",
                    [-ib, -ic, p]
                );
            }
        }
    }

    /// A probe of `q1` with `v` on `c'`, `b'` and `e'`.
    fn internal(circuit: &Circuit, v: [f64; 3]) -> Solution {
        let (id, _) = q1(&circuit.netlist);
        let mut x = Solution::zeros(circuit.layout.size());
        for (k, volts) in v.into_iter().enumerate() {
            let Node::Row(row) = circuit.layout.internal(id, k) else {
                panic!("an internal node has a row");
            };
            x.add(row, volts);
        }
        x
    }

    fn update_at(
        circuit: &Circuit,
        polarity: Polarity,
        v: [f64; 3],
        prior: [f64; 2],
    ) -> ([f64; 2], Update) {
        let (id, bjt) = q1(&circuit.netlist);
        let x = internal(circuit, v);
        let probe = Probe {
            layout: &circuit.layout,
            part: id,
            x: &x,
        };
        let mut next = [f64::NAN; 2];
        let report = update(bjt, polarity, &probe, &prior, &mut next);
        (next, report)
    }

    #[test]
    fn each_junction_limits_against_its_own_vcrit() {
        let circuit = Circuit::new(circuit("npn", ["c", "b", "gnd"], 2.0, &[])).unwrap();
        let be = junction_scale(1.0, IS).unwrap();
        let bc = junction_scale(2.0, IS).unwrap();
        assert!(be.vcrit < 1.0 && 1.0 < bc.vcrit && bc.vcrit < 2.0);
        let vbe = 1.0 - 0.4;
        let (next, report) = update_at(&circuit, Polarity::Npn, [0.0, 1.0, 0.4], [vbe, 0.0]);
        assert_eq!(next, [vbe, 1.0]);
        assert!(!report.limited);
        let (next, report) = update_at(&circuit, Polarity::Npn, [-1.0, 1.0, 0.4], [vbe, 0.0]);
        assert_eq!(next, [vbe, pnjlim(2.0, 0.0, bc.nvt, bc.vcrit).0]);
        assert!(report.limited);
    }

    #[test]
    fn a_converged_iterate_is_not_limited() {
        let circuit = Circuit::new(npn()).unwrap();
        for (polarity, s) in [(Polarity::Npn, 1.0), (Polarity::Pnp, -1.0)] {
            // At the second point `vbe - (vc - ve)` rounds one ulp away from `vb - vc`.
            for v in [
                [4.95, 0.65, 0.0],
                [4.95, 0.77, 0.01],
                [0.11, 0.76, 0.01],
                [-5.0, 0.0, 0.0],
            ] {
                let v = v.map(|volts| s * volts);
                let prior = [s * (v[B] - v[E]), s * (v[B] - v[C])];
                let (next, report) = update_at(&circuit, polarity, v, prior);
                assert_eq!(next.map(f64::to_bits), prior.map(f64::to_bits), "{v:?}");
                assert!(!report.limited, "{v:?}");
                assert_eq!(report.mismatch, 0.0, "{v:?}");
            }
        }
        // `0.2 - (1.08 - 0.0)` and `vgs - (vgs - vds)` at `(0.01, 1.08, 0.1)` each move a bit.
        // A `pmos` stores the same n-frame slots when its terminal voltages are negated.
        let mosfet = Circuit::new(open_mos(0.0)).unwrap();
        for (channel, sign) in [(Channel::N, 1.0), (Channel::P, -1.0)] {
            for v in [
                [0.2, 1.08, 0.0],
                [0.01, 1.08, 0.1],
                [5.0, 3.3, 0.0],
                [4.95, 2.53, 0.01],
            ] {
                let prior = [v[1] - v[2], v[0] - v[2]];
                let pins = v.map(|volts| sign * volts);
                let (next, report) = mos_update_at(&mosfet, channel, pins, prior);
                assert_eq!(
                    next.map(f64::to_bits),
                    prior.map(f64::to_bits),
                    "{channel:?} {v:?}"
                );
                assert!(!report.limited, "{channel:?} {v:?}");
                assert_eq!(report.mismatch, 0.0, "{channel:?} {v:?}");
            }
        }
    }

    #[test]
    fn off_state_current_is_gmin() {
        let netlist = npn();
        let params = Params::new(q1(&netlist).1);
        let (vbe, vbc) = (0.0, -5.0);
        let ibc = law(vbc, Junction::VT);
        let p = params.point(vbe, vbc);
        let junctions = -ibc * (1.0 - vbc / VAF) - ibc / BR;
        assert!(junctions < 1e-13, "{junctions}");
        assert!((p.ic - junctions - 5.0 * GMIN).abs() <= 1e-25, "{}", p.ic);
        assert!((p.ib - ibc / BR + 5.0 * GMIN).abs() <= 1e-25, "{}", p.ib);
        let model = Level1::new(m1(&open_mos(0.0)).1);
        for vds in [5.0, -0.2] {
            let (id, gm, gds) = model.id(0.0, vds);
            assert!((id - GMIN * vds).abs() <= 1e-25, "{id} at vds {vds}");
            assert_eq!(gm, 0.0, "{vds}");
            assert!((gds - GMIN).abs() <= 1e-25, "{gds} at vds {vds}");
        }
    }

    #[test]
    fn an_nmos_iterate_whose_id_misses_its_linearisation_is_not_converged() {
        let circuit = Circuit::new(open_mos(0.0)).unwrap();
        // Saturation. The solved gate is 0.1 V above the prior, so the square law
        // misses the linearised drain current by more than the tolerance.
        let (_, report) = mos_update_at(&circuit, Channel::N, [5.0, 3.1, 0.0], [3.0, 5.0]);
        assert!(!report.limited);
        assert!(report.mismatch > 1.0, "{}", report.mismatch);
    }

    #[test]
    fn an_iterate_whose_ib_misses_its_linearisation_is_not_converged() {
        let circuit = Circuit::new(npn()).unwrap();
        let params = Params::new(q1(&circuit.netlist).1);
        // Forward active, `vbc` moves alone. `ib` misses by about what `ic` misses, and `ic` is
        // 170 times larger, so only `ib` is out of tolerance.
        let prior = [0.77, 0.37];
        let old = params.point(prior[BE], prior[BC]);
        let vbc = 0.77 - 0.39;
        let ic = mismatch(
            old.ic + old.ic_bc * (vbc - old.vbc),
            params.point(prior[BE], vbc).ic,
        );
        assert!(ic < 1.0, "{ic}");
        for (polarity, s) in [(Polarity::Npn, 1.0), (Polarity::Pnp, -1.0)] {
            let v = [0.39, 0.77, 0.0].map(|volts| s * volts);
            let (_, report) = update_at(&circuit, polarity, v, prior);
            assert!(!report.limited);
            assert!(report.mismatch > 1.0, "{}", report.mismatch);
        }
    }

    /// `q1`'s base stepped from 0 to -1 V through `ohm` at 1 us. `tied` is the pin wired to the
    /// base, and the third pin is on ground. Both junctions stay reverse biased. The steps are
    /// short, because the engine's own hold that charge only loosely.
    fn stepped(tied: usize, ohm: f64) -> Netlist {
        let mut pins = ["gnd", "b", "gnd"];
        pins[tied] = "b";
        let parts = [
            q1_part("npn", pins, 1.0),
            format!(
                r#"{{ "name": "vin", "kind": "voltage_source", "pins": {{ "p": "in", "n": "gnd" }},
                    "voltage": {{ "kind": "pulse", "initial": {}, "pulsed": {},
                        "delay_ps": 1000000, "width_ps": 10000000, "period_ps": 20000000 }} }}"#,
                value(0.0, "V"),
                value(-1.0, "V")
            ),
            format!(
                r#"{{ "name": "rs", "kind": "resistor", "pins": {{ "a": "in", "b": "b" }},
                    "resistance": {}, "ratings": {{ "power": null }} }}"#,
                value(ohm, "ohm")
            ),
        ];
        let analysis =
            r#"{ "transient": { "stop_ps": 6000000, "max_step_ps": 10000, "grid_ps": 10000 } }"#;
        assemble(analysis, &["b", "in"], &parts)
    }

    /// With the collector on the base only `CJE` sees the step, and with the emitter there only
    /// `CJC`. Each charges through the source's resistance and the series resistances on its
    /// two ends, and every row of `#net.b` follows that time constant.
    #[test]
    fn a_base_step_charges_cje_and_cjc_each_with_its_own_time_constant() {
        let ohm = 100e3;
        for (tied, tau) in [(C, (ohm + RB + RE) * CJE), (E, (ohm + RB + RC) * CJC)] {
            let results = crate::simulate(&stepped(tied, ohm));
            assert!(
                results.diagnostics().is_empty(),
                "{:?}",
                results.diagnostics()
            );
            let trace = results.trace().unwrap();
            let b = "#net.b".parse::<Ref>().unwrap();
            let column = trace.columns().iter().position(|r| *r == b).unwrap();
            let mut worst = 0.0f64;
            for (at, v) in trace.time().iter().zip(trace.column(column)) {
                let since = (at.as_ps() as f64 - 1e6).max(0.0) * 1e-12;
                let want = -(1.0 - libm::exp(-since / tau));
                worst = worst.max((v - want).abs());
            }
            assert!(worst <= 1e-3, "pin {tied} on the base: {worst} V off");
        }
    }

    /// An edge on the collector of an off transistor kicks its base through `CJC`. The base, 0.12 us
    /// behind 10 kohm, is back at 0 V within the 0.1 mV a reading may move by 2.5 us later, at the
    /// engine's own steps too.
    #[test]
    fn an_off_base_keeps_nothing_of_an_edge_on_the_collector() {
        let parts = [
            q1_part("npn", ["c", "b", "gnd"], 1.0),
            format!(
                r#"{{ "name": "vin", "kind": "voltage_source", "pins": {{ "p": "in", "n": "gnd" }},
                    "voltage": {{ "kind": "step", "initial": {}, "final": {}, "at_ps": 1000000 }} }}"#,
                value(0.0, "V"),
                value(5.0, "V")
            ),
            resistor("rb", "b", "gnd", 10e3),
            resistor("rc", "in", "c", 1e3),
        ];
        let analysis = r#"{ "transient": { "stop_ps": 1000000000, "max_step_ps": 1000000000, "grid_ps": 100000 } }"#;
        let results = crate::simulate(&assemble(analysis, &["b", "c", "in"], &parts));
        let trace = results.trace().unwrap();
        let b = "#net.b".parse::<Ref>().unwrap();
        let column = trace.columns().iter().position(|r| *r == b).unwrap();
        for (at, v) in trace.time().iter().zip(trace.column(column)) {
            if at.as_ps() >= 3_500_000 {
                assert!(v.abs() <= 1e-4, "{v} V on the base at {at:?}");
            }
        }
    }

    const KP: f64 = 0.0468;
    const VTO: f64 = 1.08;
    const CGS: f64 = 55e-12;
    const CGD: f64 = 5e-12;
    const CDS: f64 = 20e-12;

    fn mos_part(kind: &str, pins: [&str; 3], lambda: f64) -> String {
        let [d, g, s] = pins;
        format!(
            r#"{{ "name": "m1", "kind": "{kind}",
                "pins": {{ "drain": "{d}", "gate": "{g}", "source": "{s}" }},
                "transconductance_parameter": {kp}, "threshold_voltage": {vto},
                "channel_length_modulation": {lambda},
                "gate_source_capacitance": {cgs}, "gate_drain_capacitance": {cgd},
                "drain_source_capacitance": {cds},
                "ratings": {{ "current": null, "power": null }} }}"#,
            kp = value(KP, "A/V^2"),
            vto = value(VTO, "V"),
            lambda = value(lambda, "1/V"),
            cgs = value(CGS, "F"),
            cgd = value(CGD, "F"),
            cds = value(CDS, "F"),
        )
    }

    fn resistor(name: &str, a: &str, b: &str, ohm: f64) -> String {
        format!(
            r#"{{ "name": "{name}", "kind": "resistor", "pins": {{ "a": "{a}", "b": "{b}" }},
                "resistance": {}, "ratings": {{ "power": null }} }}"#,
            value(ohm, "ohm")
        )
    }

    fn capacitor(name: &str, a: &str, b: &str, farad: f64) -> String {
        format!(
            r#"{{ "name": "{name}", "kind": "capacitor", "pins": {{ "a": "{a}", "b": "{b}" }},
                "capacitance": {}, "initial": null }}"#,
            value(farad, "F")
        )
    }

    fn source(name: &str, net: &str, volts: f64) -> String {
        format!(
            r#"{{ "name": "{name}", "kind": "voltage_source",
                "pins": {{ "p": "{net}", "n": "gnd" }}, "voltage": {} }}"#,
            value(volts, "V")
        )
    }

    /// `d`, `g` and `s` each have a DC path, so the gate is not floating.
    fn open_mos(lambda: f64) -> Netlist {
        let parts = [
            mos_part("nmos", ["d", "g", "s"], lambda),
            resistor("rd", "d", "gnd", 1e6),
            resistor("rg", "g", "gnd", 1e6),
            resistor("rs", "s", "gnd", 1e6),
        ];
        assemble(r#"{ "op": {} }"#, &["d", "g", "s"], &parts)
    }

    fn m1(netlist: &Netlist) -> (PartId, &Mosfet) {
        let id = netlist.part_id(&Name::new("m1").unwrap()).unwrap();
        let (_, part) = netlist.parts().nth(id.index()).unwrap();
        match &part.model {
            Model::Nmos(Nmos(mosfet)) => (id, mosfet),
            other => panic!("{other:?}"),
        }
    }

    fn mos_update_at(
        circuit: &Circuit,
        channel: Channel,
        v: [f64; 3],
        prior: [f64; 2],
    ) -> ([f64; 2], Update) {
        let (id, mosfet) = m1(&circuit.netlist);
        let mut x = Solution::zeros(circuit.layout.size());
        for (pin, volts) in mosfet.pins.into_iter().zip(v) {
            if let Node::Row(row) = Node::from(pin) {
                x.add(row, volts);
            }
        }
        let probe = Probe {
            layout: &circuit.layout,
            part: id,
            x: &x,
        };
        let mut next = [f64::NAN; 2];
        let report = mos_update(mosfet, channel, &probe, &prior, &mut next);
        (next, report)
    }

    fn within(got: f64, want: f64, slack: f64, what: &str) {
        assert!(
            (got - want).abs() <= slack,
            "{what}: {got} vs {want}, off by {}",
            (got - want).abs()
        );
    }

    /// `id`, `gm` and `gds` meet across cutoff, across saturation, and across `vds = 0`.
    /// Reverse mode is the terminal swap, so it equals `-f(vgs - vds, -vds)` plus `GMIN`.
    #[test]
    fn regions_meet_at_their_boundaries() {
        let lambda = 0.05;
        let model = Level1::new(m1(&open_mos(lambda)).1);
        let meet = |left: (f64, f64, f64), right: (f64, f64, f64), what: &str| {
            for (name, a, b) in [
                ("id", left.0, right.0),
                ("gm", left.1, right.1),
                ("gds", left.2, right.2),
            ] {
                within(a, b, 1e-6, &format!("{what} {name}"));
            }
        };
        for vds in [0.0, 0.4, 2.0, 8.0] {
            meet(
                model.id(VTO - 1e-6, vds),
                model.id(VTO + 1e-6, vds),
                "vgs = VTO",
            );
            let (id, gm, gds) = model.id(VTO, vds);
            within(id, GMIN * vds, 1e-18, "cutoff id");
            assert_eq!(gm, 0.0);
            within(gds, GMIN, 1e-18, "cutoff gds");
        }
        let vgs = 3.0;
        let vov = vgs - VTO;
        meet(
            model.id(vgs, vov - 1e-6),
            model.id(vgs, vov + 1e-6),
            "vds = vgs - VTO",
        );
        meet(model.id(vgs, -1e-6), model.id(vgs, 1e-6), "vds = 0");
        let (id, gm, gds) = model.id(vgs, 0.0);
        assert_eq!(id, 0.0);
        assert_eq!(gm, 0.0);
        within(gds, KP * vov + GMIN, 1e-12, "gds at vds = 0");

        for (vgs, vds) in [(3.0, 1.5), (2.0, 0.2), (0.5, 4.0), (4.0, 0.05)] {
            let neg = -vds;
            let (got_id, got_gm, got_gds) = model.id(vgs, neg);
            let (f, fg, fd) = model.forward(vgs - neg, -neg);
            assert_eq!(
                (got_id, got_gm, got_gds),
                (-f + GMIN * neg, -fg, fg + fd + GMIN),
                "reverse at vgs {vgs}, vds {neg}"
            );
        }

        let h = 1e-6;
        for (vgs, vds) in [
            (0.0, 4.0),
            (3.0, 0.4),
            (3.0, 6.0),
            (1.0, -2.0),
            (2.2, -0.3),
            (0.0, -0.2),
        ] {
            let (id, gm, gds) = model.id(vgs, vds);
            let gm_d = (model.id(vgs + h, vds).0 - model.id(vgs - h, vds).0) / (2.0 * h);
            let gds_d = (model.id(vgs, vds + h).0 - model.id(vgs, vds - h).0) / (2.0 * h);
            let rounding = 4.0 * f64::EPSILON * id.abs() / h;
            within(gm, gm_d, 1e-6 * gm_d.abs() + rounding + 1e-9, "gm");
            within(gds, gds_d, 1e-6 * gds_d.abs() + rounding + 1e-9, "gds");
        }
    }

    fn solved_op(netlist: &Netlist) -> std::collections::BTreeMap<String, f64> {
        let results = crate::simulate(netlist);
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        results
            .observations()
            .op()
            .unwrap()
            .values
            .iter()
            .map(|(reference, value)| (reference.to_string(), value.get()))
            .collect()
    }

    /// Level-1 drain current with `lambda` 0. Reverse bias swaps the terminals. `GMIN` stays on `vds`.
    fn square_law(vgs: f64, vds: f64) -> f64 {
        let (gate, drain, sign) = if vds >= 0.0 {
            (vgs, vds, 1.0)
        } else {
            (vgs - vds, -vds, -1.0)
        };
        let overdrive = gate - VTO;
        let channel = if overdrive <= 0.0 {
            0.0
        } else if drain >= overdrive {
            KP * overdrive * overdrive / 2.0
        } else {
            KP * drain * (overdrive - drain / 2.0)
        };
        sign * channel + GMIN * vds
    }

    /// A voltage source on the drain sinks the square-law current plus the node `GMIN`.
    #[test]
    fn drain_current_matches_the_square_law() {
        for (vd, vg, name) in [
            (5.0, 0.0, "cutoff"),
            (1.0, 5.0, "linear"),
            (5.0, 5.0, "saturation"),
            (-2.0, 0.0, "reverse"),
        ] {
            let want = square_law(vg, vd);
            let parts = [
                mos_part("nmos", ["d", "g", "gnd"], 0.0),
                source("vd", "d", vd),
                source("vg", "g", vg),
            ];
            let op = solved_op(&assemble(r#"{ "op": {} }"#, &["d", "g"], &parts));
            let (id, p) = (op["#m1.id"], op["#m1.p"]);
            within(id, want, 1e-9 * want.abs() + 1e-15, name);
            within(p, vd * id, 1e-15, name);
            within(op["#vd.i"] + id + GMIN * vd, 0.0, 1e-12, name);
            within(op["#vg.i"] + GMIN * vg, 0.0, 1e-15, name);
        }
    }

    /// A `pmos` at negated terminal voltages returns the negated drain current and the same power.
    /// The device `GMIN` flips with `vds`, so there is no extra leak to allow.
    #[test]
    fn pmos_is_nmos_mirrored() {
        for (vg, vd) in [(0.0, 5.0), (3.0, 5.0), (2.0, 0.3), (0.5, 4.0)] {
            let bias = |kind: &str, sign: f64| {
                let parts = [
                    mos_part(kind, ["d", "g", "gnd"], 0.0),
                    source("vd", "d", sign * vd),
                    source("vg", "g", sign * vg),
                ];
                solved_op(&assemble(r#"{ "op": {} }"#, &["d", "g"], &parts))
            };
            let n = bias("nmos", 1.0);
            let p = bias("pmos", -1.0);
            let (id, power) = (n["#m1.id"], n["#m1.p"]);
            assert!(id > 1e-15, "nmos id at vg {vg} V, vd {vd} V: {id}");
            for (name, got, want) in [("id", p["#m1.id"], -id), ("p", p["#m1.p"], power)] {
                assert!(
                    (got - want).abs() <= 1e-9 * want.abs() + 1e-12,
                    "{name} at vg {vg} V, vd {vd} V: {got} vs {want}"
                );
            }
        }
    }

    /// Drain at 12 V, gate at 5 V, 1 kohm from the source to ground.
    /// Those two readings are ngspice-42's operating point for this fit.
    #[test]
    fn a_source_follower_holds_the_source_off_ground() {
        let parts = [
            mos_part("nmos", ["d", "g", "s"], 0.0),
            source("vd", "d", 12.0),
            source("vg", "g", 5.0),
            resistor("rs", "s", "gnd", 1e3),
        ];
        let op = solved_op(&assemble(r#"{ "op": {} }"#, &["d", "g", "s"], &parts));
        within(op["#net.s"], 3.531516, 1e-5, "source");
        within(op["#m1.id"], 3.531516e-3, 1e-8, "id");
    }

    fn floating_nets(netlist: &Netlist) -> Vec<String> {
        crate::simulate(netlist)
            .diagnostics()
            .iter()
            .filter(|d| d.code() == "net.floating")
            .map(|d| d.refs()[0].to_string())
            .collect()
    }

    /// A gate on a capacitor and on nothing else has no DC path. A resistor to ground closes it.
    #[test]
    fn a_gate_reached_only_through_a_capacitor_is_floating() {
        let open = [
            mos_part("nmos", ["d", "g", "gnd"], 0.0),
            source("vdd", "vdd", 5.0),
            resistor("rd", "vdd", "d", 1e3),
            capacitor("cg", "g", "gnd", CGS),
        ];
        assert_eq!(
            floating_nets(&assemble(r#"{ "op": {} }"#, &["d", "g", "vdd"], &open)),
            ["#net.g"]
        );
        let held = [
            mos_part("nmos", ["d", "g", "gnd"], 0.0),
            source("vdd", "vdd", 5.0),
            resistor("rd", "vdd", "d", 1e3),
            capacitor("cg", "g", "gnd", CGS),
            resistor("rg", "g", "gnd", 1e6),
        ];
        assert_eq!(
            floating_nets(&assemble(r#"{ "op": {} }"#, &["d", "g", "vdd"], &held)),
            Vec::<String>::new()
        );
    }

    /// Drain tied to the gate leaves `CGS + CDS`. Source tied to the gate leaves `CGD + CDS`.
    /// A swap of `CGS` and `CGD` moves each time constant to the other.
    fn gate_step(drain_tied: bool) -> Netlist {
        let pins = if drain_tied {
            ["g", "g", "gnd"]
        } else {
            ["gnd", "g", "g"]
        };
        let parts = [
            mos_part("nmos", pins, 0.0),
            format!(
                r#"{{ "name": "vin", "kind": "voltage_source", "pins": {{ "p": "in", "n": "gnd" }},
                    "voltage": {{ "kind": "pulse", "initial": {}, "pulsed": {},
                        "delay_ps": 1000000, "width_ps": 100000000, "period_ps": 200000000 }} }}"#,
                value(0.0, "V"),
                value(-1.0, "V")
            ),
            resistor("rs", "in", "g", 100e3),
        ];
        let analysis = r#"{ "transient": { "stop_ps": 40000000, "max_step_ps": 1000000, "grid_ps": 100000 } }"#;
        assemble(analysis, &["g", "in"], &parts)
    }

    #[test]
    fn a_gate_step_charges_cgs_and_cgd_each_with_its_own_time_constant() {
        let ohm = 100e3;
        for (drain_tied, tau) in [(true, ohm * (CGS + CDS)), (false, ohm * (CGD + CDS))] {
            let results = crate::simulate(&gate_step(drain_tied));
            assert!(
                results.diagnostics().is_empty(),
                "{:?}",
                results.diagnostics()
            );
            let trace = results.trace().unwrap();
            let g = "#net.g".parse::<Ref>().unwrap();
            let column = trace.columns().iter().position(|r| *r == g).unwrap();
            let mut worst = 0.0f64;
            for (at, v) in trace.time().iter().zip(trace.column(column)) {
                let since = (at.as_ps() as f64 - 1e6).max(0.0) * 1e-12;
                let want = -(1.0 - libm::exp(-since / tau));
                worst = worst.max((v - want).abs());
            }
            assert!(
                worst <= 1e-3,
                "drain tied {drain_tied}: {worst} V off, tau {tau}"
            );
        }
    }

    /// `p` keeps the gate current. The trace has no `ig` column, so the resistor supplies it.
    #[test]
    fn pin_power_includes_the_gate_current() {
        let ohm = 1e6;
        let parts = [
            mos_part("nmos", ["d", "g", "gnd"], 0.0),
            format!(
                r#"{{ "name": "vin", "kind": "voltage_source", "pins": {{ "p": "in", "n": "gnd" }},
                    "voltage": {{ "kind": "pulse", "initial": {}, "pulsed": {},
                        "delay_ps": 1000000, "width_ps": 500000000, "period_ps": 1000000000 }} }}"#,
                value(0.0, "V"),
                value(5.0, "V")
            ),
            resistor("rg", "in", "g", ohm),
            source("vdd", "vdd", 5.0),
            resistor("rd", "vdd", "d", 1e3),
        ];
        let analysis = r#"{ "transient": { "stop_ps": 200000000, "max_step_ps": 1000000, "grid_ps": 1000000 } }"#;
        let results = crate::simulate(&assemble(analysis, &["d", "g", "in", "vdd"], &parts));
        assert!(
            results.diagnostics().is_empty(),
            "{:?}",
            results.diagnostics()
        );
        let trace = results.trace().unwrap();
        let column = |key: &str| {
            let reference = key.parse::<Ref>().unwrap();
            let index = trace
                .columns()
                .iter()
                .position(|r| *r == reference)
                .unwrap();
            trace.column(index)
        };
        let (id, p) = (column("#m1.id"), column("#m1.p"));
        let (vd, vg, vin) = (column("#net.d"), column("#net.g"), column("#net.in"));
        let mut gate_power = 0.0f64;
        for row in 0..id.len() {
            let ig = (vin[row] - vg[row]) / ohm - GMIN * vg[row];
            gate_power = gate_power.max((vg[row] * ig).abs());
            within(p[row], vd[row] * id[row] + vg[row] * ig, 1e-15, "p");
        }
        assert!(gate_power > 1e-9, "{gate_power}");
    }
}

/// A bipolar transistor. `npn` and `pnp` share it, and the kind is the polarity.
///
/// SPICE's Gummel-Poon model at its defaults, which is the transport form of Ebers-Moll with a
/// forward Early voltage, at 298.15 K with no temperature scaling. `RB`, `RC` and `RE` join
/// each pin to its internal node `b'`, `c'` or `e'`. With `vbe = s * (V(b') - V(e'))`,
/// `vbc = s * (V(b') - V(c'))`, `s` +1 for `npn` and -1 for `pnp`, and `VT` the junction's:
///
/// ```text
/// ibe = IS * (exp(vbe / (NF*VT)) - 1)
/// ibc = IS * (exp(vbc / (NR*VT)) - 1)
/// ic  = (ibe - ibc) * (1 - vbc/VAF) - ibc/BR - GMIN*vbc
/// ib  = ibe/BF + ibc/BR + GMIN*(vbe + vbc)
/// ```
///
/// Below `vbe = -3 * NF*VT`, `ibe` takes a `Junction`'s reverse law.
/// Below `vbc = -3 * NR*VT`, `ibc` does.
///
/// `s * ic` enters `c'` and `s * ib` enters `b'`. `CJE` is a constant capacitance from `b'` to
/// `e'`, and `CJC` from `b'` to `c'`. Every value is positive, as in a SPICE model card.
#[derive(Clone, Debug, PartialEq)]
pub struct Bjt {
    /// Nets of pins `collector`, `base`, `emitter`.
    pub pins: [NetId; 3],
    /// Ampere. `IS`.
    pub saturation_current: Value,
    /// Unit `1`. `BF`.
    pub forward_beta: Value,
    /// Unit `1`. `BR`.
    pub reverse_beta: Value,
    /// Unit `1`. `NF`.
    pub forward_emission: Value,
    /// Unit `1`. `NR`.
    pub reverse_emission: Value,
    /// Volt. `VAF`.
    pub early_voltage: Value,
    /// Ohm. `RB`.
    pub base_resistance: Value,
    /// Ohm. `RC`.
    pub collector_resistance: Value,
    /// Ohm. `RE`.
    pub emitter_resistance: Value,
    /// Farad. `CJE`.
    pub base_emitter_capacitance: Value,
    /// Farad. `CJC`.
    pub base_collector_capacitance: Value,
    /// Ampere. `IKF`, the forward knee current, above which high injection lowers the gain.
    /// `None` keeps the gain at `BF`, as an infinite `IKF` does.
    pub forward_knee_current: Option<Value>,
    /// Ampere, greater than 0. Bounds `|ic|`. `None` is an explicit `"current": null`.
    pub max_current: Option<Rating>,
    /// Watt, greater than 0. `None` is an explicit `"power": null`.
    pub max_power: Option<Rating>,
    /// The most voltage each pair of pins holds, by [`Bjt::PAIRS`].
    pub pair_limits: [Option<Value>; 3],
    /// The junction laws and gains, made from the fields above.
    params: Params,
}

impl Bjt {
    pub const PINS: [&'static str; 3] = ["collector", "base", "emitter"];
    /// Each pair of pins as the indexes in [`Self::PINS`] of the pin a sheet names first and of
    /// the pin it is over, with its key under `ratings`. Each limit is the magnitude of the
    /// voltage the junctions block: the first pin positive in an `npn`, negative in a `pnp`.
    pub const PAIRS: [(usize, usize, &'static str); 3] = [
        (0, 2, "ratings.collector_emitter_voltage"),
        (0, 1, "ratings.collector_base_voltage"),
        (2, 1, "ratings.emitter_base_voltage"),
    ];
}

/// A [`Bjt`] as an `npn`.
#[derive(Clone, Debug, PartialEq)]
pub struct Npn(pub Bjt);

/// A [`Bjt`] as a `pnp`. Every junction voltage and pin current is an `npn`'s negated.
#[derive(Clone, Debug, PartialEq)]
pub struct Pnp(pub Bjt);

/// Level 1 MOSFET equations in the n-channel frame, with the bulk tied to the source, so
/// `W/L` is folded into `KP` and there is no body effect. No temperature scaling. An `nmos`
/// evaluates them at the terminal voltages. A `pmos` negates each terminal voltage on the way
/// in and the drain current on the way out.
///
/// With `vgs = V(gate) - V(source)` and `vds = V(drain) - V(source)`, and `vds >= 0`:
///
/// ```text
/// cutoff, vgs <= VTO:                 id = 0
/// saturation, vds >= vgs - VTO:       id = KP/2 * (vgs - VTO)^2 * (1 + LAMBDA*vds)
/// linear:                             id = KP * vds * (vgs - VTO - vds/2) * (1 + LAMBDA*vds)
/// ```
///
/// `vds < 0` swaps the terminals, `id = -f(vgs - vds, -vds)`. `id` then gains `GMIN * vds`,
/// which is ngspice-42's drain-bulk `gmin` once the bulk sits on the source and `is` is 0.
/// The gate draws no DC current. `CGS`, `CGD` and `CDS` are constant capacitances between the pins.
#[derive(Clone, Debug, PartialEq)]
pub struct Mosfet {
    /// Nets of pins `drain`, `gate`, `source`.
    pub pins: [NetId; 3],
    /// Ampere per volt squared. `KP`. Greater than 0.
    pub transconductance_parameter: Value,
    /// Volt. `VTO`. Any finite value, so a depletion device can state a negative threshold.
    pub threshold_voltage: Value,
    /// Per volt. `LAMBDA`. Zero is a flat saturation current.
    pub channel_length_modulation: Value,
    /// Farad. From gate to source.
    pub gate_source_capacitance: Value,
    /// Farad. From gate to drain.
    pub gate_drain_capacitance: Value,
    /// Farad. From drain to source.
    pub drain_source_capacitance: Value,
    /// Volt, greater than 0. Datasheet body diode forward voltage (magnitude for `pmos`).
    /// Reverse bias past this threshold warns `mosfet.body_diode` because the model has no body
    /// diode.
    pub body_diode_forward_voltage: Option<Value>,
    /// Ampere, greater than 0. Bounds `|id|`. `None` is an explicit `"current": null`.
    pub max_current: Option<Rating>,
    /// Watt, greater than 0. `None` is an explicit `"power": null`.
    pub max_power: Option<Rating>,
    /// The most voltage each pair of pins holds, by [`Mosfet::PAIRS`].
    pub pair_limits: [Option<Value>; 3],
}

impl Mosfet {
    pub const PINS: [&'static str; 3] = ["drain", "gate", "source"];
    /// Each pair of pins as the indexes in [`Self::PINS`] of the pin a sheet names first and of
    /// the pin it is over, with its key under `ratings`. A drain's limit is the magnitude of the
    /// voltage the channel blocks: the drain positive in an `nmos`, negative in a `pmos`. The
    /// gate's over the source holds either way.
    pub const PAIRS: [(usize, usize, &'static str); 3] = [
        (0, 2, "ratings.drain_source_voltage"),
        (1, 2, "ratings.gate_source_voltage"),
        (0, 1, "ratings.drain_gate_voltage"),
    ];
}

/// A [`Mosfet`] as an `nmos`.
#[derive(Clone, Debug, PartialEq)]
pub struct Nmos(pub Mosfet);

/// A [`Mosfet`] as a `pmos`. Every terminal voltage and the drain current is an `nmos`'s negated.
#[derive(Clone, Debug, PartialEq)]
pub struct Pmos(pub Mosfet);

/// A MOSFET's kind. It sets the sign of every terminal voltage and of the drain current.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Channel {
    N,
    P,
}

impl Channel {
    fn sign(self) -> f64 {
        match self {
            Channel::N => 1.0,
            Channel::P => -1.0,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireBjt {
    pub(crate) name: String,
    pins: PinMap,
    saturation_current: WireValue,
    forward_beta: WireValue,
    reverse_beta: WireValue,
    forward_emission: WireValue,
    reverse_emission: WireValue,
    early_voltage: WireValue,
    base_resistance: WireValue,
    collector_resistance: WireValue,
    emitter_resistance: WireValue,
    base_emitter_capacitance: WireValue,
    base_collector_capacitance: WireValue,
    /// Absent on a BJT written before it had one.
    #[serde(default)]
    forward_knee_current: Option<WireValue>,
    ratings: WireBjtRatings,
}

/// The current and the power are required, as a number or `null`. A pair of pins with no key
/// has no limit, as one of `null` has none.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireBjtRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    power: Option<WireRating>,
    #[serde(default)]
    collector_emitter_voltage: Option<WireValue>,
    #[serde(default)]
    collector_base_voltage: Option<WireValue>,
    #[serde(default)]
    emitter_base_voltage: Option<WireValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireMosfet {
    pub(crate) name: String,
    pins: PinMap,
    transconductance_parameter: WireValue,
    threshold_voltage: WireValue,
    channel_length_modulation: WireValue,
    gate_source_capacitance: WireValue,
    gate_drain_capacitance: WireValue,
    drain_source_capacitance: WireValue,
    /// Absent on a MOSFET written before it had one.
    #[serde(default)]
    body_diode_forward_voltage: Option<WireValue>,
    ratings: WireMosfetRatings,
}

/// As [`WireBjtRatings`].
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireMosfetRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    power: Option<WireRating>,
    #[serde(default)]
    drain_source_voltage: Option<WireValue>,
    #[serde(default)]
    gate_source_voltage: Option<WireValue>,
    #[serde(default)]
    drain_gate_voltage: Option<WireValue>,
}

/// The limit of each pair of pins in `pairs`, whose keys are in the order of `values`.
fn resolve_pairs(
    part: &Ref,
    pairs: [(usize, usize, &'static str); 3],
    values: [Option<WireValue>; 3],
    out: &mut Vec<Diagnostic>,
) -> Option<[Option<Value>; 3]> {
    let [first, second, third] = values;
    let mut limit = |k: usize, value| resolve_limit(part, pairs[k].2, "V", value, out);
    let limits = [limit(0, first), limit(1, second), limit(2, third)];
    let [first, second, third] = limits;
    Some([first?, second?, third?])
}

fn resolve_bjt(ctx: ParseCtx<'_>, wire: WireBjt) -> Option<Bjt> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Bjt::PINS, &wire.pins.0, nets, out);
    let mut positive =
        |field: &'static str, unit, value| resolve_value(part_ref, field, unit, true, value, out);
    let is = positive("saturation_current", "A", wire.saturation_current);
    let bf = positive("forward_beta", "1", wire.forward_beta);
    let br = positive("reverse_beta", "1", wire.reverse_beta);
    let nf = positive("forward_emission", "1", wire.forward_emission);
    let nr = positive("reverse_emission", "1", wire.reverse_emission);
    let vaf = positive("early_voltage", "V", wire.early_voltage);
    let rb = positive("base_resistance", "ohm", wire.base_resistance);
    let rc = positive("collector_resistance", "ohm", wire.collector_resistance);
    let re = positive("emitter_resistance", "ohm", wire.emitter_resistance);
    let cje = positive(
        "base_emitter_capacitance",
        "F",
        wire.base_emitter_capacitance,
    );
    let cjc = positive(
        "base_collector_capacitance",
        "F",
        wire.base_collector_capacitance,
    );
    let ikf = match wire.forward_knee_current {
        None => Some(None),
        Some(ikf) => positive("forward_knee_current", "A", ikf).map(Some),
    };
    let ratings = wire.ratings;
    let max_current = resolve_rating(part_ref, "ratings.current", "A", ratings.current, out);
    let max_power = resolve_rating(part_ref, "ratings.power", "W", ratings.power, out);
    let pair_limits = resolve_pairs(
        part_ref,
        Bjt::PAIRS,
        [
            ratings.collector_emitter_voltage,
            ratings.collector_base_voltage,
            ratings.emitter_base_voltage,
        ],
        out,
    );
    let mut faults = Vec::new();
    if let Some(is) = &is {
        for (field, n) in [("forward_emission", &nf), ("reverse_emission", &nr)] {
            if let Some(n) = n
                && let Err(fault) = junction_scale(n.si.get(), is.si.get())
            {
                let at = (fault.field(field), fault.value(n.si.get(), is.si.get()));
                // Both junctions share `saturation_current`, which breaks the rule once.
                if !faults.contains(&at) {
                    faults.push(at);
                }
            }
        }
    }
    let junctions = faults.is_empty();
    for (field, value) in faults {
        out.push(Diagnostic::NetlistValue {
            part: part_ref.clone(),
            field: field.into(),
            value,
            rule: ValueRule::FiniteJunction,
        });
    }
    if !junctions {
        return None;
    }
    let (pins, is, bf, br, nf, nr, vaf) = (pins?, is?, bf?, br?, nf?, nr?, vaf?);
    let (rb, rc, re, cje, cjc, ikf) = (rb?, rc?, re?, cje?, cjc?, ikf?);
    let params = Params::of(&is, &nf, &nr, &bf, &br, &vaf, ikf.as_ref());
    Some(Bjt {
        pins,
        saturation_current: is,
        forward_beta: bf,
        reverse_beta: br,
        forward_emission: nf,
        reverse_emission: nr,
        early_voltage: vaf,
        base_resistance: rb,
        collector_resistance: rc,
        emitter_resistance: re,
        base_emitter_capacitance: cje,
        base_collector_capacitance: cjc,
        forward_knee_current: ikf,
        max_current: max_current?,
        max_power: max_power?,
        pair_limits: pair_limits?,
        params,
    })
}

pub(crate) fn resolve_npn(ctx: ParseCtx<'_>, wire: WireBjt) -> Option<Npn> {
    resolve_bjt(ctx, wire).map(Npn)
}

pub(crate) fn resolve_pnp(ctx: ParseCtx<'_>, wire: WireBjt) -> Option<Pnp> {
    resolve_bjt(ctx, wire).map(Pnp)
}

pub(crate) fn resolve_mosfet(ctx: ParseCtx<'_>, wire: WireMosfet) -> Option<Mosfet> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, Mosfet::PINS, &wire.pins.0, nets, out);
    let lambda_number = wire.channel_length_modulation.value.get();
    let (kp, cgs, cgd, cds) = {
        let mut positive = |field: &'static str, unit, value| {
            resolve_value(part_ref, field, unit, true, value, out)
        };
        (
            positive(
                "transconductance_parameter",
                "A/V^2",
                wire.transconductance_parameter,
            ),
            positive("gate_source_capacitance", "F", wire.gate_source_capacitance),
            positive("gate_drain_capacitance", "F", wire.gate_drain_capacitance),
            positive(
                "drain_source_capacitance",
                "F",
                wire.drain_source_capacitance,
            ),
        )
    };
    let vto = resolve_value(
        part_ref,
        "threshold_voltage",
        "V",
        false,
        wire.threshold_voltage,
        out,
    );
    let lambda = resolve_value(
        part_ref,
        "channel_length_modulation",
        "1/V",
        false,
        wire.channel_length_modulation,
        out,
    )
    .and_then(|value| {
        if lambda_number < 0.0 {
            out.push(Diagnostic::NetlistValue {
                part: part_ref.clone(),
                field: "channel_length_modulation".into(),
                value: lambda_number,
                rule: ValueRule::NonNegative,
            });
            None
        } else {
            Some(value)
        }
    });
    let body_diode_forward_voltage = match wire.body_diode_forward_voltage {
        None => Some(None),
        Some(vf) => {
            resolve_value(part_ref, "body_diode_forward_voltage", "V", true, vf, out).map(Some)
        }
    };
    let ratings = wire.ratings;
    let max_current = resolve_rating(part_ref, "ratings.current", "A", ratings.current, out);
    let max_power = resolve_rating(part_ref, "ratings.power", "W", ratings.power, out);
    let pair_limits = resolve_pairs(
        part_ref,
        Mosfet::PAIRS,
        [
            ratings.drain_source_voltage,
            ratings.gate_source_voltage,
            ratings.drain_gate_voltage,
        ],
        out,
    );
    Some(Mosfet {
        pins: pins?,
        transconductance_parameter: kp?,
        threshold_voltage: vto?,
        channel_length_modulation: lambda?,
        gate_source_capacitance: cgs?,
        gate_drain_capacitance: cgd?,
        drain_source_capacitance: cds?,
        body_diode_forward_voltage: body_diode_forward_voltage?,
        max_current: max_current?,
        max_power: max_power?,
        pair_limits: pair_limits?,
    })
}

pub(crate) fn resolve_nmos(ctx: ParseCtx<'_>, wire: WireMosfet) -> Option<Nmos> {
    resolve_mosfet(ctx, wire).map(Nmos)
}

pub(crate) fn resolve_pmos(ctx: ParseCtx<'_>, wire: WireMosfet) -> Option<Pmos> {
    resolve_mosfet(ctx, wire).map(Pmos)
}

macro_rules! bjt_kind {
    ($kind:ident, $polarity:expr) => {
        impl Kind for $kind {
            fn pins(&self) -> &[NetId] {
                &self.0.pins
            }
            fn unknowns(&self) -> Unknowns {
                Unknowns {
                    internal_nodes: 3,
                    bare_internal: true,
                    branches: 2,
                    junctions: 2,
                }
            }
            fn charges(&self) -> Vec<OwnedCapacitor> {
                charges(&self.0)
            }
            fn inductors(&self) -> Vec<OwnedInductor> {
                Vec::new()
            }
            #[inline]
            fn stamp(&self, stamp: &mut Stamp<'_>) {
                self::stamp(&self.0, $polarity, stamp);
            }
            fn reads_iterate(&self) -> bool {
                true
            }
            fn initial(&self, out: &mut [f64]) {
                initial(&self.0, out);
            }
            fn update(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) -> Update {
                update(&self.0, $polarity, probe, prior, next)
            }
            fn stamp_settled(
                &self,
                _before: &Probe<'_>,
                _after: &Probe<'_>,
                prior: &[f64],
                next: &[f64],
            ) -> bool {
                crate::newton::voltage_settled(prior[BE], next[BE])
                    && crate::newton::voltage_settled(prior[BC], next[BC])
            }
            /// The base to each other pin, because each junction conducts.
            fn dc_paths(&self) -> &'static [(usize, usize)] {
                &[(0, 1), (1, 2)]
            }
            fn quantities(&self) -> &'static [Quantity] {
                &[Quantity::Ib, Quantity::Ic, Quantity::P]
            }
            fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
                let current = self.0.max_current.as_ref().map(|v| (Quantity::Ic, v));
                (current, self.0.max_power.as_ref())
            }
            fn observe(&self, probe: &Probe<'_>, _at: Time, _side: Side) -> Option<Observed> {
                Some(Observed::values(observe(&self.0, probe), 3))
            }
            fn conduction(&self) -> Conduction {
                Conduction::Switches(0, 2)
            }
        }
    };
}

bjt_kind!(Npn, Polarity::Npn);
bjt_kind!(Pnp, Polarity::Pnp);

/// The channel linearised at the n-frame slot voltages, then the three pin capacitors.
///
/// Both voltage and current flip for a `pmos`, so the conductances stay. The constant current
/// takes the sign. The capacitor currents are the physical pin currents.
fn mos_stamp(mosfet: &Mosfet, channel: Channel, stamp: &mut Stamp<'_>) {
    let model = Level1::new(mosfet);
    let sign = channel.sign();
    let (vgs, vds) = (stamp.junction(VGS), stamp.junction(VDS));
    let (id, gm, gds) = model.id(vgs, vds);
    let [d, g, s] = mosfet.pins.map(Node::from);
    stamp.add(d, g, gm);
    stamp.add(d, s, -gm - gds);
    stamp.add(d, d, gds);
    stamp.add(s, g, -gm);
    stamp.add(s, s, gm + gds);
    stamp.add(s, d, -gds);
    stamp.current(d, s, sign * (id - gm * vgs - gds * vds));
    for cap in mos_capacitors(mosfet) {
        stamp_capacitor(stamp, cap.k, cap.ends, cap.farad, None);
    }
}

/// `id` and `p`. `id` is the channel current plus the capacitor currents into the drain pin.
fn mos_observe(mosfet: &Mosfet, channel: Channel, probe: &Probe<'_>) -> Observed {
    let sign = channel.sign();
    let [vd, vg, vs] = mosfet.pins.map(|pin| probe.v(pin));
    let id_channel = sign * Level1::new(mosfet).id(sign * (vg - vs), sign * (vd - vs)).0;
    let i_cgs = probe.branch(0);
    let i_cgd = probe.branch(1);
    let i_cds = probe.branch(2);
    let id = id_channel + i_cds - i_cgd;
    let ig = i_cgs + i_cgd;
    Observed::values([id, (vd - vs) * id + (vg - vs) * ig, 0.0], 2)
}

macro_rules! mos_kind {
    ($kind:ident, $channel:expr) => {
        impl Kind for $kind {
            fn pins(&self) -> &[NetId] {
                &self.0.pins
            }
            fn unknowns(&self) -> Unknowns {
                Unknowns {
                    internal_nodes: 0,
                    bare_internal: false,
                    branches: 3,
                    junctions: 2,
                }
            }
            fn charges(&self) -> Vec<OwnedCapacitor> {
                mos_capacitors(&self.0).to_vec()
            }
            fn inductors(&self) -> Vec<OwnedInductor> {
                Vec::new()
            }
            #[inline]
            fn stamp(&self, stamp: &mut Stamp<'_>) {
                mos_stamp(&self.0, $channel, stamp);
            }
            fn reads_iterate(&self) -> bool {
                true
            }
            /// Both slots start at 0. The square law needs no `vcrit`.
            fn initial(&self, out: &mut [f64]) {
                out[VGS] = 0.0;
                out[VDS] = 0.0;
            }
            fn update(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) -> Update {
                mos_update(&self.0, $channel, probe, prior, next)
            }
            fn stamp_settled(
                &self,
                _before: &Probe<'_>,
                _after: &Probe<'_>,
                prior: &[f64],
                next: &[f64],
            ) -> bool {
                if crate::newton::voltage_settled(prior[VGS], next[VGS])
                    && crate::newton::voltage_settled(prior[VDS], next[VDS])
                {
                    return true;
                }
                // In cutoff both directions stamp `gm = 0`, `gds = GMIN`, and zero constant
                // current regardless of terminal voltages.
                let vto = self.0.threshold_voltage.si.get();
                let cutoff = |vgs: f64, vds: f64| {
                    if vds >= 0.0 {
                        vgs <= vto
                    } else {
                        vgs - vds <= vto
                    }
                };
                cutoff(prior[VGS], prior[VDS]) && cutoff(next[VGS], next[VDS])
            }
            /// The drain to the source. The gate joins nothing.
            fn dc_paths(&self) -> &'static [(usize, usize)] {
                &[(0, 2)]
            }
            fn quantities(&self) -> &'static [Quantity] {
                &[Quantity::Id, Quantity::P]
            }
            fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
                let current = self.0.max_current.as_ref().map(|v| (Quantity::Id, v));
                (current, self.0.max_power.as_ref())
            }
            fn observe(&self, probe: &Probe<'_>, _at: Time, _side: Side) -> Option<Observed> {
                Some(mos_observe(&self.0, $channel, probe))
            }
            fn conduction(&self) -> Conduction {
                Conduction::Switches(0, 2)
            }
        }
    };
}

mos_kind!(Nmos, Channel::N);
mos_kind!(Pmos, Channel::P);
