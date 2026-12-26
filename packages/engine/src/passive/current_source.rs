use crate::netlist::Rating;
use orbe_model::Time;
use serde::Deserialize;

use crate::element::{Observed, OwnedCapacitor, OwnedInductor, TWO_PIN, Update};
use crate::mna::{Probe, Stamp, Unknowns};
use crate::name::Quantity;
use crate::netlist::json::waveform::{AMPERE, CURRENT, WireWaveform, resolve_waveform};
use crate::netlist::json::{ParseCtx, PinMap, resolve_pins};
use crate::netlist::{
    Conduction, Kind, LevelField, NetId, Schedule, Serial, SerialField, Value, Waveform,
};
use crate::newton::Side;

/// Ideal current source. `current` leaves at `p` into the circuit and returns at `n`, so a
/// source that delivers power has negative `i` and negative `p`, like a voltage source.
/// It has no DC path.
#[derive(Clone, Debug, PartialEq)]
pub struct CurrentSource {
    /// Nets of pins `p`, `n`.
    pub pins: [NetId; 2],
    /// Ampere. Any finite value.
    pub current: Waveform,
}

impl CurrentSource {
    pub const PINS: [&'static str; 2] = ["p", "n"];
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct WireCurrentSource {
    pub(crate) name: String,
    pins: PinMap,
    current: WireWaveform,
}

pub(crate) fn resolve_current_source(
    ctx: ParseCtx<'_>,
    wire: WireCurrentSource,
) -> Option<CurrentSource> {
    let ParseCtx {
        name,
        part: part_ref,
        nets,
        out,
        ..
    } = ctx;
    let WireCurrentSource { pins, current, .. } = wire;

    let pins = resolve_pins(name, CurrentSource::PINS, &pins.0, nets, out);
    let current = resolve_waveform(part_ref, &CURRENT, current, out);
    match (pins, current) {
        (Some(pins), Some(current)) => Some(CurrentSource { pins, current }),
        _ => None,
    }
}

impl Kind for CurrentSource {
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
    /// The current leaves at `p`, so it flows through the part from `n` to `p`.
    /// `Stamp::current` does not scale, so the stamp applies `source_scale` itself.
    #[inline]
    fn stamp(&self, stamp: &mut Stamp<'_>) {
        let amps = stamp.conditions.level(&self.current) * stamp.conditions.source_scale;
        stamp.current(self.pins[1], self.pins[0], amps);
    }
    fn reads_iterate(&self) -> bool {
        false
    }
    fn initial(&self, _out: &mut [f64]) {}
    fn update(&self, _probe: &Probe<'_>, _prior: &[f64], _next: &mut [f64]) -> Update {
        Update::default()
    }
    fn dc_paths(&self) -> &'static [(usize, usize)] {
        &[]
    }
    fn quantities(&self) -> &'static [Quantity] {
        TWO_PIN
    }
    fn ratings(&self) -> (Option<(Quantity, &Rating)>, Option<&Rating>) {
        (None, None)
    }
    /// The current into pin `p`.
    fn observe(&self, probe: &Probe<'_>, at: Time, side: Side) -> Option<Observed> {
        let i = -side.level(&self.current, at);
        Some(Observed::two_pin(self.pins, i, probe))
    }
    fn conduction(&self) -> Conduction {
        Conduction::Other
    }
    fn next_change_after(&self, at: Time) -> Option<Time> {
        self.current.next_change_after(at)
    }
    fn level(&self, field: &str) -> Option<LevelField<'_>> {
        if field != "current" {
            return None;
        }
        let schedule = self.current.as_steps()?;
        Some(LevelField {
            schedule,
            field: "current",
            unit: AMPERE,
        })
    }
    fn level_mut(&mut self, field: &str) -> Option<&mut Schedule<Value>> {
        (field == "current")
            .then(|| self.current.steps_mut())
            .flatten()
    }
    fn has_level(&self) -> bool {
        self.current.as_steps().is_some()
    }
    fn serial(&self) -> Option<SerialField<'_>> {
        let waveform = self.current.as_serial()?;
        Some(SerialField {
            waveform,
            field: "current",
        })
    }
    fn serial_mut(&mut self) -> Option<&mut Serial> {
        self.current.serial_mut()
    }
}

#[cfg(test)]
mod tests {
    use orbe_model::Time;

    use crate::name::Ref;
    use crate::session::Session;

    /// 0 A to 1 mA at 2 us, from `p` into 1 kohm to `gnd`. An ideal source moves its current at
    /// the step's picosecond, so 1 ps before it `out` reads 0 V and 1 ps after it 1 V.
    #[test]
    fn a_current_step_lands_at_its_time() {
        let json = r#"{
          "version": 1,
          "seed": 0,
          "analysis": { "transient": { "stop_ps": 10000000, "max_step_ps": 1000000, "grid_ps": 1000000 } },
          "ground": "gnd",
          "nets": ["gnd", "out"],
          "parts": [
            { "name": "i1", "kind": "current_source", "pins": { "p": "out", "n": "gnd" },
              "current": { "kind": "steps", "initial": { "value": 0.0, "unit": "A" },
                           "events": [{ "t_ps": 2000000, "level": { "value": 0.001, "unit": "A" } }] } },
            { "name": "r1", "kind": "resistor", "pins": { "a": "out", "b": "gnd" },
              "resistance": { "value": 1000.0, "unit": "ohm" }, "ratings": { "power": null } }
          ]
        }"#;
        let mut session = Session::open(crate::netlist::parse(json.as_bytes()).unwrap()).unwrap();
        let out: Ref = "#net.out".parse().unwrap();
        let read = |session: &Session| session.probe().unwrap().get(&out).unwrap().get();
        session.advance_to(Time::from_ps(2_000_000 - 1));
        assert!(read(&session).abs() < 1e-9, "{}", read(&session));
        session.advance_to(Time::from_ps(2_000_000 + 1));
        assert!((read(&session) - 1.0).abs() < 1e-9, "{}", read(&session));
        assert!(
            session.diagnostics().is_empty(),
            "{:?}",
            session.diagnostics()
        );
    }
}
