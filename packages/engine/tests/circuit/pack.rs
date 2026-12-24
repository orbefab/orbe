//! The hard-case pack in `tests/pack/`. Each case is a netlist and a `case.json` that names
//! its source and the warnings full physics raises on it. `tests/pack/README.md` says how to
//! add one.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use orbe_engine::blob::Blobs;
use orbe_engine::diagnostic::Severity;
use orbe_engine::netlist::{self, Analysis, Netlist};
use serde_json::{Value, json};

/// The kinds of source a case may name.
const KINDS: [&str; 5] = ["real_build", "bench", "report", "past_escape", "written"];

fn pack() -> PathBuf {
    PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/pack"))
}

fn case(name: &str) -> Value {
    let path = pack().join(name).join("case.json");
    serde_json::from_slice(&fs::read(&path).unwrap()).unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// The ESP32-S3 ROM the catalog commits, which a case that boots an app names beside it.
const ROM: &str = "packages/scene/rom/esp32s3_rev0_rom.elf";

/// A case's netlist, parsed with the blobs it names: each from the case's `blobs` folder, which
/// `orbe-run run` reads beside the netlist, or the ROM. Each file in `blobs` is named by its
/// SHA-256 and named by the netlist.
fn parse(name: &str) -> Netlist {
    parse_json(
        name,
        &fs::read(pack().join(name).join("netlist.json")).unwrap(),
    )
}

/// `json`, a case's netlist or one made from it, parsed with the case's blobs as [`parse`]
/// parses the case's own.
fn parse_json(name: &str, json: &[u8]) -> Netlist {
    let dir = pack().join(name);
    let named = netlist::blob_names(json);
    let mut blobs = Blobs::new();
    let folder = dir.join("blobs");
    if folder.is_dir() {
        for entry in fs::read_dir(&folder).unwrap() {
            let entry = entry.unwrap();
            let file = entry.file_name().into_string().unwrap();
            let sha256 = blobs.add(fs::read(entry.path()).unwrap().into());
            assert_eq!(
                sha256.to_string(),
                file,
                "{name}: blobs/{file} is not its SHA-256"
            );
            assert!(
                named.contains(&sha256),
                "{name}: the netlist names no blob {file}"
            );
        }
    }
    let root = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."));
    let rom: std::sync::Arc<[u8]> = fs::read(root.join(ROM)).unwrap().into();
    if named.contains(&Blobs::new().add(rom.clone())) {
        blobs.add(rom);
    }
    netlist::parse_with(json, &blobs).unwrap_or_else(|e| panic!("{name}: {e:?}"))
}

fn text<'a>(value: &'a Value, key: &str, name: &str) -> &'a str {
    let text = value[key]
        .as_str()
        .unwrap_or_else(|| panic!("{name}: no {key}"));
    assert!(!text.trim().is_empty(), "{name}: {key} is empty");
    text
}

/// One test per case, so the cases run side by side. A case's folder name is its test's
/// name with `-` for `_`.
macro_rules! cases {
    ($($test:ident),* $(,)?) => {
        const CASES: &[&str] = &[$(stringify!($test)),*];
        $(
            #[ignore = "full tier"]
            #[test]
            fn $test() {
                runs_as_recorded(&stringify!($test).replace('_', "-"));
            }
        )*
    };
}

cases!(
    bss138_shifter,
    coil_on_supply,
    damped_inductor_off,
    h_three_phase_resistive,
    hb_20k_fast,
    hb_20k_low_bus_shoot_through,
    hb_20k_resistive,
    hb_20k_shoot_through,
    hb_20k_tight_dead_time,
    hb_asymmetric_dead_time,
    hb_zero_dead_time,
    inductive_single_off,
    motor_pwm_490,
    nano_buzzer,
    nano_i2c_module_blip,
    nano_i2c_one_module_off,
    nano_i2c_regulator_overload,
    nano_i2c_two_rails,
    nano_i2c_usb_dip,
    nano_max7219_usb_sag,
    pwm_miller_60v_inductive,
    relay_coil_other_loop,
    relay_coil_shared_supply,
    s3_i2c_module_off,
    s3_max7219_buffer,
    s3_max7219_direct,
    s3_max7219_shifter,
    s3_sh1106_redraw,
    supply_peak_rated,
    supply_steps,
);

/// Every folder holds a transient netlist and a `case.json` that names its source, says what
/// the case covers and lists the warnings it raises, and has a test above. A netlist that names
/// blobs has a `blobs` folder beside it.
#[test]
fn every_case_names_its_source() {
    let mut found = BTreeSet::new();
    for entry in fs::read_dir(pack()).unwrap() {
        let entry = entry.unwrap();
        if !entry.file_type().unwrap().is_dir() {
            continue;
        }
        let name = entry.file_name().into_string().unwrap();
        let files: BTreeSet<_> = fs::read_dir(entry.path())
            .unwrap()
            .map(|f| f.unwrap().file_name().into_string().unwrap())
            .collect();
        let mut want = BTreeSet::from(["case.json".to_owned(), "netlist.json".to_owned()]);
        if entry.path().join("blobs").is_dir() {
            want.insert("blobs".to_owned());
        }
        assert_eq!(files, want, "{name}");
        let netlist = parse(&name);
        assert!(
            matches!(netlist.analysis(), Analysis::Transient(_)),
            "{name} is not a transient"
        );
        let case = case(&name);
        let kind = text(&case["source"], "kind", &name);
        assert!(KINDS.contains(&kind), "{name}: source kind {kind}");
        text(&case["source"], "says", &name);
        text(&case, "covers", &name);
        for warning in case["warnings"].as_array().unwrap() {
            text(warning, "code", &name);
            assert!(warning["refs"].is_array(), "{name}: refs");
        }
        found.insert(name.replace('-', "_"));
    }
    let listed: BTreeSet<_> = CASES.iter().map(|c| (*c).to_owned()).collect();
    assert_eq!(found, listed, "each case folder has one name in cases!");
}

/// The case runs to its end on full physics and raises the warnings its `case.json` lists, by
/// kind, part and pin, in order. `ORBE_BLESS=1` writes what it raised into `case.json`.
fn runs_as_recorded(name: &str) {
    let netlist = parse(name);
    let Analysis::Transient(transient) = netlist.analysis() else {
        panic!("{name} is not a transient");
    };
    let stop = transient.stop;
    let results = orbe_engine::simulate(&netlist);
    let errors: Vec<_> = results
        .diagnostics()
        .iter()
        .filter(|d| d.severity() == Severity::Error)
        .collect();
    assert!(errors.is_empty(), "{name}: {errors:?}");
    assert_eq!(
        results.observations().end(),
        Some(stop),
        "{name} stopped early"
    );
    let raised: Vec<Value> = results
        .diagnostics()
        .iter()
        .map(|d| {
            let refs: Vec<String> = d.refs().iter().map(ToString::to_string).collect();
            json!({ "code": d.code(), "refs": refs })
        })
        .collect();
    let path = pack().join(name).join("case.json");
    let mut case = case(name);
    if std::env::var_os("ORBE_BLESS").is_some() {
        case["warnings"] = Value::Array(raised);
        fs::write(&path, serde_json::to_string_pretty(&case).unwrap() + "\n").unwrap();
        return;
    }
    assert_eq!(
        case["warnings"],
        Value::Array(raised),
        "{name} raised other warnings than case.json lists. ORBE_BLESS=1 records them."
    );
}

/// The S3's bus in `s3-sh1106-redraw` meets Fast-mode, so it runs as records. The same netlist
/// with a 1 Gohm resistor from `SCL` to ground does not qualify and runs on its edges. Both raise
/// the same warnings at the same picosecond, print the same text and draw the same frames, each
/// within a picosecond of the other.
#[ignore = "full tier"]
#[test]
fn s3_sh1106_redraw_as_records_draws_what_its_edges_draw() {
    let name = "s3-sh1106-redraw";
    let json = fs::read(pack().join(name).join("netlist.json")).unwrap();
    let mut edges: Value = serde_json::from_slice(&json).unwrap();
    edges["parts"].as_array_mut().unwrap().push(json!({
        "name": "rkeep",
        "kind": "resistor",
        "pins": { "a": "board__GPIO9", "b": "GND" },
        "resistance": { "value": 1e9, "unit": "ohm" },
        "ratings": { "power": null }
    }));
    let edges = serde_json::to_vec(&edges).unwrap();
    let render = |json: &[u8]| {
        let netlist = parse_json(name, json);
        let results = orbe_engine::simulate(&netlist);
        orbe_engine::run_folder::render(
            json,
            Some(&netlist),
            &results,
            orbe_engine::timestamp::Timestamp::from_unix_seconds(0),
        )
    };
    let (records, edges) = (render(&json), render(&edges));
    let text = |folder: &orbe_engine::run_folder::RunFolder, file: &str| {
        String::from_utf8(folder.file(file).unwrap().to_vec()).unwrap()
    };
    let raised = |folder: &orbe_engine::run_folder::RunFolder| {
        let all: Vec<Value> = serde_json::from_str(&text(folder, "diagnostics.json")).unwrap();
        (all.into_iter())
            .map(|d| json!([d["code"], d["refs"], d["t_ps"]]))
            .collect::<Vec<_>>()
    };
    assert_eq!(raised(&records), raised(&edges));
    for file in [
        "traces/serial.csv",
        "traces/display-oled__display.mono-pages",
    ] {
        assert_eq!(records.file(file), edges.file(file), "{file}");
    }
    let rows = |folder| -> Vec<(u64, String)> {
        (text(folder, "traces/display.csv").lines().skip(1))
            .map(|row| {
                let (t_ps, rest) = row.split_once(',').unwrap();
                (t_ps.parse().unwrap(), rest.to_string())
            })
            .collect()
    };
    let (records, edges) = (rows(&records), rows(&edges));
    assert_eq!(records.len(), edges.len());
    for (record, edge) in records.iter().zip(&edges) {
        assert_eq!(record.1, edge.1);
        assert!(record.0.abs_diff(edge.0) <= 1, "{record:?} {edge:?}");
    }
}

/// In `nano-max7219-usb-sag` the sketch writes its face once, and the USB rail then sags from
/// 5 V to 4.4 V. Before the sag and after it, the segment current the lit MAX7219 holds is within
/// `ISEG_HOLD` of the sheet's at the rail it sits on, and so is the module's share of the USB
/// current, which keeps the host's current within the 1% bar of the sheet's.
#[ignore = "full tier"]
#[test]
fn nano_max7219_usb_sag_holds_the_sheets_segment_current() {
    use orbe_engine::Session;
    use orbe_engine::device::max7219::{ISEG_HOLD, iseg};
    use orbe_engine::name::{Name, Ref};
    use orbe_model::Time;

    let name = "nano-max7219-usb-sag";
    let mut session = Session::open(parse(name)).unwrap();
    let json: Value =
        serde_json::from_slice(&fs::read(pack().join(name).join("netlist.json")).unwrap()).unwrap();
    let matrix = (json["parts"].as_array().unwrap().iter())
        .find(|part| part["kind"] == "max7219")
        .unwrap();
    let vled = matrix["led_forward_voltage"]["value"].as_f64().unwrap();
    let column = |text: &str| -> Ref { text.parse().unwrap() };
    let (vcc, iset, host) = (
        column("#net.matrix__VCC"),
        column("#net.matrix__matrix__ISET"),
        column("#usb__host.i"),
    );
    let part = Name::new("matrix__matrix").unwrap();
    let mut held = Vec::new();
    for ms in [99, 149] {
        session.advance_to(Time::from_ps(ms * 1_000_000_000));
        let probe = session.probe().unwrap();
        let read = |column: &Ref| probe.get(column).unwrap().get();
        let sheet = iseg(read(&vcc), read(&iset), vled);
        let display = session.display(&part).unwrap();
        let panel = display.panel();
        let setting = |key: &str| f64::from(panel.settings.get(key).unwrap());
        let (iseg_a, dot_a) = (setting("iseg_10ua") * 1e-5, setting("dot_ua") * 1e-6);
        let lit = display.image().iter().filter(|&&dot| dot > 0).count() as f64;
        assert!(lit > 0.0, "{ms} ms: the face is lit");
        // The panel rounds ISEG to 10 uA and the dot current to 1 uA.
        assert!(
            (iseg_a - sheet).abs() <= ISEG_HOLD * sheet + 5e-6,
            "{ms} ms: held {iseg_a} A, sheet {sheet} A"
        );
        let dot_sheet = sheet * dot_a / iseg_a;
        let drawn = -read(&host);
        let drawn_sheet = drawn - lit * (dot_a - dot_sheet);
        assert!(
            (drawn / drawn_sheet - 1.0).abs() <= 0.01,
            "{ms} ms: USB {drawn} A, {drawn_sheet} A at the sheet's segment current"
        );
        held.push(iseg_a);
    }
    assert!(held[1] < held[0] * 0.9, "the sag dims the face: {held:?}");
}
