//! Inputs a caller declares before it makes them, as `orbe test` does from its script.

use crate::finite::Finite;
use crate::name::Name;
use crate::netlist::Contact;
use crate::run_folder::Results;
use crate::world::Quantity;

use super::super::*;
use super::fixtures::*;
use super::inputs::{ends_as_its_landings, level, recorded, set};
use super::session::{assert_same_folder, finish};
use crate::session::{Input, Planned, Rejected, Setting, State, WorldChange};

/// `v1` jumps from 1 V to 2 V at [`JUMP_PS`] into 1 kohm and 5 pF, a 5 ns time constant, so the
/// 1 ns first step after the jump is rejected and the accepted step ends before that attempt
/// did. `sw1` puts 1 kohm across the capacitor and bounces in 50 ns. `p1` divides `v1` onto 5 pF
/// at its wiper, and `rl` reads the world's light.
const DECLARED: &[u8] = br#"{
  "version": 1,
  "seed": 5,
  "analysis": { "transient": { "stop_ps": 20000000, "max_step_ps": 100000, "grid_ps": 500000 } },
  "ground": "gnd",
  "nets": ["gnd", "vcc", "vout", "nw"],
  "world": { "light": { "value": 300.0, "unit": "lx" } },
  "parts": [
    {
      "name": "v1",
      "kind": "voltage_source",
      "pins": { "p": "vcc", "n": "gnd" },
      "voltage": {
        "kind": "steps",
        "initial": { "value": 1.0, "unit": "V" },
        "events": [{ "t_ps": 5000000, "level": { "value": 2.0, "unit": "V" } }]
      }
    },
    {
      "name": "r1",
      "kind": "resistor",
      "pins": { "a": "vcc", "b": "vout" },
      "resistance": { "value": 1000.0, "unit": "ohm" },
      "ratings": { "power": null }
    },
    {
      "name": "c1",
      "kind": "capacitor",
      "pins": { "a": "vout", "b": "gnd" },
      "capacitance": { "value": 5e-12, "unit": "F" },
      "initial": null
    },
    {
      "name": "sw1",
      "kind": "switch",
      "pins": { "a": "vout", "b": "gnd" },
      "on_resistance": { "value": 1000.0, "unit": "ohm" },
      "off_resistance": { "value": 1e9, "unit": "ohm" },
      "initial": "open",
      "events": [],
      "bounce": {
        "window": { "value": 50000, "unit": "ps" },
        "max_bounces": { "value": 2, "unit": "1" }
      }
    },
    {
      "name": "p1",
      "kind": "potentiometer",
      "pins": { "a": "vcc", "wiper": "nw", "b": "gnd" },
      "resistance": { "value": 10000.0, "unit": "ohm" },
      "position": { "value": 0.5, "unit": "1" }
    },
    {
      "name": "c2",
      "kind": "capacitor",
      "pins": { "a": "nw", "b": "gnd" },
      "capacitance": { "value": 5e-12, "unit": "F" },
      "initial": null
    },
    {
      "name": "rl",
      "kind": "resistor",
      "pins": { "a": "vout", "b": "gnd" },
      "resistance": { "kind": "world", "quantity": "light", "curve": { "kind": "power",
        "x": { "value": 10.0, "unit": "lx" },
        "y": { "value": 10000.0, "unit": "ohm" },
        "exponent": { "value": -1.0, "unit": "1" },
        "max": { "value": 1000000.0, "unit": "ohm" } } },
      "ratings": { "power": null }
    }
  ]
}"#;

const JUMP_PS: u64 = 5_000_000;
const STOP_PS: u64 = 20_000_000;

/// `sw1`'s bounce window and the 2 ns gap after it.
const SETTLE_PS: u64 = 52_000;

/// A time after `after` that an attempt toward an accepted step reached past while the step
/// itself ended before it. An input asked for there lands at the end of that attempt unless
/// it was declared.
fn crossed(after: u64) -> u64 {
    let mut session = recorded(DECLARED, Rows::Grid, BUDGET);
    loop {
        let State::Running { accepted, next, .. } = &session.state else {
            panic!("no attempt after {after} ps reached past its step");
        };
        let (at, reach) = (accepted.at.as_ps(), accepted.reach.as_ps());
        if at > after && reach > at + 1 {
            return at + (reach - at) / 2;
        }
        let next = next.at;
        session.advance_to(next);
    }
}

fn input(planned: Input) -> Planned {
    Planned::Input(planned)
}

fn light(at: u64, lux: f64) -> Planned {
    Planned::World(WorldChange {
        quantity: Quantity::Light,
        at: Time::from_ps(at),
        value: Finite::new(lux).unwrap(),
    })
}

fn contact(part: &str, at: u64, to: Contact) -> Planned {
    input(set(part, at, to))
}

/// Each kind of input a script makes: a switch's contact, a potentiometer's position and a
/// world change.
fn each_kind(at: u64) -> [Planned; 3] {
    [
        contact("sw1", at, Contact::Closed),
        input(level("p1", at, 0.8)),
        light(at, 50.0),
    ]
}

/// A fresh session that records every accepted step, declares `declared`, then makes each of
/// `planned` at its time, after a call that stops 1 ps short of it. Returns where each landed.
fn run(declared: &[Planned], planned: &[Planned]) -> (Session, Vec<Result<Time, Rejected>>) {
    let mut session = recorded(DECLARED, Rows::Steps, BUDGET);
    session.declare(declared);
    let landed = planned
        .iter()
        .map(|planned| {
            let at = planned.at();
            session.advance_to(Time::from_ps(at.as_ps() - 1));
            session.advance_to(at);
            make(&mut session, planned)
        })
        .collect();
    (session, landed)
}

fn make(session: &mut Session, planned: &Planned) -> Result<Time, Rejected> {
    match planned {
        Planned::Input(input) => session.apply(input).map(|applied| applied.at),
        Planned::World(change) => session.set(change).map(|applied| applied.at),
    }
}

fn stop(session: &mut Session) {
    let stop = transient(&session.circuit.netlist).stop;
    session.advance_to(stop);
}

/// Advances `session`, which records every accepted step, to its stop, and checks that a batch
/// run of its netlist with each input it took writes the same rows, so it takes the same
/// steps.
fn takes_the_batch_steps(mut session: Session) {
    stop(&mut session);
    let landings = session.circuit.netlist.clone();
    let mut diagnostics = Vec::new();
    let outcome = run_with(
        &landings,
        &transient(&landings),
        Vec::new(),
        BUDGET,
        Rows::Steps,
        &mut diagnostics,
    );
    let batch = Results::new(outcome.observations, outcome.trace, diagnostics);
    assert_same_folder(DECLARED, &landings, &finish(session), &batch);
}

/// Without a declaration each kind lands at the end of the attempt that crossed its time. With
/// one it lands at that time, and the session writes the folder of a batch run with the input
/// scheduled there.
#[test]
fn a_declared_input_lands_at_its_time_and_takes_the_batch_steps() {
    let at = crossed(JUMP_PS);
    for planned in each_kind(at) {
        let (_, late) = run(&[], std::slice::from_ref(&planned));
        let late = late[0].unwrap();
        assert!(
            late.as_ps() > at,
            "{planned:?} lands at {late:?} undeclared"
        );
        let once = std::slice::from_ref(&planned);
        let (session, landed) = run(once, once);
        assert_eq!(landed, [Ok(Time::from_ps(at))], "{planned:?}");
        takes_the_batch_steps(session);
        let mut session = recorded(DECLARED, Rows::Grid, BUDGET);
        session.declare(once);
        session.advance_to(Time::from_ps(at));
        assert_eq!(make(&mut session, &planned), Ok(Time::from_ps(at)));
        ends_as_its_landings(session);
    }
}

/// Every kind declared for one time lands there, and the one restart there takes them all.
#[test]
fn inputs_declared_for_one_time_all_land_there() {
    let at = crossed(JUMP_PS);
    let planned = each_kind(at);
    let (session, landed) = run(&planned, &planned);
    assert_eq!(landed, [Ok(Time::from_ps(at)); 3]);
    takes_the_batch_steps(session);
}

/// `declare` says where each input lands: a second contact on `sw1` waits out its bounce
/// window, a level on `v1` waits 2 ns after its jump, and an input the session would refuse
/// declares nothing. A run that declares those
/// takes the same steps as one that declares only the first, and lands every input where it does.
#[test]
fn a_moved_or_refused_input_runs_as_if_it_were_not_declared() {
    let at = crossed(JUMP_PS);
    let later = at + 1_000_000;
    let planned = [
        contact("sw1", at, Contact::Closed),
        contact("sw1", at, Contact::Open),
        input(level("v1", at, 1.5)),
        contact("sw1", later, Contact::Open),
        contact("r1", later, Contact::Closed),
        contact("nope", later, Contact::Closed),
        input(level("p1", later, 1.5)),
        input(Input {
            part: Name::new("v1").unwrap(),
            at: Time::from_ps(later),
            setting: Setting::Contact(Contact::Closed),
        }),
        light(later, 300.0),
        light(STOP_PS, 50.0),
    ];
    let mut session = recorded(DECLARED, Rows::Grid, BUDGET);
    let moved = Time::from_ps(at + SETTLE_PS);
    let after_jump = Time::from_ps(JUMP_PS + 2_000);
    assert!(at < after_jump.as_ps(), "the level is moved");
    let mut declared = vec![None; planned.len()];
    declared[..3].copy_from_slice(&[Some(Time::from_ps(at)), Some(moved), Some(after_jump)]);
    assert_eq!(session.declare(&planned), declared);

    let (mut all, landed) = run(&planned, &planned);
    let (mut first, first_landed) = run(&planned[..1], &planned);
    assert_eq!(landed, first_landed);
    assert_eq!(
        landed[..3],
        [Ok(Time::from_ps(at)), Ok(moved), Ok(after_jump)]
    );
    assert_eq!(landed[3], Err(Rejected::NoChange));
    stop(&mut all);
    stop(&mut first);
    let landings = all.circuit.netlist.clone();
    assert_same_folder(DECLARED, &landings, &finish(all), &finish(first));
    let (session, _) = run(&planned, &planned);
    takes_the_batch_steps(session);
}

/// Declaring nothing withdraws what was declared, and the held step, which the declaration cut
/// short, is solved again without it.
#[test]
fn a_withdrawn_declaration_leaves_the_run_as_it_was() {
    let mut plain = recorded(DECLARED, Rows::Steps, BUDGET);
    let (from, at) = loop {
        let State::Running { accepted, next, .. } = &plain.state else {
            panic!("no step after the jump is longer than 10 ns");
        };
        let (from, to) = (accepted.at.as_ps(), next.at.as_ps());
        if from > JUMP_PS && to - from > 10_000 {
            break (from, from + (to - from) / 2);
        }
        let next = next.at;
        plain.advance_to(next);
    };
    let (mut withdrawn, _) = run(&each_kind(at), &[]);
    withdrawn.advance_to(Time::from_ps(from));
    assert_eq!(withdrawn.next_at(), Some(Time::from_ps(at)));
    withdrawn.declare(&[]);
    assert_eq!(withdrawn.next_at(), plain.next_at());
    stop(&mut withdrawn);
    stop(&mut plain);
    let netlist = plain.circuit.netlist.clone();
    assert_same_folder(DECLARED, &netlist, &finish(withdrawn), &finish(plain));
}

/// A step held at a declared time reads, before the input lands, as the batch run's row there.
#[test]
fn a_probe_at_a_held_step_is_its_row() {
    let at = crossed(JUMP_PS);
    let planned = contact("sw1", at, Contact::Closed);
    let mut session = recorded(DECLARED, Rows::Grid, BUDGET);
    session.declare(std::slice::from_ref(&planned));
    session.advance_to(Time::from_ps(at));
    let State::Running {
        accepted,
        now,
        next,
    } = &session.state
    else {
        panic!("the session ended");
    };
    assert!(accepted.at.as_ps() < at && now.as_ps() == at && next.at.as_ps() == at);
    let row = next.row.clone();
    let probe = session.probe().unwrap();
    assert_eq!((probe.at(), probe.values()), (Time::from_ps(at), &row[..]));
}
