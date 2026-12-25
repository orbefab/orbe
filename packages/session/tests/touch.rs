//! A finger on a touch controller: `press @tp <x> <y>`, a press again to move it, and `release
//! @tp`, on the round panel of `e2e/touch/scene.jsonc`, where an ESP32-S3 prints
//! `touch f=<fingers> x=<x> y=<y>` each time the CST816's INT falls. A live session, a test file
//! and a batch run of the same touches print the same lines, and a page that joins the scene
//! learns which controller a finger on the panel's glass presses.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use orbe_engine::run_folder::render;
use orbe_engine::timestamp::Timestamp;
use orbe_session::viewer::{self, Feed};
use orbe_session::{Code, Command, Data, Files, Live, PAGE_PRESS, TOUCH_REPORT, test};
use serde_json::json;

fn project() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../e2e/touch")
}

fn command(line: &str) -> Command {
    Command::parse(line, &project()).unwrap().unwrap()
}

fn opened() -> Live {
    let mut live = Live::new("t", Files::disk());
    let reply = live.run(&command("open"));
    assert!(reply.ok(), "{}", reply.text());
    live
}

fn ok(live: &mut Live, line: &str) -> Data {
    let reply = live.run(&command(line));
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply.data
}

fn touch_lines(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.starts_with("touch "))
        .collect()
}

/// The serial text the snapshot shows now.
/// What the port the sketch prints to shows. The boot ROM prints to another.
fn serial(live: &mut Live) -> String {
    match ok(live, "snapshot") {
        Data::Snapshot(snapshot) => (snapshot.serial.iter())
            .find(|port| port.text.contains("touch "))
            .map(|port| port.text.clone())
            .unwrap_or_default(),
        other => panic!("a snapshot is {other:?}"),
    }
}

/// The app installs its INT handler after ten polls 33 ms apart, so by 600 ms it reads touches.
const SCRIPT: &str = "step 600ms
press @tp 180 90
press @tp 200 95
release @tp
step 50ms";

const PRINTED: [&str; 3] = [
    "touch f=1 x=180 y=90",
    "touch f=1 x=200 y=95",
    "touch f=0 x=200 y=95",
];

#[test]
fn a_live_touch_prints_what_a_batch_run_of_the_same_touches_prints() {
    let mut live = opened();
    let mut landed = Vec::new();
    for line in SCRIPT.lines() {
        if let Data::Touched {
            x,
            y,
            down,
            landed_ps,
            ..
        } = ok(&mut live, line)
        {
            landed.push(json!({ "t_ps": landed_ps, "x": x, "y": y, "down": down }));
        }
    }
    // Sent at once, the three reports land a report period apart, as the controller reports.
    let report = TOUCH_REPORT.as_ps();
    let at: Vec<u64> = landed.iter().map(|t| t["t_ps"].as_u64().unwrap()).collect();
    assert_eq!(
        at,
        [
            600_000_000_000,
            600_000_000_000 + report,
            600_000_000_000 + 2 * report
        ]
    );
    let shown = serial(&mut live);
    assert_eq!(touch_lines(&shown), PRINTED);

    // The same scene with the touches in its netlist, run to the same time in one batch.
    let scene = project().join("scene.jsonc");
    let netlist = orbe_scene::read(&Files::disk(), &scene).expect("the scene checks");
    let mut json: serde_json::Value = serde_json::from_str(&netlist.json).unwrap();
    json["analysis"]["transient"]["stop_ps"] = json!(650_000_000_000u64);
    let parts = json["parts"].as_array_mut().unwrap();
    let tp = parts.iter_mut().find(|part| part["name"] == "tp").unwrap();
    tp["touches"] = json!(landed);
    let bytes = serde_json::to_vec(&json).unwrap();
    let parsed =
        orbe_engine::netlist::parse_with(&bytes, &netlist.blobs).expect("the netlist parses");
    let results = orbe_engine::simulate(&parsed);
    let folder = render(
        &bytes,
        Some(&parsed),
        &results,
        Timestamp::from_unix_seconds(0),
    );
    let csv = String::from_utf8(folder.file("traces/serial.csv").unwrap().to_vec()).unwrap();
    // Rows are `t_ps,part,usart,byte`, a byte in decimal.
    let mut ports: BTreeMap<&str, String> = BTreeMap::new();
    for row in csv.lines().skip(1) {
        let mut columns = row.split(',').skip(2);
        let port = ports.entry(columns.next().unwrap()).or_default();
        port.push(char::from(columns.next().unwrap().parse::<u8>().unwrap()));
    }
    let batch = (ports.values())
        .find(|text| text.contains("touch "))
        .cloned()
        .unwrap_or_default();
    assert_eq!(touch_lines(&batch), PRINTED);
    // The snapshot shows the last lines of the same text.
    let shown: Vec<&str> = shown.lines().collect();
    let batch: Vec<&str> = batch.lines().collect();
    assert_eq!(batch[batch.len() - shown.len()..], shown[..]);
}

#[test]
fn a_test_file_touches_at_the_times_its_script_reaches() {
    let root = project();
    let script = format!(
        "open\n{SCRIPT}\n{}",
        PRINTED
            .map(|line| format!("expect serial contains \"{line}\""))
            .join("\n")
    );
    let report = test::run(
        Files::disk(),
        &root.join("tests/touch.test"),
        &script,
        &root,
    );
    let lines: Vec<String> = report.lines.iter().map(|line| line.reply.text()).collect();
    assert!(report.passed(), "{}", lines.join("\n"));
    assert!(
        lines
            .iter()
            .any(|line| line == "touched tp at (200, 95) at t=610ms"),
        "{lines:?}"
    );
}

#[test]
fn a_touch_needs_a_point_a_controller_and_a_finger_to_lift() {
    let mut live = opened();
    let refused = |live: &mut Live, line: &str| {
        let reply = live.run(&command(line));
        let error = reply.error.expect(line);
        (error.code, error.message)
    };
    assert_eq!(
        refused(&mut live, "press @tp"),
        (
            Code::Usage,
            "`tp` is a touch controller, which a finger presses at a point".into()
        )
    );
    assert_eq!(
        refused(&mut live, "press @lcd 1 2"),
        (
            Code::NotSettable,
            "`lcd` is not a touch controller, so it takes no point".into()
        )
    );
    assert_eq!(
        refused(&mut live, "release @tp"),
        (Code::NoChange, "no finger is on `tp`".into())
    );
    assert_eq!(refused(&mut live, "press @tp 4096 0").0, Code::Value);
    ok(&mut live, "press @tp 0 4095");
    ok(&mut live, "release @tp");
}

#[test]
fn a_page_learns_which_controller_the_glass_takes_and_presses_it_by_point() {
    let mut live = opened();
    let scene = live.scene().unwrap();
    assert_eq!(scene["channels"]["screens"], json!(["@lcd"]));
    assert_eq!(scene["channels"]["touch"], json!(["@tp"]));
    let mut feed = Feed::default();
    feed.join(&live);
    let (reply, message) = viewer::answer(
        &mut live,
        r#"{"id": 5, "cmd": "press", "ref": "@tp", "x": 180, "y": 90}"#,
    );
    assert!(reply.ok(), "{}", reply.text());
    assert_eq!(
        message["reply"]["data"],
        json!({ "refs": ["tp"], "x": 180, "y": 90, "down": true, "landed_ms": 1e-9 })
    );
    let (reply, message) =
        viewer::answer(&mut live, r#"{"id": 6, "cmd": "release", "ref": "@tp"}"#);
    assert!(reply.ok(), "{}", reply.text());
    assert_eq!(message["reply"]["data"]["down"], false);
    assert_eq!(
        message["reply"]["data"]["landed_ms"],
        orbe_session::ms_value(PAGE_PRESS.as_ps())
    );
    // The next finger waits its turn, and then moves with no wait but the report's.
    for (x, landed) in [(90, 160), (91, 170)] {
        let press = json!({ "id": 7, "cmd": "press", "ref": "@tp", "x": x, "y": 90 });
        let (_, message) = viewer::answer(&mut live, &press.to_string());
        assert_eq!(message["reply"]["data"]["landed_ms"], f64::from(landed));
    }
}

/// Copies the folder `from` into `to`, files and folders alike.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if path.is_dir() {
            copy_tree(&path, &to.join(entry.file_name()));
        } else {
            std::fs::copy(&path, to.join(entry.file_name())).unwrap();
        }
    }
}

#[test]
fn a_round_glass_shows_the_rows_get_prints_for_it() {
    // Pixels off the round glass print as spaces, so its rows end in spaces a saved file drops.
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    copy_tree(&project(), root);
    let mut live = Live::new("t", Files::disk());
    let line = |text: &str| Command::parse(text, root).unwrap().unwrap();
    assert!(live.run(&line("open")).ok());
    assert!(live.run(&line("step 10ms")).ok());
    let got = live.run(&line("get @lcd")).text_with(&orbe_session::Show {
        edges: None,
        art: true,
    });
    let got = got.as_str();
    let rows: Vec<&str> = got.lines().skip(1).collect();
    assert_eq!(rows.len(), 360);
    assert!(rows[0].ends_with(' ') && rows[180].contains('.'), "{got}");
    let saved: String = rows
        .iter()
        .map(|row| format!("{}\n", row.trim_end()))
        .collect();
    std::fs::create_dir_all(root.join("tests")).unwrap();
    std::fs::write(root.join("tests/glass.screen"), saved).unwrap();
    let report = test::run(
        Files::disk(),
        &root.join("tests/glass.test"),
        "open\nstep 10ms\nexpect @lcd.screen shows tests/glass.screen",
        root,
    );
    let lines: Vec<String> = report.lines.iter().map(|line| line.reply.text()).collect();
    assert!(report.passed(), "{}", lines.join("\n"));
}
