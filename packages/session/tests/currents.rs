//! The current in each wire, strip and leg, as a viewer that asks for it gets it, in circuits
//! whose currents one can work out.

use std::path::Path;

use orbe_session::viewer::{self, Feed, Hands};
use orbe_session::{Command, Files, Live, Reply};
use serde_json::{Value, json};

use crate::undriven_gate::files_of;

/// 5 V across 1 kohm and 1.5 kohm on a breadboard: 2 mA everywhere.
const DIVIDER: &str = r#"{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-400" },
    "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
    "r1": { "type": "resistor-axial", "resistance": "1k" },
    "r2": { "type": "resistor-axial", "resistance": "1.5k" }
  },
  "layout": {
    "bb": { "at": [0, 0, 0] },
    "v1": { "at": [-60, 0, 0] },
    "r1": { "on": { "a": "bb.a1" } },
    "r2": { "on": { "a": "bb.b5" } }
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.center", "bb.c1"],
    ["v1.sleeve", "bb.c9"]
  ]
}"#;

/// 5 V through 220 ohm and an LED, with `led1` placed as `LED` says.
const LAMP: &str = r#"{
  "format": 4,
  "parts": {
    "bb": { "type": "breadboard-400" },
    "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
    "r1": { "type": "resistor-axial", "resistance": "220" },
    "led1": { "type": "led-5mm" }
  },
  "layout": {
    "bb": { "at": [0, 0, 0] },
    "v1": { "at": [-60, 0, 0] },
    "r1": { "on": { "a": "bb.a1" } },
    "led1": LED
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.center", "bb.c1"],
    ["v1.sleeve", "bb.e6"]
  ]
}"#;

/// A motor on 3 V, switched on its low side by a button, with a diode across it.
const MOTOR: &str = r#"{
  "format": 4,
  "parts": {
    "v1": { "type": "barrel-jack-dc21", "voltage": 3 },
    "motor": { "type": "dc-motor-rf300fa" },
    "d1": { "type": "diode-1n4007" },
    "btn1": { "type": "tactile-switch-6mm", "bounce": null }
  },
  "layout": {
    "v1": { "at": [0, 0, 0] },
    "motor": { "at": [40, 0, 0] },
    "d1": { "at": [80, 0, 0] },
    "btn1": { "at": [120, 0, 0] }
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.center", "motor.+"],
    ["motor.-", "btn1.a"],
    ["btn1.b", "v1.sleeve"],
    ["motor.-", "d1.anode"],
    ["d1.cathode", "motor.+"]
  ]
}"#;

const ON: &str = r#"{"id": 1, "cmd": "currents", "on": true}"#;
const OFF: &str = r#"{"id": 2, "cmd": "currents", "on": false}"#;

/// A session with one viewer that shows the currents.
struct Shown {
    live: Live,
    feed: Feed,
    links: Vec<Value>,
    /// The newest currents: the reply's, then each frame's.
    now: Value,
}

impl Shown {
    fn open(files: Files, dir: &Path) -> Shown {
        let mut live = opened(files, dir);
        let mut feed = Feed::default();
        feed.join(&live);
        let (reply, message) = viewer::answer(&mut live, ON);
        assert!(reply.ok(), "{}", reply.text());
        feed.after(&live, &reply);
        let currents = &message["currents"];
        Shown {
            links: currents["links"].as_array().unwrap().clone(),
            now: currents["now"].clone(),
            live,
            feed,
        }
    }

    fn scene(text: &str) -> Shown {
        Shown::open(files_of(text), Path::new("proj"))
    }

    fn block(id: &str) -> Shown {
        let blocks = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../blocks");
        Shown::open(Files::disk(), &blocks.join(id))
    }

    fn run(&mut self, line: &str) {
        let reply = run(&mut self.live, line);
        for frame in self.feed.after(&self.live, &reply) {
            if let Some(currents) = frame.get("currents") {
                self.now = currents.clone();
            }
        }
    }

    fn link(&self, from: &str, to: &str) -> usize {
        let ends = json!([from, to]);
        (self.links.iter().position(|link| link["ends"] == ends))
            .unwrap_or_else(|| panic!("no link from {from} to {to} in {:?}", self.links))
    }

    /// Ampere, on average since the frame before. `None` where it is not known.
    fn mean(&self, from: &str, to: &str) -> Option<f64> {
        self.now["mean"][self.link(from, to)].as_f64()
    }

    fn rms(&self, from: &str, to: &str) -> f64 {
        self.now["rms"][self.link(from, to)].as_f64().unwrap()
    }

    /// Volt at `pin`, as `orbe get` reads it.
    fn volts(&mut self, pin: &str) -> f64 {
        let got = run(&mut self.live, &format!("get {pin}")).json();
        let volts = &got["data"]["value"]["v"];
        volts.as_f64().unwrap_or_else(|| panic!("{pin}: {got}"))
    }
}

fn opened(files: Files, dir: &Path) -> Live {
    let mut live = Live::new("t", files);
    let open = Command::parse("open", dir).unwrap().unwrap();
    let reply = live.run(&open);
    assert!(reply.ok(), "{}", reply.text());
    live
}

fn run(live: &mut Live, line: &str) -> Reply {
    let command = Command::parse(line, Path::new("")).unwrap().unwrap();
    let reply = live.run(&command);
    assert!(reply.ok(), "{line}: {}", reply.text());
    reply
}

#[track_caller]
fn near(got: Option<f64>, want: f64) {
    let got = got.expect("a known current");
    assert!(
        (got - want).abs() <= 2e-3 * want.abs(),
        "{got} is not {want}"
    );
}

#[test]
fn a_divider_carries_one_current_through_every_wire_strip_and_leg() {
    let mut shown = Shown::scene(DIVIDER);
    let path = [
        ("@v1.center", "@bb.c1", 2e-3),
        ("@v1.sleeve", "@bb.c9", -2e-3),
        ("@v1.center", "@v1", -2e-3),
        ("@v1.sleeve", "@v1", 2e-3),
        ("@bb.a1", "@r1", 2e-3),
        ("@bb.a5", "@r1", -2e-3),
        ("@bb.b5", "@r2", 2e-3),
        ("@bb.b9", "@r2", -2e-3),
        ("@bb.a1", "@bb.c1", -2e-3),
        ("@bb.a5", "@bb.b5", 2e-3),
        ("@bb.b9", "@bb.c9", 2e-3),
    ];
    // The reply holds the present current, before any time passes.
    assert_eq!(shown.now["over_ps"], 0);
    for _ in 0..2 {
        for &(from, to, amps) in &path {
            near(shown.mean(from, to), amps);
        }
        shown.run("step 3ms");
        assert!(shown.now["over_ps"].as_u64().unwrap() > 0);
    }
    assert_eq!(shown.links.len(), path.len());
    // A wire is the one the scene draws, and everything else says where it runs.
    let scene = shown.live.scene().unwrap();
    for link in &shown.links {
        match link["kind"].as_str() {
            Some("wire") => {
                let wire = &scene["built"]["wires"][link["wire"].as_u64().unwrap() as usize];
                let between: Vec<String> = (wire["between"].as_array().unwrap().iter())
                    .map(|end| format!("@{}", end.as_str().unwrap()))
                    .collect();
                assert_eq!(json!(between), link["ends"]);
            }
            _ => assert!(link["points"].as_array().unwrap().len() >= 2, "{link}"),
        }
    }
}

/// A second divider that shares nothing with the first has a ground of its own, and each supply
/// takes back what it gave.
#[test]
fn two_circuits_apart_each_carry_their_own_current() {
    let second = r#""v2": { "type": "barrel-jack-dc21", "voltage": 3 },
    "r3": { "type": "resistor-axial", "resistance": "1k" },
    "v1": {"#;
    let scene = (DIVIDER.replacen("\"v1\": {", second, 1))
        .replacen(
            "\"v1\": { \"at\"",
            "\"v2\": { \"at\": [-60, 60, 0] }, \"r3\": { \"at\": [0, 60, 0] }, \"v1\": { \"at\"",
            1,
        )
        .replace(
            "\"wires\": [",
            "\"wires\": [[\"v2.center\", \"r3.a\"], [\"v2.sleeve\", \"r3.b\"],",
        );
    let mut shown = Shown::scene(&scene);
    shown.run("step 3ms");
    near(shown.mean("@v1.sleeve", "@bb.c9"), -2e-3);
    near(shown.mean("@v1.sleeve", "@v1"), 2e-3);
    near(shown.mean("@v2.center", "@r3.a"), 3e-3);
    near(shown.mean("@v2.sleeve", "@r3.b"), -3e-3);
    near(shown.mean("@v2.sleeve", "@v2"), 3e-3);
}

#[test]
fn an_led_carries_what_its_resistor_lets_through() {
    // Its anode shares column 5 with r1, and its cathode column 6 with the ground wire.
    let mut shown = Shown::scene(&LAMP.replace("LED", r#"{ "on": { "anode": "bb.b5" } }"#));
    shown.run("step 1ms");
    let amps = (5.0 - shown.volts("@led1.anode")) / 220.0;
    assert!((0.010..0.016).contains(&amps), "{amps}");
    near(shown.mean("@bb.b5", "@led1"), amps);
    near(shown.mean("@bb.b6", "@led1"), -amps);
    near(shown.mean("@v1.center", "@bb.c1"), amps);
}

#[test]
fn the_current_passes_the_feet_of_a_bypassed_led() {
    // Both its legs stand in column 5, whose metal joins them.
    let led = r#"{ "on": { "anode": "bb.b5" }, "rotate": [0, 0, 90] }"#;
    let scene = LAMP.replace("LED", led).replace("bb.e6", "bb.e5");
    let mut shown = Shown::scene(&scene);
    shown.run("step 1ms");
    let amps = 5.0 / 220.0;
    near(shown.mean("@v1.center", "@bb.c1"), amps);
    let mut legs = 0;
    for (k, link) in shown.links.iter().enumerate() {
        let on = |end: &str| link["ends"][1] == end;
        if on("@led1") {
            legs += 1;
            assert_eq!(shown.now["mean"][k], 0.0, "{link}");
        } else if link["kind"] == "strip" && link["ends"][0].as_str().unwrap().ends_with('5') {
            near(shown.now["mean"][k].as_f64(), amps);
        }
    }
    assert_eq!(legs, 2);
}

#[test]
fn a_motor_s_current_goes_round_through_its_diode_when_the_switch_opens() {
    let mut shown = Shown::scene(MOTOR);
    shown.run("step 1ms");
    assert!(shown.mean("@motor.-", "@motor").unwrap().abs() < 1e-5);
    shown.run("press @btn1");
    shown.run("step 400ms");
    shown.run("step 20ms");
    // The motor's sheet gives 22 mA at 3 V with no load.
    let supply = ("@v1.center", "@motor.+");
    near(shown.mean(supply.0, supply.1), 0.022);
    near(shown.mean("@motor.-", "@btn1.a"), 0.022);
    near(shown.mean("@motor.-", "@motor"), -0.022);
    assert!(shown.mean("@motor.-", "@d1.anode").unwrap().abs() < 1e-5);
    // The first step's mean still holds some time before the release.
    shown.run("release @btn1");
    shown.run("step 1us");
    shown.run("step 3us");
    let round = shown.mean("@motor.+", "@motor").unwrap();
    assert!(round > 5e-3, "{round}");
    near(shown.mean("@motor.-", "@d1.anode"), round);
    near(shown.mean("@d1.cathode", "@motor.+"), round);
    assert!(shown.mean(supply.0, supply.1).unwrap().abs() < 1e-3 * round);
}

/// Pin 9 of a Nano dims an LED at 490 Hz. The sketch starts 65 ms in, and in its 25th
/// step of 30 ms it writes 120 of 255. So a mean over ten periods is that share of the current while the pin is high, and the
/// mean square is that share of its square.
#[test]
fn a_dimmed_led_s_wire_carries_its_duty_of_the_whole_current() {
    let mut shown = Shown::block("nano-led-fade");
    shown.run("step 789ms");
    shown.run("step 20.4ms");
    let wire = ("@bb.j4", "@bb.j20");
    let (mean, rms) = (
        shown.mean(wire.0, wire.1).unwrap(),
        shown.rms(wire.0, wire.1),
    );
    let (duty, on) = (mean * mean / (rms * rms), rms * rms / mean);
    assert!((duty - 120.0 / 255.0).abs() < 5e-3, "{duty}");
    // 5 V less the LED's 1.9 V and the pin's own drop, over 220 ohm.
    assert!((0.011..0.0142).contains(&on), "{on}");
    near(shown.mean("@bb.h24", "@led1"), mean);
}

#[test]
fn a_wire_in_a_loop_and_a_bus_that_passes_whole_bytes_have_no_number() {
    let second = "[\"v1.sleeve\", \"bb.c9\"],\n    [\"v1.sleeve\", \"bb.d9\"]";
    let scene = DIVIDER.replace("[\"v1.sleeve\", \"bb.c9\"]", second);
    let shown = Shown::scene(&scene);
    for hole in ["@bb.c9", "@bb.d9"] {
        assert_eq!(shown.mean("@v1.sleeve", hole), None);
        let link = &shown.links[shown.link("@v1.sleeve", hole)];
        assert_eq!(link["splits"], true);
    }
    // What the two wires share is known where it is whole.
    near(shown.mean("@v1.sleeve", "@v1"), 2e-3);
    near(shown.mean("@v1.center", "@bb.c1"), 2e-3);

    // SCL and SDA, then DIN, CLK and CS.
    for (block, sent, lines) in [
        ("nano-oled", "step 300ms", 2),
        ("nano-lcd-st7789", "step 700ms", 3),
    ] {
        let mut shown = Shown::block(block);
        shown.run(sent);
        let unknown: Vec<&Value> = (shown
            .links
            .iter()
            .zip(shown.now["mean"].as_array().unwrap()))
        .filter(|(link, mean)| link["kind"] == "wire" && mean.is_null())
        .map(|(link, _)| link)
        .collect();
        assert_eq!(unknown.len(), lines, "{block}: {unknown:?}");
        assert!(unknown.iter().all(|link| link.get("splits").is_none()));
    }
}

#[test]
fn a_session_reads_the_currents_only_while_a_viewer_shows_them() {
    let mut live = opened(files_of(DIVIDER), Path::new("proj"));
    let (mut feed, mut hands) = (Feed::default(), Hands::default());
    let scene = live.scene().unwrap().to_string();
    assert!(!scene.contains("\"currents\""));
    let mut frame = |live: &mut Live| {
        let reply = run(live, "step 20ms");
        let frames = feed.after(live, &reply);
        frames.last().unwrap().get("currents").is_some()
    };
    assert!(!frame(&mut live));
    let (reply, message) = hands.answer(&mut live, 1, ON);
    assert!(reply.ok());
    assert_eq!(message["id"], 1);
    assert!(frame(&mut live) && frame(&mut live));
    // A second viewer has its own switch, and joining moves nothing of the first's.
    let (_, joined) = hands.answer(&mut live, 2, ON);
    assert_eq!(joined["currents"], message["currents"]);
    let (_, off) = hands.answer(&mut live, 1, OFF);
    assert!(off.get("currents").is_none());
    assert!(frame(&mut live));
    assert!(hands.left(&mut live, 2).is_empty());
    assert!(!frame(&mut live));
    // The next scene starts with them off.
    hands.answer(&mut live, 3, ON);
    let open = Command::parse("open", Path::new("proj")).unwrap().unwrap();
    let reply = live.run(&open);
    hands.ran(&open, &reply);
    assert!(!frame(&mut live));
}

/// The last viewer that shows them leaves and another turns them on, with no frame between: its
/// first mean holds nothing of what the first viewer followed.
#[test]
fn currents_that_begin_again_hold_nothing_from_before() {
    let mut live = opened(files_of(DIVIDER), Path::new("proj"));
    let (mut feed, mut hands) = (Feed::default(), Hands::default());
    hands.answer(&mut live, 1, ON);
    let reply = run(&mut live, "step 20ms");
    feed.after(&live, &reply);
    hands.left(&mut live, 1);
    let (_, message) = hands.answer(&mut live, 2, ON);
    let reply = run(&mut live, "step 20ms");
    let frames = feed.after(&live, &reply);
    let currents = &frames.last().unwrap()["currents"];
    let before = message["currents"]["now"]["mean"].as_array().unwrap();
    let after = currents["mean"].as_array().unwrap();
    assert_eq!(before.len(), after.len());
    for (before, after) in before.iter().zip(after) {
        near(after.as_f64(), before.as_f64().unwrap());
    }
}
