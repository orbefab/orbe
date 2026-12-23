use orbe_scratch::Scratch;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::runs::common;
use common::{repo, report, run_netlist, transient_folder};
use orbe_engine::run_folder::Results;

/// A path inside a fresh temp folder, which is removed when the test ends, even on a panic.
fn scratch(name: &str) -> (Scratch, PathBuf) {
    let scratch = Scratch::new();
    let path = scratch.join(name);
    (scratch, path)
}

fn example() -> PathBuf {
    named_example("divider")
}

fn named_example(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/circuits")
        .join(name)
        .join("netlist.json")
}

fn codes_and_refs(doc: &serde_json::Value) -> Vec<(String, String)> {
    doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| {
            let refs: Vec<&str> = d["refs"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r.as_str().unwrap())
                .collect();
            (d["code"].as_str().unwrap().to_string(), refs.join(" "))
        })
        .collect()
}

fn assert_four_files(out: &Path) {
    for name in [
        "manifest.json",
        "netlist.json",
        "diagnostics.json",
        "observations.json",
    ] {
        assert!(out.join(name).is_file(), "missing {name}");
    }
}

#[ignore = "full tier"]
#[test]
fn ok_run_writes_the_folder_and_exits_zero() {
    let (_out_scratch, out) = scratch("ok");
    let netlist = example();
    let (code, doc) = run_netlist(&netlist, &out, &[]);
    assert_eq!(code, 0, "{doc}");
    assert_eq!(doc["status"], "ok");
    assert_eq!(doc["out"], out.to_str().unwrap());
    assert_eq!(doc["errors"], 0);
    assert_eq!(doc["warnings"], 0);
    assert_eq!(doc["diagnostics"], serde_json::json!([]));
    assert_four_files(&out);
    assert_eq!(
        fs::read(out.join("netlist.json")).unwrap(),
        fs::read(&netlist).unwrap()
    );
    let observations: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("observations.json")).unwrap()).unwrap();
    let vout = observations["op"]["#net.vout"].as_f64().unwrap();
    let expect = 10.0 / 3.0;
    assert!((vout - expect).abs() <= 1e-8 * expect.abs());
}

#[ignore = "full tier"]
#[test]
fn rejected_netlist_exits_one_and_still_writes_diagnostics() {
    let (_out_scratch, out) = scratch("rejected");
    let netlist = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/netlist/fixtures/invalid/several.json");
    let (code, doc) = run_netlist(&netlist, &out, &[]);
    assert_eq!(code, 1, "{doc}");
    assert_eq!(doc["status"], "failed");
    assert_eq!(doc["errors"], 2);
    assert_eq!(doc["warnings"], 0);
    let codes: Vec<_> = doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap())
        .collect();
    assert_eq!(codes, ["netlist.unit", "netlist.unknown_net"]);
    assert_four_files(&out);
    let on_disk: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("diagnostics.json")).unwrap()).unwrap();
    assert_eq!(on_disk, doc["diagnostics"]);
    let observations = fs::read(out.join("observations.json")).unwrap();
    assert_eq!(observations, b"{}\n");
    let manifest: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("manifest.json")).unwrap()).unwrap();
    assert!(manifest["seed"].is_null());
}

/// The pages that state the version state this one.
#[test]
fn the_docs_name_the_engine_version() {
    let version = orbe_engine::run_folder::ENGINE_VERSION;
    let page = |name: &str| fs::read_to_string(repo(&format!("docs/engine/{name}"))).unwrap();
    let run_folder = page("run-folder.md");
    assert!(run_folder.contains(&format!("\"engine_version\": \"{version}\"")));
    assert!(run_folder.contains(&format!("The current values are 0 and `{version}`.")));
}

#[ignore = "full tier"]
#[test]
fn a_floating_net_exits_zero_with_one_warning() {
    let (_dir_scratch, dir) = scratch("float");
    fs::create_dir_all(&dir).unwrap();
    let netlist = dir.join("netlist.json");
    let out = dir.join("out");
    fs::write(
        &netlist,
        br#"{
      "version": 1,
      "seed": 0,
      "analysis": { "op": {} },
      "ground": "gnd",
      "nets": ["gnd", "isle"],
      "parts": []
    }"#,
    )
    .unwrap();
    let (code, doc) = run_netlist(&netlist, &out, &[]);
    assert_eq!(code, 0, "{doc}");
    assert_eq!(doc["status"], "ok");
    assert_eq!(doc["warnings"], 1);
    assert_eq!(doc["errors"], 0);
    assert_eq!(doc["diagnostics"][0]["code"], "net.floating");
    assert_eq!(
        doc["diagnostics"][0]["refs"],
        serde_json::json!(["#net.isle"])
    );
    assert_four_files(&out);
}

#[ignore = "full tier"]
#[test]
fn two_runs_differ_only_in_created_at() {
    let netlist = example();
    let (_first_out_scratch, first_out) = scratch("twice-a");
    let (_second_out_scratch, second_out) = scratch("twice-b");
    let (code, doc) = run_netlist(&netlist, &first_out, &[]);
    assert_eq!(code, 0, "{doc}");
    std::thread::sleep(Duration::from_millis(1100));
    let (code, doc) = run_netlist(&netlist, &second_out, &[]);
    assert_eq!(code, 0, "{doc}");
    for name in ["netlist.json", "diagnostics.json", "observations.json"] {
        assert_eq!(
            fs::read(first_out.join(name)).unwrap(),
            fs::read(second_out.join(name)).unwrap(),
            "{name}"
        );
    }
    let mut first: serde_json::Value =
        serde_json::from_slice(&fs::read(first_out.join("manifest.json")).unwrap()).unwrap();
    let mut second: serde_json::Value =
        serde_json::from_slice(&fs::read(second_out.join("manifest.json")).unwrap()).unwrap();
    let first_at = first.as_object_mut().unwrap().remove("created_at").unwrap();
    let second_at = second
        .as_object_mut()
        .unwrap()
        .remove("created_at")
        .unwrap();
    assert_ne!(first_at, second_at);
    assert_eq!(first, second);
}

#[ignore = "full tier"]
#[test]
fn the_9v_led_breaks_three_ratings_and_still_writes_its_operating_point() {
    let (_out_scratch, out) = scratch("led-9v");
    let netlist = named_example("led-9v");
    let (code, doc) = run_netlist(&netlist, &out, &[]);
    assert_eq!(code, 0, "{doc}");
    assert_eq!(doc["status"], "ok");
    assert_eq!(doc["errors"], 0);
    assert_eq!(doc["warnings"], 3);
    let found = codes_and_refs(&doc);
    let expected = [
        ("rating.current", "#led1.i"),
        ("rating.power", "#led1.p"),
        ("rating.power", "#r1.p"),
    ];
    let expected: Vec<_> = expected
        .iter()
        .map(|(c, r)| (c.to_string(), r.to_string()))
        .collect();
    assert_eq!(found, expected);

    let observations: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("observations.json")).unwrap()).unwrap();
    for d in doc["diagnostics"].as_array().unwrap() {
        assert_eq!(d["severity"], "warning");
        assert_eq!(d["t_ps"], 0);
        assert!(d["data"]["over_ps"].is_null(), "{d}");
        assert_eq!(d["data"]["peak_ps"], 0);
        let quantity = d["refs"][0].as_str().unwrap();
        let observed = observations["op"][quantity].as_f64().unwrap();
        assert_eq!(d["data"]["peak"].as_f64().unwrap(), observed.abs());
        assert!(observed.abs() > d["data"]["limit"].as_f64().unwrap());
    }
    let on_disk: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("diagnostics.json")).unwrap()).unwrap();
    assert_eq!(on_disk, doc["diagnostics"]);
}

#[ignore = "full tier"]
#[test]
fn the_5v_led_is_within_its_ratings() {
    let (_out_scratch, out) = scratch("led-5v");
    let netlist = named_example("led-5v");
    let (code, doc) = run_netlist(&netlist, &out, &[]);
    assert_eq!(code, 0, "{doc}");
    assert_eq!(doc["diagnostics"], serde_json::json!([]));
    assert_eq!(fs::read(out.join("diagnostics.json")).unwrap(), b"[]\n");
    let observations: serde_json::Value =
        serde_json::from_slice(&fs::read(out.join("observations.json")).unwrap()).unwrap();
    assert!(observations["op"]["#led1.i"].as_f64().unwrap() < 0.03);
}

/// That the run folder `out`, written for the transient example `name` with `results`, exits 0,
/// reports the diagnostics that example expects, and keeps every file, row and row 0 that
/// `transient_folder` holds a transient to. `a_grid_never_changes_the_run` in
/// `packages/engine/tests/circuit/transient.rs` calls this on its run on each example's own grid.
pub(crate) fn assert_transient_example_folder(name: &str, out: &Path, results: &Results) {
    let (code, doc) = report(out, results);
    assert_eq!(code, 0, "{doc}");
    let found = codes_and_refs(&doc);
    if name == "regulator-load-step" {
        assert_eq!(
            found,
            vec![("rating.current".to_string(), "#u1.iout".to_string())],
            "{name}: {}",
            doc["diagnostics"]
        );
    } else if name == "diode-led-two-caps" {
        // Its 100 uF starts charged from the 5 V supply.
        assert_eq!(
            found,
            vec![("capacitor.power_on_surge".to_string(), "#c2".to_string())],
            "{name}: {}",
            doc["diagnostics"]
        );
    } else if name == "esp32s3-dualcore" {
        // Start-up's radio, debug-trace and reset writes are quiet.
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
    } else if name == "esp32s3-echo" || name == "esp32s3-uart" {
        // The driver's USB_SERIAL_JTAG_CONF0_REG access is modeled.
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
        assert_kept_resets(name, &doc, 0);
    } else if name == "esp32s3-encoder" {
        // GPIO1 and GPIO2 pad reads and start-up's radio and reset writes are quiet.
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
        // The ISR prints one `edge` line for each of the 7 closings, so it fails when the
        // seam hands the chip no pad.
        let serial = fs::read_to_string(out.join("traces/serial.csv")).unwrap();
        let console: String = serial
            .lines()
            .skip(1)
            .filter(|row| row.split(',').nth(2) == Some("USB_SERIAL_JTAG"))
            .map(|row| char::from(row.rsplit(',').next().unwrap().parse::<u8>().unwrap()))
            .collect();
        let edges = console.lines().filter(|line| line.starts_with("edge "));
        assert_eq!(edges.count(), 7, "{name}: {console}");
    } else if name == "esp32s3-hello" {
        // The restart sets SYSTEM_PERIP_RST_EN0_REG, then writes 0. Both stores change
        // TIMERS_RST and SPI01_RST, which the model keeps and does not run, then the restart.
        let mut want = vec![("chip.unmodeled_register".to_string(), "#u1".to_string()); 2];
        want.push(("chip.restart".to_string(), "#u1".to_string()));
        assert_eq!(found, want, "{name}: {}", doc["diagnostics"]);
        assert_kept_resets(name, &doc, 2);
    } else if name == "esp32s3-screen" || name == "esp32s3-screen-psram" {
        // GPIO17's pad read and start-up's radio and reset writes are quiet.
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
    } else if name == "esp32s3-touch" {
        // GPIO7 and GPIO8 pad reads are quiet, and IDF's write of `I2C_CTR_REG` clears
        // `RX_FULL_ACK_LEVEL`, which the model runs.
        let want: Vec<(String, String)> = Vec::new();
        assert_eq!(found, want, "{name}: {}", doc["diagnostics"]);
        assert_kept_resets(name, &doc, 0);
    } else if name == "esp32s3-timers" {
        // USB_SERIAL_JTAG_CONF0_REG, UART0's early log, the general timers, the RNG and the
        // SAR ADC are modeled, so arming T0, reading `WDEV_RND_REG` and the SENS start-up add
        // no warning.
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
        assert_kept_resets(name, &doc, 0);
    } else if name == "esp32s3-ring" {
        // Start-up's radio and reset writes are quiet.
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
    } else if name == "esp32s3-pulls" {
        // The sketch reads GPIO44 once with both pulls off on a pad that holds only 2 pF.
        assert_eq!(
            found,
            vec![(
                "chip.floating_input".to_string(),
                "#u1.pin.GPIO44 #net.pad".to_string()
            )],
            "{name}: {}",
            doc["diagnostics"]
        );
    } else if name == "esp32s3-adc" {
        // GPIO6's pad read and the start-up resets are quiet.
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
    } else if name == "esp32s3-psram" {
        // Octal PSRAM init, MSPI timing tuning, DCache sync and USB-Serial-JTAG are modeled.
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
        assert_kept_resets(name, &doc, 0);
    } else if name == "st7789-faults" {
        // An early `SWRESET`, a read, a scroll, a cut-short `CASET`, 18-bit pixels and a 9-bit
        // transaction each warn once. `render_tft.py` checks each one's time.
        assert!(found.iter().all(|(_, refs)| refs == "#lcd1"), "{found:?}");
        let warned: Vec<(&str, &str)> = (doc["diagnostics"].as_array().unwrap().iter())
            .map(|d| {
                let name = d["data"].get("rule").or(d["data"].get("feature"));
                (d["code"].as_str().unwrap(), name.unwrap().as_str().unwrap())
            })
            .collect();
        assert_eq!(
            warned,
            [
                ("chip.protocol", "timing"),
                ("chip.unmodeled_feature", "read"),
                ("chip.unmodeled_feature", "scroll"),
                ("chip.protocol", "command"),
                ("chip.unmodeled_feature", "pixel_format"),
                ("chip.protocol", "bus"),
            ],
            "{name}: {}",
            doc["diagnostics"]
        );
    } else {
        assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
    }
    transient_folder(name, out);
}

/// That `doc` reports `count` writes to `SYSTEM_PERIP_RST_EN0_REG` whose effect the model does
/// not run, and no other register it keeps.
fn assert_kept_resets(name: &str, doc: &serde_json::Value, count: usize) {
    let kept: Vec<_> = doc["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|d| d["data"]["kept"] == true)
        .collect();
    assert_eq!(kept.len(), count, "{name}: {}", doc["diagnostics"]);
    for d in kept {
        let message = d["message"].as_str().unwrap();
        assert!(
            message.contains("whose effect the model does not run"),
            "{message}"
        );
        assert_eq!(d["data"]["register"], "SYSTEM+0x20", "{message}");
    }
}

/// The scripts that call `orbe-run` stop on any exit but 0, so the process's own exits are
/// checked here: no arguments is a usage error, and a missing netlist is an io error that writes
/// nothing.
#[test]
fn the_binary_exits_two_on_usage_and_three_on_a_missing_netlist() {
    let bin = env!("CARGO_BIN_EXE_orbe-run");
    let usage = std::process::Command::new(bin).output().unwrap();
    assert_eq!(usage.status.code(), Some(2));
    let doc: serde_json::Value = serde_json::from_slice(&usage.stdout).unwrap();
    assert_eq!(doc["status"], "usage_error", "{doc}");

    let (_out_scratch, out) = scratch("missing-netlist");
    let missing = std::process::Command::new(bin)
        .arg("run")
        .arg(scratch("no-such-netlist").1.join("netlist.json"))
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(3));
    let doc: serde_json::Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(doc["status"], "io_error", "{doc}");
    assert!(!out.exists(), "{} was written", out.display());
}

/// Each file of a run folder's `traces`, by name.
fn traces(out: &Path) -> Vec<(std::ffi::OsString, Vec<u8>)> {
    let mut files: Vec<_> = fs::read_dir(out.join("traces"))
        .unwrap()
        .map(|entry| {
            let path = entry.unwrap().path();
            (
                path.file_name().unwrap().to_owned(),
                fs::read(&path).unwrap(),
            )
        })
        .collect();
    files.sort();
    files
}

/// A counting clock, so the test reads no wall time: each read is 1000 ns after the last.
fn ticks() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NOW: AtomicU64 = AtomicU64::new(0);
    NOW.fetch_add(1000, Ordering::Relaxed)
}

/// `--profile` adds the run's counts and its time split to the report, and writes the same run
/// folder. The chip's runs, the solves and the ratings' checks each took time, and the parts
/// add up to the whole.
#[ignore = "full tier"]
#[test]
fn a_profiled_run_writes_the_same_folder() {
    let netlist = named_example("atmega-blink");
    let (_plain_scratch, plain) = scratch("plain");
    let (_profiled_scratch, profiled) = scratch("profiled");
    let (code, _) = run_netlist(&netlist, &plain, &[]);
    assert_eq!(code, 0);
    let (results, profile) =
        orbe_engine::runner::run_file_profiled(&netlist, &profiled, &[], ticks)
            .unwrap_or_else(|failure| panic!("{}", failure.message));
    for name in ["netlist.json", "diagnostics.json", "observations.json"] {
        assert_eq!(
            fs::read(plain.join(name)).unwrap(),
            fs::read(profiled.join(name)).unwrap(),
            "{name}"
        );
    }
    assert_eq!(traces(&plain), traces(&profiled));
    let report = orbe_engine::runner::RunReport::new(&profiled, &results).with_profile(profile);
    let doc = serde_json::to_value(&report).unwrap();
    let counts = &doc["profile"]["counts"];
    assert!(counts["landings"].as_u64().unwrap() > 0, "{counts}");
    assert!(counts["iterations"].as_u64().unwrap() > 0, "{counts}");
    let time = &doc["profile"]["time"];
    for (ns, runs) in [
        ("solve_ns", "solves"),
        ("chip_ns", "chip_runs"),
        ("ratings_ns", "ratings_checks"),
    ] {
        assert!(time[ns].as_u64().unwrap() > 0, "{ns}: {time}");
        assert!(time[runs].as_u64().unwrap() > 0, "{runs}: {time}");
    }
    let parts: u64 = [
        "solve_ns",
        "chip_ns",
        "device_ns",
        "network_ns",
        "ratings_ns",
        "other_ns",
    ]
    .iter()
    .map(|ns| time[*ns].as_u64().unwrap())
    .sum();
    assert_eq!(parts, time["total_ns"].as_u64().unwrap(), "{time}");
}
