use std::collections::BTreeMap;

use orbe_model::{Time, Value as FieldValue};

use crate::device::Mismatch;
use crate::netlist::{
    Appended, Baud, Contact, Frame, MIN_GAP_PS, Model, Netlist, PartId, Schedule, SerialSend, Value,
};

use crate::diagnostic::{Bounds, ValueRule};
use crate::finite::Finite;
use crate::name::Name;

use super::{Session, State, Status};
use crate::tran::Changer;
use crate::world::Quantity;

/// A change to one part, asked for from `at` on.
#[derive(Clone, Debug, PartialEq)]
pub struct Input {
    pub part: Name,
    pub at: Time,
    pub setting: Setting,
}

/// The bytes one `apply` sends on a `serial` source, as 8N1 frames at `baud`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Serial {
    pub baud: Baud,
    pub frame: Frame,
    pub bytes: Vec<u8>,
}

/// What an input sets. The part's kind decides which fields it accepts.
#[derive(Clone, Debug, PartialEq)]
pub enum Setting {
    /// A switch's contact.
    Contact(Contact),
    /// Volts (`voltage`), amperes (`current`), the position fraction (`position`), or a device's
    /// live input, in that field's SI unit. A bool input stores `0.0` or `1.0`.
    Level { field: String, value: Finite },
    /// 8N1 frames on a `serial` source.
    Serial(Serial),
    /// An event a device part declares, such as `touch` on a `cst816`.
    Event(DeviceEvent),
}

/// An event by the name its device declares, with a value for each of the event's fields in any
/// order. A `cst816` takes `touch` with integers `x` and `y` from 0 to 4095 and a bool `down`, and a
/// `cst9217` the same event with `x` and `y` from 0 to 465.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceEvent {
    pub name: String,
    pub fields: Vec<(String, FieldValue)>,
}

/// A world quantity's value from `at` on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorldChange {
    pub quantity: Quantity,
    pub at: Time,
    /// In the quantity's unit.
    pub value: Finite,
}

/// An input or a world change a caller will make later, for [`Session::declare`].
#[derive(Clone, Debug, PartialEq)]
pub enum Planned {
    Input(Input),
    World(WorldChange),
}

impl Planned {
    /// The time it asks for.
    pub fn at(&self) -> Time {
        match self {
            Planned::Input(input) => input.at,
            Planned::World(change) => change.at,
        }
    }
}

/// Where a world change lands, and what it does to its quantity's schedule.
struct WorldLanding {
    at: Time,
    /// Events at or after this time are dropped.
    drop_at: Time,
    /// Whether a step of the new value is appended at `at`.
    append: bool,
}

/// An input in its part's events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Applied {
    /// Where it landed, the time asked for or later.
    pub at: Time,
    /// The session's status after the re-solve.
    pub status: Status,
}

/// A world `set`: where it landed, the session afterwards, and how many of that quantity's
/// later scheduled steps it removed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorldApplied {
    /// Where it landed, the time asked for or later.
    pub at: Time,
    /// The session's status after the re-solve.
    pub status: Status,
    /// Later scheduled steps of this quantity that the set removed.
    pub dropped: u32,
    /// The value was already in force from the landing on. Later steps may still have been
    /// dropped. Nothing was appended.
    pub already: bool,
}

/// Why `apply` changed nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rejected {
    /// The session has stopped or faulted.
    Ended,
    /// No part has the input's name.
    UnknownPart,
    /// A setting on a part that takes none of any kind: a resistor, a capacitor, an inductor, a
    /// relay, a junction, a `step` or `pulse` source, a chip, or a device that declares no
    /// event. A device part takes only its events, so a contact, a level or a serial send on a
    /// `cst816` is this too.
    NotSettable,
    /// A contact on a source or a potentiometer, a level on a switch, a serial send on a
    /// switch, a potentiometer, or a plain or `steps` source, or a contact or a level on a
    /// `serial` source, or a device event on a switch, a potentiometer, a plain or `steps`
    /// source, or a `serial` source. On a device part, an event it does not declare, or one
    /// with a field missing, unknown, repeated or of the wrong kind.
    WrongSetting,
    /// A position outside `(0, 1)`, a leg that breaks the resistance rules, a device event's
    /// integer outside its span, such as a touch off the glass, or a world value
    /// outside its quantity's range.
    Value(ValueRule),
    /// It would land at or after `stop`, or a serial send's frames would not end inside a
    /// time the engine can store.
    PastStop,
    /// The setting equals the value after the part's last event, or a serial send has no bytes.
    /// A world change equals the value in force, and that quantity has no later scheduled step.
    NoChange,
    /// The netlist does not declare the world quantity, so no part reads it and the trace has
    /// no column for it.
    Undeclared,
}

/// Why [`Session::send_to_station`] refused to inject a network MSDU.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NetworkSendRejected {
    /// The session has already stopped or faulted.
    Ended,
    /// The netlist has no `network`.
    NoNetwork,
    /// The event's time is before the session's current time or last accepted step.
    EventInPast,
    /// The event's time is at or past `stop`.
    PastStop,
}

impl Session {
    /// Appends `input` to its part's events at the first time from the one it asks for that is
    /// after `now`'s accepted step, at or after `now` and the accepted step's reach, and legal
    /// after the part's last event. A contact sets a switch. A level sets a `steps` source or a
    /// potentiometer, in that field's unit. A serial send sets a `serial` source. It lands at the
    /// latest of that time and the end of the source's last event, so a send asked for while the
    /// last frames are still on the wire starts when the line is idle. The start bit is at that
    /// time. A device event lands on its part, and one equal to the last still lands.
    /// One call appends one event and solves the held step once, however many bytes it
    /// sends. A batch run of the netlist with the input scheduled there takes every accepted
    /// step. The held step is solved again with the new edge, and every step that then lands by
    /// `now` is accepted. A level or a serial start is a jump, so that solve restarts. The status is the session's after that
    /// re-solve. A failed restart ends the session at the landing. Any other fault ends it at the
    /// accepted step.
    pub fn apply(&mut self, input: &Input) -> Result<Applied, Rejected> {
        let (id, appended, at) = (self.from(input.at)).and_then(|from| {
            input_landing(&self.circuit.netlist, input, from, self.transient.stop)
        })?;
        self.circuit.netlist.append(id, at, appended);
        let model = &self.circuit.netlist.part(id).model;
        if let Some(window) = crate::mcu::i2c_records::moved(model, at) {
            self.actives.keep_i2c_on_edges(&window);
        }
        self.landed(at);
        Ok(self.land(Changer::Part(id), at))
    }

    /// Lands `change` at the first time from the one it asks for that `apply` would land an
    /// input at, and drops that quantity's later steps. A step at the landing has not taken
    /// effect yet: a read there is the value from before it. Other quantities keep their steps.
    /// The value already in force from the landing on, when no later step differs from it, is
    /// [`Rejected::NoChange`]. A later step that differs is dropped and, when the value was
    /// already that, nothing is appended. An event exactly at the landing stays when it already
    /// holds the value. One that holds something else is dropped. When the value from before
    /// that event is the one asked for, nothing is appended: a read at the landing still sees
    /// it. A change of the value appends one step there. Either way the held step
    /// is solved again from the accepted one, as `apply` does, and a jump restarts. Every part
    /// field that reads the quantity follows the schedule this leaves.
    pub fn set(&mut self, change: &WorldChange) -> Result<WorldApplied, Rejected> {
        let landing = (self.from(change.at)).and_then(|from| {
            world_landing(&self.circuit.netlist, change, from, self.transient.stop)
        })?;
        let accepted_at = match &self.state {
            State::Running { accepted, .. } => accepted.at,
            State::Ended { .. } => unreachable!("from() accepted a running session"),
        };
        let dropped = revise_world(&mut self.circuit.netlist, change, &landing);
        if landing.append {
            self.landed(landing.at);
        }
        let quantity = change.quantity;
        let next = self
            .circuit
            .netlist
            .world()
            .next_change_after(quantity, accepted_at);
        self.breakpoints.retarget(Changer::World(quantity), next);
        let applied = self.resettle(landing.at);
        Ok(WorldApplied {
            at: applied.at,
            status: applied.status,
            dropped: u32::try_from(dropped).expect("a quantity's steps fit in the reply"),
            already: !landing.append,
        })
    }

    /// Declares the inputs and world changes a caller will make, in the order it will make
    /// them, each asked for at its own time. Each lands where `apply` or `set` would land it
    /// after the ones before it, and that time becomes a breakpoint. A call that ends there
    /// holds the step that lands there until the input arrives, so an input asked for at a
    /// declared time lands at it, and the session takes the steps of a batch run with the
    /// inputs scheduled there. A step where a frame ends on the air does not wait, as
    /// [`Self::advance_to`] says. One that would be refused, or a world change that appends
    /// nothing, declares nothing. Returns where each lands, or `None` for those. The
    /// declarations replace any earlier ones still waiting, and when that moves a breakpoint
    /// inside the held step, the held step is solved again from the accepted one.
    pub fn declare(&mut self, planned: &[Planned]) -> Vec<Option<Time>> {
        let stop = self.transient.stop;
        let mut netlist = self.circuit.netlist.clone();
        let landings: Vec<Option<Time>> = planned
            .iter()
            .map(|planned| {
                let from = self.from(planned.at()).ok()?;
                match planned {
                    Planned::Input(input) => {
                        let (id, appended, at) = input_landing(&netlist, input, from, stop).ok()?;
                        netlist.append(id, at, appended);
                        Some(at)
                    }
                    Planned::World(change) => {
                        let landing = world_landing(&netlist, change, from, stop).ok()?;
                        revise_world(&mut netlist, change, &landing);
                        landing.append.then_some(landing.at)
                    }
                }
            })
            .collect();
        let mut declared = BTreeMap::new();
        for &at in landings.iter().flatten() {
            *declared.entry(at).or_insert(0) += 1;
        }
        let was = std::mem::replace(&mut self.declared, declared);
        if let State::Running { next, .. } = &self.state {
            let reach = next.reach;
            let moved = was
                .keys()
                .chain(self.declared.keys())
                .any(|&at| at <= reach);
            if was != self.declared && moved {
                self.resolve();
            }
        }
        landings
    }

    /// An input or a world change landed at `at`, so one declared there no longer waits.
    fn landed(&mut self, at: Time) {
        if let Some(count) = self.declared.get_mut(&at) {
            *count -= 1;
            if *count == 0 {
                self.declared.remove(&at);
            }
        }
    }

    /// The first time an input asked for at `asked` may land: after the accepted step, at or
    /// after `now`, and at or after the accepted step's reach.
    fn from(&self, asked: Time) -> Result<Time, Rejected> {
        let State::Running { accepted, now, .. } = &self.state else {
            return Err(Rejected::Ended);
        };
        let after_accepted = Time::from_ps(accepted.at.as_ps() + 1);
        Ok(asked.max(*now).max(after_accepted).max(accepted.reach))
    }

    /// Arms `changer`'s new edge at `at` and solves the held step again from the accepted one.
    fn land(&mut self, changer: Changer, at: Time) -> Applied {
        self.breakpoints.arm(changer, at);
        self.resettle(at)
    }

    /// Solves the held step again from the accepted one. The breakpoints are already the
    /// schedule's.
    pub(super) fn resettle(&mut self, at: Time) -> Applied {
        let status = self.resolve();
        Applied { at, status }
    }

    /// Solves the held step again from the accepted one and accepts every step that then lands
    /// by `now`.
    fn resolve(&mut self) -> Status {
        let State::Running { accepted, now, .. } = std::mem::replace(&mut self.state, State::TAKEN)
        else {
            unreachable!("the session runs");
        };
        self.state = self.solved(accepted, None);
        self.advance_to(now)
    }

    /// Queues `msdu` from the network's router to `sta` at `at` and resettles the held step so
    /// any air frame ending before the previously solved landing is taken in order. Refuses an
    /// event before `now` or the last accepted step as [`NetworkSendRejected::EventInPast`].
    #[cfg(test)]
    pub(crate) fn send_to_station(
        &mut self,
        at: Time,
        sta: orbe_net::Mac,
        msdu: &[u8],
    ) -> Result<Applied, NetworkSendRejected> {
        let State::Running { accepted, now, .. } = &self.state else {
            return Err(NetworkSendRejected::Ended);
        };
        let (accepted_at, now) = (accepted.at, *now);
        if at < now || at < accepted_at {
            return Err(NetworkSendRejected::EventInPast);
        }
        if at >= self.transient.stop {
            return Err(NetworkSendRejected::PastStop);
        }
        self.actives.queue_network_msdu(
            self.circuit.netlist.world(),
            accepted_at,
            at,
            sta,
            msdu,
        )?;
        Ok(self.resettle(at))
    }

    /// Runs `f` against the network at the session's current time and resettles the held step.
    #[cfg(test)]
    pub(crate) fn with_network<R>(
        &mut self,
        mut f: impl FnMut(&mut orbe_net::Network, Time) -> R,
    ) -> Option<R> {
        if !matches!(self.state, State::Running { .. }) {
            return None;
        }
        let State::Running { accepted, now, .. } = &self.state else {
            return None;
        };
        let (accepted_at, now) = (accepted.at, *now);
        let result = self.actives.with_network_twin(
            self.circuit.netlist.world(),
            accepted_at,
            now,
            |net| f(net, now),
        )?;
        let _ = self.resettle(now);
        Some(result)
    }
}

/// The part `input` sets, the event it appends and the time it lands, from `from` on, in
/// `netlist`.
fn input_landing(
    netlist: &Netlist,
    input: &Input,
    from: Time,
    stop: Time,
) -> Result<(PartId, Appended, Time), Rejected> {
    let id = netlist.part_id(&input.part).ok_or(Rejected::UnknownPart)?;
    let (appended, at, same) = decision(&netlist.part(id).model, &input.setting, from)?;
    if same {
        return Err(Rejected::NoChange);
    }
    Ok((id, appended, before_stop(at, stop)?))
}

/// Where `change` lands from `from` on in `netlist`, and what it does there.
fn world_landing(
    netlist: &Netlist,
    change: &WorldChange,
    from: Time,
    stop: Time,
) -> Result<WorldLanding, Rejected> {
    let schedule = netlist
        .world()
        .schedule(change.quantity)
        .ok_or(Rejected::Undeclared)?;
    if !change.quantity.holds(change.value.get()) {
        return Err(Rejected::Value(ValueRule::Range(Bounds::World(
            change.quantity,
        ))));
    }
    let pending = schedule.after(from).si;
    let kept = schedule.before(from).si;
    let differs = schedule
        .events()
        .iter()
        .any(|event| event.at > from && event.to.si != change.value);
    if pending == change.value && !differs {
        return Err(Rejected::NoChange);
    }
    let at = if pending == change.value {
        from
    } else {
        landing_without_later(schedule, from).ok_or(Rejected::PastStop)?
    };
    let at = before_stop(Some(at), stop)?;
    // A step at `from` has not taken effect: a read there is `kept`. Keeping the step is right
    // only when it already holds the value. Dropping it restores `kept`, so a set of that value
    // appends nothing.
    let keep_landing = pending == change.value;
    let drop_at = if keep_landing {
        Time::from_ps(from.as_ps().saturating_add(1))
    } else {
        from
    };
    Ok(WorldLanding {
        at,
        drop_at,
        append: !keep_landing && kept != change.value,
    })
}

/// Applies `landing` of `change` to `netlist`: drops the later events, then appends the new
/// value when the landing does. Returns how many events it dropped.
fn revise_world(netlist: &mut Netlist, change: &WorldChange, landing: &WorldLanding) -> usize {
    let dropped = netlist.drop_world_from(change.quantity, landing.drop_at);
    if landing.append {
        netlist.append_world(change.quantity, landing.at, change.value);
    }
    dropped
}

fn before_stop(at: Option<Time>, stop: Time) -> Result<Time, Rejected> {
    at.filter(|&at| at < stop).ok_or(Rejected::PastStop)
}

/// The first time at or after `from` that a new step can land once events at or after `from`
/// are gone. That is 1 ps with none left before `from`, and [`MIN_GAP_PS`] after the last one
/// that stays. `None` when that time does not fit in a time.
fn landing_without_later(schedule: &Schedule<Value>, from: Time) -> Option<Time> {
    let last = schedule.events().iter().rev().find(|event| event.at < from);
    let first = match last {
        None => 1,
        Some(event) => event.at.as_ps().checked_add(MIN_GAP_PS)?,
    };
    Some(Time::from_ps(from.as_ps().max(first)))
}

/// The appended event, the first legal landing at or after `from`, and whether the setting
/// already equals the value after the part's last event.
fn decision(
    model: &Model,
    setting: &Setting,
    from: Time,
) -> Result<(Appended, Option<Time>, bool), Rejected> {
    match (model, setting) {
        (Model::Switch(switch), Setting::Contact(to)) if switch.closed.is_none() => Ok((
            Appended::Contact(*to),
            switch.earliest(from),
            *switch.schedule.after_last() == *to,
        )),
        (Model::Switch(switch), Setting::Level { field, value }) => {
            let Some(closed) = switch
                .closed
                .as_ref()
                .filter(|_| field == crate::passive::Switch::LEVEL)
            else {
                return Err(Rejected::WrongSetting);
            };
            if let Some(rule) = crate::passive::switch::closed_rule(value.get()) {
                return Err(Rejected::Value(rule));
            }
            let (appended, _, same) = level_decision(closed, field, *value, from);
            Ok((appended, switch.earliest(from), same))
        }
        (Model::Potentiometer(pot), Setting::Level { field, value }) => {
            if field != crate::passive::Potentiometer::LEVEL {
                return Err(Rejected::WrongSetting);
            }
            if let Some(rule) = pot.level_rule(value.get()) {
                return Err(Rejected::Value(rule));
            }
            Ok(level_decision(&pot.position, field, *value, from))
        }
        (Model::LoadCell(cell), Setting::Level { field, value })
            if field == crate::passive::LoadCell::LEVEL =>
        {
            if let Some(rule) = cell.level_rule(value.get()) {
                return Err(Rejected::Value(rule));
            }
            Ok(level_decision(&cell.weight, field, *value, from))
        }
        (Model::Potentiometer(_), Setting::Contact(_)) => Err(Rejected::WrongSetting),
        (Model::ChangeoverSwitch(switch), Setting::Level { field, value })
            if field == crate::passive::ChangeoverSwitch::LEVEL =>
        {
            if let Some(rule) = crate::passive::changeover_switch::position_rule(value.get()) {
                return Err(Rejected::Value(rule));
            }
            let (appended, _, same) = level_decision(&switch.position, field, *value, from);
            Ok((appended, switch.earliest(from), same))
        }
        (_, Setting::Event(event)) => event_decision(model, event, from),
        (_, Setting::Serial(send)) => serial_decision(model, send, from),
        (_, Setting::Contact(_)) => {
            if model.serial().is_some() || model.has_level() {
                Err(Rejected::WrongSetting)
            } else {
                Err(Rejected::NotSettable)
            }
        }
        (_, Setting::Level { field, value }) => {
            if let Some(level) = model.level(field) {
                if let Some((row, _, _)) = model.device()
                    && let Some(spec) = row.inputs.iter().find(|spec| spec.name == field)
                    && !spec.holds(value.get())
                {
                    return Err(Rejected::Value(ValueRule::Range(spec.bounds())));
                }
                return Ok(level_decision(level.schedule, field, *value, from));
            }
            if model.serial().is_some() || model.has_level() {
                Err(Rejected::WrongSetting)
            } else {
                Err(Rejected::NotSettable)
            }
        }
    }
}

fn serial_decision(
    model: &Model,
    send: &Serial,
    from: Time,
) -> Result<(Appended, Option<Time>, bool), Rejected> {
    let Some(field) = model.serial() else {
        return Err(if takes_another_setting(model) {
            Rejected::WrongSetting
        } else {
            Rejected::NotSettable
        });
    };
    if send.bytes.is_empty() {
        return Err(Rejected::NoChange);
    }
    let at = match field.waveform.events().last() {
        Some(event) => from.max(event.end()),
        None => from,
    };
    let wire = SerialSend {
        baud: send.baud,
        frame: send.frame,
        bytes: send.bytes.clone(),
    };
    let at = wire.end(at).map(|_| at);
    Ok((Appended::Serial(wire), at, false))
}

fn takes_another_setting(model: &Model) -> bool {
    matches!(model, Model::Switch(_)) || model.has_level() || model.serial().is_some()
}

fn event_decision(
    model: &Model,
    event: &DeviceEvent,
    from: Time,
) -> Result<(Appended, Option<Time>, bool), Rejected> {
    let Some((row, events, _)) = model.device().filter(|(row, _, _)| !row.events.is_empty()) else {
        return Err(if takes_another_setting(model) {
            Rejected::WrongSetting
        } else {
            Rejected::NotSettable
        });
    };
    let spec = row
        .events
        .iter()
        .find(|spec| spec.name == event.name)
        .ok_or(Rejected::WrongSetting)?;
    let declared = spec
        .declared(&event.fields)
        .map_err(|mismatch| match mismatch {
            Mismatch::Shape => Rejected::WrongSetting,
            Mismatch::Span { max } => Rejected::Value(ValueRule::Span { max }),
        })?;
    Ok((Appended::Event(declared), events.earliest(from), false))
}

fn level_decision(
    schedule: &Schedule<Value>,
    field: &str,
    level: Finite,
    from: Time,
) -> (Appended, Option<Time>, bool) {
    (
        Appended::Level {
            field: field.to_string(),
            value: level,
        },
        schedule.earliest(from, 0),
        schedule.after_last().si == level,
    )
}
