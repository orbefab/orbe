use orbe_scratch::Scratch;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::runs::common;
use common::examples::{blob_dirs, transient_examples};
use common::{
    display_parts, files, has_kind, led_parts, repo, run_netlist, sends_records, transient_folder,
};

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

#[ignore = "full tier"]
#[test]
fn each_transient_example_writes_a_trace_whose_row_0_is_the_operating_point() {
    for name in transient_examples() {
        let (_out_scratch, out) = scratch(&format!("tran-{name}"));
        let netlist = named_example(&name);
        let (code, doc) = run_netlist(&netlist, &out, &blob_dirs(netlist.parent().unwrap()));
        assert_eq!(code, 0, "{doc}");
        let found = codes_and_refs(&doc);
        if name == "regulator-load-step" {
            assert_eq!(
                found,
                vec![("rating.current".to_string(), "#u1.iout".to_string())],
                "{name}: {}",
                doc["diagnostics"]
            );
        } else if name == "esp32s3-dualcore" {
            // Start-up's radio, debug-trace and reset writes are quiet.
            assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
        } else if name == "esp32s3-echo" || name == "esp32s3-uart" {
            // The driver's USB_SERIAL_JTAG_CONF0_REG access is modeled.
            assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
            assert_kept_resets(&name, &doc, 0);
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
            assert_kept_resets(&name, &doc, 2);
        } else if name == "esp32s3-screen" || name == "esp32s3-screen-psram" {
            // GPIO17's pad read and start-up's radio and reset writes are quiet.
            assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
        } else if name == "esp32s3-touch" {
            // GPIO7 and GPIO8 pad reads are quiet, and IDF's write of `I2C_CTR_REG` clears
            // `RX_FULL_ACK_LEVEL`, which the model runs.
            let want: Vec<(String, String)> = Vec::new();
            assert_eq!(found, want, "{name}: {}", doc["diagnostics"]);
            assert_kept_resets(&name, &doc, 0);
        } else if name == "esp32s3-timers" {
            // USB_SERIAL_JTAG_CONF0_REG, UART0's early log, the general timers, the RNG and the
            // SAR ADC are modeled, so arming T0, reading `WDEV_RND_REG` and the SENS start-up add
            // no warning.
            assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
            assert_kept_resets(&name, &doc, 0);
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
            assert_kept_resets(&name, &doc, 0);
        } else {
            assert!(found.is_empty(), "{name}: {}", doc["diagnostics"]);
        }
        transient_folder(&name, &out);
    }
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

#[ignore = "full tier"]
#[test]
fn two_runs_of_each_transient_example_differ_only_in_created_at() {
    let names = transient_examples();
    let outs = |round: &str| -> Vec<(Scratch, PathBuf)> {
        names
            .iter()
            .map(|name| {
                let (scratch, out) = scratch(&format!("tran-twice-{name}-{round}"));
                let netlist = named_example(name);
                let (code, doc) =
                    run_netlist(&netlist, &out, &blob_dirs(netlist.parent().unwrap()));
                assert_eq!(code, 0, "{doc}");
                (scratch, out)
            })
            .collect()
    };
    let first = outs("a");
    std::thread::sleep(Duration::from_millis(1100));
    let second = outs("b");
    for (((_, left), (_, right)), name) in first.iter().zip(&second).zip(names) {
        let mut left_files = files(left);
        let mut right_files = files(right);
        let manifest = |files: &mut std::collections::BTreeMap<String, Vec<u8>>| {
            let mut doc: serde_json::Value =
                serde_json::from_slice(&files.remove("manifest.json").unwrap()).unwrap();
            doc.as_object_mut().unwrap().remove("created_at").unwrap()
        };
        assert_ne!(manifest(&mut left_files), manifest(&mut right_files));
        let observations: serde_json::Value =
            serde_json::from_slice(&left_files["observations.json"]).unwrap();
        let logic = usize::from(observations.get("logic").is_some());
        let netlist: serde_json::Value =
            serde_json::from_slice(&left_files["netlist.json"]).unwrap();
        // An ATmega328P writes `serial.csv` for its USART and `i2c.csv` for its TWI, an
        // ESP32-S3 writes `serial.csv` for its console, a replay or an ESP32-S3 writes
        // `link.csv`, display parts write `display.csv`, one frame memory file and one PNG
        // each, and a `ws2812` writes `leds.csv`.
        let displays = display_parts(&netlist).len();
        let chip = 2 * usize::from(has_kind(&netlist, "atmega328p"))
            + usize::from(has_kind(&netlist, "esp32s3") && !has_kind(&netlist, "atmega328p"))
            + usize::from(sends_records(&netlist))
            + usize::from(displays > 0)
            + 2 * displays
            + usize::from(led_parts(&netlist));
        assert_eq!(left_files.len(), 7 + logic + chip, "{name}");
        assert_eq!(left_files, right_files, "{}", left.display());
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
