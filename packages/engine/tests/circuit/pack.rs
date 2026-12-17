//! The hard-case pack in `tests/pack/`. Each case is a netlist and a `case.json` that names
//! its source and the warnings full physics raises on it. `tests/pack/README.md` says how to
//! add one.

use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

use orbe_engine::diagnostic::Severity;
use orbe_engine::netlist::{self, Analysis};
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
    pwm_miller_60v_inductive,
    relay_coil_other_loop,
    relay_coil_shared_supply,
    supply_peak_rated,
    supply_steps,
);

/// Every folder holds a transient netlist and a `case.json` that names its source, says what
/// the case covers and lists the warnings it raises, and has a test above.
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
        assert_eq!(
            files,
            BTreeSet::from(["case.json".to_owned(), "netlist.json".to_owned()]),
            "{name}"
        );
        let bytes = fs::read(entry.path().join("netlist.json")).unwrap();
        let netlist = netlist::parse(&bytes).unwrap_or_else(|e| panic!("{name}: {e:?}"));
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
    let bytes = fs::read(pack().join(name).join("netlist.json")).unwrap();
    let netlist = netlist::parse(&bytes).unwrap();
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
