//! Live-input tests on the test-only [`TestLive`] dummy device: reading a single live set at its
//! timestamp, setting two fields on the same timestamp with zero skew, landing a set on an
//! existing breakpoint, splitting and rewinding a session against a batch run, wire parsing, and
//! verifying the fast path on a device that declares no live inputs.

use orbe_model::{Cx, Device, Drives, Error, Params, State, Stop, Time};

use super::active::{NS, US, net, resistor};
use super::session::{assert_same_folder, finish};
use crate::active::native::{Env, Hosted, Native, Quiet};
use crate::active::{self, Core};
use crate::device::test_live::{ANGLE, DISTANCE, MOTION, TestLive, TestLiveDevice};
use crate::device::{LiveInputs, resolve_live_input};
use crate::diagnostic::{Bounds, Diagnostic, ValueRule};
use crate::finite::Finite;
use crate::name::{Name, Ref};
use crate::netlist::json::waveform::WirePosition;
use crate::netlist::{Appended, Chip, Model, Netlist, Part, Schedule, Value};
use crate::session::{BUDGET, Input, Planned, Rejected, Session, Setting, Status};
use crate::tran::{self, Rows};
use crate::world::World;

fn dc_source(name: &str, pin_p: &str, volts: f64) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "voltage_source", "pins": {{ "p": "{pin_p}", "n": "gnd" }},
          "voltage": {{ "value": {volts}, "unit": "V" }} }}"#
    )
}

fn constant_schedule(value: f64) -> Schedule<Value> {
    Schedule {
        initial: Value {
            si: Finite::new(value).unwrap(),
        },
        events: Vec::new(),
    }
}

fn level(part: &str, field: &str, at_ps: u64, value: f64) -> Input {
    Input {
        part: Name::new(part).unwrap(),
        at: Time::from_ps(at_ps),
        setting: Setting::Level {
            field: field.to_string(),
            value: Finite::new(value).unwrap(),
        },
    }
}

fn build_netlist(
    stop_ps: u64,
    max_step_ps: u64,
    grid_ps: u64,
    in_step_ps: Option<u64>,
    with_caps: bool,
    initial: [f64; 3],
) -> Netlist {
    let v_in = match in_step_ps {
        Some(at_ps) => format!(
            r#"{{ "name": "v_in", "kind": "voltage_source", "pins": {{ "p": "in", "n": "gnd" }},
              "voltage": {{ "kind": "step", "initial": {{ "value": 0.0, "unit": "V" }},
                "final": {{ "value": 5.0, "unit": "V" }}, "at_ps": {at_ps} }} }}"#
        ),
        None => dc_source("v_in", "in", 0.0),
    };
    let caps = if with_caps {
        r#",
        { "name": "c0", "kind": "capacitor", "pins": { "a": "out0", "b": "gnd" },
          "capacitance": { "value": 1e-11, "unit": "F" }, "initial": null },
        { "name": "c1", "kind": "capacitor", "pins": { "a": "out1", "b": "gnd" },
          "capacitance": { "value": 1e-11, "unit": "F" }, "initial": null }"#
    } else {
        ""
    };
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{
            "stop_ps": {stop_ps}, "max_step_ps": {max_step_ps}, "grid_ps": {grid_ps}
          }} }},
          "ground": "gnd",
          "nets": ["gnd", "vcc", "out0", "out1", "in"],
          "parts": [
            {vcc},
            {v_in},
            {r0},
            {r1}{caps}
          ]
        }}"#,
        vcc = dc_source("v1", "vcc", 5.0),
        r0 = resistor("r0", "out0", "gnd", 10_000.0),
        r1 = resistor("r1", "out1", "gnd", 10_000.0),
    );
    let mut netlist = crate::netlist::parse(json.as_bytes()).unwrap();
    let pins = [
        net(&netlist, "vcc"),
        net(&netlist, "gnd"),
        net(&netlist, "out0"),
        net(&netlist, "out1"),
        net(&netlist, "in"),
    ];
    let inputs = LiveInputs::new(vec![
        constant_schedule(initial[0]),
        constant_schedule(initial[1]),
        constant_schedule(initial[2]),
    ]);
    netlist.add_part(Part {
        name: Name::new("u1").unwrap(),
        model: Model::Chip(Chip::TestLive(Box::new(TestLive { pins, inputs }))),
    });
    netlist
}

fn device_of(session: &Session) -> &TestLiveDevice {
    session
        .actives
        .cores()
        .iter()
        .find_map(|core| match core {
            Core::Device(dev) => dev
                .as_any()
                .downcast_ref::<Native<TestLiveDevice, Quiet>>()
                .map(Native::device),
            _ => None,
        })
        .expect("a TestLive device core")
}

fn voltage(session: &Session, net_name: &str) -> f64 {
    let r: Ref = format!("#net.{net_name}").parse().unwrap();
    session.probe().unwrap().get(&r).unwrap().get()
}

#[test]
fn one_set_is_read_at_the_right_time_and_validation_rejects_bad_inputs() {
    let netlist = build_netlist(20 * US, 2 * US, US, None, false, [0.5, 0.0, -10.0]);
    let mut session = Session::open(netlist).unwrap();
    let u1 = Name::new("u1").unwrap();

    // `part_level` exposes every named field on the device with its unit.
    let dist = session.part_level(&u1, "distance").unwrap();
    assert_eq!((dist.field, dist.unit), ("distance", "m"));
    assert_eq!(dist.schedule.initial().si.get(), 0.5);
    let motion = session.part_level(&u1, "motion").unwrap();
    assert_eq!((motion.field, motion.unit), ("motion", "1"));
    assert_eq!(motion.schedule.initial().si.get(), 0.0);
    let angle = session.part_level(&u1, "angle").unwrap();
    assert_eq!((angle.field, angle.unit), ("angle", "deg"));
    assert_eq!(angle.schedule.initial().si.get(), -10.0);
    assert!(session.part_level(&u1, "unknown").is_none());

    // Validation errors on the device's live inputs.
    assert_eq!(
        session.apply(&level("u1", "unknown", 3 * US, 1.0)),
        Err(Rejected::WrongSetting)
    );
    assert_eq!(
        session.apply(&level("u1", "distance", 3 * US, 0.01)),
        Err(Rejected::Value(ValueRule::Range(DISTANCE.bounds())))
    );
    assert_eq!(
        session.apply(&level("u1", "distance", 3 * US, 4.5)),
        Err(Rejected::Value(ValueRule::Range(DISTANCE.bounds())))
    );
    assert_eq!(
        session.apply(&level("u1", "motion", 3 * US, 0.5)),
        Err(Rejected::Value(ValueRule::Range(MOTION.bounds())))
    );
    assert_eq!(
        session.apply(&level("u1", "angle", 3 * US, -10.0)),
        Err(Rejected::NoChange)
    );
    assert_eq!(
        session.apply(&Input {
            part: u1.clone(),
            at: Time::from_ps(3 * US),
            setting: Setting::Contact(crate::netlist::Contact::Closed),
        }),
        Err(Rejected::WrongSetting)
    );

    // Initial outputs are both low.
    assert!(voltage(&session, "out0") < 0.1);
    assert!(voltage(&session, "out1") < 0.1);

    // Advance to 2 us, then schedule `angle = 45.0` at 5 us.
    assert_eq!(session.advance_to(Time::from_ps(2 * US)), Status::Running);
    let applied = session.apply(&level("u1", "angle", 5 * US, 45.0)).unwrap();
    assert_eq!(applied.at, Time::from_ps(5 * US));

    // At exactly 5 us, `Side::Before` holds: the device still sees -10.0 and `out1` is low.
    assert_eq!(session.advance_to(Time::from_ps(5 * US)), Status::Running);
    assert_eq!(
        session
            .part_level(&u1, "angle")
            .unwrap()
            .schedule
            .before(Time::from_ps(5 * US))
            .si
            .get(),
        -10.0
    );
    assert!(voltage(&session, "out1") < 0.1);
    assert!(device_of(&session).changes.is_empty());

    // 1 ps later the device has woken on the change and put its drive-change stop at 5 us + 1 ps.
    // The probe at 5 us + 1 ps is still `Side::Before` that drive edge; 1 ps after the stop the
    // new drive voltage appears on `out1`.
    assert_eq!(
        session.advance_to(Time::from_ps(5 * US + 1)),
        Status::Running
    );
    assert_eq!(
        device_of(&session).changes,
        [(Time::from_ps(5 * US + 1), [0.5, 0.0, 45.0])]
    );
    assert_eq!(
        session.advance_to(Time::from_ps(5 * US + 2)),
        Status::Running
    );
    assert!(voltage(&session, "out0") < 0.1);
    assert!(voltage(&session, "out1") > 4.9);
}

#[test]
fn two_fields_set_at_the_same_timestamp_land_with_no_skew() {
    let netlist = build_netlist(20 * US, 4 * US, US, None, false, [0.5, 0.0, -5.0]);
    let mut session = Session::open(netlist).unwrap();

    // Set `distance` at 8 us first, then `angle` EARLIER at 3 us so `Breakpoints::arm` must move
    // the part's armed breakpoint forward.
    assert_eq!(
        session
            .apply(&level("u1", "distance", 8 * US, 1.5))
            .unwrap()
            .at,
        Time::from_ps(8 * US)
    );
    assert_eq!(
        session
            .apply(&level("u1", "angle", 3 * US, 15.0))
            .unwrap()
            .at,
        Time::from_ps(3 * US)
    );
    assert_eq!(
        session.advance_to(Time::from_ps(3 * US + 2)),
        Status::Running
    );
    assert!(voltage(&session, "out1") > 4.9);
    assert!(voltage(&session, "out0") < 0.1);

    // Now set `motion = 1.0` at the SAME timestamp 8 us as `distance = 1.5`, and verify both
    // land at 8 us with zero skew (one stop at 8 us + 1 ps seeing both new values at once).
    assert_eq!(
        session
            .apply(&level("u1", "motion", 8 * US, 1.0))
            .unwrap()
            .at,
        Time::from_ps(8 * US)
    );
    assert_eq!(session.advance_to(Time::from_ps(8 * US)), Status::Running);
    assert!(voltage(&session, "out0") < 0.1);
    assert_eq!(
        session.advance_to(Time::from_ps(8 * US + 2)),
        Status::Running
    );
    assert!(voltage(&session, "out0") > 4.9);
    assert_eq!(
        device_of(&session).changes,
        [
            (Time::from_ps(3 * US + 1), [0.5, 0.0, 15.0]),
            (Time::from_ps(8 * US + 1), [1.5, 1.0, 15.0]),
        ]
    );

    // Also declare two fields at the exact same future timestamp 12 us, advance to 12 us (held
    // by `declare`), and apply both at `now = 12 us`: both must land at 12 us with no skew.
    let drop_dist = level("u1", "distance", 12 * US, 0.25);
    let drop_motion = level("u1", "motion", 12 * US, 0.0);
    let landings = session.declare(&[
        Planned::Input(drop_dist.clone()),
        Planned::Input(drop_motion.clone()),
    ]);
    assert_eq!(
        landings,
        [Some(Time::from_ps(12 * US)), Some(Time::from_ps(12 * US))]
    );
    assert_eq!(session.advance_to(Time::from_ps(12 * US)), Status::Running);
    assert_eq!(
        session.apply(&drop_dist).unwrap().at,
        Time::from_ps(12 * US)
    );
    assert_eq!(
        session.apply(&drop_motion).unwrap().at,
        Time::from_ps(12 * US)
    );
    assert_eq!(
        session.advance_to(Time::from_ps(12 * US + 2)),
        Status::Running
    );
    assert!(voltage(&session, "out0") < 0.1);
    assert_eq!(
        device_of(&session).changes.last().copied(),
        Some((Time::from_ps(12 * US + 1), [0.25, 0.0, 15.0]))
    );
}

#[test]
fn a_set_landing_exactly_on_a_breakpoint_obeys_side_before() {
    // `v_in` steps from 0 V to 5 V at 5 us, creating a breakpoint there and flipping `u1`'s `IN`
    // watch on the restart solve at 5 us. Also `1 ns` (1_000 ps) is always a ramp-end breakpoint.
    let netlist = build_netlist(15 * US, 5 * US, US, Some(5 * US), false, [0.5, 0.0, -10.0]);
    let mut session = Session::open(netlist).unwrap();

    // Land `angle = 30.0` exactly on the `1 ns` ramp-end breakpoint.
    assert_eq!(
        session.apply(&level("u1", "angle", NS, 30.0)).unwrap().at,
        Time::from_ps(NS)
    );
    // Land `distance = 2.0` and `motion = 1.0` exactly on the `5 us` source-step breakpoint.
    assert_eq!(
        session
            .apply(&level("u1", "distance", 5 * US, 2.0))
            .unwrap()
            .at,
        Time::from_ps(5 * US)
    );
    assert_eq!(
        session
            .apply(&level("u1", "motion", 5 * US, 1.0))
            .unwrap()
            .at,
        Time::from_ps(5 * US)
    );

    assert_eq!(session.advance_to(Time::from_ps(NS)), Status::Running);
    assert!(voltage(&session, "out1") < 0.1, "before 1 ns change");
    assert_eq!(session.advance_to(Time::from_ps(NS + 2)), Status::Running);
    assert!(voltage(&session, "out1") > 4.9, "after 1 ns change");

    assert_eq!(session.advance_to(Time::from_ps(5 * US)), Status::Running);
    assert!(voltage(&session, "out0") < 0.1, "before 5 us change");
    // The watch flip on `IN` at 5 us read `Side::Before` (distance=0.5, motion=0.0, angle=30.0).
    assert_eq!(
        device_of(&session)
            .watch_reads
            .iter()
            .find(|&&(at, _, _)| at == Time::from_ps(5 * US))
            .copied(),
        Some((Time::from_ps(5 * US), true, [0.5, 0.0, 30.0]))
    );

    assert_eq!(
        session.advance_to(Time::from_ps(5 * US + 2)),
        Status::Running
    );
    assert!(voltage(&session, "out0") > 4.9, "after 5 us change");
    assert_eq!(
        device_of(&session).changes,
        [
            (Time::from_ps(NS + 1), [0.5, 0.0, 30.0]),
            (Time::from_ps(5 * US + 1), [2.0, 1.0, 30.0]),
        ]
    );
}

#[test]
fn splitting_and_rewinding_a_run_matches_the_batch_run_bit_for_bit() {
    let base = build_netlist(20 * US, 4 * US, US, Some(10 * US), true, [0.5, 0.0, -5.0]);
    let crate::netlist::Analysis::Transient(transient) = *base.analysis() else {
        unreachable!();
    };

    // Open a recorded session and step in fine chunks while applying live inputs that force
    // `ahead` cores to rewind (since `max_step = 4 us` runs `ahead` past the input times).
    let mut session = tran::record(base.clone(), &transient, Rows::Grid).unwrap();
    let mut batch = base;
    let u1 = batch.part_id(&Name::new("u1").unwrap()).unwrap();

    let mut apply_and_record = |session: &mut Session, field: &str, ask_ps: u64, value: f64| {
        let input = level("u1", field, ask_ps, value);
        let applied = session.apply(&input).unwrap();
        batch.append(
            u1,
            applied.at,
            Appended::Level {
                field: field.to_string(),
                value: Finite::new(value).unwrap(),
            },
        );
        applied.at
    };

    assert_eq!(
        session.advance_to(Time::from_ps(1_500_000)),
        Status::Running
    );
    apply_and_record(&mut session, "angle", 2_500_000, 20.0);
    assert_eq!(
        session.advance_to(Time::from_ps(5_500_000)),
        Status::Running
    );
    // Two fields applied at the exact same timestamp inside an already-solved step.
    let a = apply_and_record(&mut session, "distance", 6_500_000, 2.5);
    let b = apply_and_record(&mut session, "motion", 6_500_000, 1.0);
    assert_eq!(a, b);
    assert_eq!(a, Time::from_ps(6_500_000));

    // Advance across multiple small chunks and land another change on the 10 us breakpoint.
    assert_eq!(
        session.advance_to(Time::from_ps(7_000_000)),
        Status::Running
    );
    apply_and_record(&mut session, "angle", 10 * US, -45.0);
    for t in [8_000_000, 9_500_000, 10 * US, 12_345_678, 15 * US] {
        assert_eq!(session.advance_to(Time::from_ps(t)), Status::Running);
    }
    apply_and_record(&mut session, "motion", 16 * US, 0.0);
    assert_eq!(session.advance_to(Time::from_ps(20 * US)), Status::Stopped);

    let streamed = finish(session);
    let reference = crate::simulate(&batch);
    assert_same_folder(&[], &batch, &reference, &streamed);
}

#[test]
fn wire_format_matches_potentiometer_and_validates_bool_and_ranges() {
    let part = Ref::Part(Name::new("u1").unwrap());

    // Plain value object.
    let wire: WirePosition = serde_json::from_str(r#"{ "value": 1.25, "unit": "m" }"#).unwrap();
    let mut diag = Vec::new();
    let schedule = resolve_live_input(&part, &DISTANCE, wire, &mut diag).unwrap();
    assert!(diag.is_empty(), "{diag:?}");
    assert_eq!(schedule.initial().si.get(), 1.25);
    assert!(schedule.events().is_empty());

    // `steps` waveform, identical to `Potentiometer::position`.
    let wire: WirePosition = serde_json::from_str(
        r#"{
          "kind": "steps",
          "initial": { "value": 0.0, "unit": "1" },
          "events": [
            { "t_ps": 10000, "level": { "value": 1.0, "unit": "1" } },
            { "t_ps": 20000, "level": { "value": 0.0, "unit": "1" } }
          ]
        }"#,
    )
    .unwrap();
    let schedule = resolve_live_input(&part, &MOTION, wire, &mut diag).unwrap();
    assert!(diag.is_empty(), "{diag:?}");
    assert_eq!(schedule.before(Time::from_ps(10_000)).si.get(), 0.0);
    assert_eq!(schedule.before(Time::from_ps(10_001)).si.get(), 1.0);
    assert_eq!(schedule.before(Time::from_ps(20_001)).si.get(), 0.0);

    // Non-bool value on a bool live input is rejected with `ValueRule::Range`, and says 0 or 1.
    let wire: WirePosition = serde_json::from_str(r#"{ "value": 0.5, "unit": "1" }"#).unwrap();
    assert!(resolve_live_input(&part, &MOTION, wire, &mut diag).is_none());
    assert!(matches!(
        diag.as_slice(),
        [Diagnostic::NetlistValue {
            rule: ValueRule::Range(Bounds::Bool),
            ..
        }]
    ));
    assert_eq!(
        diag[0].message_with(&|r| r.to_string()),
        "#u1 motion is 0.5; it must be 0 or 1"
    );

    // Out-of-range value on a ranged live input is rejected with `ValueRule::Range`, and names
    // the input's own unit and ends.
    diag.clear();
    let wire: WirePosition = serde_json::from_str(r#"{ "value": 200.0, "unit": "deg" }"#).unwrap();
    assert!(resolve_live_input(&part, &ANGLE, wire, &mut diag).is_none());
    assert!(matches!(
        diag.as_slice(),
        [Diagnostic::NetlistValue {
            rule: ValueRule::Range(Bounds::Span { unit: "deg", .. }),
            ..
        }]
    ));
    assert_eq!(
        diag[0].message_with(&|r| r.to_string()),
        "#u1 angle is 200.0 deg; it must be from -180.0 to 180.0 deg"
    );

    // Wrong unit is rejected with `NetlistUnit`.
    diag.clear();
    let wire: WirePosition = serde_json::from_str(r#"{ "value": 1.0, "unit": "cm" }"#).unwrap();
    assert!(resolve_live_input(&part, &DISTANCE, wire, &mut diag).is_none());
    assert!(matches!(diag.as_slice(), [Diagnostic::NetlistUnit { .. }]));
}

/// A device that declares no live inputs (keeping the default `Device::INPUTS = &[]`).
#[derive(Clone, Copy, Debug, Default)]
struct NoInputsDevice {
    calls: u32,
}

impl State for NoInputsDevice {}

impl Device for NoInputsDevice {
    fn new(_params: &Params<'_>) -> Result<Self, Error> {
        Ok(NoInputsDevice::default())
    }

    fn run_until(&mut self, _cx: &mut Cx, _limit: Time) -> Option<Stop> {
        self.calls += 1;
        None
    }

    fn drive(&self) -> Drives {
        Drives::OFF
    }
}

#[test]
fn a_device_with_no_inputs_takes_the_fast_path() {
    assert!(NoInputsDevice::INPUTS.is_empty());
    let mut native = Native::new(NoInputsDevice::default(), Quiet, 0);
    assert!(native.inputs().is_empty());

    // Even if an `Env` with live schedules were passed, the empty-`INPUTS` fast path never reads
    // them and hands the device `Cx::default()` (`Inputs::NONE`).
    let world = World::default();
    let bogus = LiveInputs::new(vec![constant_schedule(42.0)]);
    assert_eq!(
        native.run_until(Env::new(&world, &bogus), Time::from_ps(US)),
        None
    );
    assert_eq!(native.device().calls, 1);

    // Run `NoInputsDevice` through `Session::start` as a real active chip to verify it steps
    // cleanly with no live-input schedules.
    let json = format!(
        r#"{{
          "version": 1,
          "seed": 0,
          "analysis": {{ "transient": {{
            "stop_ps": {stop}, "max_step_ps": {step}, "grid_ps": {step}
          }} }},
          "ground": "gnd",
          "nets": ["gnd", "vcc"],
          "parts": [{vcc}, {r1}]
        }}"#,
        stop = 5 * US,
        step = US,
        vcc = dc_source("v1", "vcc", 5.0),
        r1 = resistor("r1", "vcc", "gnd", 1_000.0),
    );
    let netlist = crate::netlist::parse(json.as_bytes()).unwrap();
    let crate::netlist::Analysis::Transient(transient) = *netlist.analysis() else {
        unreachable!();
    };
    let chip = active::Chip {
        part: None,
        outputs: Vec::new(),
        watches: Vec::new(),
        signals: Vec::new(),
        samples: Vec::new(),
        usarts: &[],
        twi: false,
        sends: false,
        supply: None,
        draw: None,
        takes: active::Takes::default(),
        core: Core::Device(Box::new(Native::new(NoInputsDevice::default(), Quiet, 0))),
    };
    let columns = crate::observe::Columns::new(&netlist);
    let mut session =
        Session::start(netlist, &transient, vec![chip], BUDGET, columns, None).unwrap();
    assert!(session.actives.cores()[0].inputs().is_empty());
    assert_eq!(session.advance_to(Time::from_ps(5 * US)), Status::Stopped);
}
