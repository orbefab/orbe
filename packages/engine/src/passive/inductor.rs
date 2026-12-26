use crate::netlist::Rating;
use orbe_model::Time;
use serde::Deserialize;

use crate::element::{Observed, OwnedCapacitor, OwnedInductor, StoreEnd, TWO_PIN, Update};
use crate::mna::{Probe, Stamp, Unknowns};
use crate::name::Quantity;
use crate::netlist::json::{ParseCtx, PinMap, WireValue, resolve_pins, resolve_value};
use crate::netlist::{Conduction, Kind, NetId, Value};
use crate::newton::{History, Side};

/// Seconds. A held inductor sits beside `HOLD / L` siemens, the backward Euler companion of a
/// step this long, the dual of a held capacitor's `HOLD / C` ohm. An exact hold would leave two
/// inductors in series with nothing but gmin to share a difference in their currents.
const HOLD: f64 = 1e-15;

/// A coil that ends at `b`, the part's only store, so its branch is 0. `stamp_coil` puts `ohm`
/// from the coil's other end to internal node 0, and the inductance from there to `b`. An
/// inductor is one, and so is a relay's coil.
pub(crate) fn coil(b: NetId, henry: f64, ohm: f64) -> OwnedInductor {
    OwnedInductor {
        k: 0,
        ends: [StoreEnd::Internal(0), StoreEnd::Net(b)],
        henry,
        ohm,
    }
}

fn owned(inductor: &Inductor) -> OwnedInductor {
    coil(
        inductor.pins[1],
        inductor.inductance.si.get(),
        inductor.series_resistance.si.get(),
    )
}

/// `coil`'s resistance from `a` to internal node 0, and its inductance.
pub(crate) fn stamp_coil(stamp: &mut Stamp<'_>, a: NetId, coil: OwnedInductor) {
    let x = stamp.internal(0);
    stamp.conductance(a, x, 1.0 / coil.ohm);
    stamp_inductor(stamp, coil.k, coil.ends, coil.henry);
}

/// Stamp inductor `k` from `ends[0]` to `ends[1]`. Its branch, the part's after its capacitors',
/// is the current entering `ends[0]`. The operating point is a short. A restart holds the current
/// in the solution before the edge, scaled with the sources. A step follows the step's
/// companion, `v = g * i + rhs`, read from the currents in the accepted solutions it reads, and
/// stamps it as `i = v / g - rhs / g`.
pub(crate) fn stamp_inductor(stamp: &mut Stamp<'_>, k: usize, ends: [StoreEnd; 2], henry: f64) {
    let [x, b] = ends.map(|end| end.node(stamp.layout, stamp.part));
    let branch = stamp.layout.flux_branch(stamp.part, k);
    stamp.branch_current(x, b, branch);
    match stamp.conditions.history {
        History::Start | History::Leaky | History::Empty(_) => {
            stamp.branch_row(x, b, branch, 0.0, 1.0, 0.0)
        }
        History::Restart { previous } => {
            let i0 = stamp.probe(previous).branch(branch);
            let scale = stamp.conditions.source_scale;
            stamp.branch_row(x, b, branch, 1.0, -HOLD / henry, i0 * scale);
        }
        History::Step(step) => {
            let (g, rhs) = step.companion(henry, |x| stamp.probe(x).branch(branch));
            stamp.branch_row(x, b, branch, 1.0, -1.0 / g, -rhs / g);
        }
    }
}

/// An ideal inductance in series with a resistance. `a` reaches the inductance through the
/// resistance. A short behind the resistance at the operating point.
#[derive(Clone, Debug, PartialEq)]
pub struct Inductor {
    /// Nets of pins `a`, `b`.
    pub pins: [NetId; 2],
    /// Henry, greater than 0.
    pub inductance: Value,
    /// Ohm, greater than 0.
    pub series_resistance: Value,
}

impl Inductor {
    pub const PINS: [&'static str; 2] = ["a", "b"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireInductor {
    pub(crate) name: String,
    pins: PinMap,
    inductance: WireValue,
    series_resistance: WireValue,
}

pub(crate) fn resolve_inductor(ctx: ParseCtx<'_>, wire: WireInductor) -> Option<Inductor> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let WireInductor {
        pins,
        inductance,
        series_resistance,
        ..
    } = wire;

    let pins = resolve_pins(name, Inductor::PINS, &pins.0, nets, out);
    let inductance = resolve_value(part_ref, "inductance", "H", true, inductance, out);
    let series_resistance = resolve_value(
        part_ref,
        "series_resistance",
        "ohm",
        true,
        series_resistance,
        out,
    );
    match (pins, inductance, series_resistance) {
        (Some(pins), Some(inductance), Some(series_resistance)) => Some(Inductor {
            pins,
            inductance,
            series_resistance,
        }),
        _ => None,
    }
}

impl Kind for Inductor {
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
        vec![owned(self)]
    }
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        stamp_coil(stamp, self.pins[0], owned(self));
    }
    fn reads_iterate(&self) -> bool {
        false
    }
    fn initial(&self, _out: &mut [f64]) {}
    fn update(&self, _probe: &Probe<'_>, _prior: &[f64], _next: &mut [f64]) -> Update {
        Update::default()
    }
    /// A short behind its resistance.
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        &[(0, 1)]
    }
    fn quantities(&self) -> &'static [Quantity] {
        TWO_PIN
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        (None, None)
    }
    fn observe(&self, probe: &Probe<'_>, _at: Time, _side: Side) -> Option<Observed> {
        Some(Observed::two_pin(self.pins, probe.branch(0), probe))
    }
    fn conduction(&self) -> Conduction {
        Conduction::Other
    }
}
