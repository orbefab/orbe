//! A scene's `network` as the commands see it: the MQTT relay Block reads the network, publishes
//! as the broker and changes the access point, a Wi-Fi sketch in a scene without `network`
//! stops with a hint to add one, a wrong password warns `network.join`, and two boards on one
//! network are two stations, each with its own MAC and address.

#![cfg(target_os = "linux")]

#[allow(dead_code)]
#[path = "session/harness.rs"]
mod harness;
mod live;
#[path = "registry_env.rs"]
mod registry_env;

use std::fs;

use serde_json::{Value, json};
use tempfile::TempDir;

use harness::Runtime;
use live::common;

const RELAY: &str = "devkitc-wifi-mqtt-relay";

/// The relay Block in a folder of its own, beside a link to the repo's parts, with `test` as
/// its only test and a retained `off` on `cmd/relay` at its broker.
fn relay(test: &str) -> TempDir {
    relay_block(RELAY, test)
}

/// [`relay`] with the Block `id`, a relay Block of either chip.
fn relay_block(id: &str, test: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let block = dir.path().join("blocks").join(id);
    common::copy_dir(&common::repo().join("blocks").join(id), &block);
    common::link_parts(dir.path());
    fs::remove_dir_all(block.join("tests")).unwrap();
    fs::create_dir(block.join("tests")).unwrap();
    fs::write(block.join("tests/wifi.test"), test).unwrap();
    let scene = fs::read_to_string(block.join("scene.jsonc")).unwrap();
    let host = r#""host": "mqtt.orbe.test","#;
    assert_eq!(scene.matches(host).count(), 1);
    let seeded = format!(r#"{host} "retained": {{ "cmd/relay": "off" }},"#);
    fs::write(block.join("scene.jsonc"), scene.replace(host, &seeded)).unwrap();
    dir
}

#[test]
fn the_relay_reads_the_network_takes_a_publish_and_rejoins_after_the_access_point_drops() {
    let dir = relay(
        "open\n\
         step --until @board.wifi connected --timeout 5s\n\
         get network\n\
         get network.aps.home\n\
         get @board.wifi\n\
         get @board.wifi.ip\n\
         step --until network.mqtt state/relay off --timeout 5s\n\
         set network.mqtt.publish cmd/relay on\n\
         step --until network.mqtt state/relay on --timeout 1s\n\
         get network.mqtt state/relay\n\
         expect network contains \"mqtt broker pub cmd/relay on\"\n\
         expect network contains \"mqtt board pub state/relay on\"\n\
         set network.aps.home.rssi -80\n\
         get network.aps.home.rssi\n\
         set network.aps.home.up false\n\
         step 1ms\n\
         expect @board.wifi disconnected\n\
         expect network contains \"home down\"\n\
         set network.aps.home.up true\n\
         step --until @board.wifi connected --timeout 15s\n\
         expect @board.wifi.ip 192.168.1.100\n\
         expect no diagnostics\n",
    );
    let run = Runtime::new()
        .orbe(&dir.path().join("blocks").join(RELAY), &["test", "-v"])
        .ok();
    let out = &run.stdout;
    assert!(out.contains("1 passed, 0 failed\n"), "{out}");
    for line in [
        "2026-01-01T00:00:00Z; home \"orbe-lab\" up ch 6 -50 dBm; board 192.168.1.100",
        "  home \"orbe-lab\" up ch 6 -50 dBm\n",
        "  board.wifi connected home 192.168.1.100 -50 dBm\n",
        "  board.wifi.ip 192.168.1.100\n",
        "  published \"on\" on cmd/relay at t=",
        "network mqtt broker pub cmd/relay on",
        "passed network contains \"mqtt board pub state/relay on\"",
        "  set network.aps.home.rssi to -80 at t=",
        "  -80\n",
        "network home down",
        "network home up",
    ] {
        assert!(out.contains(line), "{line:?} in\n{out}");
    }
}

/// The network keeps a station's place while its chip restarts, and the chip has its radio on for
/// milliseconds before it joins again. `connected` waits for that join and its address.
#[test]
fn a_board_restarted_by_its_button_reads_connected_only_once_it_has_joined_again() {
    let boards = [(RELAY, "sw_reset"), ("esp32-wifi-mqtt-relay", "sw_en")];
    common::in_parallel(&boards, |(block, button)| {
        let test = format!(
            "open\n\
             step --until @board.wifi connected --timeout 5s\n\
             press @board.{button}\n\
             step 20ms\n\
             expect @board.wifi disconnected\n\
             release @board.{button}\n\
             step --until @board.wifi connected --timeout 5s\n"
        );
        let dir = relay_block(block, &test);
        let run = Runtime::new()
            .orbe(&dir.path().join("blocks").join(block), &["test", "-v"])
            .ok();
        let (_, last) = run.stdout.rsplit_once("step --until").unwrap();
        for line in [
            "network board joined home\n",
            "network dhcp board 192.168.1.100\n",
        ] {
            assert!(last.contains(line), "{block}: {line:?} in\n{last}");
        }
    });
}

/// A board that subscribes again after the access point drops is given the retained payload,
/// as from a real MQTT 3.1.1 broker. A plain publish leaves the scene's retained "off", and
/// a retained publish replaces it. `get network.mqtt.retained <topic>` reads the retained one.
#[test]
fn a_resubscribe_after_a_drop_gets_the_retained_payload_not_the_last_one() {
    let dir = relay(
        "open\n\
         step --until network.mqtt state/relay off --timeout 10s\n\
         set network.mqtt.publish cmd/relay on\n\
         step --until network.mqtt state/relay on --timeout 1s\n\
         get network.mqtt.retained cmd/relay\n\
         set network.aps.home.up false\n\
         step 1ms\n\
         set network.aps.home.up true\n\
         step --until network.mqtt state/relay off --timeout 60s\n\
         step 50ms\n\
         expect @relay open\n\
         set network.mqtt.retain cmd/relay on\n\
         step --until network.mqtt state/relay on --timeout 1s\n\
         get network.mqtt.retained cmd/relay\n\
         set network.mqtt.publish cmd/relay off\n\
         step --until network.mqtt state/relay off --timeout 1s\n\
         get network.mqtt.retained cmd/relay\n\
         set network.aps.home.up false\n\
         step 1ms\n\
         set network.aps.home.up true\n\
         step --until network.mqtt state/relay on --timeout 60s\n\
         step 50ms\n\
         expect @relay closed\n\
         expect no diagnostics\n",
    );
    let run = Runtime::new()
        .orbe(&dir.path().join("blocks").join(RELAY), &["test", "-v"])
        .ok();
    let out = &run.stdout;
    assert!(out.contains("1 passed, 0 failed\n"), "{out}");
    let lines: Vec<&str> = out.lines().collect();
    let got: Vec<&str> = (lines.windows(2))
        .filter(|pair| pair[0].contains("get network.mqtt.retained cmd/relay"))
        .map(|pair| pair[1])
        .collect();
    assert_eq!(got, ["  off", "  on", "  on"], "{out}");
    assert!(
        out.contains("  published \"on\" retained on cmd/relay at t="),
        "{out}"
    );
}

/// The relay Block open live, past the sketch's first report of `off` on `state/relay`.
fn relay_open(runtime: &Runtime) -> (TempDir, std::path::PathBuf) {
    let dir = relay("open\nexpect no diagnostics\n");
    let root = dir.path().join("blocks").join(RELAY);
    runtime.orbe(&root, &["open"]).ok();
    runtime
        .orbe(
            &root,
            &[
                "step",
                "--until",
                "network.mqtt state/relay off",
                "--timeout",
                "10s",
            ],
        )
        .ok();
    (dir, root)
}

/// `get network.mqtt <topic>` keeps the shape it had in 0.8.0, the bare last payload or
/// `(none)`, and a string or `null` in JSON. `get network.mqtt.retained <topic>` reads the
/// retained payload the same way.
#[test]
fn the_last_and_the_retained_payload_are_two_readings_of_the_same_shape() {
    let runtime = Runtime::new();
    let (_dir, root) = relay_open(&runtime);
    let get = |args: &[&str]| {
        let text = runtime.orbe(&root, &[&["get"][..], args].concat()).ok();
        let json = runtime
            .orbe(&root, &[&["get"][..], args, &["--json"]].concat())
            .ok()
            .json();
        (text.stdout, json["data"]["value"].clone())
    };
    let set = |args: &[&str]| runtime.orbe(&root, &[&["set"][..], args].concat()).ok();
    assert_eq!(
        get(&["network.mqtt", "cmd/relay"]),
        ("off\n".into(), json!("off"))
    );
    assert_eq!(
        get(&["network.mqtt", "no/topic"]),
        ("(none)\n".into(), Value::Null)
    );
    assert_eq!(
        get(&["network.mqtt.retained", "no/topic"]),
        ("(none)\n".into(), Value::Null)
    );
    set(&["network.mqtt.publish", "cmd/relay", "on"]);
    assert_eq!(
        get(&["network.mqtt", "cmd/relay"]),
        ("on\n".into(), json!("on"))
    );
    assert_eq!(
        get(&["network.mqtt.retained", "cmd/relay"]),
        ("off\n".into(), json!("off"))
    );
    set(&["network.mqtt.retain", "cmd/relay", "on"]);
    assert_eq!(
        get(&["network.mqtt.retained", "cmd/relay"]),
        ("on\n".into(), json!("on"))
    );
    set(&["network.mqtt.retain", "cmd/relay", ""]);
    assert_eq!(
        get(&["network.mqtt", "cmd/relay"]),
        ("\n".into(), json!(""))
    );
    assert_eq!(
        get(&["network.mqtt.retained", "cmd/relay"]),
        ("(none)\n".into(), Value::Null)
    );
    runtime.orbe(&root, &["close"]).ok();
}

/// `get network.mqtt` with no topic reads the whole broker, so a flag after it is a flag, as
/// `--session`, `--session=`, `--json` and `-h` are. A topic that starts with `-` goes after
/// `--`. Only the word right after `contains` is text, so a needle `contains` leaves `--json`
/// after it a flag.
#[test]
fn flags_after_get_network_mqtt_and_a_needle_contains_are_flags() {
    let runtime = Runtime::new();
    let dir = relay("open\nexpect no diagnostics\n");
    let root = dir.path().join("blocks").join(RELAY);
    runtime.orbe(&root, &["open", "--session", "mq"]).ok();
    for args in [
        &["get", "network.mqtt", "--session", "mq"][..],
        &["get", "network.mqtt", "--session=mq"],
    ] {
        let run = runtime.orbe(&root, args).ok();
        assert!(
            run.stdout.starts_with("broker mqtt.orbe.test; "),
            "{args:?}: {}",
            run.stdout
        );
    }
    let json = runtime
        .orbe(&root, &["get", "network.mqtt", "--json", "--session", "mq"])
        .ok()
        .json();
    assert_eq!(json["data"]["path"], "network.mqtt", "{json}");
    assert_eq!(json["data"]["value"]["host"], "mqtt.orbe.test", "{json}");
    let help = runtime.orbe(&root, &["get", "network.mqtt", "-h"]).ok();
    assert!(help.stdout.contains("Usage: orbe get"), "{}", help.stdout);
    let dashed = runtime
        .orbe(
            &root,
            &["get", "--session", "mq", "network.mqtt", "--", "-t"],
        )
        .ok();
    assert_eq!(dashed.stdout, "(none)\n");
    let needle = runtime.orbe(
        &root,
        &[
            "expect",
            "--session",
            "mq",
            "network.mqtt",
            "t1",
            "contains",
            "contains",
            "--json",
        ],
    );
    assert_eq!(needle.code, 1, "{}{}", needle.stdout, needle.stderr);
    let envelope = needle.json();
    assert_eq!(envelope["error"]["code"], "expect_failed", "{envelope}");
    assert_eq!(
        envelope["data"]["expected"], "network.mqtt \"t1\" contains \"contains\"",
        "{envelope}"
    );
    runtime.orbe(&root, &["close", "--session", "mq"]).ok();
}

/// `step` marks a retained publish, and lists an empty payload with no trailing space.
#[test]
fn step_marks_a_retained_publish_and_ends_an_empty_payload_at_the_topic() {
    let runtime = Runtime::new();
    let (_dir, root) = relay_open(&runtime);
    for (key, payload, want) in [
        ("publish", "on", "network mqtt broker pub cmd/relay on\n"),
        (
            "retain",
            "on",
            "network mqtt broker pub cmd/relay on (retained)\n",
        ),
        ("publish", "", "network mqtt broker pub cmd/relay\n"),
        (
            "retain",
            "",
            "network mqtt broker pub cmd/relay (retained)\n",
        ),
    ] {
        let key = format!("network.mqtt.{key}");
        runtime
            .orbe(&root, &["set", &key, "cmd/relay", payload])
            .ok();
        let listed = runtime.orbe(&root, &["step", "1ms"]).ok().stdout;
        assert!(listed.contains(want), "{want:?} in\n{listed}");
    }
    runtime.orbe(&root, &["close"]).ok();
}

/// A topic the broker refuses gets a hint that names each rule it checks, the length included.
#[test]
fn a_refused_topic_s_hint_names_the_length_limit() {
    let runtime = Runtime::new();
    let (_dir, root) = relay_open(&runtime);
    let long = "a".repeat(65_536);
    for key in ["network.mqtt.publish", "network.mqtt.retain"] {
        let run = runtime.orbe(&root, &["set", key, &long, "on"]);
        assert_ne!(run.code, 0, "{}", said(&run));
        assert!(
            said(&run).contains("a topic is 1 to 65,535 bytes and has no `+`, `#` or NUL"),
            "{}",
            said(&run)
        );
    }
    runtime.orbe(&root, &["close"]).ok();
}

/// What a command printed, on either stream. A live command prints its error on stdout.
fn said(run: &harness::Run) -> String {
    format!("{}{}", run.stdout, run.stderr)
}

#[test]
fn a_fixed_key_a_wildcard_topic_and_an_unknown_path_are_refused_live() {
    let dir = relay("open\nexpect no diagnostics\n");
    let root = dir.path().join("blocks").join(RELAY);
    let runtime = Runtime::new();
    runtime.orbe(&root, &["open"]).ok();
    let run = runtime.orbe(&root, &["set", "network.aps.home.ssid", "other"]);
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        said(&run).contains("error[not_settable]"),
        "{}{}",
        run.stdout,
        run.stderr
    );
    let run = runtime.orbe(&root, &["set", "network.mqtt.publish", "cmd/#", "on"]);
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        said(&run).contains("`+` or `#`"),
        "{}{}",
        run.stdout,
        run.stderr
    );
    let run = runtime.orbe(&root, &["get", "network.aps.shop"]);
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(said(&run).contains("shop"), "{}{}", run.stdout, run.stderr);
    let run = runtime
        .orbe(&root, &["set", "network.aps.home.rssi", "-80"])
        .ok();
    assert!(run.stdout.contains("-80"), "{}", run.stdout);
    let run = runtime.orbe(&root, &["set", "network.aps.home.rssi", "-10"]);
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        said(&run).contains("-100 to -20"),
        "{}{}",
        run.stdout,
        run.stderr
    );
    runtime.orbe(&root, &["close"]).ok();
}

#[test]
fn a_wifi_sketch_in_a_scene_without_network_stops_with_a_hint_to_add_one() {
    let dir = relay("open\nstep 2s\nexpect no diagnostics\n");
    let root = dir.path().join("blocks").join(RELAY);
    let scene = fs::read_to_string(root.join("scene.jsonc")).unwrap();
    let start = scene.find("  \"network\": {").unwrap();
    let end = start + scene[start..].find("\n  },\n").unwrap() + "\n  },\n".len();
    let without = scene[..start].to_string() + &scene[end..];
    let without = without.replace("\"format\": 2", "\"format\": 1");
    fs::write(root.join("scene.jsonc"), without).unwrap();
    let run = Runtime::new().orbe(&root, &["test"]);
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout.contains("chip.unsupported_setting")
            && run
                .stdout
                .contains("the sketch started the radio and the scene has no `network`"),
        "{}",
        run.stdout
    );

    let runtime = Runtime::new();
    runtime.orbe(&root, &["open"]).ok();
    let run = runtime.orbe(&root, &["get", "network"]);
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        said(&run).contains("the scene has no `network`"),
        "{}{}",
        run.stdout,
        run.stderr
    );
    let run = runtime.orbe(&root, &["step", "2s"]);
    assert_ne!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        said(&run).contains("the sketch started the radio and the scene has no `network`. for Wi-Fi, add `network` to scene.jsonc, as `orbe skills get wifi` shows. Bluetooth is not simulated"),
        "{}{}",
        run.stdout,
        run.stderr
    );
    let run = runtime.orbe(&root, &["snapshot"]).ok();
    assert!(
        run.stdout.contains("the Wi-Fi and Bluetooth radio, at 0x")
            && run
                .stdout
                .contains("whose Wi-Fi runs only when the scene has `network` and whose Bluetooth is not simulated"),
        "{}",
        run.stdout
    );
    runtime.orbe(&root, &["close"]).ok();
}

#[test]
fn a_wrong_password_leaves_with_reason_15_and_warns_network_join() {
    let dir = relay("open\nexpect no diagnostics\n");
    let root = dir.path().join("blocks").join(RELAY);
    let scene = fs::read_to_string(root.join("scene.jsonc")).unwrap();
    let wrong = scene.replace(
        "\"password\": \"breadboard\"",
        "\"password\": \"wrongpass\"",
    );
    assert_ne!(scene, wrong);
    fs::write(root.join("scene.jsonc"), wrong).unwrap();
    let runtime = Runtime::new();
    runtime.orbe(&root, &["open"]).ok();
    runtime
        .orbe(
            &root,
            &[
                "step",
                "--until",
                "network contains \"board left home reason 15\"",
                "--timeout",
                "10s",
            ],
        )
        .ok();
    let run = runtime.orbe(&root, &["get", "@board.wifi"]).ok();
    assert!(run.stdout.contains("disconnected"), "{}", run.stdout);
    let run = runtime.orbe(&root, &["snapshot"]).ok();
    assert!(
        run.stdout.contains("warning[network.join]")
            && run
                .stdout
                .contains("the password the sketch passes to WiFi.begin is not the access point's"),
        "{}",
        run.stdout
    );
    runtime.orbe(&root, &["close"]).ok();
}

/// The relay Block's folder with `scene` in place of its scene, and `test` as its only test.
fn two_boards(scene: &str, test: &str) -> (TempDir, std::path::PathBuf) {
    let dir = relay(test);
    let root = dir.path().join("blocks").join(RELAY);
    fs::write(root.join("scene.jsonc"), scene).unwrap();
    (dir, root)
}

/// Two boards with the same sketch each get a MAC of their own from their place in the scene,
/// so the access point leases each its own address and each board's Wi-Fi reads connected.
#[test]
fn two_boards_running_one_sketch_get_two_addresses() {
    let (_dir, root) = two_boards(
        r#"{
  "format": 4,
  "parts": {
    "a": { "type": "esp32s3-devkitc-1", "app": "build/relay.ino.bin", "partitions": "build/relay.ino.partitions.bin" },
    "usb_a": { "type": "usb-cable-micro-b" },
    "b": { "type": "esp32s3-devkitc-1", "app": "build/relay.ino.bin", "partitions": "build/relay.ino.partitions.bin" },
    "usb_b": { "type": "usb-cable-micro-b" }
  },
  "layout": {
    "a": { "at": [0, 0, 0] },
    "usb_a": { "mate": "a.j2" },
    "b": { "at": [60, 0, 0] },
    "usb_b": { "mate": "b.j2" }
  },
  "nets": { "GND": "a.GND" },
  "wires": [["a.GND", "b.GND"]],
  "network": {
    "aps": { "home": { "ssid": "orbe-lab", "password": "breadboard" } },
    "mqtt": { "host": "mqtt.orbe.test" }
  }
}
"#,
        "open\n\
         step --until @a.wifi connected --timeout 10s\n\
         step --until @b.wifi connected --timeout 10s\n\
         get network\n\
         get @a.wifi\n\
         get @b.wifi\n\
         expect @a.wifi.ip 192.168.1.100\n\
         expect @b.wifi.ip 192.168.1.101\n\
         expect network contains \"dhcp b 192.168.1.101\"\n\
         expect no diagnostics\n",
    );
    let run = Runtime::new().orbe(&root, &["test", "-v"]);
    let out = &run.stdout;
    assert!(out.contains("1 passed, 0 failed\n"), "{out}{}", run.stderr);
    for line in [
        "; a 192.168.1.100; b 192.168.1.101\n",
        "  a.wifi connected home 192.168.1.100 -50 dBm\n",
        "  b.wifi connected home 192.168.1.101 -50 dBm\n",
    ] {
        assert!(out.contains(line), "{line:?} in\n{out}");
    }
}

/// The stock sketches' network.
const STOCK_NETWORK: &str =
    r#"{ "aps": { "home": { "ssid": "orbe", "password": "orbe-password" } } }"#;

/// Two DevKitC-1 boards, `a` and `b`, on the stock station's network, running the stock sketch
/// of fixture `a` and of fixture `b`, with `test` as the only test.
fn stock_boards(a: &str, b: &str, test: &str) -> (TempDir, std::path::PathBuf) {
    stock_boards_on(STOCK_NETWORK, a, b, test)
}

/// [`stock_boards`] with `network` as the scene's network.
fn stock_boards_on(network: &str, a: &str, b: &str, test: &str) -> (TempDir, std::path::PathBuf) {
    let fixtures = common::repo().join("packages/scene/tests/fixtures");
    let scene = r#"{
  "format": 4,
  "parts": {
    "a": { "type": "esp32s3-devkitc-1", "app": "build/a.bin", "partitions": "build/relay.ino.partitions.bin" },
    "usb_a": { "type": "usb-cable-micro-b" },
    "b": { "type": "esp32s3-devkitc-1", "app": "build/b.bin", "partitions": "build/relay.ino.partitions.bin" },
    "usb_b": { "type": "usb-cable-micro-b" }
  },
  "layout": {
    "a": { "at": [0, 0, 0] },
    "usb_a": { "mate": "a.j2" },
    "b": { "at": [60, 0, 0] },
    "usb_b": { "mate": "b.j2" }
  },
  "nets": { "GND": "a.GND" },
  "wires": [["a.GND", "b.GND"]],
  "network": NETWORK
}
"#
    .replace("NETWORK", network);
    let (dir, root) = two_boards(&scene, test);
    for (name, fixture) in [("a.bin", a), ("b.bin", b)] {
        fs::copy(
            fixtures.join(fixture).join("app.bin"),
            root.join("build").join(name),
        )
        .unwrap();
    }
    (dir, root)
}

/// Runs the one test in `root` and checks it passed and printed each of `lines`.
fn passes_with(root: &std::path::Path, lines: &[&str]) {
    let run = Runtime::new().orbe(root, &["test", "-v"]);
    let out = &run.stdout;
    assert!(out.contains("1 passed, 0 failed\n"), "{out}{}", run.stderr);
    for line in lines {
        assert!(out.contains(line), "{line:?} in\n{out}");
    }
}

/// A sketch that sets its own MAC with `esp_wifi_set_mac` before it joins is still its board:
/// the engine knows which chip's radio joined, so both boards read connected, each at the
/// address its own MAC leased. `step --until` waits on the board, not on the MAC it had when
/// the step began.
#[test]
fn a_board_whose_sketch_sets_its_own_mac_reads_its_own_address() {
    let (_dir, root) = stock_boards(
        "esp32s3-stock-station",
        "esp32s3-stock-setmac",
        "open\n\
         step --until @b.wifi connected --timeout 10s\n\
         step --until @a.wifi connected --timeout 10s\n\
         get network\n\
         get @a.wifi\n\
         get @b.wifi\n\
         expect @b.wifi.ip 192.168.1.100\n\
         expect @a.wifi.ip 192.168.1.101\n\
         expect network contains \"dhcp b 192.168.1.100\"\n",
    );
    passes_with(
        &root,
        &[
            "; a 192.168.1.101; b 192.168.1.100\n",
            "  a.wifi connected home 192.168.1.101 -50 dBm\n",
            "  b.wifi connected home 192.168.1.100 -50 dBm\n",
        ],
    );
}

/// `step --until` waits on a board, not on the MAC it had when the step began, so it holds
/// once `b` takes a new address after its sketch changes its MAC.
#[test]
fn step_until_waits_on_a_board_whose_sketch_changes_its_mac() {
    let (_dir, root) = stock_boards(
        "esp32s3-stock-blink",
        "esp32s3-stock-macswap",
        "open\n\
         step --until @b.wifi.ip 192.168.1.101 --timeout 10s\n\
         get @b.wifi\n\
         expect @b.wifi connected\n\
         expect network contains \"dhcp b 192.168.1.100\"\n",
    );
    passes_with(&root, &["  b.wifi connected home 192.168.1.101 -50 dBm\n"]);
}

/// A board whose sketch takes the MAC of a board whose radio never starts is the station that
/// joined on it. The idle board reads disconnected, and the address is the other board's.
#[test]
fn a_board_on_an_idle_boards_mac_leaves_the_idle_board_disconnected() {
    let (_dir, root) = stock_boards(
        "esp32s3-stock-blink",
        "esp32s3-stock-macswap",
        "open\n\
         step 4s\n\
         get network\n\
         get @a.wifi\n\
         get @b.wifi\n\
         expect @a.wifi disconnected\n\
         expect network contains \"dhcp b 192.168.1.101\"\n",
    );
    passes_with(
        &root,
        &[
            "; a disconnected; b 192.168.1.101\n",
            "  a.wifi disconnected\n",
            "  b.wifi connected home 192.168.1.101 -50 dBm\n",
        ],
    );
}

/// Two boards whose sketches set one MAC are one station to the access point, as on a real
/// network: the later association takes it over. Only the board that holds it reads
/// connected, and the address is that board's alone.
#[test]
fn two_boards_on_one_mac_are_one_station_held_by_the_later_join() {
    let (_dir, root) = stock_boards(
        "esp32s3-stock-setmac",
        "esp32s3-stock-setmac",
        "open\n\
         step 3s\n\
         get network\n\
         get @a.wifi\n\
         get @b.wifi\n\
         expect @a.wifi disconnected\n\
         expect @b.wifi connected\n",
    );
    passes_with(
        &root,
        &[
            "; a disconnected; b 192.168.1.100\n",
            "  a.wifi disconnected\n",
            "  b.wifi connected home 192.168.1.100 -50 dBm\n",
        ],
    );
}

/// A board that joins on the MAC another board already joined on takes that station over. `b`
/// joins on its own MAC, then changes it to `a`'s and joins again, and `a` joins after it on
/// the same MAC, so `a` holds the station and `b` reads disconnected.
#[test]
fn a_later_join_on_a_boards_mac_takes_its_station_over() {
    let (_dir, root) = stock_boards(
        "esp32s3-stock-station",
        "esp32s3-stock-macswap",
        "open\n\
         step --until @a.wifi connected --timeout 6s\n\
         get network\n\
         expect network contains \"dhcp b 192.168.1.101\"\n\
         expect network contains \"dhcp a 192.168.1.101\"\n\
         expect @b.wifi disconnected\n",
    );
    passes_with(&root, &["; a 192.168.1.101; b disconnected\n"]);
}

/// The access point holds one station per MAC, and a station that authenticates again loses
/// its association. So when `b` authenticates on the MAC `a` joined on, `a` reads disconnected
/// from then on, even when `b` never associates. `b` runs `macswap`, which moves it onto `a`'s
/// MAC; its authentication there lands 13 to 14 ms after the `b left home` step stops, and its
/// association 25 to 26 ms after, so `b` is held in reset at 20 ms, between the two.
#[test]
fn a_board_whose_mac_another_board_authenticates_on_reads_disconnected() {
    let (_dir, root) = stock_boards(
        "esp32s3-stock-station",
        "esp32s3-stock-macswap",
        "open\n\
         press @b.sw_reset\n\
         step --until @a.wifi connected --timeout 6s\n\
         release @b.sw_reset\n\
         step --until network contains \"b left home\" --timeout 6s\n\
         step 20ms\n\
         press @b.sw_reset\n\
         step 100ms\n\
         get network\n\
         get @a.wifi.ip\n\
         expect @a.wifi disconnected\n\
         expect @b.wifi disconnected\n\
         expect no diagnostics\n",
    );
    passes_with(
        &root,
        &["; a disconnected; b disconnected\n", "  a.wifi.ip none\n"],
    );
}

/// `get network.mqtt` names each client by the board whose radio connected it, not by the
/// board that holds its MAC now. `a` connects to the broker, then `b` takes `a`'s MAC over
/// while `a`'s client is still open, and the client is still `a`'s.
#[test]
fn an_mqtt_client_is_the_board_s_that_connected_it_after_its_mac_is_taken_over() {
    let (_dir, root) = stock_boards_on(
        r#"{ "aps": { "home": { "ssid": "orbe", "password": "orbe-password" } }, "mqtt": { "host": "mqtt.orbe.test" } }"#,
        "esp32s3-stock-mqtt",
        "esp32s3-stock-macswap",
        "open\n\
         press @b.sw_reset\n\
         step --until network contains \"mqtt a connected as esp32-mqtt\" --timeout 6s\n\
         release @b.sw_reset\n\
         step --until network contains \"dhcp b 192.168.1.100\" --timeout 6s\n\
         get network\n\
         get network.mqtt\n\
         expect @a.wifi disconnected\n",
    );
    passes_with(
        &root,
        &[
            "; a disconnected; b 192.168.1.100\n",
            "  broker mqtt.orbe.test; clients: a as esp32-mqtt; topics: none\n",
        ],
    );
}
