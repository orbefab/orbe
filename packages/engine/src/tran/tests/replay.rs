use crate::netlist::{Baud, Contact, Frame};

use crate::logic::{Change, Level};
use crate::name::Name;

use crate::run_folder::{self, RunFolder};
use crate::serial::SerialByte;
use crate::timestamp::Timestamp;

use super::super::*;
use super::fixtures::transient;
use super::inputs::without_events;
use super::session::{Rng, example, finish};
use crate::active;
use crate::mcu::Mcu;
use crate::session::{EdgeCursor, Input, Serial, SerialCursor, Setting, State, Status};

/// One 60 Hz frame at 1x.
const FRAME_PS: u64 = 16_666_666_667;

/// `packages/engine/tests/circuits/atmega-button` with no switch event, 1 s at 10 ms steps. With the switch open the
/// firmware changes no pin.
fn quiet_button() -> Vec<u8> {
    without_events(&example("atmega-button", u64::MAX))
}

/// `quiet_button` with a second LED charged from a 5 V step through 1 Mohm, with 1 uF across
/// it. Its error check rejects steps near some frames, and each retry lands short of where the
/// copy ran.
fn charging_button() -> Vec<u8> {
    let mut json: serde_json::Value = serde_json::from_slice(&quiet_button()).unwrap();
    let volts = |value: f64| serde_json::json!({"value": value, "unit": "V"});
    let nets = json["nets"].as_array_mut().unwrap();
    nets.extend(["vchg".into(), "vcap".into()]);
    let parts = json["parts"].as_array_mut().unwrap();
    let mut led = parts
        .iter()
        .find(|part| part["name"] == "led1")
        .unwrap()
        .clone();
    led["name"] = "led2".into();
    led["pins"] = serde_json::json!({"anode": "vcap", "cathode": "gnd"});
    parts.extend([
        serde_json::json!({
            "name": "v2",
            "kind": "voltage_source",
            "pins": {"p": "vchg", "n": "gnd"},
            "voltage": {"kind": "step", "initial": volts(0.0), "final": volts(5.0), "at_ps": 1000},
        }),
        serde_json::json!({
            "name": "r2",
            "kind": "resistor",
            "pins": {"a": "vchg", "b": "vcap"},
            "resistance": {"value": 1e6, "unit": "ohm"},
            "ratings": {"power": null},
        }),
        serde_json::json!({
            "name": "c2",
            "kind": "capacitor",
            "pins": {"a": "vcap", "b": "gnd"},
            "capacitance": {"value": 1e-6, "unit": "F"},
            "initial": null,
        }),
        led,
    ]);
    serde_json::to_vec(&json).unwrap()
}

/// `quiet_button` beside a copy of `packages/engine/tests/circuits/atmega-fade` for each prefix,
/// whose parts and nets, ground aside, take that prefix. Each fading chip stops on every PWM
/// edge, and the quiet one, first in part order, never stops.
fn beside_fades(prefixes: &[&str]) -> Vec<u8> {
    let mut json: serde_json::Value = serde_json::from_slice(&quiet_button()).unwrap();
    let fade: serde_json::Value =
        serde_json::from_slice(&example("atmega-fade", u64::MAX)).unwrap();
    for prefix in prefixes {
        let net = |name: &serde_json::Value| -> serde_json::Value {
            match name.as_str().unwrap() {
                "gnd" => "gnd".into(),
                name => format!("{prefix}{name}").into(),
            }
        };
        let nets = fade["nets"].as_array().unwrap();
        let added: Vec<_> = nets.iter().filter(|name| *name != "gnd").map(net).collect();
        json["nets"].as_array_mut().unwrap().extend(added);
        for part in fade["parts"].as_array().unwrap() {
            let mut part = part.clone();
            part["name"] = format!("{prefix}{}", part["name"].as_str().unwrap()).into();
            for pin in part["pins"].as_object_mut().unwrap().values_mut() {
                *pin = net(pin);
            }
            json["parts"].as_array_mut().unwrap().push(part);
        }
    }
    serde_json::to_vec(&json).unwrap()
}

/// `quiet_button` beside one fading chip.
fn fading_button() -> Vec<u8> {
    beside_fades(&["f"])
}

/// Each scene a rewind is checked on: one chip, one with steps its error check rejects, and
/// the quiet chip beside one and two fading chips.
fn scenes() -> [(&'static str, Vec<u8>); 4] {
    [
        ("atmega-button", quiet_button()),
        ("charging", charging_button()),
        ("fading", fading_button()),
        ("two fading", beside_fades(&["f", "g"])),
    ]
}

/// Where a contact asked for at `now` lands, and how far, in ps, the rewind there would run
/// each core again: from where it was last kept to the landing.
fn replay_spans(session: &Session) -> (Time, Vec<u64>) {
    let State::Running { accepted, now, .. } = &session.state else {
        panic!("the session runs");
    };
    let lands = (*now)
        .max(Time::from_ps(accepted.at.as_ps() + 1))
        .max(accepted.reach);
    let spans = session
        .actives
        .kept()
        .map(|kept| lands.as_ps() - kept.as_ps())
        .collect();
    (lands, spans)
}

/// The oscillator cycle each chip's committed core has reached.
fn committed_cycles(session: &Session) -> Vec<u64> {
    (session.actives.cores().iter())
        .map(|core| {
            let active::Core::Mcu(Mcu::Atmega328p(host)) = core else {
                panic!("an atmega328p core");
            };
            host.mcu.cpu().cycles()
        })
        .collect()
}

fn contact(at: Time, to: Contact) -> Input {
    Input {
        part: Name::new("sw1").unwrap(),
        at,
        setting: Setting::Contact(to),
    }
}

/// 16 MHz cycles from power-on to `at`.
fn cycles(at: Time) -> u64 {
    at.as_ps() * 16 / 1_000_000
}

/// A rewind runs the core again from where it was kept near the last call's target, so a
/// contact after any number of quiet frames or slices runs the cycles of one step at most, not
/// those since power-on, and exactly those `replay_spans` names. Frames 9 and 10 of the
/// charging scene end on steps a retry landed short of the copy. At 1 ms slices, 16 ms and
/// 37 ms end calls that took no landing, after a landing at which the core was not kept.
#[test]
fn a_contact_after_quiet_frames_runs_the_core_again_for_one_step_at_most() {
    const MS: u64 = 1_000_000_000;
    for (name, input) in scenes() {
        let netlist = crate::netlist::parse(&input).unwrap();
        // The example's clock is 16 MHz.
        let step_cycles = cycles(Time::from_ps(transient(&netlist).max_step));
        let frames = [1, 4, 9, 10, 16, 40].map(|frames| (frames, FRAME_PS));
        let slices = [10, 16, 37].map(|slices| (slices, MS));
        for (calls, call_ps) in frames.into_iter().chain(slices) {
            let mut session = Session::open(netlist.clone()).unwrap();
            for k in 1..=calls {
                session.advance_to(Time::from_ps(k * call_ps));
            }
            let before = committed_cycles(&session);
            let (lands, spans) = replay_spans(&session);
            let applied = session
                .apply(&contact(session.now(), Contact::Closed))
                .unwrap();
            let what = format!("{name} {calls} calls of {call_ps} ps");
            assert_eq!(applied.at, lands, "{what}");
            let after = committed_cycles(&session);
            let kept: Vec<Time> = session.actives.kept().collect();
            // The rail island steps the charging scene's 1 uF on without a retry, so its contact
            // can land past the last kept core, and the core runs again for one step at most.
            #[cfg(not(feature = "rail-island"))]
            assert!(kept.contains(&lands), "{what}: the contact landed no chip");
            for k in 0..spans.len() {
                let replayed = after[k] - before[k];
                // A chip's clock starts off t = 0, so a span's cycles may round either way.
                let named = cycles(lands) - cycles(Time::from_ps(lands.as_ps() - spans[k]));
                if kept[k] == lands {
                    assert!(
                        replayed.abs_diff(named) <= 1,
                        "{what}: {replayed}, not {named}"
                    );
                }
                assert!(
                    replayed <= step_cycles,
                    "{what}: the contact ran chip {k} {replayed} cycles again"
                );
            }
        }
    }
}

/// After any call short of `stop`, a contact asked for at `now` runs no core again over more
/// than one step: after each 1 ms slice of the first 100 ms, after each 60 Hz frame up to the
/// 40th, and after each 1 ms slice from a contact 0.1 ms before a call's end, and after one
/// 11 ms call from it.
#[test]
fn an_input_after_any_call_runs_no_core_again_over_more_than_one_step() {
    const MS: u64 = 1_000_000_000;
    for (name, input) in scenes() {
        let netlist = crate::netlist::parse(&input).unwrap();
        let max_step = transient(&netlist).max_step;
        let check = |session: &Session, what: &str| {
            let (lands, spans) = replay_spans(session);
            for (k, span) in spans.into_iter().enumerate() {
                assert!(
                    span <= max_step,
                    "{name} {what}: a contact at {lands:?} runs core {k} again over {span} ps"
                );
            }
        };
        let mut session = Session::open(netlist.clone()).unwrap();
        for ms in 1..=100 {
            session.advance_to(Time::from_ps(ms * MS));
            check(&session, &format!("after the slice to {ms} ms"));
        }
        let mut session = Session::open(netlist.clone()).unwrap();
        for frame in 1..=40 {
            session.advance_to(Time::from_ps(frame * FRAME_PS));
            check(&session, &format!("after frame {frame}"));
        }
        for slice in [1, 11] {
            let mut session = Session::open(netlist.clone()).unwrap();
            let event = 49 * MS + MS * 9 / 10;
            for ms in 1..=49 {
                session.advance_to(Time::from_ps(ms * MS));
            }
            session.advance_to(Time::from_ps(event));
            session
                .apply(&contact(session.now(), Contact::Closed))
                .unwrap();
            check(&session, "after a contact at 49.9 ms");
            for k in 1..=20 / slice {
                let to = event + k * slice * MS;
                session.advance_to(Time::from_ps(to));
                check(
                    &session,
                    &format!("{k} calls of {slice} ms after the contact"),
                );
            }
        }
    }
}

/// The cycles thrown away or run again over the first 300 ms in calls of `call_ps`, summed over
/// every core: from the commit each rewind ran again from to where its copy had reached, and from
/// the snapshot or commit each commit behind its copy ran from to the commit. With
/// `keep_every`, every core is kept at each landing within one step of a call's target.
fn discarded_cycles(netlist: &crate::netlist::Netlist, call_ps: u64, keep_every: bool) -> u64 {
    const END_PS: u64 = 300_000_000_000;
    let mut session = Session::open(netlist.clone()).unwrap();
    session.actives.keep_every = keep_every;
    for k in 1..=END_PS.div_ceil(call_ps) {
        session.advance_to(Time::from_ps((k * call_ps).min(END_PS)));
    }
    let discarded = session.actives.discarded();
    discarded
        .into_iter()
        .map(|ps| cycles(Time::from_ps(ps)))
        .sum()
}

/// Near a call's end a core that took nothing at a landing runs ahead only to the next stop,
/// so a commit at the next landing costs no run. A quiet chip, alone or beside fading chips,
/// then never runs again at 1 ms slices or at 60 Hz frames. The charging scene's retries land
/// short of where its copy ran, and there it runs again less than when every core is kept at
/// each landing within one step of a call's target.
#[test]
fn a_core_near_a_calls_end_runs_again_less_than_one_kept_at_every_landing() {
    const MS: u64 = 1_000_000_000;
    for (name, input) in scenes() {
        let netlist = crate::netlist::parse(&input).unwrap();
        for call_ps in [MS, FRAME_PS] {
            let kept = discarded_cycles(&netlist, call_ps, false);
            let every = discarded_cycles(&netlist, call_ps, true);
            let what = format!("{name} at {call_ps} ps calls: {kept} cycles thrown away");
            match name {
                "charging" => assert!(kept < every, "{what}, not under {every}"),
                _ => assert_eq!(kept, 0, "{what}, {every} when every core is kept"),
            }
        }
    }
}

/// An input asked for at a frame, relative to `now` there.
#[derive(Clone, Copy)]
enum Ask {
    Contact(Contact),
    /// Halfway from `now` to the end of the held step.
    ContactInsideTheHeldStep(Contact),
    Serial(&'static [u8]),
}

fn input(session: &Session, ask: Ask) -> Input {
    let now = session.now();
    let (part, at, setting) = match ask {
        Ask::Contact(to) => ("sw1", now, Setting::Contact(to)),
        Ask::ContactInsideTheHeldStep(to) => {
            let State::Running { next, .. } = &session.state else {
                panic!("the session runs");
            };
            let at = Time::from_ps(now.as_ps() + (next.at.as_ps() - now.as_ps()) / 2);
            ("sw1", at, Setting::Contact(to))
        }
        Ask::Serial(bytes) => (
            "vrx",
            now,
            Setting::Serial(Serial {
                baud: Baud::new(9600).unwrap(),
                frame: Frame::EightN1,
                bytes: bytes.to_vec(),
            }),
        ),
    };
    Input {
        part: Name::new(part).unwrap(),
        at,
        setting,
    }
}

/// What a caller reads after a frame.
#[derive(Debug, PartialEq)]
struct Read {
    at: Time,
    probe: Vec<u64>,
    interpolated: bool,
    levels: Vec<Level>,
    edges: Vec<Change>,
    serial: Vec<SerialByte>,
    landed: Vec<Time>,
    status: Status,
}

/// `session` advanced frame by frame to its end, with `script`'s inputs applied after the frames
/// they name. `split` gives the targets of the calls that reach each frame, the frame last.
fn frames(
    session: &mut Session,
    frame_ps: u64,
    script: &[(u64, &[Ask])],
    mut split: impl FnMut(&Session, u64) -> Vec<u64>,
) -> Vec<Read> {
    let mut reads = Vec::new();
    let (mut edges, mut serial) = (EdgeCursor::default(), SerialCursor::default());
    let mut frame = 0;
    while session.status() == Status::Running {
        frame += 1;
        for to in split(session, frame * frame_ps) {
            session.advance_to(Time::from_ps(to));
        }
        let landed = script
            .iter()
            .filter(|&&(at, _)| at == frame)
            .flat_map(|(_, asks)| asks.iter())
            .map(|&ask| session.apply(&input(session, ask)).unwrap().at)
            .collect();
        let probe = session.probe().unwrap();
        let (new_edges, edges_after) = session.edges_since(edges).unwrap();
        let (new_serial, serial_after) = session.serial_since(serial).unwrap();
        reads.push(Read {
            at: probe.at(),
            probe: probe.values().iter().map(|v| v.get().to_bits()).collect(),
            interpolated: probe.interpolated(),
            levels: session.levels().to_vec(),
            edges: new_edges.to_vec(),
            serial: new_serial.to_vec(),
            landed,
            status: session.status(),
        });
        (edges, serial) = (edges_after, serial_after);
    }
    reads
}

/// One call per frame.
fn whole(_: &Session, to: u64) -> Vec<u64> {
    vec![to]
}

/// Up to four seeded calls before each frame: on the step about to land, 1 ps either side of
/// it, and at a random time before the frame.
fn chunked(seed: u64) -> impl FnMut(&Session, u64) -> Vec<u64> {
    let mut rng = Rng(seed);
    move |session, to| {
        let State::Running { now, next, .. } = &session.state else {
            return vec![to];
        };
        let (now, landing) = (now.as_ps(), next.at.as_ps());
        let mut targets: Vec<u64> = (0..rng.below(4))
            .map(|_| match rng.below(4) {
                0 => landing,
                1 => landing - 1,
                2 => landing + 1,
                _ => now + 1 + rng.below(to - now),
            })
            .filter(|&at| at < to)
            .collect();
        targets.sort_unstable();
        targets.push(to);
        targets
    }
}

fn files(folder: &RunFolder) -> Vec<(String, Vec<u8>)> {
    folder
        .files()
        .map(|(name, bytes)| (name.to_string(), bytes.to_vec()))
        .collect()
}

/// A recorded session advanced one call per frame, the same with seeded calls inside each
/// frame, and an unrecorded session with those calls read the same after every frame, with
/// the same inputs at the same frames. The recorded ones write one folder, and a recorded run
/// of the ended session's netlist, which holds each input it took, writes it too. The bytes read
/// across the frames are the bytes of that run, each once, and are returned.
fn splits_read_the_same(
    name: &str,
    input: &[u8],
    frame_ps: u64,
    script: &[(u64, &[Ask])],
) -> Vec<SerialByte> {
    let netlist = crate::netlist::parse(input).unwrap();
    let span = transient(&netlist);
    let recorded = || record(netlist.clone(), &span, Rows::Grid).unwrap();
    let folder_of = |session: Session| {
        let results = finish(session);
        files(&run_folder::render(
            input,
            None,
            &results,
            Timestamp::from_unix_seconds(0),
        ))
    };
    let mut one = recorded();
    let want = frames(&mut one, frame_ps, script, whole);
    let landed: usize = want.iter().map(|read| read.landed.len()).sum();
    let asked: usize = script.iter().map(|(_, asks)| asks.len()).sum();
    assert_eq!(landed, asked, "{name}");
    assert_eq!(want.last().unwrap().status, Status::Stopped, "{name}");
    assert!(want.iter().any(|read| !read.edges.is_empty()), "{name}");
    let landed = one.circuit.netlist.clone();
    let folder = folder_of(one);
    for seed in [0x5eed_2001, 0x5eed_2002] {
        let mut chunked_recorded = recorded();
        let mut unrecorded = Session::open(netlist.clone()).unwrap();
        for session in [&mut chunked_recorded, &mut unrecorded] {
            let got = frames(session, frame_ps, script, chunked(seed));
            assert_eq!(got.len(), want.len(), "{name} {seed:#x}");
            for (got, want) in got.iter().zip(&want) {
                assert_eq!(got, want, "{name} {seed:#x} at {:?}", want.at);
            }
        }
        assert!(
            folder_of(chunked_recorded) == folder,
            "{name} {seed:#x}: the folder differs"
        );
    }
    let mut batch = record(landed, &span, Rows::Grid).unwrap();
    batch.advance_to(Time::from_ps(u64::MAX));
    let read: Vec<SerialByte> = want.iter().flat_map(|read| read.serial.clone()).collect();
    let sent = batch.serial_since(SerialCursor::default()).unwrap().0;
    assert_eq!(read, sent, "{name}");
    assert!(
        folder_of(batch) == folder,
        "{name}: the folder of its landings differs"
    );
    read
}

/// A press after 40 quiet frames and a release right after it, a press asked for inside the
/// held step, and two more pairs a frame or two apart. Then contacts in the charging scene,
/// after frames that end on a short retry.
#[test]
fn contacts_read_the_same_in_any_split() {
    use Ask::{Contact as At, ContactInsideTheHeldStep as Inside};
    let script: &[(u64, &[Ask])] = &[
        (40, &[At(Contact::Closed), At(Contact::Open)]),
        (44, &[Inside(Contact::Closed)]),
        (47, &[At(Contact::Open)]),
        (50, &[At(Contact::Closed)]),
        (51, &[Inside(Contact::Open)]),
        (53, &[At(Contact::Closed), At(Contact::Open)]),
    ];
    splits_read_the_same("atmega-button", &quiet_button(), FRAME_PS, script);
    let script: &[(u64, &[Ask])] = &[
        (9, &[At(Contact::Closed)]),
        (10, &[At(Contact::Open)]),
        (14, &[Inside(Contact::Closed)]),
        (20, &[At(Contact::Open), At(Contact::Closed)]),
        (40, &[At(Contact::Open)]),
    ];
    splits_read_the_same("charging", &charging_button(), FRAME_PS, script);
}

/// The contacts of `contacts_read_the_same_in_any_split` on the quiet chip, beside a chip that
/// stops on every PWM edge, so each frame's last step holds many landings.
#[test]
fn contacts_beside_a_busy_chip_read_the_same_in_any_split() {
    use Ask::{Contact as At, ContactInsideTheHeldStep as Inside};
    let script: &[(u64, &[Ask])] = &[
        (20, &[At(Contact::Closed), At(Contact::Open)]),
        (24, &[Inside(Contact::Closed)]),
        (27, &[At(Contact::Open)]),
        (30, &[At(Contact::Closed)]),
        (31, &[Inside(Contact::Open)]),
        (33, &[At(Contact::Closed), At(Contact::Open)]),
    ];
    splits_read_the_same("fading", &fading_button(), FRAME_PS, script);
}

/// The netlist's own sends, a send that waits for them to leave the wire, and two later sends,
/// in frames of 0.5 ms.
#[test]
fn serial_sends_read_the_same_in_any_split() {
    let input = example("atmega-serial-echo", u64::MAX);
    let script: &[(u64, &[Ask])] = &[
        (8, &[Ask::Serial(b"a")]),
        (19, &[Ask::Serial(b"xy")]),
        (20, &[Ask::Serial(b"z")]),
    ];
    let read = splits_read_the_same("atmega-serial-echo", &input, 500_000_000, script);
    assert!(read.len() > 4, "an echo of an applied send");
}

/// A commit behind its copy runs from the latest snapshot after the last commit, or from that
/// commit, never from a snapshot the copy took before it. A run from there would be the same
/// run, only longer. With the quiet chip beside a fading one, in 1 ms calls, a press at 21 ms
/// and a release at 22 ms leave a snapshot from before a commit that a later commit would
/// find.
#[test]
fn a_commit_behind_its_copy_runs_from_no_snapshot_before_its_last_commit() {
    let netlist = crate::netlist::parse(&fading_button()).unwrap();
    let script: &[(u64, &[Ask])] = &[
        (21, &[Ask::Contact(Contact::Closed)]),
        (22, &[Ask::Contact(Contact::Open)]),
    ];
    let mut session = Session::open(netlist).unwrap();
    frames(&mut session, 1_000_000_000, script, whole);
    assert_eq!(session.actives.behind_kept(), [0, 0]);
}
