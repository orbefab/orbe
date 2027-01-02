//! A brushed DC motor, its winding and its shaft solved together as one circuit.
//!
//! One motor constant `K` is both the back-EMF per unit of speed and the torque per ampere,
//! since in SI units the two are the same number for any motor. The shaft's equation
//! `J dω/dt = K i - T(ω)` is the current law of a node whose voltage is the back-EMF
//! `u = K ω`. Multiplying by `1 / K` turns the inertia into a capacitance `J / K²`, the viscous
//! friction into a conductance `B / K²`, and the friction and load torques into a current
//! `T / K`, all from that shaft node to ground. The armature current `i` flows into the shaft
//! node, and the winding is `a`, the resistance, the inductance, then a source of `u` volts to
//! `b`, in series. The source takes `u i` from the circuit, and the shaft gets `K i ω`, the same
//! power. The capacitor's charge energy `½ (J / K²) u²` is the rotor's `½ J ω²`, and the
//! conductance and the friction current take exactly the friction's power, so the motor makes
//! no energy and loses none the shaft does not.
//!
//! The shaft node sits on ground, not on `b`, because Newton settles a node to a share of its
//! own voltage. With `b` on a 6 V drain, a back-EMF read as the difference of two 6 V nodes
//! carried millivolts of that slack, and the inertia's millifarads turned it into charge that
//! drove the step to picoseconds.
//!
//! A motor with a gearbox on it is the same circuit. Its shaft here is the rotor's, and
//! `gear_ratio` only turns the load at the output shaft and the speed read there into the rotor's.

use orbe_model::Time;
use serde::Deserialize;

use crate::diagnostic::ValueRule;
use crate::element::{Observed, OwnedCapacitor, OwnedInductor, StoreEnd, Update};
use crate::finite::Finite;
use crate::mna::{Node, Probe, Stamp, Unknowns};
use crate::name::Quantity;
use crate::netlist::json::{
    AMPERE, ParseCtx, PinMap, WireRating, WireValue, bounded, resolve_pins, resolve_rating,
    resolve_value,
};
use crate::netlist::{Conduction, Kind, NetId, Rating, Value};
use crate::passive::capacitor::stamp_capacitor;
use crate::passive::inductor::stamp_inductor;
use crate::semiconductor::junction::mismatch;

/// The shaft speed, rad/s, over which the friction and load torques turn from one direction to
/// the other. A shaft held below the torque that starts it creeps at a speed on this scale,
/// faster the nearer the torque is to the one that starts it.
pub(crate) const KNEE_SPEED: f64 = 0.01;

/// Revolutions per minute in one radian per second.
pub(crate) const RPM_PER_RAD_S: f64 = 60.0 / (2.0 * std::f64::consts::PI);

const A: usize = 0;
const B: usize = 1;
/// Internal node 0 sits between the resistance and the inductance.
const WINDING: usize = 0;
/// Internal node 1 sits between the inductance and the back-EMF source.
const EMF: usize = 1;
/// Internal node 2 is the shaft, its voltage over ground the back-EMF `K ω`.
const SHAFT: usize = 2;
/// Branch 0 carries the inertia's current, branch 1 the inductance's, branch 2 the source's.
const SOURCE_BRANCH: usize = 2;

/// A brushed DC motor. `a` through `resistance` to internal node 0, then `inductance` to
/// internal node 1, with `loss_resistance` across the inductance, then a source of the back-EMF
/// `K ω` to `b`. Internal node 2 is the shaft, whose voltage over ground is that back-EMF. The
/// winding current flows into it, and from it to ground sit the rotor inertia as
/// `inertia / K²` farad, held at 0 V at the operating point so the shaft starts at rest,
/// the viscous friction as `viscous_friction / K²` siemens, and the friction and load
/// torques as `(friction_torque + load_torque / gear_ratio) / K * tanh(ω / KNEE_SPEED)` ampere.
/// Current into `a` turns the shaft forward.
#[derive(Clone, Debug, PartialEq)]
pub struct DcMotor {
    /// Nets of pins `a`, `b`.
    pub pins: [NetId; 2],
    /// Ohm, greater than 0. The terminal resistance, brushes included.
    pub resistance: Value,
    /// Henry, greater than 0.
    pub inductance: Value,
    /// Ohm, greater than 0, across the inductance: the iron and eddy losses that damp the
    /// winding's ringing with the capacitance around it. `None` leaves the inductance lossless.
    pub loss_resistance: Option<Value>,
    /// V*s/rad, greater than 0. `K`, the back-EMF per unit of shaft speed, and the same number
    /// in N*m/A, the shaft torque per ampere.
    pub motor_constant: Value,
    /// kg*m^2, greater than 0. The rotor's moment of inertia.
    pub inertia: Value,
    /// N*m, at least 0. The friction torque, which opposes the turn at any speed.
    pub friction_torque: Value,
    /// N*m*s/rad, at least 0. The torque per unit of speed that opposes the turn.
    pub viscous_friction: Value,
    /// N*m, at least 0. A load on the output shaft that opposes the turn, as friction does.
    pub load_torque: Value,
    /// The turns of the rotor in one turn of the output shaft, greater than 0. 1 with no gearbox.
    /// `inertia` and both frictions are the rotor's, with what the gearbox adds to them.
    pub gear_ratio: Value,
    /// Ampere on the winding. `None` when the part states no current rating.
    pub max_current: Option<Rating>,
    /// Volt, greater than 0. The top of the operating range, checked on its RMS average unless
    /// `basis` says otherwise. `None` when the part states none.
    pub max_voltage: Option<Rating>,
}

impl DcMotor {
    pub const PINS: [&'static str; 2] = ["a", "b"];

    /// The capacitance that stands for the rotor's inertia, farad.
    pub(crate) fn inertia_farad(&self) -> f64 {
        self.inertia.si.get() / (self.k() * self.k())
    }

    /// The conductance that stands for the viscous friction, siemens.
    pub(crate) fn viscous_siemens(&self) -> f64 {
        self.viscous_friction.si.get() / (self.k() * self.k())
    }

    /// The current that stands for the friction and load torques at full speed, ampere.
    pub(crate) fn friction_ampere(&self) -> f64 {
        let load = self.load_torque.si.get() / self.gear_ratio.si.get();
        (self.friction_torque.si.get() + load) / self.k()
    }

    /// The back-EMF at `KNEE_SPEED`, volt.
    pub(crate) fn knee_volts(&self) -> f64 {
        self.k() * KNEE_SPEED
    }

    fn k(&self) -> f64 {
        self.motor_constant.si.get()
    }

    /// The friction and load current at back-EMF `u`, with its slope.
    fn friction(&self, u: f64) -> (f64, f64) {
        let amps = self.friction_ampere();
        let knee = self.knee_volts();
        let t = libm::tanh(u / knee);
        (amps * t, amps / knee * (1.0 - t * t))
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireDcMotor {
    pub(crate) name: String,
    pins: PinMap,
    resistance: WireValue,
    inductance: WireValue,
    #[serde(default)]
    loss_resistance: Option<WireValue>,
    motor_constant: WireValue,
    inertia: WireValue,
    friction_torque: WireValue,
    #[serde(default)]
    viscous_friction: Option<WireValue>,
    #[serde(default)]
    load_torque: Option<WireValue>,
    #[serde(default)]
    gear_ratio: Option<WireValue>,
    #[serde(default)]
    ratings: WireDcMotorRatings,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct WireDcMotorRatings {
    #[serde(default)]
    current: Option<WireRating>,
    #[serde(default)]
    voltage: Option<WireRating>,
}

const NEWTON_METRE: &str = "N*m";

pub(crate) fn resolve_dc_motor(ctx: ParseCtx<'_>, wire: WireDcMotor) -> Option<DcMotor> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, DcMotor::PINS, &wire.pins.0, nets, out);
    let mut positive =
        |field: &'static str, unit, value| resolve_value(part_ref, field, unit, true, value, out);
    let resistance = positive("resistance", "ohm", wire.resistance);
    let inductance = positive("inductance", "H", wire.inductance);
    let loss_resistance = match wire.loss_resistance {
        None => Some(None),
        Some(value) => positive("loss_resistance", "ohm", value).map(Some),
    };
    let motor_constant = positive("motor_constant", "V*s/rad", wire.motor_constant);
    let inertia = positive("inertia", "kg*m^2", wire.inertia);
    let gear_ratio = match wire.gear_ratio {
        None => Finite::new(1.0).map(|si| Value { si }),
        Some(value) => positive("gear_ratio", "1", value),
    };
    let mut non_negative = |field: &'static str, unit, value: Option<WireValue>| match value {
        None => Some(Value {
            si: Finite::new(0.0).expect("0 is finite"),
        }),
        Some(value) => bounded(
            part_ref,
            field,
            unit,
            value,
            |number| (number < 0.0).then_some(ValueRule::NonNegative),
            out,
        ),
    };
    let friction_torque = non_negative("friction_torque", NEWTON_METRE, Some(wire.friction_torque));
    let viscous_friction = non_negative("viscous_friction", "N*m*s/rad", wire.viscous_friction);
    let load_torque = non_negative("load_torque", NEWTON_METRE, wire.load_torque);
    let max_current = resolve_rating(
        part_ref,
        "ratings.current",
        AMPERE,
        wire.ratings.current,
        out,
    );
    let max_voltage = resolve_rating(part_ref, "ratings.voltage", "V", wire.ratings.voltage, out);
    Some(DcMotor {
        pins: pins?,
        resistance: resistance?,
        inductance: inductance?,
        loss_resistance: loss_resistance?,
        motor_constant: motor_constant?,
        inertia: inertia?,
        friction_torque: friction_torque?,
        viscous_friction: viscous_friction?,
        load_torque: load_torque?,
        gear_ratio: gear_ratio?,
        max_current: max_current?,
        max_voltage: max_voltage?,
    })
}

impl Kind for DcMotor {
    fn pins(&self) -> &[NetId] {
        &self.pins
    }
    /// The winding node, the node before the source and the shaft node, the inertia's branch,
    /// the inductance's and the source's, and the friction's back-EMF as a junction slot.
    fn unknowns(&self) -> Unknowns {
        Unknowns {
            internal_nodes: 3,
            branches: 3,
            junctions: 1,
            ..Unknowns::default()
        }
    }
    fn charges(&self) -> Vec<OwnedCapacitor> {
        vec![OwnedCapacitor {
            k: 0,
            ends: [StoreEnd::Internal(SHAFT), StoreEnd::Net(NetId::GROUND)],
            farad: self.inertia_farad(),
        }]
    }
    fn inductors(&self) -> Vec<OwnedInductor> {
        vec![OwnedInductor {
            k: 0,
            ends: [StoreEnd::Internal(WINDING), StoreEnd::Internal(EMF)],
            henry: self.inductance.si.get(),
            ohm: self.resistance.si.get(),
        }]
    }
    /// The source's row holds `V(emf) - V(b) = V(shaft)`, the shaft node's row takes the
    /// source's current in, and the friction is linearised at the junction slot's back-EMF.
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        let [a, b] = self.pins;
        let winding = stamp.internal(WINDING);
        let emf = stamp.internal(EMF);
        let shaft = stamp.internal(SHAFT);
        stamp.conductance(a, winding, 1.0 / self.resistance.si.get());
        stamp_inductor(
            stamp,
            0,
            [StoreEnd::Internal(WINDING), StoreEnd::Internal(EMF)],
            self.inductance.si.get(),
        );
        if let Some(loss) = &self.loss_resistance {
            stamp.conductance(winding, emf, 1.0 / loss.si.get());
        }
        stamp.branch_current(emf, b, SOURCE_BRANCH);
        stamp.branch_row(emf, b, SOURCE_BRANCH, 0.0, 1.0, 0.0);
        let source = Node::Row(stamp.layout.branch_row(stamp.part, SOURCE_BRANCH));
        stamp.add(source, shaft, -1.0);
        stamp.add(shaft, source, -1.0);
        stamp_capacitor(
            stamp,
            0,
            [StoreEnd::Internal(SHAFT), StoreEnd::Net(NetId::GROUND)],
            self.inertia_farad(),
            Some(0.0),
        );
        let viscous = self.viscous_siemens();
        if viscous > 0.0 {
            stamp.conductance(shaft, Node::Ground, viscous);
        }
        let u = stamp.junction(0);
        let (amps, slope) = self.friction(u);
        stamp.conductance(shaft, Node::Ground, slope);
        stamp.current(shaft, Node::Ground, amps - slope * u);
    }
    fn reads_iterate(&self) -> bool {
        true
    }
    fn initial(&self, out: &mut [f64]) {
        out[0] = 0.0;
    }
    /// A step that would carry the back-EMF from one side of the friction's knee to the other
    /// stops at 0, where the slope is steepest, so Newton cannot swing across the flat tails.
    fn update(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) -> Update {
        let solved = probe.internal(SHAFT);
        let old = prior[0];
        let crosses = old.abs() > self.knee_volts() && solved * old < 0.0;
        next[0] = if crosses { 0.0 } else { solved };
        let (amps, slope) = self.friction(old);
        let linear = amps + slope * (solved - old);
        let (actual, _) = self.friction(solved);
        Update::whole(crosses, mismatch(linear, actual))
    }
    fn linearise(&self, probe: &Probe<'_>, prior: &[f64], next: &mut [f64]) {
        let solved = probe.internal(SHAFT);
        let old = prior[0];
        let crosses = old.abs() > self.knee_volts() && solved * old < 0.0;
        next[0] = if crosses { 0.0 } else { solved };
    }
    fn stamp_settled(
        &self,
        _before: &Probe<'_>,
        _after: &Probe<'_>,
        prior: &[f64],
        next: &[f64],
    ) -> bool {
        crate::newton::voltage_settled(prior[0], next[0])
    }
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        &[(A, B)]
    }
    fn quantities(&self) -> &'static [Quantity] {
        &[Quantity::I, Quantity::V, Quantity::P, Quantity::Rpm]
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        (
            self.max_current
                .as_ref()
                .map(|rating| (Quantity::I, rating)),
            None,
        )
    }
    /// The current in at `a`, the terminal voltage, the power taken in, and the output shaft's
    /// speed.
    fn observe(
        &self,
        probe: &Probe<'_>,
        _at: Time,
        _side: crate::newton::Side,
    ) -> Option<Observed> {
        let [a, b] = self.pins;
        let i = probe.branch(SOURCE_BRANCH);
        let v = probe.v(a) - probe.v(b);
        let rotor = probe.internal(SHAFT) / self.k() * RPM_PER_RAD_S;
        let rpm = rotor / self.gear_ratio.si.get();
        Some(Observed::values([i, v, v * i, rpm], 4))
    }
    /// Its resistance limits the current, as a resistor's does.
    fn conduction(&self) -> Conduction {
        Conduction::Limits
    }
}
