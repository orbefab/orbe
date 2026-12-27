use orbe_model::Time;
use serde::Deserialize;

use crate::diagnostic::{Diagnostic, ValueRule};
use crate::element::{Observed, OwnedCapacitor, OwnedInductor, Update};
use crate::mna::{Probe, Stamp, Unknowns};
use crate::name::{Name, Quantity};
use crate::netlist::json::waveform::{WirePosition, WireSteps};
use crate::netlist::json::{
    FRACTION_UNIT, ParseCtx, PinMap, WireInt, WireRating, WireValue, check_events, resolve_int,
    resolve_limit, resolve_pins, resolve_rating, resolve_value,
};
use crate::netlist::{
    Bounce, Conduction, Contact, Edge, Event, IntValue, Kind, LevelField, NetId, Rating, Schedule,
    Value, bounce,
};
use crate::newton::{History, Side};
use crate::passive::switch::{WireBounce, resolve_bounce};

/// A three-pin switch whose slider joins `com` to `a` or to `b` and stays there. It opens
/// before it closes, so `a` and `b` never meet: a move opens the old contact at once, and the
/// new one closes `open_time` later, with its bounce.
#[derive(Clone, Debug, PartialEq)]
pub struct ChangeoverSwitch {
    /// Nets of pins `a`, `com`, `b`.
    pub pins: [NetId; 3],
    /// Ohm, greater than 0.
    pub on_resistance: Value,
    /// Ohm, greater than 0.
    pub off_resistance: Value,
    /// The leg `com` joins, counted along the row `a`, `com`, `b`: 1 or 3. Without the open time
    /// and the bounce.
    pub position: Schedule<Value>,
    /// How long both contacts are open in a move.
    pub open_time: IntValue,
    pub bounce: Option<Bounce>,
    /// The pin `com` meets, `None` while both contacts are open: `position` with each move's
    /// open time and bounce.
    pub joined: Schedule<Option<usize>>,
    /// Ampere, greater than 0: contact current limit, bounding `i`. `None` when unrated.
    pub max_current: Option<Rating>,
    /// Volt either way across an open contact. `None` when unrated.
    pub max_voltage: Option<Value>,
}

impl ChangeoverSwitch {
    pub const PINS: [&'static str; 3] = ["a", "com", "b"];
    pub const A: usize = 0;
    pub const COM: usize = 1;
    pub const B: usize = 2;
    /// The document field an input moves while a session runs.
    pub const LEVEL: &'static str = "position";

    /// The first time at or after `from` that the slider may move again, which is after the last
    /// move has settled.
    pub(crate) fn earliest(&self, from: Time) -> Option<Time> {
        let settle = settle(&self.open_time, self.bounce.as_ref());
        self.position.earliest(from, settle)
    }

    /// Moves the contacts to the last event of `position`, which was just appended.
    pub(crate) fn settle_last(&mut self, seed: u64, name: &Name) {
        let index = self.position.events.len() - 1;
        let last = &self.position.events[index];
        let bounce = self.bounce.as_ref();
        let edges = moved(seed, name, index as u64, last, &self.open_time, bounce);
        self.joined.events.extend(edges);
    }

    fn conductance(&self, joined: Option<usize>, pin: usize) -> f64 {
        let ohms = if joined == Some(pin) {
            &self.on_resistance
        } else {
            &self.off_resistance
        };
        1.0 / ohms.si.get()
    }
}

/// The pin `com` meets at `level`, or `None` for a level that is no position.
fn pin_at(level: f64) -> Option<usize> {
    if level == 1.0 {
        Some(ChangeoverSwitch::A)
    } else if level == 3.0 {
        Some(ChangeoverSwitch::B)
    } else {
        None
    }
}

/// The rule a position breaks.
pub(crate) fn position_rule(level: f64) -> Option<ValueRule> {
    pin_at(level).is_none().then_some(ValueRule::Position)
}

/// Picoseconds from a move until the new contact is still.
fn settle(open_time: &IntValue, bounce: Option<&Bounce>) -> u64 {
    open_time
        .value
        .saturating_add(bounce.map_or(0, |bounce| bounce.window.value))
}

/// What `step`, move `index`, does to the contacts, ascending.
fn moved(
    seed: u64,
    name: &Name,
    index: u64,
    step: &Event<Value>,
    open_time: &IntValue,
    bounce: Option<&Bounce>,
) -> Vec<Event<Option<usize>>> {
    let (at, to) = (step.at, pin_at(step.to.si.get()));
    let closes = Edge {
        at: Time::from_ps(at.as_ps() + open_time.value),
        to: Contact::Closed,
    };
    let closing = bounce::expand_event(seed, name, index, closes, bounce)
        .into_iter()
        .map(|edge| Event {
            at: edge.at,
            to: to.filter(|_| edge.to == Contact::Closed),
        });
    std::iter::once(Event { at, to: None })
        .chain(closing)
        .collect()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireChangeoverRatings {
    #[serde(deserialize_with = "Option::deserialize")]
    current: Option<WireRating>,
    #[serde(deserialize_with = "Option::deserialize")]
    voltage: Option<WireValue>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireChangeoverSwitch {
    pub(crate) name: String,
    pins: PinMap,
    on_resistance: WireValue,
    off_resistance: WireValue,
    position: WirePosition,
    open_time: WireInt<u64>,
    #[serde(deserialize_with = "Option::deserialize")]
    bounce: Option<WireBounce>,
    /// Absent on a switch that rates no current or voltage.
    #[serde(default)]
    ratings: Option<WireChangeoverRatings>,
}

pub(crate) fn resolve_changeover_switch(
    ctx: ParseCtx<'_>,
    wire: WireChangeoverSwitch,
) -> Option<ChangeoverSwitch> {
    let ParseCtx {
        seed,
        name,
        part,
        nets,
        out,
        ..
    } = ctx;
    let pins = resolve_pins(name, ChangeoverSwitch::PINS, &wire.pins.0, nets, out);
    let mut ohms = |field: &'static str, value| resolve_value(part, field, "ohm", true, value, out);
    let on_resistance = ohms("on_resistance", wire.on_resistance);
    let off_resistance = ohms("off_resistance", wire.off_resistance);
    let open_time = resolve_int(part, "open_time", "ps", wire.open_time, out);
    let bounce = match wire.bounce {
        None => Some(None),
        Some(bounce) => resolve_bounce(part, bounce, out).map(Some),
    };
    let (max_current, max_voltage) = match wire.ratings {
        None => (Some(None), Some(None)),
        Some(ratings) => (
            resolve_rating(part, "ratings.current", "A", ratings.current, out),
            resolve_limit(part, "ratings.voltage", "V", ratings.voltage, out),
        ),
    };
    let mut level = |field: String, wire: WireValue| {
        let number = wire.value.get();
        let value = resolve_value(part, field.clone(), FRACTION_UNIT, false, wire, out);
        let Some(rule) = position_rule(number) else {
            return value;
        };
        out.push(Diagnostic::NetlistValue {
            part: part.clone(),
            field: field.into(),
            value: number,
            rule,
        });
        None
    };
    let (initial, steps) = match wire.position {
        WirePosition::Value(value) => (level("position".into(), value), Vec::new()),
        WirePosition::Steps(WireSteps { initial, events }) => {
            let initial = level("position.initial".into(), initial);
            let steps = (events.into_iter().enumerate())
                .map(|(index, event)| {
                    let field = format!("position.events[{index}].level");
                    Some(Event {
                        at: Time::from_ps(event.t_ps),
                        to: level(field, event.level)?,
                    })
                })
                .collect();
            (initial, steps)
        }
    };
    let steps: Option<Vec<Event<Value>>> = steps.into_iter().collect();
    let (initial, steps, open_time, bounce) = (initial?, steps?, open_time?, bounce?);
    let settle = settle(&open_time, bounce.as_ref());
    if !check_events(
        part,
        "position.events",
        initial.clone(),
        &steps,
        settle,
        |left, right| left.si == right.si,
        out,
    ) {
        return None;
    }
    let joined = (0..)
        .zip(&steps)
        .flat_map(|(index, step)| moved(seed, name, index, step, &open_time, bounce.as_ref()))
        .collect();
    Some(ChangeoverSwitch {
        pins: pins?,
        on_resistance: on_resistance?,
        off_resistance: off_resistance?,
        joined: Schedule {
            initial: pin_at(initial.si.get()),
            events: joined,
        },
        position: Schedule {
            initial,
            events: steps,
        },
        open_time,
        bounce,
        max_current: max_current?,
        max_voltage: max_voltage?,
    })
}

impl Kind for ChangeoverSwitch {
    fn pins(&self) -> &[NetId] {
        &self.pins
    }
    fn unknowns(&self) -> Unknowns {
        Unknowns::default()
    }
    fn charges(&self) -> Vec<OwnedCapacitor> {
        Vec::new()
    }
    fn inductors(&self) -> Vec<OwnedInductor> {
        Vec::new()
    }
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        let conditions = stamp.conditions;
        let joined = *conditions.side().read(&self.joined, conditions.at);
        for pin in [Self::A, Self::B] {
            let g = match conditions.history {
                History::Leaky if joined != Some(pin) => 0.0,
                _ => self.conductance(joined, pin),
            };
            stamp.conductance(self.pins[Self::COM], self.pins[pin], g);
        }
    }
    fn reads_iterate(&self) -> bool {
        false
    }
    fn initial(&self, _out: &mut [f64]) {}
    fn update(&self, _probe: &Probe<'_>, _prior: &[f64], _next: &mut [f64]) -> Update {
        Update::default()
    }
    /// A resistor each, in either state.
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        &[(Self::A, Self::COM), (Self::COM, Self::B)]
    }
    fn quantities(&self) -> &'static [Quantity] {
        &[Quantity::I]
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        let current = self.max_current.as_ref();
        (current.map(|rating| (Quantity::I, rating)), None)
    }
    /// The current into `com`, which is the closed contact's with the open one's leakage.
    fn observe(&self, probe: &Probe<'_>, at: Time, side: Side) -> Option<Observed> {
        let joined = *side.read(&self.joined, at);
        let com = probe.v(self.pins[Self::COM]);
        let i = [Self::A, Self::B]
            .map(|pin| (com - probe.v(self.pins[pin])) * self.conductance(joined, pin))
            .iter()
            .sum();
        Some(Observed::values([i], 1))
    }
    fn conduction(&self) -> Conduction {
        Conduction::Contacts(&[(Self::COM, Self::A), (Self::COM, Self::B)])
    }
    fn next_change_after(&self, at: Time) -> Option<Time> {
        self.joined.next_change_after(at)
    }
    fn level(&self, field: &str) -> Option<LevelField<'_>> {
        (field == Self::LEVEL).then_some(LevelField {
            schedule: &self.position,
            field: Self::LEVEL,
            unit: FRACTION_UNIT,
        })
    }
    fn level_mut(&mut self, field: &str) -> Option<&mut Schedule<Value>> {
        (field == Self::LEVEL).then_some(&mut self.position)
    }
    fn has_level(&self) -> bool {
        true
    }
}
