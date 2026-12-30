//! What a run's capacitors hold at t = 0, when the supplies come on.
//!
//! A capacitor with no `initial` starts a run charged, as the operating point leaves it, so a
//! rail stands at its level from the first step. An open contact's insulation and a transistor
//! that is off would charge one too, given days, and then nothing is left to charge once the
//! contact closes. [`start`] finds those, and they start empty.

use std::collections::BTreeSet;

use orbe_model::Time;

use crate::active;
use crate::diagnostic::Diagnostic;
use crate::mna::{Solution, Solver};
use crate::name::Ref;
use crate::netlist::{Contact, Model, Netlist, PartId};
use crate::newton::{Circuit, Conditions, History, Iterate};
use crate::op::{self, Settled};
use crate::passive::Capacitor;
use crate::topology;

/// Siemens across each capacitor in [`History::Leaky`]. An off transistor passes 1e-12 S there,
/// and what charges a capacitor in earnest passes far more.
pub(crate) const BLEED: f64 = 1e-9;

/// A capacitor was charged through leakage alone when no more than this share of its voltage is
/// left once the open contacts pass nothing and [`BLEED`] empties it.
const LEFT_SHARE: f64 = 0.1;

/// V. A capacitor charged to less than this has nothing to lose.
const CHARGED_V: f64 = 0.1;

/// Farad. A capacitor over this draws a surge worth a word when a supply charges it.
const SURGE_FARAD: f64 = 47e-6;

/// Ohm. A resistor of this or more on the way from a capacitor's supply round to its return holds
/// the surge down, to 50 mA at 5 V.
const SURGE_OHM: f64 = 100.0;

/// The capacitors with no `initial`.
fn free(netlist: &Netlist) -> impl Iterator<Item = (PartId, &Capacitor)> {
    netlist.parts().filter_map(|(id, part)| match &part.model {
        Model::Capacitor(cap) if cap.initial.is_none() => Some((id, cap)),
        _ => None,
    })
}

/// The voltage `cap` holds in `solution`, from its first pin to its second. No current runs
/// through its series resistance at t = 0.
fn held(cap: &Capacitor, solution: &Solution) -> f64 {
    solution.voltage(cap.pins[0]) - solution.voltage(cap.pins[1])
}

/// Whether anything in the circuit may pass only leakage at t = 0: a contact, or a transistor.
fn blocks(netlist: &Netlist) -> bool {
    netlist.parts().any(|(_, part)| match &part.model {
        Model::Switch(switch) => *switch.schedule.before(Time::ZERO) == Contact::Open,
        Model::Npn(_)
        | Model::Pnp(_)
        | Model::Nmos(_)
        | Model::Pmos(_)
        | Model::Relay(_)
        | Model::HBridge(_)
        | Model::ChangeoverSwitch(_) => true,
        _ => false,
    })
}

/// The start solve under `history`.
pub(crate) fn settle(
    circuit: &Circuit,
    solver: &mut Solver,
    cores: &[active::Core],
    history: History<'_>,
) -> Result<Settled, Diagnostic> {
    let conditions = Conditions {
        history,
        ..Conditions::NOMINAL
    };
    op::settle(
        circuit,
        solver,
        conditions,
        Iterate::initial(circuit),
        None,
        circuit.power_on(),
        cores,
        &[],
        None,
        op::OP_BUDGET,
    )
}

/// A run's t = 0, where each capacitor that only leakage charges starts empty. `cores` are the
/// chips' before it.
///
/// Emptying one can leave its charge to the next one in series with it, so it looks again after
/// each solve until leakage alone charges none.
pub(crate) fn start(
    circuit: &Circuit,
    solver: &mut Solver,
    cores: &[active::Core],
) -> Result<Settled, Diagnostic> {
    let mut start = settle(circuit, solver, cores, History::Start)?;
    let netlist = &circuit.netlist;
    let charged = |start: &Settled, id, cap: &Capacitor, empty: &BTreeSet<PartId>| {
        !empty.contains(&id) && held(cap, &start.iterate.solution).abs() >= CHARGED_V
    };
    let mut empty = BTreeSet::new();
    if !blocks(netlist) || !free(netlist).any(|(id, cap)| charged(&start, id, cap, &empty)) {
        return Ok(start);
    }
    // Its own solver, so a circuit with nothing to empty solves on as it did.
    let mut leaky = Solver::new(&circuit.layout);
    let Ok(leaky) = settle(circuit, &mut leaky, cores, History::Leaky) else {
        return Ok(start);
    };
    loop {
        let before = empty.len();
        for (id, cap) in free(netlist) {
            let left = held(cap, &leaky.iterate.solution).abs();
            let volts = held(cap, &start.iterate.solution).abs();
            if charged(&start, id, cap, &empty) && left <= LEFT_SHARE * volts {
                empty.insert(id);
            }
        }
        if empty.len() == before {
            return Ok(start);
        }
        // A circuit that does not solve so keeps the start it has.
        let Ok(next) = settle(circuit, solver, cores, History::Empty(&empty)) else {
            return Ok(start);
        };
        start = next;
    }
}

/// A `capacitor.power_on_surge` for each capacitor placed in the scene, not inside a part, that
/// `start` holds charged from a supply with nothing between them to hold the current down.
pub(crate) fn surges(netlist: &Netlist, start: &Solution) -> Vec<Diagnostic> {
    free(netlist)
        .filter_map(|(id, cap)| {
            let volts = held(cap, start);
            let farad = cap.capacitance.si.get();
            let name = &netlist.part(id).name;
            let mut ends = cap.pins;
            if volts < 0.0 {
                ends.reverse();
            }
            let surges = farad > SURGE_FARAD
                && volts.abs() >= CHARGED_V
                && topology::scene_part(name) == name.as_str()
                && topology::loops_under(netlist, ends, SURGE_OHM);
            surges.then(|| Diagnostic::CapacitorPowerOnSurge {
                part: Ref::Part(name.clone()),
                farads: farad,
                volts: volts.abs(),
            })
        })
        .collect()
}
