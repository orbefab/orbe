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

/// Parts whose pins share a net, each on 5 V with a wire of its own to each pin.
const SHARED: &str = r#"{
  "format": 4,
  "parts": {
    "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
    "relay": { "type": "relay-srd-05vdc-sl-c" },
    "r1": { "type": "resistor-axial", "resistance": "1k" },
    "shift": { "type": "hc595-dip16" },
    "r2": { "type": "resistor-axial", "resistance": "1k" },
    "pot": { "type": "potentiometer-wh148", "resistance": "10k", "position": 0.4 },
    "q1": { "type": "npn-2n2222-to92" },
    "r3": { "type": "resistor-axial", "resistance": "1k" }
  },
  "layout": {
    "v1": { "at": [0, 0, 0] },
    "relay": { "at": [40, 0, 0] },
    "r1": { "at": [80, 0, 0] },
    "shift": { "at": [120, 0, 0] },
    "r2": { "at": [160, 0, 0] },
    "pot": { "at": [200, 0, 0] },
    "q1": { "at": [240, 0, 0] },
    "r3": { "at": [280, 0, 0] }
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.center", "relay.coil_a"], ["v1.center", "relay.COM"], ["relay.coil_b", "v1.sleeve"],
    ["relay.NO", "r1.a"], ["r1.b", "v1.sleeve"],
    ["v1.center", "shift.VCC"], ["v1.center", "shift.SRCLR"], ["v1.center", "r2.a"],
    ["r2.b", "shift.QA"], ["shift.GND", "v1.sleeve"], ["shift.OE", "v1.sleeve"],
    ["shift.SER", "v1.sleeve"], ["shift.SRCLK", "v1.sleeve"], ["shift.RCLK", "v1.sleeve"],
    ["v1.center", "pot.a"], ["pot.a", "pot.wiper"], ["pot.b", "v1.sleeve"],
    ["v1.center", "r3.a"], ["r3.b", "q1.base"], ["r3.b", "q1.collector"],
    ["q1.emitter", "v1.sleeve"]
  ]
}"#;

/// Each pin of one net has a current of its own where the part's paths tell them apart, and none
/// where they do not.
#[test]
fn pins_of_one_net_do_not_share_one_number() {
    let mut shown = Shown::scene(SHARED);
    shown.run("step 30ms");
    shown.run("step 5ms");
    // The relay's coil is 70 ohm and its contact 0.1 ohm.
    let (coil, load) = (5.0 / 70.0, 5.0 / 1000.1);
    for (pin, amps) in [("@relay.coil_a", coil), ("@relay.COM", load)] {
        near(shown.mean("@v1.center", pin), amps);
        near(shown.mean(pin, "@relay"), amps);
    }
    // QA rests low, so its 5 V through r2 leaves at GND alone.
    let sunk = (5.0 - shown.volts("@shift.QA")) / 1000.0;
    assert!(sunk > 4.5e-3, "{sunk}");
    near(shown.mean("@shift.QA", "@shift"), sunk);
    near(shown.mean("@shift.GND", "@shift"), -sunk);
    for pin in ["SRCLR", "OE", "SER", "SRCLK", "RCLK"] {
        let pin = format!("@shift.{pin}");
        assert_eq!(shown.mean(&pin, "@shift"), Some(0.0), "{pin}");
    }
    // The wire over the pot's first 4 kohm carries it all.
    let turned = 5.0 / 6000.0;
    near(shown.mean("@pot.a", "@pot.wiper"), turned);
    near(shown.mean("@pot.wiper", "@pot"), turned);
    assert_eq!(shown.mean("@pot.a", "@pot"), Some(0.0));
    // A transistor's base and collector on one net: only the two together are known.
    for pin in ["@q1.base", "@q1.collector"] {
        assert_eq!(shown.mean("@r3.b", pin), None);
        assert_eq!(shown.mean(pin, "@q1"), None);
    }
    let through = (5.0 - shown.volts("@q1.base")) / 1000.0;
    near(shown.mean("@q1.emitter", "@q1"), -through);
}

/// `r1` stands in the breadboard, and a jumper from its own pin feeds a third resistor beside
/// the second.
#[test]
fn a_leg_and_a_jumper_at_one_pin_each_have_their_own_current() {
    let scene = (DIVIDER.replace(
        "\"r2\": { \"type\"",
        "\"r3\": { \"type\": \"resistor-axial\", \"resistance\": \"3k\" }, \"r2\": { \"type\"",
    ))
    .replace(
        "\"r2\": { \"on\"",
        "\"r3\": { \"at\": [0, 60, 0] }, \"r2\": { \"on\"",
    )
    .replace(
        "\"wires\": [",
        "\"wires\": [[\"r1.b\", \"r3.a\"], [\"r3.b\", \"v1.sleeve\"],",
    );
    let mut shown = Shown::scene(&scene);
    shown.run("step 3ms");
    // 1.5 kohm beside 3 kohm is 1 kohm, so 2.5 V stand across each.
    near(shown.mean("@bb.a5", "@bb.b5"), 2.5 / 1500.0);
    near(shown.mean("@bb.a5", "@r1"), -2.5 / 1500.0);
    near(shown.mean("@r1.b", "@r3.a"), 2.5 / 3000.0);
    near(shown.mean("@r1.b", "@r1"), -2.5 / 3000.0);
    near(shown.mean("@bb.a1", "@r1"), 2.5e-3);
}

/// Both ends of the coil and the contact on one net: the contact's current is known, so the
/// coil's two pins take none of it.
#[test]
fn pins_with_no_number_do_not_take_what_a_known_one_beside_them_does() {
    let scene = r#"{
      "format": 4,
      "parts": {
        "bb": { "type": "breadboard-400" },
        "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
        "relay": { "type": "relay-srd-05vdc-sl-c" },
        "r1": { "type": "resistor-axial", "resistance": "1k" },
        "r2": { "type": "resistor-axial", "resistance": "1k" },
        "r3": { "type": "resistor-axial", "resistance": "1k" }
      },
      "layout": {
        "bb": { "at": [0, 0, 0] },
        "v1": { "at": [-60, 0, 0] },
        "relay": { "at": [40, 60, 0] },
        "r1": { "at": [80, 60, 0] },
        "r2": { "at": [120, 60, 0] },
        "r3": { "at": [160, 60, 0] }
      },
      "ground": "v1.sleeve",
      "wires": [
        ["v1.center", "bb.a1"], ["bb.b1", "relay.coil_a"], ["bb.c1", "relay.coil_b"],
        ["bb.d1", "relay.COM"], ["relay.NC", "r1.a"], ["r1.b", "v1.sleeve"],
        ["v1.center", "r2.a"], ["r2.b", "v1.sleeve"], ["v1.center", "r3.a"], ["r3.b", "v1.sleeve"]
      ]
    }"#;
    let mut shown = Shown::scene(scene);
    shown.run("step 10ms");
    let load = 5.0 / 1000.1;
    near(shown.mean("@v1.center", "@bb.a1"), load);
    near(shown.mean("@bb.d1", "@relay.COM"), load);
    near(shown.mean("@relay.COM", "@relay"), load);
    near(shown.mean("@relay.NC", "@relay"), -load);
    assert_eq!(shown.mean("@bb.b1", "@relay.coil_a"), None);
}

/// A slide switch puts its load on 5 V or on 5 V behind a resistor. A second one has its middle
/// leg and leg 1 on one net.
const SLIDES: &str = r#"{
  "format": 4,
  "parts": {
    "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
    "sw1": { "type": "slide-switch-ss12d00" },
    "r1": { "type": "resistor-axial", "resistance": "1k" },
    "r2": { "type": "resistor-axial", "resistance": "1k" },
    "sw2": { "type": "slide-switch-ss12d00" },
    "r3": { "type": "resistor-axial", "resistance": "1k" }
  },
  "layout": {
    "v1": { "at": [0, 0, 0] },
    "sw1": { "at": [40, 0, 0] },
    "r1": { "at": [80, 0, 0] },
    "r2": { "at": [120, 0, 0] },
    "sw2": { "at": [160, 0, 0] },
    "r3": { "at": [200, 0, 0] }
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.center", "sw1.1"], ["v1.center", "r1.a"], ["r1.b", "sw1.3"],
    ["sw1.2", "r2.a"], ["r2.b", "v1.sleeve"],
    ["v1.center", "sw2.1"], ["v1.center", "sw2.2"], ["sw2.3", "r3.a"], ["r3.b", "v1.sleeve"]
  ]
}"#;

#[test]
fn a_slide_switch_carries_its_current_through_the_leg_it_joins() {
    let mut shown = Shown::scene(SLIDES);
    for (position, first, last) in [(1, 5e-3, 0.0), (3, 0.0, 2.5e-3), (1, 5e-3, 0.0)] {
        shown.run(&format!("set @sw1.position {position}"));
        shown.run(&format!("set @sw2.position {position}"));
        // Past the move and its bounce.
        shown.run("step 10ms");
        shown.run("step 5ms");
        // An open contact leaks through 100 Mohm.
        let at = |pin: &str, want: f64| {
            let part = pin.split('.').next().unwrap();
            let got = shown.mean(pin, part).unwrap_or_else(|| panic!("{pin}"));
            assert!((got - want).abs() < 5e-6, "{pin} on {position}: {got}");
            got
        };
        let one = at("@sw1.1", first) + at("@sw1.3", last) + at("@sw1.2", -first - last);
        let through = if position == 3 { 5e-3 } else { 0.0 };
        let two = at("@sw2.1", 0.0) + at("@sw2.2", through) + at("@sw2.3", -through);
        // Each number has four digits.
        assert!(one.abs() < 3e-6 && two.abs() < 3e-6, "{one} and {two}");
    }
}

/// Two modules whose supply is the wrong way round behind one resistor, and a MOSFET that is off
/// with its source above its drain.
const BACKWARDS: &str = r#"{
  "format": 4,
  "parts": {
    "v1": { "type": "barrel-jack-dc21", "voltage": 5 },
    "r1": { "type": "resistor-axial", "resistance": "470" },
    "m1": { "type": "gy-bmp280" },
    "m2": { "type": "gy-bmp280" },
    "r2": { "type": "resistor-axial", "resistance": "1k" },
    "q1": { "type": "nmos-irlz44n-to220" },
    "r3": { "type": "resistor-axial", "resistance": "10k" }
  },
  "layout": {
    "v1": { "at": [0, 0, 0] },
    "r1": { "at": [40, 0, 0] },
    "m1": { "at": [80, 0, 0] },
    "m2": { "at": [120, 0, 0] },
    "r2": { "at": [160, 0, 0] },
    "q1": { "at": [200, 0, 0] },
    "r3": { "at": [240, 0, 0] }
  },
  "ground": "v1.sleeve",
  "wires": [
    ["v1.center", "r1.a"], ["r1.b", "m1.GND"], ["m1.GND", "m2.GND"],
    ["m1.VCC", "v1.sleeve"], ["m2.VCC", "v1.sleeve"],
    ["v1.center", "r2.a"], ["r2.b", "q1.source"], ["q1.source", "r3.a"],
    ["r3.b", "q1.gate"], ["q1.drain", "v1.sleeve"]
  ]
}"#;

/// The diode in a chip and the one in a MOSFET each carry their current in at one pin and out at
/// the other.
#[test]
fn a_diode_inside_a_part_carries_its_current_through_its_pins() {
    let mut shown = Shown::scene(BACKWARDS);
    shown.run("step 20ms");
    shown.run("step 5ms");
    let through = (5.0 - shown.volts("@m1.GND")) / 470.0;
    assert!((0.005..0.0100).contains(&through), "{through}");
    near(shown.mean("@r1.b", "@m1.GND"), through);
    near(shown.mean("@m1.GND", "@m2.GND"), through / 2.0);
    for module in ["m1", "m2"] {
        let part = format!("@{module}");
        near(shown.mean(&format!("{part}.GND"), &part), through / 2.0);
        near(shown.mean(&format!("{part}.VCC"), &part), -through / 2.0);
        near(
            shown.mean(&format!("{part}.VCC"), "@v1.sleeve"),
            through / 2.0,
        );
    }
    let body = (5.0 - shown.volts("@q1.source")) / 1000.0;
    assert!((0.003..0.0045).contains(&body), "{body}");
    near(shown.mean("@r2.b", "@q1.source"), body);
    near(shown.mean("@q1.source", "@q1"), body);
    near(shown.mean("@q1.drain", "@q1"), -body);
    near(shown.mean("@v1.sleeve", "@v1"), through + body);
}

#[test]
fn a_relay_module_s_supply_and_contact_each_have_their_own_current() {
    let devkitc = [
        "step --until network.mqtt state/relay off --timeout 10s",
        "set network.mqtt.publish cmd/relay on",
        "step --until network.mqtt state/relay on --timeout 1s",
        "step 50ms",
    ];
    for (block, lines) in [
        ("nano-relay-led", &["step 350ms"][..]),
        ("devkitc-wifi-mqtt-relay", &devkitc),
        ("esp32-wifi-mqtt-relay", &devkitc),
    ] {
        let mut shown = Shown::block(block);
        for line in lines {
            shown.run(line);
        }
        shown.run("step 50ms");
        let at = |pin: &str| shown.mean(&format!("@relay.{pin}"), "@relay").unwrap();
        let [vcc, com, no, input, gnd] = ["VCC", "COM", "NO", "IN", "GND"].map(at);
        // The closed contact lights an LED, and the coil's 70 ohm is behind VCC.
        assert!((0.010..0.016).contains(&com), "{block}: COM {com}");
        assert!((0.065..0.080).contains(&vcc), "{block}: VCC {vcc}");
        // Each number has four digits.
        assert!((com + no).abs() < 2e-5, "{block}: {com} and {no}");
        assert!(
            (vcc + input + gnd).abs() < 2e-5,
            "{block}: {vcc}, {input} and {gnd}"
        );
    }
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

    // SCL and SDA, then DIN, CS and the two jumpers that take CLK past the Nano.
    for (block, sent, lines) in [
        ("nano-oled", "step 300ms", 2),
        ("nano-lcd-st7789", "step 700ms", 4),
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

    // Colours go from pixel to pixel whole, through resistors in series too, so no wire between
    // two pixels has a number, before the first frame or after.
    let mut shown =
        Shown::scene(&PIXELS.replace("LAST", r#"["r1.b", "r2.a"], ["r2.b", "p3.DIN"]"#));
    for step in ["step 1ms", "step 100ms", "step 20ms"] {
        shown.run(step);
        for (from, to) in [
            ("@p1.DOUT", "@p2.DIN"),
            ("@p2.DOUT", "@r1.a"),
            ("@r1.b", "@r2.a"),
            ("@r2.b", "@p3.DIN"),
        ] {
            assert_eq!(shown.mean(from, to), None, "{from} to {to} after {step}");
        }
    }
    assert!(shown.mean("@nano.D6", "@p1.DIN").is_some());
    for pixel in ["@p1.VDD", "@p2.VDD", "@p3.VDD"] {
        assert!(shown.mean("@nano.5V", pixel).unwrap() > 5e-3);
    }

    // A resistor from the last line to ground or to 5 V keeps the lines on their edges, so each
    // wire has its number. The first frame comes in the second step.
    for (end, taken) in [("nano.GND", 1e-6..1e-3), ("nano.5V", -5e-4..-4e-4)] {
        let last = r#"["r1.b", "p3.DIN"], ["p3.DIN", "r2.a"], ["r2.b", "END"]"#;
        let mut shown = Shown::scene(&PIXELS.replace("LAST", &last.replace("END", end)));
        shown.run("step 60ms");
        shown.run("step 20ms");
        assert_eq!(shown.mean("@p1.DOUT", "@p2.DIN"), Some(0.0));
        for (from, to) in [
            ("@p2.DOUT", "@r1.a"),
            ("@r1.b", "@p3.DIN"),
            ("@p3.DIN", "@r2.a"),
            ("@r2.b", &format!("@{end}")),
        ] {
            let mean = shown.mean(from, to).expect("a known current");
            assert!(taken.contains(&mean), "{from} to {to}: {mean}");
        }
    }
}

/// Three pixels on a Nano, the last behind 470 ohm, with 10 kohm wired as `LAST` says.
const PIXELS: &str = r#"{
  "format": 4,
  "parts": {
    "nano": { "type": "nano-board", "firmware": "build/rainbow.ino.hex" },
    "usb": { "type": "usb-cable-mini-b" },
    "p1": { "type": "ws2812b-5050" },
    "p2": { "type": "ws2812b-5050" },
    "p3": { "type": "ws2812b-5050" },
    "r1": { "type": "resistor-axial", "resistance": "470" },
    "r2": { "type": "resistor-axial", "resistance": "10k" }
  },
  "layout": {
    "nano": { "at": [0, 0, 0] },
    "usb": { "mate": "nano.usb" },
    "p1": { "at": [90, 0, 0] },
    "p2": { "at": [110, 0, 0] },
    "p3": { "at": [130, 0, 0] },
    "r1": { "at": [150, 0, 0] },
    "r2": { "at": [180, 0, 0] }
  },
  "ground": "nano.GND",
  "wires": [
    ["nano.5V", "p1.VDD"], ["nano.5V", "p2.VDD"], ["nano.5V", "p3.VDD"],
    ["nano.GND", "p1.VSS"], ["nano.GND", "p2.VSS"], ["nano.GND", "p3.VSS"],
    ["nano.D6", "p1.DIN"], ["p1.DOUT", "p2.DIN"],
    ["p2.DOUT", "r1.a"], LAST
  ]
}"#;

/// An Uno's bus on its 3V3 pin, whose regulator nothing loads until a line goes low.
const UNLOADED: &str = r#"{
  "format": 4,
  "parts": {
    "uno": { "type": "uno-board", "firmware": "build/mpu6050.ino.hex" },
    "usb": { "type": "usb-cable-b" },
    "u1": { "type": "bmp280" },
    "r1": { "type": "resistor-axial", "resistance": "1k" },
    "r2": { "type": "resistor-axial", "resistance": "1k" }
  },
  "layout": {
    "uno": { "at": [0, 0, 0] },
    "usb": { "mate": "uno.usb" },
    "u1": { "at": [90, 0, 0] },
    "r1": { "at": [120, 0, 0] },
    "r2": { "at": [150, 0, 0] }
  },
  "ground": "uno.GND",
  "wires": [
    ["uno.3V3", "u1.VDD"], ["uno.3V3", "u1.VDDIO"], ["uno.3V3", "u1.CSB"],
    ["uno.GND", "u1.GND"], ["uno.GND", "u1.SDO"],
    ["uno.A4", "u1.SDI"], ["uno.A5", "u1.SCK"],
    ["uno.3V3", "r1.a"], ["r1.b", "uno.A5"], ["uno.3V3", "r2.a"], ["r2.b", "uno.A4"]
  ]
}"#;

/// The regulator turns on with the first low, so what the lows take is what they take on the
/// bus's edges, which a capacitor too small to count for anything else keeps it on.
#[test]
fn a_low_that_turns_an_idle_regulator_on_takes_what_it_takes_on_its_edges() {
    let edges = (UNLOADED.replace(
        "\"r1\": { \"type\"",
        "\"c1\": { \"type\": \"capacitor-ceramic-disc\", \"capacitance\": \"1p\" }, \"r1\": { \"type\"",
    ))
    .replace(
        "\"r1\": { \"at\"",
        "\"c1\": { \"at\": [180, 0, 0] }, \"r1\": { \"at\"",
    )
    .replace(
        "\"wires\": [",
        "\"wires\": [[\"uno.A5\", \"c1.a\"], [\"c1.b\", \"uno.GND\"],",
    );
    let [records, edges] = [UNLOADED, &edges].map(|scene| {
        let mut shown = Shown::scene(scene);
        shown.run("step 70ms");
        let sda = shown.mean("@uno.A4", "@uno");
        let amps = ["@r1.a", "@r2.a", "@uno.3V3"].map(|pin| {
            let part = pin.split('.').next().unwrap();
            shown.mean(pin, part).unwrap()
        });
        (sda.is_none(), amps)
    });
    assert!(records.0 && !edges.0, "{records:?} and {edges:?}");
    let [scl, sda, rail] = edges.1;
    assert!(scl > 1e-6 && sda > 1e-6, "{edges:?}");
    for (records, edges) in records.1.into_iter().zip([scl, sda, rail]) {
        assert!(
            (records - edges).abs() <= 0.03 * (scl + sda),
            "{records} as records and {edges} on edges"
        );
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
