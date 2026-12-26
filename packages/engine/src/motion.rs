//! Trial. The build's moving pieces beside the circuit. Every tick of simulated time is a
//! landing of the solver. There the pieces take what each servo and motor did since the last
//! one, move, and leave each shaft's new speed, angle and current with the circuit. A tick is
//! taken once, as its step is accepted, so a session split into calls takes the same ones.

use orbe_model::Time;
use orbe_motion::{DriveKind, In, Out, Rig};

use crate::active::Actives;
use crate::mna::Solution;
use crate::name::{Quantity, Ref};
use crate::netlist::{Model, PartId};
use crate::newton::Circuit;
use crate::observe::Columns;

pub(crate) struct Moving {
    pub(crate) rig: Rig,
    shafts: Vec<Shaft>,
    last: Time,
}

enum Shaft {
    /// The active chip's slot.
    Servo(usize),
    /// Its current's column, and that column's integral at the last tick.
    Motor {
        part: PartId,
        column: usize,
        integral: f64,
    },
}

impl Moving {
    /// The netlist's pieces at rest, or what is wrong with them.
    pub(crate) fn new(circuit: &Circuit, columns: &Columns) -> Result<Option<Moving>, String> {
        let Some(model) = circuit.netlist.motion() else {
            return Ok(None);
        };
        let rig = Rig::new(model.clone())?;
        let shafts = (rig.drives().iter())
            .map(|drive| {
                let named =
                    |(_, part): &(PartId, &crate::netlist::Part)| part.name.as_str() == drive.part;
                let (id, part) = (circuit.netlist.parts().find(named))
                    .ok_or_else(|| format!("no part `{}` drives anything", drive.part))?;
                match (drive.kind, &part.model) {
                    (DriveKind::Servo { .. }, Model::Chip(crate::netlist::Chip::Sg90(_))) => {
                        let slot = circuit
                            .actives
                            .iter()
                            .position(|chip| chip.part == Some(id));
                        Ok(Shaft::Servo(slot.expect("a servo is an active chip")))
                    }
                    (DriveKind::Motor { .. }, Model::DcMotor(_)) => {
                        let column = columns.index(&Ref::Quantity(part.name.clone(), Quantity::I));
                        let column = column.expect("a motor's current has a column");
                        Ok(Shaft::Motor {
                            part: id,
                            column,
                            integral: 0.0,
                        })
                    }
                    _ => Err(format!("`{}` is no drive of that kind", drive.part)),
                }
            })
            .collect::<Result<_, String>>()?;
        Ok(Some(Moving {
            rig,
            shafts,
            last: Time::ZERO,
        }))
    }

    pub(crate) fn next(&self) -> Time {
        Time::from_ps(self.rig.next_ps())
    }

    /// The tick at `at`, on the solution `x` of the step that landed there. `integrals` holds
    /// each column's integral through `at`, in its unit times picoseconds.
    pub(crate) fn tick(
        &mut self,
        at: Time,
        circuit: &mut Circuit,
        actives: &mut Actives,
        x: &Solution,
        integrals: &[f64],
    ) {
        let span = (at.as_ps() - self.last.as_ps()) as f64;
        self.last = at;
        let inputs: Vec<In> = (self.shafts.iter_mut())
            .map(|shaft| match shaft {
                Shaft::Servo(slot) => In::Servo {
                    command_deg: actives.shaft_command(*slot),
                    volts: circuit.actives[*slot].samples[0].at(x),
                },
                Shaft::Motor {
                    column, integral, ..
                } => {
                    let through = integrals[*column];
                    let before = std::mem::replace(integral, through);
                    In::Motor {
                        amps: (through - before) / span,
                    }
                }
            })
            .collect();
        for (shaft, out) in self.shafts.iter().zip(self.rig.tick(&inputs)) {
            match (shaft, out) {
                (Shaft::Servo(slot), Out::Servo { deg, amps, stalled }) => {
                    actives.turn_shaft(circuit, *slot, at, deg, amps, stalled);
                }
                (Shaft::Motor { part, .. }, Out::Motor { rad_s }) => {
                    circuit.netlist.turn_motor(*part, rad_s);
                }
                _ => unreachable!("each shaft gets its own kind of answer"),
            }
        }
    }
}
