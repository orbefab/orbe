//! A Block whose bus runs as records reads what the same Block reads with its bus on its edges.
//! A Nano's I2C, its SPI hardware and `shiftOut` each have a path of their own, and each has a
//! Block here.

use crate::common;

use std::collections::BTreeMap;

use orbe_engine::blob::Blobs;
use orbe_engine::name::Name;
use orbe_engine::{Session, Status};
use orbe_model::Time;
use orbe_scene::Files;
use serde_json::{Value, json};

const MS: u64 = 1_000_000_000;

/// How far a net may read from the same net on its edges, in volts.
const NET_VOLTS: f64 = 2e-3;

/// A Block, the part whose bus it runs, that part's clock pin, the moments to read it at in
/// milliseconds, and whether a run has sent records.
pub(crate) struct Case {
    pub(crate) block: &'static str,
    pub(crate) part: &'static str,
    pub(crate) clock: &'static str,
    pub(crate) stops: &'static [u64],
    pub(crate) sent: fn(&Session) -> bool,
    /// The part that keeps its bus on its edges.
    keeps_edges: fn() -> Value,
}

pub(crate) const CASES: &[Case] = &[
    Case {
        block: "nano-oled",
        part: "oled__display",
        clock: "SCL",
        stops: &[90, 300],
        sent: Session::sent_i2c_records,
        keeps_edges: resistor,
    },
    Case {
        block: "nano-mpu6050",
        part: "imu__u",
        clock: "SCL",
        stops: &[90, 290],
        sent: Session::sent_i2c_records,
        keeps_edges: resistor,
    },
    Case {
        block: "nano-max7219-matrix",
        part: "matrix__matrix",
        clock: "CLK",
        stops: &[90],
        sent: Session::sent_bang_records,
        keeps_edges: capacitor,
    },
    Case {
        block: "nano-max7219-scroll",
        part: "matrix__m0",
        clock: "CLK",
        stops: &[80, 110],
        sent: Session::sent_spi_records,
        keeps_edges: capacitor,
    },
];

/// What a run shows a user.
struct Ran {
    /// Each net's voltage at each stop.
    volts: Vec<BTreeMap<String, f64>>,
    /// What each display's glass shows at each stop, by part.
    frames: Vec<BTreeMap<String, Vec<u8>>>,
    /// Each warning's code and refs, and each reading near a limit.
    warned: Vec<Value>,
    serial: String,
    /// Whether a display's memory held a lit dot.
    lit: bool,
    /// Whether its bus sent records.
    records: bool,
}

fn run(case: &Case, netlist: &Value, blobs: &Blobs) -> Ran {
    let json = serde_json::to_vec(netlist).unwrap();
    let mut session = Session::open_json(&json, blobs).unwrap();
    let mut ran = Ran {
        volts: Vec::new(),
        frames: Vec::new(),
        warned: Vec::new(),
        serial: String::new(),
        lit: false,
        records: false,
    };
    for ms in case.stops {
        let status = session.advance_to(Time::from_ps(ms * MS));
        assert_eq!(
            status,
            Status::Running,
            "{}: {:?}",
            case.block,
            session.fault()
        );
        let probe = session.probe().unwrap();
        ran.volts.push(
            (probe.refs().iter())
                .map(|column| (column.to_string(), probe.get(column).unwrap().get()))
                .filter(|(column, _)| column.starts_with("#net."))
                .collect(),
        );
        ran.frames.push(
            (netlist["parts"].as_array().unwrap().iter())
                .map(|part| part["name"].as_str().unwrap())
                .filter_map(|name| {
                    let display = session.display(&Name::new(name).unwrap())?;
                    ran.lit |= display.image().iter().any(|byte| *byte > 0);
                    Some((name.to_string(), display.pixels()))
                })
                .collect(),
        );
    }
    let warnings = session.diagnostics();
    ran.warned = (warnings.iter())
        .map(|warning| json!([warning.code(), warning.refs()]))
        .collect();
    ran.warned.extend(
        (session.near().iter())
            .map(|near| json!([format!("{:?}", near.limit), near.subject.to_string()])),
    );
    let (bytes, _) = session.serial_since(Default::default()).unwrap();
    ran.serial = bytes.iter().map(|sent| char::from(sent.byte)).collect();
    ran.records = (case.sent)(&session);
    ran
}

/// The same netlist with a part on the clock that keeps the bus on its edges and is too small to
/// move a reading.
pub(crate) fn on_edges(case: &Case, netlist: &Value) -> Value {
    let mut netlist = netlist.clone();
    let parts = netlist["parts"].as_array_mut().unwrap();
    let clock = (parts.iter())
        .find(|part| part["name"] == case.part)
        .unwrap_or_else(|| panic!("{} has no {}", case.block, case.part))["pins"][case.clock]
        .clone();
    let mut keeps = (case.keeps_edges)();
    keeps["name"] = "keeps_edges".into();
    keeps["pins"] = json!({ "a": clock, "b": "GND" });
    parts.push(keeps);
    netlist
}

/// 1 Gohm, which draws 5 nA.
fn resistor() -> Value {
    json!({ "kind": "resistor", "resistance": { "value": 1e9, "unit": "ohm" }, "ratings": { "power": null } })
}

/// 1e-18 F, since the bits a sketch shifts out run as records past a resistor.
fn capacitor() -> Value {
    json!({ "kind": "capacitor", "capacitance": { "value": 1e-18, "unit": "F" }, "initial": null })
}

#[test]
fn a_nanos_bus_reads_the_same_as_records_and_on_its_edges() {
    for case in CASES {
        let block = case.block;
        let scene = common::repo()
            .join("blocks")
            .join(block)
            .join("scene.jsonc");
        let read = orbe_scene::read(&Files::disk(), &scene).unwrap();
        let netlist: Value = serde_json::from_str(&read.json).unwrap();
        let records = run(case, &netlist, &read.blobs);
        let edges = run(case, &on_edges(case, &netlist), &read.blobs);
        assert!(records.records, "{block}: the bus sent no record");
        assert!(!edges.records, "{block}: the bus left its edges");
        assert!(
            records.lit || !records.serial.is_empty(),
            "{block}: no screen drew and no text was sent"
        );

        assert_eq!(records.serial, edges.serial, "{block}: the serial text");
        assert_eq!(records.warned, edges.warned, "{block}: the warnings");
        for (k, ms) in case.stops.iter().enumerate() {
            for (part, frame) in &records.frames[k] {
                assert!(
                    frame == &edges.frames[k][part],
                    "{block}: {part} at {ms} ms"
                );
            }
            for (net, volts) in &records.volts[k] {
                let edge = edges.volts[k][net];
                assert!(
                    (volts - edge).abs() <= NET_VOLTS,
                    "{block}: {net} at {ms} ms reads {volts} V as records and {edge} V on its edges"
                );
            }
        }
    }
}

/// Runs `netlist` through each of `stops`, in picoseconds: the glass of the display `lcd__display`
/// at each stop of `at`, and each warning's code.
fn pictures(netlist: &Value, blobs: &Blobs, stops: &[u64], at: &[u64]) -> (Vec<Vec<u8>>, Value) {
    let json = serde_json::to_vec(netlist).unwrap();
    let mut session = Session::open_json(&json, blobs).unwrap();
    let mut glass = Vec::new();
    for &stop in stops {
        let status = session.advance_to(Time::from_ps(stop));
        assert_eq!(status, Status::Running, "{:?}", session.fault());
        if at.contains(&stop) {
            let display = session
                .display(&Name::new("lcd__display").unwrap())
                .unwrap();
            glass.push(display.pixels());
        }
    }
    let warned = (session.diagnostics().into_iter()).map(|w| json!([w.code(), w.refs()]));
    (glass, warned.collect())
}

/// 22 pF on a display's clock or data line, a scope probe's worth, changes no pixel, half way
/// through the picture and at its end, and neither does a run cut into uneven steps.
#[test]
fn a_small_capacitor_or_a_cut_run_changes_no_pixel_of_a_picture() {
    for (block, half, end) in [
        ("nano-lcd-st7789", 885, 960),
        ("devkitc-lcd-st7789", 655, 720),
    ] {
        let scene = common::repo().join("blocks").join(block);
        let read = orbe_scene::read(&Files::disk(), &scene.join("scene.jsonc")).unwrap();
        let bare: Value = serde_json::from_str(&read.json).unwrap();
        let at = [half * MS, end * MS];
        let want = pictures(&bare, &read.blobs, &at, &at);
        let lit = |glass: &[u8]| glass.chunks(4).filter(|p| p[..3] != [0; 3]).count();
        let [first, last] = [0, 1].map(|k| lit(&want.0[k]));
        assert!(0 < first && first < last, "{block}: {first} and {last} lit");
        for pin in ["SCLK", "DIN"] {
            let mut loaded = bare.clone();
            let parts = loaded["parts"].as_array_mut().unwrap();
            let line = (parts.iter())
                .find(|part| part["name"] == "lcd__display")
                .unwrap();
            let line = line["pins"][pin].clone();
            parts.push(json!({
                "name": "probe", "kind": "capacitor", "pins": { "a": line, "b": "GND" },
                "capacitance": { "value": 22e-12, "unit": "F" }, "initial": null,
            }));
            let mut cuts: Vec<u64> = (0..40)
                .map(|n| (half - 20) * MS + n * 987_654_321)
                .collect();
            cuts.extend(at);
            cuts.sort_unstable();
            let got = pictures(&loaded, &read.blobs, &cuts, &at);
            assert!(
                got == want,
                "{block} with 22 pF on {pin}: {} and {}",
                got.1,
                want.1
            );
        }
    }
}
