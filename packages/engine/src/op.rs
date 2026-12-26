use orbe_model::Time;

use crate::netlist::Netlist;

use crate::diagnostic::{Diagnostic, Solve};
use crate::finite::Finite;

use crate::run_folder::OpPoint;

use crate::name::Ref;

use crate::active::{self, Actives};
use crate::chip;
use crate::ladder::{self, Next, Rung};
use crate::mna::Solver;
use crate::newton::{Circuit, Conditions, Failure, History, Iterate, Side, newton};
use crate::observe::{self, Columns};
use crate::ratings::{Ratings, Timing};
use crate::watch::Levels;

pub(crate) const OP_BUDGET: u32 = 100;

/// The most solves `settle` runs at one time before the chips are `chip.unsettled`. Chips
/// have no propagation delay, so two that keep flipping each other at one time never settle.
const SETTLE_ROUNDS: u32 = 8;

/// The operating point, with a finding per rating it breaks.
pub(crate) fn run(netlist: &Netlist, diagnostics: &mut Vec<Diagnostic>) -> Option<OpPoint> {
    let columns = Columns::new(netlist);
    let (circuit, cores, states, row) = match solve(netlist, &columns) {
        Ok(solved) => solved,
        Err(diagnostic) => {
            diagnostics.push(diagnostic);
            return None;
        }
    };
    let mut ratings = Ratings::new(
        netlist,
        &circuit.actives,
        circuit.gate_states(),
        &columns,
        Timing::Point,
    );
    ratings.sample(Time::ZERO, &row, &cores, &states);
    ratings.seed_temperatures(&row, netlist.world());
    diagnostics.extend(ratings.findings());
    diagnostics.extend(ratings.temperatures(netlist.world(), None, None));
    Some(observe::op_point(&columns, &row))
}

/// The operating point's row, with the circuit, the power-on cores and the chip states it was
/// solved with.
#[allow(clippy::type_complexity)]
fn solve(
    netlist: &Netlist,
    columns: &Columns,
) -> Result<(Circuit, Vec<active::Core>, Vec<chip::State>, Vec<Finite>), Diagnostic> {
    let circuit = Circuit::new(netlist.clone())?;
    let start = Iterate::initial(&circuit);
    let mut cores = Actives::power_on(&circuit);
    let settled = settle(
        &circuit,
        &mut Solver::new(&circuit.layout),
        Conditions::NOMINAL,
        start,
        None,
        circuit.power_on(),
        &cores,
        &[],
        None,
        OP_BUDGET,
    )?;
    for &(k, switch) in &settled.switched {
        cores[k].apply_gate_switch(switch);
    }
    let row = observe::observe(
        &circuit,
        columns,
        &settled.iterate.solution,
        Time::ZERO,
        Side::Before,
    )?;
    Ok((circuit, cores, settled.chips, row))
}

/// A solve the chips agree with: its chip states, and the levels they read on it.
pub(crate) struct Settled {
    pub(crate) iterate: Iterate,
    pub(crate) chips: Vec<chip::State>,
    pub(crate) levels: Levels,
    /// Whether the first solve converged from the guess.
    pub(crate) guessed: bool,
    /// Supply-gate transitions during settle, in round order, including re-applying
    /// `supply_powered` when a gate that powered up at this instant sees its watch levels move
    /// in a later settle round.
    pub(crate) switched: Vec<(usize, active::GateSwitch)>,
    /// Whether any active chip's gate switched or its power-up drive/draw changed during settle.
    pub(crate) image_changed: bool,
}

/// The ladder at `base` with `chips` in force, from `start`, with `budget` per rung. Under
/// `History::Start` that is the operating point, and under `History::Restart` the operating
/// point with every capacitor held. Then every chip reacts to the levels on that solve, and
/// while any state changed it solves again. `prior` is the levels just before, `None` at
/// t = 0. Levels are read only on the solve that converged at `base`, never on a fallback
/// rung. Without a chip it is one climb.
///
/// `initially_switched` carries any supply-gate transitions applied on the landing at this
/// instant before settle; any gate that powered up at this instant (there or in an earlier
/// settle round) re-runs `supply_powered` if its watch levels change in a later round, and
/// triggers another round if its drives or draw change.
///
/// A gated chip still turning on and off after [`SETTLE_ROUNDS`] failed to start: its supply
/// carries it with no load and not with the chip on. From here on it loads its supply while off,
/// and the rounds start over. Then the supply settles below the minimum, and the chip starts
/// when something feeds it better, as a pressed button does.
///
/// A `guess` starts the first solve instead of `start`, Newton alone with
/// [`GUESS_BUDGET`](crate::session::predict::GUESS_BUDGET). When that does not converge the
/// first solve is the climb from `start`, as without a guess.
#[allow(clippy::too_many_arguments)]
pub(crate) fn settle(
    circuit: &Circuit,
    solver: &mut Solver,
    base: Conditions<'_>,
    start: Iterate,
    guess: Option<Iterate>,
    chips: Vec<chip::State>,
    cores: &[active::Core],
    initially_switched: &[(usize, active::GateSwitch)],
    prior: Option<&Levels>,
    budget: u32,
) -> Result<Settled, Diagnostic> {
    let mut chips = chips;
    let mut start = start;
    let mut guess = guess;
    let mut guessed = false;
    let mut prior = prior.cloned();
    let mut changed = Vec::new();
    // The chip whose supply gate alone switched in the last round, and in the one before too.
    let (mut lone, mut weak) = (None, None);
    let mut settled_cores: Option<Vec<active::Core>> = None;
    let mut switched = Vec::new();
    let mut image_changed = false;
    let mut powered: Vec<(usize, orbe_model::Levels)> = initially_switched
        .iter()
        .filter_map(|&(k, switch)| match switch {
            active::GateSwitch::Powered(levels) => Some((k, levels)),
            active::GateSwitch::Released => None,
        })
        .collect();
    let (mut rounds, mut switched_before) = (0, 0);
    loop {
        if rounds == SETTLE_ROUNDS {
            if !circuit.load_failed_starts(&mut chips, &switched[switched_before..]) {
                break;
            }
            (rounds, switched_before) = (0, switched.len());
        }
        rounds += 1;
        let conditions = Conditions {
            chips: &chips,
            cores: settled_cores.as_deref().unwrap_or(cores),
            ..base
        };
        // Levels are read on this round's drives and contacts.
        let now = circuit.moment(
            conditions.at,
            conditions.side(),
            conditions.cores,
            conditions.chips,
        );
        let undriven = circuit.drivers.undriven(&now, &circuit.watches);
        let budget_from_guess = crate::session::predict::GUESS_BUDGET.min(budget);
        let iterate = match guess
            .take()
            .map(|guess| newton(circuit, solver, &conditions, guess, budget_from_guess))
        {
            Some(Ok(converged)) => {
                guessed = true;
                converged.iterate
            }
            Some(Err(_)) | None => climb(circuit, solver, conditions, start, |_| budget)?,
        };
        let levels = circuit
            .watches
            .levels(&iterate.solution, prior.as_ref(), &undriven);
        let next = circuit.react(&chips, prior.as_ref().unwrap_or(&levels), &levels);
        let newly_switched = circuit.switched_gates(&chips, &next, &levels);
        if !newly_switched.is_empty() {
            image_changed = true;
            let local = settled_cores.get_or_insert_with(|| cores.to_vec());
            for &(k, switch) in &newly_switched {
                local[k].apply_gate_switch(switch);
                match switch {
                    active::GateSwitch::Released => powered.retain(|&(slot, _)| slot != k),
                    active::GateSwitch::Powered(lv) => {
                        if let Some(entry) = powered.iter_mut().find(|(slot, _)| *slot == k) {
                            entry.1 = lv;
                        } else {
                            powered.push((k, lv));
                        }
                    }
                }
            }
            switched.extend(newly_switched.iter().copied());
        }
        let mut repowered_changed = Vec::new();
        for (k, last_levels) in &mut powered {
            if newly_switched.iter().any(|&(slot, _)| slot == *k) {
                continue;
            }
            let now = orbe_model::Levels::from_slice(levels.of(circuit.active_watches(*k)));
            if now == *last_levels {
                continue;
            }
            *last_levels = now;
            let local = settled_cores.get_or_insert_with(|| cores.to_vec());
            let old_drive = local[*k].drive().to_vec();
            let old_draw = local[*k].draw();
            local[*k].supply_powered(now);
            switched.push((*k, active::GateSwitch::Powered(now)));
            if local[*k].drive() != old_drive || local[*k].draw() != old_draw {
                image_changed = true;
                repowered_changed.push(*k);
            }
        }
        if next == chips && repowered_changed.is_empty() {
            return Ok(Settled {
                iterate,
                chips,
                levels,
                guessed,
                switched,
                image_changed,
            });
        }
        changed = circuit
            .state_parts()
            .zip(next.iter().zip(&chips))
            .filter(|(_, (new, old))| new != old)
            .map(|(id, _)| Ref::Part(circuit.netlist.part(id).name.clone()))
            .chain(repowered_changed.into_iter().filter_map(|k| {
                let id = circuit.actives[k].part?;
                Some(Ref::Part(circuit.netlist.part(id).name.clone()))
            }))
            .collect();
        let alone = (changed.len() == 1 && newly_switched.len() == 1).then(|| newly_switched[0].0);
        weak = alone.filter(|_| alone == lone);
        lone = alone;
        chips = next;
        start = iterate;
        prior = Some(levels);
    }
    Err(Diagnostic::ChipUnsettled {
        at: base.at,
        chips: changed,
        rounds: SETTLE_ROUNDS,
        weak_supply: weak.map(|k| active::gated_supply(circuit, k).1),
    })
}

/// The ladder driver. `budget` gives each rung's Newton budget, so a test can make a rung fail.
pub(crate) fn climb(
    circuit: &Circuit,
    solver: &mut Solver,
    base: Conditions<'_>,
    start: Iterate,
    budget: impl Fn(Rung) -> u32,
) -> Result<Iterate, Diagnostic> {
    let mut rung = Rung::Plain;
    let mut warm: Option<Iterate> = None;
    let mut iterations = 0;
    let mut gmin = None;
    let mut source_scale = 0.0;
    let mut offender = None;
    loop {
        let from = match &warm {
            Some(iterate) if rung.warm() => iterate.clone(),
            _ => start.clone(),
        };
        let converged = match newton(circuit, solver, &rung.conditions(base), from, budget(rung)) {
            Ok(converged) => {
                iterations += converged.iterations;
                match rung {
                    Rung::Gmin { extra, .. } if extra > 0.0 => gmin = Some(extra),
                    Rung::Source { scale, .. } => source_scale = scale,
                    _ => {}
                }
                warm = Some(converged.iterate);
                true
            }
            Err(Failure::Singular { row }) => {
                return Err(Diagnostic::SolverSingular {
                    at: base.at,
                    unknown: circuit.layout.describe(&circuit.netlist, row),
                });
            }
            Err(Failure::NonFinite { row }) => {
                return Err(Diagnostic::SolverNonFinite {
                    at: base.at,
                    unknown: circuit.layout.describe(&circuit.netlist, row),
                });
            }
            Err(Failure::Stalled(stall)) => {
                iterations += stall.iterations;
                offender = Some(stall.offender);
                false
            }
        };
        // The start keeps what it has when one of these fails, so an answer from damped Newton
        // would change a start that another rung solved.
        let optional = matches!(base.history, History::Leaky | History::Empty(_));
        match ladder::next(rung, converged) {
            Next::Try(next) if !(optional && next == Rung::Damped) => rung = next,
            Next::Done => return Ok(warm.expect("the last rung converged")),
            Next::Try(_) | Next::Exhausted => {
                let offender = offender.expect("an exhausted ladder had a stalled rung");
                return Err(Diagnostic::SolverConvergence {
                    at: base.at,
                    unknown: offender.describe(circuit),
                    iterations,
                    gmin,
                    source_scale,
                    solve: Solve::Ladder,
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::netlist::{self, Appended, Netlist};

    use std::path::PathBuf;

    use crate::finite::Finite;
    use crate::name::Name;

    use super::*;
    use crate::mna::{SOLVES, Solution};
    use crate::newton::{Converged, Integration};

    fn example(name: &str) -> Vec<u8> {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/circuits")
            .join(name)
            .join("netlist.json");
        std::fs::read(path).unwrap()
    }

    fn parse(bytes: &[u8]) -> Netlist {
        netlist::parse(bytes).unwrap()
    }

    fn voltage(netlist: &Netlist, solution: &Solution, name: &str) -> f64 {
        let (id, _) = netlist
            .nets()
            .find(|(_, net)| net.as_str() == name)
            .unwrap();
        solution.voltage(id)
    }

    fn climb_op(circuit: &Circuit, budget: impl Fn(Rung) -> u32) -> Result<Iterate, Diagnostic> {
        climb(
            circuit,
            &mut Solver::new(&circuit.layout),
            Conditions::NOMINAL,
            Iterate::initial(circuit),
            budget,
        )
    }

    fn assert_same_point(left: &Iterate, right: &Iterate) {
        let pairs = left
            .solution
            .components()
            .iter()
            .zip(right.solution.components());
        for (row, (&a, &b)) in pairs.enumerate() {
            assert!((a - b).abs() <= 1e-9 * a.abs(), "row {row}: {a} vs {b}");
        }
    }

    #[test]
    fn gmin_stepping_reaches_the_plain_newton_point() {
        for name in ["led-5v", "led-9v"] {
            let bytes = example(name);
            let netlist = parse(&bytes);
            let circuit = Circuit::new(netlist.clone()).unwrap();
            let plain = climb_op(&circuit, |_| OP_BUDGET).unwrap();
            let stepped = climb_op(&circuit, |rung| match rung {
                Rung::Plain | Rung::Source { .. } | Rung::Damped => 1,
                Rung::Gmin { .. } => OP_BUDGET,
            })
            .unwrap();
            assert_same_point(&plain, &stepped);
        }
    }

    #[test]
    fn source_stepping_reaches_the_plain_newton_point() {
        for name in ["led-5v", "led-9v"] {
            let bytes = example(name);
            let netlist = parse(&bytes);
            let circuit = Circuit::new(netlist.clone()).unwrap();
            let plain = climb_op(&circuit, |_| OP_BUDGET).unwrap();
            let stepped = climb_op(&circuit, |rung| match rung {
                Rung::Plain | Rung::Gmin { .. } | Rung::Damped => 1,
                Rung::Source { .. } => OP_BUDGET,
            })
            .unwrap();
            assert_same_point(&plain, &stepped);
        }
    }

    #[test]
    fn damped_newton_reaches_the_plain_newton_point() {
        for name in ["led-5v", "led-9v"] {
            let circuit = Circuit::new(parse(&example(name))).unwrap();
            let plain = climb_op(&circuit, |_| OP_BUDGET).unwrap();
            let damped = climb_op(&circuit, |rung| match rung {
                Rung::Damped => OP_BUDGET,
                _ => 1,
            })
            .unwrap();
            assert_same_point(&plain, &damped);
        }
    }

    #[test]
    fn an_exhausted_ladder_names_the_junction() {
        let netlist = parse(&example("led-9v"));
        let circuit = Circuit::new(netlist.clone()).unwrap();
        let failed = climb_op(&circuit, |_| 1).unwrap_err();
        let text = serde_json::to_string(&failed).unwrap();
        assert_eq!(
            text,
            r##"{"code":"solver.convergence","severity":"error","refs":["#led1"],"t_ps":0,"message":"Newton did not converge at #led1 after 4 iterations; source stepping reached 0","data":{"gmin":null,"iterations":4,"source_scale":0.0}}"##
        );
    }

    #[test]
    fn source_scale_zero_turns_every_source_off() {
        let divider = String::from_utf8(example("divider")).unwrap();
        let netlist = parse(
            divider
                .replace(
                    r#""parts": ["#,
                    r#""parts": [
    {
      "name": "i1",
      "kind": "current_source",
      "pins": { "p": "vout", "n": "gnd" },
      "current": { "value": 0.001, "unit": "A" }
    },"#,
                )
                .as_bytes(),
        );
        let circuit = Circuit::new(netlist.clone()).unwrap();
        let conditions = Conditions {
            source_scale: 0.0,
            ..Conditions::NOMINAL
        };
        let converged = newton(
            &circuit,
            &mut Solver::new(&circuit.layout),
            &conditions,
            Iterate::initial(&circuit),
            OP_BUDGET,
        )
        .unwrap();
        for (id, name) in netlist.nets() {
            let volts = converged.iterate.solution.voltage(id);
            assert!(volts.abs() <= 1e-12, "{} is {volts}", name.as_str());
        }
    }

    fn solves() -> u64 {
        SOLVES.with(|solves| solves.get())
    }

    /// Newton from zeros, and the systems it solved.
    fn newton_from_zeros(name: &str) -> (Converged, u64) {
        let circuit = Circuit::new(parse(&example(name))).unwrap();
        let start = Iterate::initial(&circuit);
        let before = solves();
        let converged = newton(
            &circuit,
            &mut Solver::new(&circuit.layout),
            &Conditions::NOMINAL,
            start,
            OP_BUDGET,
        )
        .unwrap();
        (converged, solves() - before)
    }

    #[test]
    fn newton_on_a_circuit_without_a_junction_solves_once() {
        let (converged, solves) = newton_from_zeros("divider");
        assert_eq!((converged.iterations, solves), (2, 1));
    }

    fn bits(converged: &Converged) -> Vec<u64> {
        let x = converged.iterate.solution.components();
        x.iter().map(|v| v.to_bits()).collect()
    }

    /// An RC on a steps source, stepped by backward Euler and held after each step. Every
    /// solve with the memo matches a solve without it to the bit, across the source's step at
    /// 9.9995 ms and a level appended at 14.95 ms the way a live `set` appends it.
    #[test]
    fn the_memo_answers_with_the_bits_of_a_fresh_solve() {
        let netlist = String::from_utf8(example("v-steps"))
            .unwrap()
            .replace(r#""t_ps": 9999500,"#, r#""t_ps": 9999500000,"#)
            .replace(r#""stop_ps": 20000000,"#, r#""stop_ps": 20000000000,"#);
        let mut circuit = Circuit::new(parse(netlist.as_bytes())).unwrap();
        let v1 = circuit.netlist.part_id(&Name::new("v1").unwrap()).unwrap();
        let h_ps = 100_000_000;
        let mut memo = Solver::new(&circuit.layout);
        let mut previous = Solution::zeros(circuit.layout.size());
        let mut vout = Vec::new();
        let mut memo_solves = [0; 3];
        for k in 1..=200 {
            if k == 150 {
                circuit.netlist.append(
                    v1,
                    Time::from_ps(14_950_000_000),
                    Appended::Level {
                        field: "voltage".to_string(),
                        value: Finite::new(3.0).unwrap(),
                    },
                );
            }
            let at = Time::from_ps(k * h_ps);
            let step = Conditions {
                at,
                history: History::Step(Integration {
                    h_ps,
                    coefficients: [1.0, -1.0, 0.0],
                    previous: &previous,
                    before: None,
                }),
                ..Conditions::NOMINAL
            };
            let mut solve = |conditions: &Conditions| {
                let start = Iterate {
                    solution: previous.clone(),
                    junctions: Vec::new(),
                };
                let before = solves();
                let warm =
                    newton(&circuit, &mut memo, conditions, start.clone(), OP_BUDGET).unwrap();
                memo_solves[usize::from(k >= 100) + usize::from(k >= 150)] += solves() - before;
                let cold = newton(
                    &circuit,
                    &mut Solver::new(&circuit.layout),
                    conditions,
                    start,
                    OP_BUDGET,
                )
                .unwrap();
                assert_eq!(bits(&warm), bits(&cold), "at step {k}");
                assert_eq!(warm.iterations, cold.iterations, "at step {k}");
                warm
            };
            let stepped = solve(&step);
            let held = solve(&Conditions {
                at,
                history: History::Restart {
                    previous: &stepped.iterate.solution,
                },
                ..Conditions::NOMINAL
            });
            vout.push(held.iterate.solution.get(1));
            previous = stepped.iterate.solution;
        }
        for (k, volts) in [(99, 5.0), (149, 1.0), (200, 3.0)] {
            assert!(
                (vout[k - 1] - volts).abs() < 1e-6,
                "{} at step {k}",
                vout[k - 1]
            );
        }
        // Each window makes 100 calls or more, and once the RC settles its systems repeat.
        assert!(memo_solves.iter().all(|&n| n < 50), "{memo_solves:?}");
    }

    #[test]
    fn gmin_pulls_a_divider_toward_ground() {
        let netlist = parse(&example("divider"));
        let circuit = Circuit::new(netlist.clone()).unwrap();
        let gmin = 1e-2;
        let conditions = Conditions {
            gmin,
            ..Conditions::NOMINAL
        };
        let converged = newton(
            &circuit,
            &mut Solver::new(&circuit.layout),
            &conditions,
            Iterate::initial(&circuit),
            OP_BUDGET,
        )
        .unwrap();
        let vout = voltage(&netlist, &converged.iterate.solution, "vout");
        let g1 = 1.0 / 1000.0;
        let g2 = 1.0 / 2000.0;
        let expected = g1 * 5.0 / (g1 + g2 + gmin);
        let unloaded = g1 * 5.0 / (g1 + g2);
        assert!((vout - expected).abs() <= 1e-9, "{vout} vs {expected}");
        assert!(vout < unloaded, "{vout} was not pulled below {unloaded}");
    }

    #[test]
    fn newton_on_a_linear_landing_with_settled_diode_solves_once() {
        let json = r#"{
          "version": 1, "seed": 0,
          "analysis": { "transient": { "stop_ps": 2000000, "max_step_ps": 100000, "grid_ps": 100000 } },
          "ground": "gnd",
          "nets": ["gnd", "vcc", "a", "sig", "mid"],
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
              "voltage": { "value": 5.0, "unit": "V" } },
            { "name": "r1", "kind": "resistor", "pins": { "a": "vcc", "b": "a" },
              "resistance": { "value": 330.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "led1", "kind": "led", "pins": { "anode": "a", "cathode": "gnd" },
              "saturation_current": { "value": 6.711e-10, "unit": "A" },
              "emission_coefficient": { "value": 4.427, "unit": "1" },
              "series_resistance": { "value": 2.115, "unit": "ohm" },
              "ratings": { "current": null, "power": null } },
            { "name": "v2", "kind": "voltage_source", "pins": { "p": "sig", "n": "gnd" },
              "voltage": { "kind": "step", "initial": { "value": 0.0, "unit": "V" },
                           "final": { "value": 5.0, "unit": "V" }, "at_ps": 1000000 } },
            { "name": "r2", "kind": "resistor", "pins": { "a": "sig", "b": "mid" },
              "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "r3", "kind": "resistor", "pins": { "a": "mid", "b": "gnd" },
              "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } }
          ]
        }"#;
        let netlist = parse(json.as_bytes());
        let circuit = Circuit::new(netlist.clone()).unwrap();
        assert!(!circuit.linear);
        let mut solver = Solver::new(&circuit.layout);
        let op = newton(
            &circuit,
            &mut solver,
            &Conditions::NOMINAL,
            Iterate::initial(&circuit),
            OP_BUDGET,
        )
        .unwrap();
        let after = Conditions {
            at: Time::from_ps(1_000_000),
            history: History::Restart {
                previous: &op.iterate.solution,
            },
            ..Conditions::NOMINAL
        };
        let before = solves();
        let converged =
            newton(&circuit, &mut solver, &after, op.iterate.clone(), OP_BUDGET).unwrap();
        assert_eq!((converged.iterations, solves() - before), (2, 1));
        let mid = voltage(&netlist, &converged.iterate.solution, "mid");
        assert!((mid - 2.5).abs() <= 1e-8, "{mid}");
    }

    #[test]
    fn newton_on_a_regulating_ldo_load_step_solves_once_and_dropout_solves_fully() {
        let json = r#"{
          "version": 1, "seed": 0,
          "analysis": { "transient": { "stop_ps": 4000000, "max_step_ps": 100000, "grid_ps": 100000 } },
          "ground": "gnd",
          "nets": ["gnd", "vin", "vout", "sw"],
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "vin", "n": "gnd" },
              "voltage": { "kind": "steps", "initial": { "value": 5.0, "unit": "V" },
                           "events": [{ "t_ps": 2000000, "level": { "value": 3.8, "unit": "V" } }] } },
            { "name": "u1", "kind": "linear_regulator",
              "pins": { "in": "vin", "out": "vout", "gnd": "gnd" },
              "output_voltage": { "value": 3.3, "unit": "V" },
              "line_regulation": { "value": 9.756e-5, "unit": "1" },
              "output_resistance": { "value": 0.00125, "unit": "ohm" },
              "dropout_voltage": { "value": 1.086, "unit": "V" },
              "dropout_resistance": { "value": 0.143, "unit": "ohm" },
              "current_limit": { "value": 1.2, "unit": "A" },
              "quiescent_current": { "value": 0.005, "unit": "A" },
              "ground_current_ratio": { "value": 0.01, "unit": "1" },
              "ratings": { "current": null, "power": null } },
            { "name": "r1", "kind": "resistor", "pins": { "a": "vout", "b": "gnd" },
              "resistance": { "value": 100.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "r2", "kind": "resistor", "pins": { "a": "vout", "b": "sw" },
              "resistance": { "value": 100.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "s1", "kind": "switch", "pins": { "a": "sw", "b": "gnd" },
              "on_resistance": { "value": 0.1, "unit": "ohm" },
              "off_resistance": { "value": 1e9, "unit": "ohm" },
              "initial": "open",
              "events": [{ "t_ps": 1000000, "state": "closed" }], "bounce": null }
          ]
        }"#;
        let netlist = parse(json.as_bytes());
        let circuit = Circuit::new(netlist.clone()).unwrap();
        let mut solver = Solver::new(&circuit.layout);
        let op = newton(
            &circuit,
            &mut solver,
            &Conditions::NOMINAL,
            Iterate::initial(&circuit),
            OP_BUDGET,
        )
        .unwrap();
        // Load step inside flat regulation: 33 mA -> 66 mA, far from dropout and current limit.
        let load_step = Conditions {
            at: Time::from_ps(1_000_000),
            history: History::Restart {
                previous: &op.iterate.solution,
            },
            ..Conditions::NOMINAL
        };
        let before = solves();
        let loaded = newton(
            &circuit,
            &mut solver,
            &load_step,
            op.iterate.clone(),
            OP_BUDGET,
        )
        .unwrap();
        assert_eq!((loaded.iterations, solves() - before), (2, 1));
        assert!((voltage(&netlist, &loaded.iterate.solution, "vout") - 3.3).abs() < 1e-3);

        // Supply dip into dropout knee: must not skip confirmation iterations.
        let dropout = Conditions {
            at: Time::from_ps(2_000_000),
            history: History::Restart {
                previous: &loaded.iterate.solution,
            },
            ..Conditions::NOMINAL
        };
        let before = solves();
        let sagged = newton(
            &circuit,
            &mut solver,
            &dropout,
            loaded.iterate.clone(),
            OP_BUDGET,
        )
        .unwrap();
        assert!(solves() - before > 1, "dropout must iterate");
        assert!(voltage(&netlist, &sagged.iterate.solution, "vout") < 2.8);
    }

    #[test]
    fn newton_does_not_skip_when_op_amp_differential_input_jumps() {
        let json = r#"{
          "version": 1, "seed": 0,
          "analysis": { "transient": { "stop_ps": 2000000, "max_step_ps": 100000, "grid_ps": 100000 } },
          "ground": "gnd",
          "nets": ["gnd", "vcc", "inp", "out"],
          "parts": [
            { "name": "vs", "kind": "voltage_source", "pins": { "p": "vcc", "n": "gnd" },
              "voltage": { "value": 5.0, "unit": "V" } },
            { "name": "vin", "kind": "voltage_source", "pins": { "p": "inp", "n": "gnd" },
              "voltage": { "kind": "step", "initial": { "value": 1.0, "unit": "V" },
                           "final": { "value": 3.0, "unit": "V" }, "at_ps": 1000000 } },
            { "name": "rl", "kind": "resistor", "pins": { "a": "out", "b": "gnd" },
              "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "u1", "kind": "op_amp",
              "pins": { "in_p": "inp", "in_n": "out", "out": "out", "vcc": "vcc", "gnd": "gnd" },
              "gain_bandwidth": { "value": 1e6, "unit": "Hz" },
              "slew_rate": { "value": 1e6, "unit": "V/s" },
              "open_loop_gain": { "value": 1e5, "unit": "1" },
              "input_bias_current": { "value": 1.5e-8, "unit": "A" },
              "swing_high": { "value": 0.0025, "unit": "V" },
              "swing_low": { "value": 0.051, "unit": "V" },
              "output_resistance": { "value": 30.0, "unit": "ohm" },
              "short_circuit_current": { "value": 0.04, "unit": "A" },
              "supply_current": { "value": 1.05e-4, "unit": "A" },
              "input_headroom": { "value": 0.0, "unit": "V" } }
          ]
        }"#;
        let netlist = parse(json.as_bytes());
        let circuit = Circuit::new(netlist).unwrap();
        let mut solver = Solver::new(&circuit.layout);
        let op = newton(
            &circuit,
            &mut solver,
            &Conditions::NOMINAL,
            Iterate::initial(&circuit),
            OP_BUDGET,
        )
        .unwrap();
        let after = Conditions {
            at: Time::from_ps(1_000_000),
            history: History::Restart {
                previous: &op.iterate.solution,
            },
            ..Conditions::NOMINAL
        };
        let before = solves();
        let _ = newton(&circuit, &mut solver, &after, op.iterate.clone(), OP_BUDGET).unwrap();
        assert!(solves() - before > 1, "op-amp input jump must iterate");
    }

    #[test]
    fn newton_on_a_cutoff_mosfet_with_swinging_drain_solves_once() {
        let json = r#"{
          "version": 1, "seed": 0,
          "analysis": { "transient": { "stop_ps": 2000000, "max_step_ps": 100000, "grid_ps": 100000 } },
          "ground": "gnd",
          "nets": ["gnd", "vdd", "d"],
          "parts": [
            { "name": "v1", "kind": "voltage_source", "pins": { "p": "vdd", "n": "gnd" },
              "voltage": { "kind": "step", "initial": { "value": 0.0, "unit": "V" },
                           "final": { "value": 12.0, "unit": "V" }, "at_ps": 1000000 } },
            { "name": "r1", "kind": "resistor", "pins": { "a": "vdd", "b": "d" },
              "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "m1", "kind": "nmos", "pins": { "drain": "d", "gate": "gnd", "source": "gnd" },
              "threshold_voltage": { "value": 2.5, "unit": "V" },
              "transconductance_parameter": { "value": 1.0, "unit": "A/V^2" },
              "channel_length_modulation": { "value": 0.01, "unit": "1/V" },
              "gate_source_capacitance": { "value": 1e-12, "unit": "F" },
              "gate_drain_capacitance": { "value": 1e-12, "unit": "F" },
              "drain_source_capacitance": { "value": 1e-12, "unit": "F" },
              "ratings": { "current": null, "power": null } }
          ]
        }"#;
        let netlist = parse(json.as_bytes());
        let circuit = Circuit::new(netlist.clone()).unwrap();
        let mut solver = Solver::new(&circuit.layout);
        let op = newton(
            &circuit,
            &mut solver,
            &Conditions::NOMINAL,
            Iterate::initial(&circuit),
            OP_BUDGET,
        )
        .unwrap();
        let after = Conditions {
            at: Time::from_ps(1_100_000_000),
            history: History::Step(Integration {
                h_ps: 100_000_000,
                coefficients: [1.0, -1.0, 0.0],
                previous: &op.iterate.solution,
                before: None,
            }),
            ..Conditions::NOMINAL
        };
        let before = solves();
        let converged =
            newton(&circuit, &mut solver, &after, op.iterate.clone(), OP_BUDGET).unwrap();
        assert_eq!((converged.iterations, solves() - before), (2, 1));
        let vd = voltage(&netlist, &converged.iterate.solution, "d");
        assert!((vd - 12.0).abs() < 0.1, "{vd}");
    }

    #[test]
    fn newton_checks_active_draw_fade_ramp_and_skips_above_hold() {
        let json = r#"{
          "version": 1, "seed": 0,
          "analysis": { "transient": { "stop_ps": 4000000, "max_step_ps": 100000, "grid_ps": 100000 } },
          "ground": "gnd",
          "nets": ["gnd", "vs", "vdd", "sig", "mid", "rs", "rw", "e", "d4", "d5", "d6", "d7", "v0", "a"],
          "parts": [
            { "name": "vs", "kind": "voltage_source", "pins": { "p": "vs", "n": "gnd" },
              "voltage": { "kind": "steps", "initial": { "value": 5.0, "unit": "V" },
                           "events": [{ "t_ps": 2000000, "level": { "value": 1.8, "unit": "V" } }] } },
            { "name": "r_sup", "kind": "resistor", "pins": { "a": "vs", "b": "vdd" },
              "resistance": { "value": 500.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "v2", "kind": "voltage_source", "pins": { "p": "sig", "n": "gnd" },
              "voltage": { "kind": "step", "initial": { "value": 0.0, "unit": "V" },
                           "final": { "value": 5.0, "unit": "V" }, "at_ps": 1000000 } },
            { "name": "r2", "kind": "resistor", "pins": { "a": "sig", "b": "mid" },
              "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "r3", "kind": "resistor", "pins": { "a": "mid", "b": "gnd" },
              "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "r_v0", "kind": "resistor", "pins": { "a": "v0", "b": "gnd" },
              "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "r_a", "kind": "resistor", "pins": { "a": "a", "b": "gnd" },
              "resistance": { "value": 10000.0, "unit": "ohm" }, "ratings": { "power": null } },
            { "name": "lcd", "kind": "hd44780",
              "pins": {
                "VSS": "gnd", "VDD": "vdd", "V0": "v0",
                "RS": "rs", "RW": "rw", "E": "e",
                "D0": "gnd", "D1": "gnd", "D2": "gnd", "D3": "gnd",
                "D4": "d4", "D5": "d5", "D6": "d6", "D7": "d7",
                "A": "a", "K": "gnd"
              },
              "output": { "high_drop": { "value": 0.0, "unit": "V" }, "high_resistance": { "value": 100.0, "unit": "ohm" },
                          "low_drop": { "value": 0.0, "unit": "V" }, "low_resistance": { "value": 100.0, "unit": "ohm" } },
              "pull_up": { "value": 20000.0, "unit": "ohm" },
              "input_threshold": { "low": { "value": 0.2, "unit": "1" }, "high": { "value": 0.7, "unit": "1" } },
              "operating_voltage": { "value": 4.5, "unit": "V" },
              "lcd_voltage": { "value": 3.0, "unit": "V" },
              "backlight_voltage": { "value": 3.0, "unit": "V" },
              "draw": { "logic_current": { "value": 0.002, "unit": "A" }, "holds_above": { "value": 2.7, "unit": "V" } } }
          ]
        }"#;
        let netlist = parse(json.as_bytes());
        let circuit = Circuit::new(netlist.clone()).unwrap();
        assert!(!circuit.linear);
        let cores = crate::active::Actives::power_on(&circuit);
        let mut solver = Solver::new(&circuit.layout);
        // Settle at t = 0 with VDD = 4.0 V (above holds_above = 2.7 V, gate powered).
        let settled = crate::op::settle(
            &circuit,
            &mut solver,
            Conditions::NOMINAL,
            Iterate::initial(&circuit),
            None,
            circuit.power_on(),
            &cores,
            &[],
            None,
            OP_BUDGET,
        )
        .unwrap();
        // Step on independent signal branch while VDD stays above holds_above: 1 solve.
        let linear_step = Conditions {
            at: Time::from_ps(1_000_000),
            history: History::Restart {
                previous: &settled.iterate.solution,
            },
            chips: &settled.chips,
            cores: &cores,
            ..Conditions::NOMINAL
        };
        let before = solves();
        let stepped = newton(
            &circuit,
            &mut solver,
            &linear_step,
            settled.iterate.clone(),
            OP_BUDGET,
        )
        .unwrap();
        assert_eq!((stepped.iterations, solves() - before), (2, 1));
        assert!((voltage(&netlist, &stepped.iterate.solution, "mid") - 2.5).abs() <= 1e-8);

        // Supply drops into Draw's cubic fade ramp (0 < VDD < 2.7 V): must iterate.
        let brownout = Conditions {
            at: Time::from_ps(2_000_000),
            history: History::Restart {
                previous: &stepped.iterate.solution,
            },
            chips: &settled.chips,
            cores: &cores,
            ..Conditions::NOMINAL
        };
        let before = solves();
        let sagged = newton(
            &circuit,
            &mut solver,
            &brownout,
            stepped.iterate.clone(),
            OP_BUDGET,
        )
        .unwrap();
        assert!(
            solves() - before > 1,
            "brownout inside Draw ramp must iterate"
        );
        let vdd = voltage(&netlist, &sagged.iterate.solution, "vdd");
        assert!(vdd > 0.5 && vdd < 1.8, "{vdd}");
    }
}
