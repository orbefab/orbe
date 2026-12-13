//! A session advanced in seeded chunks reads what a batch run of the same netlist holds: its
//! serial rows, its diagnostics and its last row. It uses only the public items a binding calls:
//! `orbe_engine::run`, `orbe_engine::simulate` and `Session`, and `orbe_engine::run_shortcut`
//! where a batch run steps the transistors a session switches at once as that session does.

use orbe_model::Time;

use orbe_engine::netlist::{self, Appended, Baud, Contact, Frame, Netlist, SerialSend};

use std::fs;
use std::path::Path;

use crate::runs::common;
use common::examples::{self as example_files, examples};
use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::{Diagnostic, Severity, ValueRule};
use orbe_engine::finite::Finite;
use orbe_engine::name::Name;

use orbe_engine::run_folder::Results;
use orbe_engine::run_folder::RunFolder;
use orbe_engine::timestamp::Timestamp;
use orbe_engine::{Input, Refused, Rejected, Serial, SerialCursor, Session, Setting, Status};

/// One 60 Hz frame of a run paced at 1x.
const FRAME_PS: u64 = 16_666_666_667;

/// Past every run's stop.
const END: Time = Time::from_ps(u64::MAX);

/// A seeded xorshift, so a failing chunking replays.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % n
    }
}

/// The time a batch folder is stamped with. No check reads it.
fn created_at() -> Timestamp {
    Timestamp::from_unix_seconds(0)
}

fn stop_ps(json: &[u8]) -> u64 {
    let doc: serde_json::Value = serde_json::from_slice(json).unwrap();
    doc["analysis"]["transient"]["stop_ps"]
        .as_u64()
        .expect("a transient has a stop")
}

/// Advances `session` on `json` in seeded calls until it ends or stands at `until`. A call moves
/// 1 ps, a 60 Hz frame at 1x or a 60th of a run shorter than one frame, a 60th of the run, or up
/// to an eighth of it, and stops at `until`. After each call it reads the probe, the levels and
/// the new serial bytes, and those reads change nothing. Then `input` may apply an input at
/// `now`. Returns the serial bytes read, as rows of `serial.csv`.
fn advance_in_chunks(
    session: &mut Session,
    json: &[u8],
    until: Time,
    rng: &mut Rng,
    mut input: impl FnMut(&mut Session, &mut Rng),
) -> Vec<String> {
    let stop = stop_ps(json);
    let frame = if stop >= FRAME_PS {
        FRAME_PS
    } else {
        stop / 60 + 1
    };
    let mut cursor = SerialCursor::default();
    let mut rows = Vec::new();
    loop {
        let stride = match rng.below(8) {
            0 | 1 => 1,
            2 => frame,
            3..=5 => (stop / 60).max(1),
            _ => 1 + rng.below((stop / 8).max(1)),
        };
        let to = Time::from_ps(session.now().as_ps().saturating_add(stride)).min(until);
        let status = session.advance_to(to);
        let now = session.now();
        assert_eq!(session.probe().unwrap().at(), now);
        assert_eq!(session.levels().len(), session.signals().len());
        let (bytes, next) = session.serial_since(cursor).expect("cursor still held");
        let usarts = session.usarts();
        rows.extend(bytes.iter().map(|byte| {
            let (part, usart) = &usarts[usize::from(byte.usart)];
            format!(
                "{},{},{usart},{}",
                byte.at.as_ps(),
                part.as_str(),
                byte.byte
            )
        }));
        cursor = next;
        assert_eq!(session.now(), now, "a read moved the session");
        if status != Status::Running || now >= until {
            return rows;
        }
        input(session, rng);
    }
}

/// `session`, ended, read the run in `results`: the same warnings, the same fault, and, when it
/// stopped, the last row bit for bit.
fn assert_reads_the_batch(name: &str, session: &Session, results: &Results) {
    let warnings: Vec<Diagnostic> = results
        .diagnostics()
        .iter()
        .filter(|diagnostic| {
            diagnostic.severity() == Severity::Warning
                && diagnostic.code() != "trace.row_interpolated"
        })
        .cloned()
        .collect();
    assert_eq!(session.diagnostics(), warnings, "{name}: warnings");
    let errors: Vec<&Diagnostic> = results
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.severity() == Severity::Error)
        .collect();
    assert_eq!(
        session.fault().into_iter().collect::<Vec<_>>(),
        errors,
        "{name}: fault"
    );
    if session.status() != Status::Stopped {
        return;
    }
    let trace = results.trace().expect("a stopped run has a trace");
    let last = trace.time().len() - 1;
    let probe = session.probe().unwrap();
    assert_eq!(probe.at(), trace.time()[last], "{name}: last row");
    for (j, column) in trace.columns().iter().enumerate() {
        assert_eq!(
            probe.get(column).unwrap().get().to_bits(),
            trace.column(j)[last].to_bits(),
            "{name}: {column} on the last row"
        );
    }
}

/// `rows` are the rows of the folder's `serial.csv`, and none without one.
fn assert_serial_rows(name: &str, folder: &RunFolder, rows: &[String]) {
    let csv = folder
        .file("traces/serial.csv")
        .unwrap_or(b"t_ps,part,usart,byte\n");
    let csv = std::str::from_utf8(csv).unwrap();
    let want: Vec<&str> = csv.lines().skip(1).collect();
    assert_eq!(rows, want, "{name}: serial rows");
}

/// `json` opened with `blobs` and advanced in chunks to its end with no input reads what
/// `orbe-run run --shortcut` writes for it, which runs each transistor as a session does. An
/// `op` analysis opens no session, and `orbe-run run` still writes its folder.
fn reads_as_a_batch_run(name: &str, json: &[u8], blobs: &Blobs, seed: u64) {
    let batch = orbe_engine::run_shortcut(json, blobs, created_at());
    let mut session = match Session::open_json(json, blobs) {
        Ok(session) => session,
        Err(Refused::Op) => {
            assert!(batch.folder.file("observations.json").is_some(), "{name}");
            return;
        }
        Err(refused) => panic!("{name}: {refused:?}"),
    };
    let rows = advance_in_chunks(&mut session, json, END, &mut Rng(seed), |_, _| {});
    assert_serial_rows(name, &batch.folder, &rows);
    assert_reads_the_batch(name, &session, &batch.results);
}

fn example(path: &Path) -> (String, Vec<u8>, Blobs) {
    let name = path.file_name().unwrap().to_string_lossy().into_owned();
    let json = fs::read(path.join("netlist.json")).unwrap();
    (name, json, example_files::blobs(path))
}

#[ignore = "full tier"]
#[test]
fn every_example_reads_what_a_batch_run_writes() {
    let examples: Vec<_> = examples().iter().map(|path| example(path)).collect();
    assert!(examples.len() >= 14);
    std::thread::scope(|scope| {
        for (k, (name, json, blobs)) in examples.iter().enumerate() {
            scope.spawn(move || reads_as_a_batch_run(name, json, blobs, 0x5eed_8000 + k as u64));
        }
    });
}

/// The cut folder keeps the two `pulses` rows that had already ended, the full run's first three
/// `leds.csv` rows, and the full run's diagnostics, with no `chip.protocol`.
fn assert_ring_cut(label: &str, full: &RunFolder, cut: &RunFolder) {
    let diagnostics = std::str::from_utf8(cut.file("diagnostics.json").unwrap()).unwrap();
    assert!(
        !diagnostics.contains("chip.protocol"),
        "{label}: chip.protocol in {diagnostics}"
    );
    assert_eq!(
        diagnostics,
        std::str::from_utf8(full.file("diagnostics.json").unwrap()).unwrap(),
        "{label}: diagnostics"
    );
    let full_leds = std::str::from_utf8(full.file("traces/leds.csv").unwrap()).unwrap();
    let cut_leds = std::str::from_utf8(cut.file("traces/leds.csv").unwrap()).unwrap();
    let full_rows: Vec<&str> = full_leds
        .lines()
        .skip(1)
        .filter(|line| !line.is_empty())
        .collect();
    let cut_rows: Vec<&str> = cut_leds
        .lines()
        .skip(1)
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(cut_rows, full_rows[..3], "{label}: leds.csv");
    let link = std::str::from_utf8(cut.file("traces/link.csv").unwrap()).unwrap();
    let pulses = link
        .lines()
        .skip(1)
        .filter(|line| line.split(',').nth(4) == Some("pulses"))
        .count();
    assert_eq!(pulses, 2, "{label}: {link}");
}

/// A batch run stopped `offset` ps after frame 2's start keeps what had ended there, and a session
/// stopped there reads it.
fn run_ring_cut(
    name: &str,
    json: &[u8],
    blobs: &Blobs,
    full: &RunFolder,
    start: u64,
    offset: u64,
    seed: u64,
) {
    let label = format!("{name} +{offset}");
    let cut = start + offset;
    let mut doc: serde_json::Value = serde_json::from_slice(json).unwrap();
    doc["analysis"]["transient"]["stop_ps"] = serde_json::Value::from(cut);
    let cut_json = serde_json::to_vec(&doc).unwrap();
    let batch = orbe_engine::run_with(&cut_json, blobs, created_at());
    assert_ring_cut(&label, full, &batch.folder);
    let mut session = Session::open_json(&cut_json, blobs).unwrap();
    let rows = advance_in_chunks(&mut session, &cut_json, END, &mut Rng(seed), |_, _| {});
    assert_eq!(session.status(), Status::Stopped, "{label}");
    assert_serial_rows(&label, &batch.folder, &rows);
    assert_reads_the_batch(&label, &session, &batch.results);
}

/// Frame 2's entry 275 starts 330 µs after that record's start, 275 entries of 1.2 µs. A second
/// cut, 600 ns later, is inside the same entry. The start comes from a full run. A batch run
/// stopped at either time keeps what had ended, and a session stopped there reads it. No folder
/// file holds the pairs a cut reads, since the chain writes only latched frames, so the RMT unit
/// tests pin those pairs.
#[ignore = "full tier"]
#[test]
fn a_cut_inside_frame_2_keeps_what_had_ended() {
    let path = examples()
        .into_iter()
        .find(|path| path.file_name().unwrap() == "esp32s3-ring")
        .expect("packages/engine/tests/circuits/esp32s3-ring");
    let (name, json, blobs) = example(&path);
    let full = orbe_engine::run_with(&json, &blobs, created_at()).folder;
    let link = std::str::from_utf8(full.file("traces/link.csv").unwrap()).unwrap();
    let pulses: Vec<Vec<&str>> = link
        .lines()
        .skip(1)
        .map(|line| line.split(',').collect::<Vec<_>>())
        .filter(|cells| cells.get(4) == Some(&"pulses"))
        .collect();
    assert_eq!(pulses.len(), 3, "{name}: {link}");
    let start: u64 = pulses[2][1].parse().unwrap();
    run_ring_cut(&name, &json, &blobs, &full, start, 330_000_000, 0x5eed_8275);
    run_ring_cut(&name, &json, &blobs, &full, start, 330_600_000, 0x5eed_8276);
}

/// `v-steps` as a JSON value.
fn v_steps() -> serde_json::Value {
    serde_json::from_slice(
        &fs::read(common::repo(
            "packages/engine/tests/circuits/v-steps/netlist.json",
        ))
        .unwrap(),
    )
    .unwrap()
}

/// `v-steps` with a floating pair of nets and a power rating the charge pulse's average exceeds.
/// Charging 5 nF through 1 kohm dumps about 62 nJ. Through a 10.2 ms time constant that reads
/// about 6 µW, over 1 µW. A 1 mW rating would stay under, because the pulse is too short to
/// raise the filter that far.
fn floating() -> serde_json::Value {
    let mut json = v_steps();
    json["nets"]
        .as_array_mut()
        .unwrap()
        .extend(["x".into(), "y".into()]);
    json["parts"][1]["ratings"]["power"] = serde_json::json!({ "value": 1e-6, "unit": "W" });
    json["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "r2",
            "kind": "resistor",
            "pins": { "a": "x", "b": "y" },
            "resistance": { "value": 1000.0, "unit": "ohm" },
            "ratings": { "power": null }
        }));
    json
}

#[ignore = "full tier"]
#[test]
fn a_session_reads_floating_nets_and_ratings_as_a_batch_run_reports_them() {
    let json = serde_json::to_vec(&floating()).unwrap();
    let results = orbe_engine::run(&json, created_at()).results;
    let codes: Vec<_> = results.diagnostics().iter().map(|d| d.code()).collect();
    assert_eq!(codes, ["net.floating", "net.floating", "rating.power"]);
    reads_as_a_batch_run("floating", &json, &Blobs::new(), 0x5eed_8100);
}

/// The folder `orbe-run run` writes for `json`, the floating `v-steps` changed so it cannot run,
/// lists the floating nets, then `code`.
fn reported_after_its_floating_nets(json: &[u8], code: &str) {
    let folder = orbe_engine::run(json, created_at()).folder;
    let diagnostics: serde_json::Value =
        serde_json::from_slice(folder.file("diagnostics.json").unwrap()).unwrap();
    let codes: Vec<_> = diagnostics
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["net.floating", "net.floating", code]);
}

/// The floating `v-steps` on a grid past the row limit, refused before any solve. A session
/// records no rows, so it still opens.
#[ignore = "full tier"]
#[test]
fn a_grid_past_the_row_limit_reports_its_floating_nets() {
    let mut json = floating();
    json["analysis"]["transient"]["stop_ps"] = 2_000_000_000.into();
    json["analysis"]["transient"]["grid_ps"] = 1_000.into();
    let json = serde_json::to_vec(&json).unwrap();
    reported_after_its_floating_nets(&json, "trace.too_large");
    assert!(Session::open_json(&json, &Blobs::new()).is_ok());
}

/// The floating `v-steps` starting at 1e200 V, which faults the operating point at t = 0.
#[ignore = "full tier"]
#[test]
fn a_fault_at_t_0_reports_its_floating_nets() {
    let mut json = floating();
    json["parts"][0]["voltage"]["initial"]["value"] = 1e200.into();
    let json = serde_json::to_vec(&json).unwrap();
    reported_after_its_floating_nets(&json, "solver.nonfinite");
    let Err(Refused::Failed(refused)) = Session::open_json(&json, &Blobs::new()) else {
        panic!("a session opens");
    };
    assert_eq!(refused.code(), "solver.nonfinite");
}

/// `v-steps` whose second step is 1e200 V, which faults the run at that step.
#[ignore = "full tier"]
#[test]
fn a_faulted_session_reads_the_fault_a_batch_run_reports() {
    let mut json = v_steps();
    json["parts"][0]["voltage"]["events"][1]["level"]["value"] = 1e200.into();
    let json = serde_json::to_vec(&json).unwrap();
    let mut session = Session::open_json(&json, &Blobs::new()).unwrap();
    assert_eq!(session.advance_to(END), Status::Faulted);
    assert_eq!(session.fault().unwrap().code(), "solver.nonfinite");
    reads_as_a_batch_run("fault", &json, &Blobs::new(), 0x5eed_8200);
}

/// `packages/engine/tests/circuits/<name>` opened and advanced in chunks to its end reads what
/// `orbe-run run` writes for its bytes. At each chunk end `reject` may apply inputs that are
/// refused, and those change nothing the session reads.
fn reads_as_a_batch_run_after_refusals(
    name: &str,
    seed: u64,
    mut reject: impl FnMut(&mut Session),
) {
    let json = fs::read(common::repo(&format!(
        "packages/engine/tests/circuits/{name}/netlist.json"
    )))
    .unwrap();
    let batch = orbe_engine::run(&json, created_at());
    let mut session = Session::open_json(&json, &Blobs::new()).unwrap();
    let rows = advance_in_chunks(&mut session, &json, END, &mut Rng(seed), |session, _| {
        reject(session)
    });
    assert_eq!(session.status(), Status::Stopped, "{name}");
    assert_serial_rows(name, &batch.folder, &rows);
    assert_reads_the_batch(name, &session, &batch.results);
}

/// Applies each input, at `now` unless it names a time, and asserts it is refused.
fn refuse_each(session: &mut Session, refusals: &[(&str, Option<Time>, Setting, Rejected)]) {
    for (part, at, setting, why) in refusals {
        let input = Input {
            part: Name::new(part).unwrap(),
            at: at.unwrap_or(session.now()),
            setting: setting.clone(),
        };
        assert_eq!(session.apply(&input), Err(*why), "{part}");
    }
}

/// At each chunk end `v-steps` refuses its own last level on `v1`, a level on a part it does not
/// have, a new level on `v1` at `stop`, a contact on `v1`, and a level on `r1`.
/// `atmega-analog-serial` refuses a position of 2 on `rv1`. That is every kind of refusal a
/// running session gives.
#[ignore = "full tier"]
#[test]
fn refused_inputs_leave_what_a_session_reads_as_a_batch_run_of_its_bytes() {
    let level = |field: &str, value| Setting::Level {
        field: field.to_string(),
        value: Finite::new(value).unwrap(),
    };
    let json = fs::read(common::repo(
        "packages/engine/tests/circuits/v-steps/netlist.json",
    ))
    .unwrap();
    let stop = Some(Time::from_ps(stop_ps(&json)));
    let closed = Setting::Contact(Contact::Closed);
    let v_steps = [
        ("v1", None, level("voltage", 1.0), Rejected::NoChange),
        ("v9", None, level("voltage", 1.0), Rejected::UnknownPart),
        ("v1", stop, level("voltage", 2.0), Rejected::PastStop),
        ("v1", None, closed, Rejected::WrongSetting),
        ("r1", None, level("voltage", 1.0), Rejected::NotSettable),
    ];
    let pot = [(
        "rv1",
        None,
        level("position", 2.0),
        Rejected::Value(ValueRule::Fraction),
    )];
    std::thread::scope(|scope| {
        scope.spawn(|| {
            reads_as_a_batch_run_after_refusals("v-steps", 0x5eed_8600, |session| {
                refuse_each(session, &v_steps)
            })
        });
        scope.spawn(|| {
            reads_as_a_batch_run_after_refusals("atmega-analog-serial", 0x5eed_8601, |session| {
                refuse_each(session, &pot)
            })
        });
    });
}

/// `v-steps` advanced to its stop refuses a new level on `v1` with `Ended`.
#[ignore = "full tier"]
#[test]
fn an_input_after_the_end_is_refused() {
    let json = fs::read(common::repo(
        "packages/engine/tests/circuits/v-steps/netlist.json",
    ))
    .unwrap();
    let mut session = Session::open_json(&json, &Blobs::new()).unwrap();
    assert_eq!(session.advance_to(END), Status::Stopped);
    let level = Setting::Level {
        field: "voltage".to_string(),
        value: Finite::new(2.0).unwrap(),
    };
    refuse_each(&mut session, &[("v1", None, level, Rejected::Ended)]);
}

/// What a seeded input writes.
#[derive(Clone, Copy)]
enum Seed {
    Contact,
    Level,
    Serial,
}

/// The part each example takes inputs on, and which setting a seeded input writes.
const INPUTS: &[(&str, &str, Seed)] = &[
    ("atmega-button", "sw1", Seed::Contact),
    ("button-led", "sw1", Seed::Contact),
    ("rc-switch", "sw1", Seed::Contact),
    ("v-steps", "v1", Seed::Level),
    ("v-serial", "v1", Seed::Serial),
    ("atmega-serial-echo", "vrx", Seed::Serial),
];

/// One seeded input on `part` at `now`. A contact or a level from 0 V to 5 V, or one 8N1 byte
/// at 9600 baud. A contact equal to the last is moved to the other one. Where it landed and what
/// it set, when it landed.
fn apply_seeded(
    session: &mut Session,
    rng: &mut Rng,
    part: &Name,
    seed: Seed,
) -> Option<(Time, Setting)> {
    let mut settings = Vec::new();
    match seed {
        Seed::Contact => {
            let closed = rng.below(2) == 0;
            for closed in [closed, !closed] {
                settings.push(Setting::Contact(if closed {
                    Contact::Closed
                } else {
                    Contact::Open
                }));
            }
        }
        Seed::Level => {
            let volts = Finite::new(rng.below(11) as f64 / 2.0).unwrap();
            settings.push(Setting::Level {
                field: "voltage".to_string(),
                value: volts,
            });
        }
        Seed::Serial => settings.push(Setting::Serial(Serial {
            baud: Baud::new(9600).unwrap(),
            frame: Frame::EightN1,
            bytes: vec![u8::try_from(rng.below(256)).unwrap()],
        })),
    }
    for setting in settings {
        let input = Input {
            part: part.clone(),
            at: session.now(),
            setting,
        };
        match session.apply(&input) {
            Ok(applied) => return Some((applied.at, input.setting)),
            Err(Rejected::NoChange) => {}
            Err(rejected) => {
                assert_eq!(rejected, Rejected::PastStop);
                return None;
            }
        }
    }
    None
}

/// `setting` as the event it appends to a part's netlist.
fn appended(setting: Setting) -> Appended {
    match setting {
        Setting::Contact(contact) => Appended::Contact(contact),
        Setting::Level { field, value } => Appended::Level { field, value },
        Setting::Serial(Serial { baud, frame, bytes }) => {
            Appended::Serial(SerialSend { baud, frame, bytes })
        }
        other => panic!("no seeded input sets {other:?}"),
    }
}

/// `packages/engine/tests/circuits/<name>` opened and advanced in chunks to its end, with a
/// seeded input on `part` at each chunk end until one lands and at half of them after. Returns
/// the session, the serial rows it read, and the netlist with each landed input appended where
/// it landed. One seed gives the same session every time.
fn with_inputs(
    name: &str,
    part: &str,
    seed_kind: Seed,
    seed: u64,
) -> (Session, Vec<String>, Netlist) {
    let json = fs::read(common::repo(&format!(
        "packages/engine/tests/circuits/{name}/netlist.json"
    )))
    .unwrap();
    let part = Name::new(part).unwrap();
    let mut landed = netlist::parse(&json).unwrap();
    let id = landed.part_id(&part).unwrap();
    let mut session = Session::open_json(&json, &Blobs::new()).unwrap();
    let mut applied = 0;
    let rows = advance_in_chunks(&mut session, &json, END, &mut Rng(seed), |session, rng| {
        if (applied == 0 || rng.below(2) == 1)
            && let Some((at, setting)) = apply_seeded(session, rng, &part, seed_kind)
        {
            landed.append(id, at, appended(setting));
            applied += 1;
        }
    });
    assert!(applied > 0, "{name}: no input landed");
    (session, rows, landed)
}

/// The example with inputs, advanced to its end, reads what a batch run of the netlist with each
/// input appended where it landed holds, and the serial rows read are its `serial.csv`.
fn reads_as_a_batch_run_of_its_landings(name: &str, part: &str, seed_kind: Seed, seed: u64) {
    let (session, rows, landed) = with_inputs(name, part, seed_kind, seed);
    assert_eq!(session.status(), Status::Stopped, "{name}");
    let results = orbe_engine::simulate(&landed);
    let folder = orbe_engine::run_folder::render(b"", Some(&landed), &results, created_at());
    assert_serial_rows(name, &folder, &rows);
    assert_reads_the_batch(name, &session, &results);
}

#[ignore = "full tier"]
#[test]
fn inputs_read_as_a_batch_run_of_the_netlist_they_land_in() {
    std::thread::scope(|scope| {
        for (k, &(name, part, seed_kind)) in INPUTS.iter().enumerate() {
            scope.spawn(move || {
                reads_as_a_batch_run_of_its_landings(name, part, seed_kind, 0x5eed_8300 + k as u64)
            });
        }
    });
}
