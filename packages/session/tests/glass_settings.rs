//! `chip.glass_settings`: the round panel `st77916-round-lcd-360` hears, once a start, whether a
//! sketch sent the settings its glass needs. A replay sends the bytes each library puts on the
//! bus, from its own list or from the part's.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use orbe_session::viewer::Feed;
use orbe_session::{Command, Diagnostic, Files, Live, test};
use serde_json::{Value, json};

#[path = "../../scene/tests/common/mod.rs"]
mod layout;

const CODE: &str = "chip.glass_settings";
const PANEL: &str = "st77916-round-lcd-360";
/// The defaults of the two libraries, by the name of their file.
const ESPRESSIF: &str = include_str!("glass-settings/espressif.txt");
const ARDUINO_GFX: &str = include_str!("glass-settings/arduino-gfx.txt");

/// The list of the panel's part.
fn part_list() -> Vec<String> {
    let path = layout::repo().join("parts").join(PANEL).join("part.jsonc");
    let text = fs::read_to_string(path).unwrap();
    let from = text.find("\"list\": [").expect("the part has a list");
    let to = from + text[from..].find(']').unwrap();
    (text[from..to].split('"').skip(3).step_by(2))
        .map(String::from)
        .collect()
}

fn lines(list: &str) -> Vec<String> {
    (list.lines())
        .filter(|line| !line.starts_with('#'))
        .map(String::from)
        .collect()
}

#[derive(Clone, Copy)]
enum Library {
    /// `esp_lcd`: the command word as four bytes with CS held, then its parameters.
    EspLcd,
    /// Arduino_GFX, and plain code: the word as a command and an address, then the parameters.
    ArduinoGfx,
}

/// What the panel's backlight pin is wired to.
#[derive(Clone, Copy)]
enum Light {
    Supply,
    Nothing,
    /// The supply from this many ms on, and ground before.
    From(u64),
}

/// The transfers of a bus, one after another, and the backlight beside them.
struct Bus {
    events: Vec<Value>,
    at_ps: u64,
    light: Light,
}

impl Bus {
    fn new() -> Bus {
        Bus {
            events: Vec::new(),
            at_ps: 1_000_000_000,
            light: Light::Supply,
        }
    }

    fn event(&mut self, phases: Value, lanes: u8, bytes: &[u8], cs: &str) {
        self.events.push(
            json!({ "t_ps": self.at_ps, "phases": phases, "lanes": lanes, "bytes": bytes, "cs": cs }),
        );
        self.at_ps += 2_000_000 + 100_000 * bytes.len() as u64;
    }

    /// Each line's command and bytes, as `library` sends them. A `pixels` line is a pixel write.
    fn send<'a>(&mut self, library: Library, list: impl IntoIterator<Item = &'a str>) {
        for line in list {
            let (pixels, hex) = match line.strip_prefix("pixels ") {
                Some(hex) => (true, hex),
                None => (false, line),
            };
            let bytes: Vec<u8> = (hex.split(' '))
                .map(|byte| u8::from_str_radix(byte, 16).unwrap())
                .collect();
            let word = |opcode: u8, command: u8| {
                json!([{ "bits": 8, "lanes": 1, "value": opcode },
                       { "bits": 24, "lanes": 1, "value": u32::from(command) << 8 }])
            };
            match library {
                _ if pixels => self.event(word(0x32, 0x3c), 4, &bytes, "released"),
                Library::ArduinoGfx => self.event(word(0x02, bytes[0]), 1, &bytes[1..], "released"),
                Library::EspLcd if bytes.len() == 1 => {
                    self.event(json!([]), 1, &[0x02, 0, bytes[0], 0], "released");
                }
                Library::EspLcd => {
                    self.event(json!([]), 1, &[0x02, 0, bytes[0], 0], "held");
                    self.event(json!([]), 1, &bytes[1..], "released");
                }
            }
        }
    }

    /// What each library's `begin` or `init` sends around `list`, then a picture.
    fn start<'a>(&mut self, library: Library, list: impl IntoIterator<Item = &'a str>) {
        match library {
            Library::EspLcd => {
                self.send(library, ["11", "36 00", "3A 55"]);
                self.send(library, list);
                self.send(library, ["29"]);
            }
            Library::ArduinoGfx => {
                self.send(library, ["3A 55"]);
                self.send(library, list);
                self.send(library, ["21", "11", "29", "36 00"]);
            }
        }
        self.send(library, ["2A 00 00 00 03", "2B 00 00 00 00"]);
        self.send(library, PICTURE);
    }
}

const PICTURE: [&str; 2] = ["2C", "pixels F8 00 07 E0 00 1F FF FF"];

/// A project whose replay sends `bus` to the panel, with `accept` on the panel.
fn project(bus: Bus, accept: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let parts = dir.path().join("parts");
    layout::install_part(PANEL, &parts.join(PANEL));
    fs::create_dir_all(parts.join("replay")).unwrap();
    let zero =
        json!({ "value": 0.0, "unit": "V", "source": { "closed_form": { "note": "a test" } } });
    let ohms =
        json!({ "value": 25.0, "unit": "ohm", "source": { "closed_form": { "note": "a test" } } });
    let bus_pins = ["CS", "SCLK", "D0", "D1", "D2", "D3"];
    let mut pins = serde_json::Map::new();
    let mut wires = String::new();
    for (k, pin) in ["VCC", "GND"].into_iter().chain(bus_pins).enumerate() {
        pins.insert(pin.into(), json!([k + 1]));
        let panel = match pin {
            "VCC" => "VCI",
            "SCLK" => "SCL",
            pin => pin,
        };
        write!(wires, "[\"bus.{pin}\", \"lcd.{panel}\"], ").unwrap();
    }
    let same: serde_json::Map<String, Value> =
        (pins.keys()).map(|pin| (pin.clone(), json!(pin))).collect();
    let replay = json!({
        "format": 14, "part": "replay", "pins": pins,
        "model": {
            "kind": "spi_replay", "pins": same,
            "clock_hz": { "value": 80_000_000, "unit": "Hz", "source": { "closed_form": { "note": "a test" } } },
            "output": { "high_drop": zero, "high_resistance": ohms, "low_drop": zero, "low_resistance": ohms },
            "events": bus.events,
        },
    });
    fs::write(parts.join("replay/part.jsonc"), replay.to_string()).unwrap();
    fs::create_dir_all(parts.join("supply")).unwrap();
    fs::write(
        parts.join("supply/part.jsonc"),
        r#"{ "format": 1, "pins": { "pos": [1], "neg": [2] }, "model": { "kind": "voltage_source", "pins": { "p": "pos", "n": "neg" },
          "voltage": { "value": 3.3, "unit": "V", "source": { "closed_form": { "note": "a test" } } } } }"#,
    )
    .unwrap();
    let (from_ms, light) = match bus.light {
        Light::Supply => (1, r#"["v1.pos", "lcd.LEDK"], "#),
        Light::Nothing => (1, ""),
        Light::From(ms) => (ms, r#"["sw.b", "lcd.LEDK"], ["down.a", "lcd.LEDK"], "#),
    };
    let two_pins = |id: &str, model: Value| {
        fs::create_dir_all(parts.join(id)).unwrap();
        let part = json!({ "format": 1, "pins": { "a": [1], "b": [2] }, "model": model });
        fs::write(parts.join(id).join("part.jsonc"), part.to_string()).unwrap();
    };
    let ohm = |value: f64| json!({ "value": value, "unit": "ohm", "source": "user" });
    two_pins(
        "light-switch",
        json!({
            "kind": "switch", "on_resistance": ohm(0.1), "off_resistance": ohm(1e9), "initial": "open",
            "events": [{ "t_ps": from_ms * 1_000_000_000, "state": "closed" }], "bounce": null,
        }),
    );
    two_pins(
        "pull-down",
        json!({ "kind": "resistor", "resistance": ohm(1e4), "ratings": { "power": null } }),
    );
    let scene = format!(
        r#"{{ "format": 1, "parts": {{ "v1": {{ "type": "supply" }}, "bus": {{ "type": "replay" }}, "lcd": {{ "type": "{PANEL}"{accept} }},
            "sw": {{ "type": "light-switch" }}, "down": {{ "type": "pull-down" }} }},
          "wires": [["v1.pos", "sw.a"], ["v1.neg", "down.b"], ["v1.pos", "bus.VCC"], ["v1.neg", "bus.GND"], ["v1.pos", "lcd.RESET"], {light}{wires}],
          "ground": "v1.neg" }}"#
    );
    fs::write(dir.path().join("scene.jsonc"), scene).unwrap();
    dir
}

fn files() -> Files {
    Files::disk().with_test_kinds()
}

/// What `orbe test` makes of `lines` after 5 ms.
fn report(bus: Bus, accept: &str, lines: &str) -> test::Report {
    let dir = project(bus, accept);
    let report = test::run(
        files(),
        &PathBuf::from("glass.test"),
        &format!("open\nstep 5ms\nexpect @lcd.VCI > 3V\n{lines}\n"),
        dir.path(),
    );
    assert!(report.refused.is_none(), "{:?}", report.refused);
    let opened = report.lines[0].reply.ok();
    assert!(opened, "{}", report.lines[0].reply.text());
    report
}

/// [`report`]'s verdict, and the panel's warnings of its settings.
fn tested(bus: Bus, accept: &str, lines: &str) -> (bool, Vec<Diagnostic>) {
    let report = report(bus, accept, lines);
    let warned = (report.seen.iter())
        .flat_map(|seen| &seen.warnings)
        .filter(|d| d.code == CODE)
        .cloned()
        .collect();
    (report.passed() && report.problems().is_empty(), warned)
}

fn started(library: Library, list: &[String]) -> Bus {
    let mut bus = Bus::new();
    bus.start(library, list.iter().map(String::as_str));
    bus
}

#[test]
fn a_sketch_that_sends_no_settings_warns_once_and_fails_its_test() {
    let (passed, warned) = tested(started(Library::ArduinoGfx, &[]), "", "");
    assert!(!passed);
    let [only] = &warned[..] else {
        panic!("{warned:#?}");
    };
    let needs = only.json["data"]["settings"].as_u64().unwrap();
    assert_eq!(only.json["data"]["wrong"], needs);
    let list = format!("parts/{PANEL}/glass_settings.h");
    assert_eq!(
        only.message(),
        format!(
            "lcd showed a picture at 1.02ms with none of the {needs} settings its glass needs, so the real screen will likely show stripes or a wrong picture. Send the list in {list}"
        )
    );
}

#[test]
fn a_library_that_sends_its_own_default_list_warns_once_and_fails_its_test() {
    for (library, list) in [
        (Library::EspLcd, ESPRESSIF),
        (Library::ArduinoGfx, ARDUINO_GFX),
    ] {
        let (passed, warned) = tested(started(library, &lines(list)), "", "");
        assert!(!passed);
        assert_eq!(warned.len(), 1, "{warned:#?}");
        let data = &warned[0].json["data"];
        let some = format!(
            "{} of the {} settings its glass needs missing or different, ",
            data["wrong"], data["settings"]
        );
        assert!(
            warned[0].message().contains(&some),
            "{}",
            warned[0].message()
        );
    }
}

#[test]
fn the_parts_list_is_clean_however_a_library_sends_it() {
    for library in [Library::EspLcd, Library::ArduinoGfx] {
        let bus = started(library, &part_list());
        let (passed, warned) = tested(bus, "", "expect no diagnostics");
        assert!(passed && warned.is_empty(), "{warned:#?}");
    }
}

#[test]
fn an_accepted_or_expected_warning_passes() {
    let accept = format!(
        r#", "accept": [{{ "warning": "{CODE}", "pin": "VCI", "why": "Another glass sits on it." }}]"#
    );
    let (passed, warned) = tested(started(Library::ArduinoGfx, &[]), &accept, "");
    assert!(passed && warned.len() == 1, "{warned:#?}");
    assert!(warned[0].accepted_by_scene());
    let expect = format!("expect warning {CODE} @lcd");
    let (passed, _) = tested(started(Library::ArduinoGfx, &[]), "", &expect);
    assert!(passed);
}

#[test]
fn a_screen_reset_and_started_again_is_checked_again() {
    let list = part_list();
    let mut bus = started(Library::ArduinoGfx, &list);
    bus.send(Library::ArduinoGfx, ["01"]);
    bus.start(Library::ArduinoGfx, []);
    let (passed, warned) = tested(bus, "", "");
    assert!(!passed && warned.len() == 1, "{warned:#?}");
    assert_eq!(warned[0].json["data"]["start"], 2);
    assert!(
        warned[0]
            .message()
            .contains("showed a picture after start 2 at "),
        "{}",
        warned[0].message()
    );
}

/// Two starts with no settings, the second at 3 ms.
fn two_wrong_starts() -> Bus {
    let mut bus = started(Library::ArduinoGfx, &[]);
    bus.at_ps = 3_000_000_000;
    bus.send(Library::ArduinoGfx, ["01"]);
    bus.start(Library::ArduinoGfx, []);
    bus
}

fn starts<'a>(warned: impl IntoIterator<Item = &'a Diagnostic>) -> Vec<u64> {
    (warned.into_iter())
        .filter(|d| d.code == CODE)
        .map(|d| d.json["data"]["start"].as_u64().unwrap())
        .collect()
}

#[test]
fn a_test_names_each_wrong_start() {
    let report = report(two_wrong_starts(), "", "");
    assert_eq!(starts(report.problems()), [1, 2]);
    let seen = report.seen.iter().flat_map(|seen| &seen.warnings);
    assert_eq!(starts(seen), [1, 2]);
}

#[test]
fn a_step_over_a_later_wrong_start_lists_it() {
    let dir = project(two_wrong_starts(), "");
    let mut live = Live::new("t", files());
    let mut listed = |line: &str| {
        let reply = live.run(&Command::parse(line, dir.path()).unwrap().unwrap());
        assert!(reply.ok(), "{line}: {}", reply.text());
        starts(reply.warnings())
    };
    assert_eq!(listed("open"), [0; 0]);
    assert_eq!(listed("step 2ms"), [1]);
    assert_eq!(listed("step 2ms"), [2]);
    assert_eq!(listed("step 2ms"), [0; 0]);
}

/// A sketch that draws or clears to black in the dark, sends the list and then lights the glass
/// shows nobody a wrong picture.
#[test]
fn a_picture_in_the_dark_before_the_list_is_clean() {
    let list = part_list();
    for (first, again) in [
        (PICTURE, true),
        (["2C", "pixels 00 00 00 00"], true),
        (PICTURE, false),
    ] {
        let mut bus = Bus::new();
        bus.light = Light::From(4);
        bus.send(Library::ArduinoGfx, ["3A 55", "11", "29"]);
        bus.send(Library::ArduinoGfx, first);
        bus.send(Library::ArduinoGfx, list.iter().map(String::as_str));
        if again {
            bus.send(Library::ArduinoGfx, PICTURE);
        }
        assert!(bus.at_ps < 4_000_000_000);
        let (passed, warned) = tested(bus, "", "expect no diagnostics");
        assert!(passed && warned.is_empty(), "{warned:#?}");
    }
}

#[test]
fn a_wrong_picture_warns_when_the_light_shows_it() {
    let mut bus = started(Library::ArduinoGfx, &[]);
    bus.light = Light::From(4);
    let (passed, warned) = tested(bus, "", "");
    assert!(!passed && warned.len() == 1, "{warned:#?}");
    let message = warned[0].message();
    assert!(
        message.starts_with("lcd showed a picture at 4ms "),
        "{message}"
    );
}

#[test]
fn a_backlight_pin_wired_to_nothing_counts_as_lit() {
    let mut bus = started(Library::ArduinoGfx, &[]);
    bus.light = Light::Nothing;
    let (_, warned) = tested(bus, "", "");
    assert_eq!(starts(&warned), [1]);
}

#[test]
fn a_setting_changed_after_a_right_picture_warns_at_the_next() {
    let spoilt = || {
        let mut bus = started(Library::ArduinoGfx, &part_list());
        bus.send(Library::ArduinoGfx, ["F0 01", "F1 01", "B0 57", "F0 00"]);
        bus
    };
    let (passed, _) = tested(spoilt(), "", "expect no diagnostics");
    assert!(passed, "no picture came after it");
    let mut bus = spoilt();
    bus.send(Library::ArduinoGfx, PICTURE);
    let (passed, warned) = tested(bus, "", "");
    assert!(!passed && warned.len() == 1, "{warned:#?}");
    assert_eq!(warned[0].json["data"]["wrong"], 1);
}

/// The page marks the screen from the picture the warning is about on, until the settings are
/// right.
#[test]
fn a_frame_says_which_screen_will_likely_look_wrong() {
    let list = part_list();
    let mut bus = started(Library::ArduinoGfx, &[]);
    bus.light = Light::From(2);
    bus.at_ps = 5_000_000_000;
    bus.send(Library::ArduinoGfx, list.iter().map(String::as_str));
    let dir = project(bus, "");
    let mut live = Live::new("t", files());
    let run = |live: &mut Live, line: &str| {
        let command = Command::parse(line, dir.path()).unwrap().unwrap();
        let reply = live.run(&command);
        assert!(reply.ok(), "{line}: {}", reply.text());
    };
    run(&mut live, "open");
    let mut feed = Feed::default();
    feed.join(&live);
    let mut wrong = |live: &Live| {
        let frame = feed.frame(live.sample().unwrap(), &[], &Default::default(), None);
        frame.map_or(Value::Null, |frame| frame["screen_wrong"].clone())
    };
    assert_eq!(wrong(&live), Value::Null);
    let warned = |live: &mut Live| starts(&live.seen(&[]).unwrap().warnings).len();
    run(&mut live, "step 1500us");
    assert_eq!((wrong(&live), warned(&mut live)), (Value::Null, 0));
    run(&mut live, "step 1ms");
    assert_eq!((wrong(&live), warned(&mut live)), (json!([true]), 1));
    run(&mut live, "step 7ms");
    assert_eq!(wrong(&live), Value::Null);
}

/// The file a sketch includes sends what the part's list holds, and `knob-dial` has the same file.
#[test]
fn the_header_and_the_parts_list_hold_the_same_commands() {
    let part: &Path = &layout::repo().join("parts").join(PANEL);
    let header = fs::read_to_string(part.join("glass_settings.h")).unwrap();
    let rows: Vec<String> = (header.lines())
        .filter_map(|line| line.trim_start().strip_prefix("ROW("))
        .map(|row| {
            let (row, _) = row.split_once(')').unwrap();
            let bytes: Vec<&str> = (row.split(", ").skip(1))
                .map(|byte| byte.strip_prefix("0x").unwrap())
                .collect();
            bytes.join(" ")
        })
        .collect();
    assert_eq!(rows.len(), 184);
    assert_eq!(rows, part_list());
    let dial = layout::repo().join("blocks/knob-dial/firmware/dial/glass_settings.h");
    assert_eq!(fs::read_to_string(dial).unwrap(), header);
}
