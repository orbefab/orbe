//! Sketches that use the ATmega328P's EEPROM, watchdog, power-down sleep, Timer1 input capture
//! and USART multi-processor mode the way a user's sketch does, each on the development board
//! fragment of `packages/engine/tests/circuits/atmega-board-blink` in a live session. Each test
//! reads what a user would: the text on the board's serial port and when it arrived.
//!
//! The fragment's fuses leave `BOOTRST` unprogrammed, so every reset starts the sketch at word 0
//! after the crystal's start-up and the reset time-out. The runtime's `Serial.begin(115200)`
//! sets `U2X0` and `UBRR0 = 16`, so a bit is 8 * 17 cycles (Table 20-1).

use orbe_model::Time;

use crate::runs::common::repo;
use orbe_engine::finite::Finite;
use orbe_engine::name::Name;
use orbe_engine::netlist::{self, Contact};
use orbe_engine::{Input, SerialCursor, Session, Setting, Status};

const CYCLE_PS: u64 = 62_500;
const MS: u64 = 1_000_000_000;
/// The reset time-out of the fragment's low fuse `0xFF`, a full-swing crystal with `SUT` 11:
/// 16K CK of start-up, 14 CK and 65 ms (Table 9-4).
const RESET_TIMEOUT_PS: u64 = (16_384 + 14) * CYCLE_PS + 65 * MS;

/// The board fragment's parts with `sketch` on its chip. Each part's name and each net but
/// `gnd` takes `prefix`, except the nets `shared` renames.
fn board(sketch: &str, prefix: &str, shared: &[(&str, &str)]) -> Vec<serde_json::Value> {
    let path = repo("packages/engine/tests/circuits/atmega-board-blink/netlist.json");
    let fragment: serde_json::Value =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let hex = std::fs::read_to_string(repo(&format!(
        "packages/engine/tests/firmware/sketch/{sketch}.hex"
    )))
    .unwrap();
    let rename = |net: &str| -> String {
        if net == "gnd" {
            return net.to_string();
        }
        match shared.iter().find(|(from, _)| *from == net) {
            Some((_, to)) => to.to_string(),
            None => format!("{prefix}{net}"),
        }
    };
    let mut parts = fragment["parts"].as_array().unwrap().clone();
    for part in &mut parts {
        let name = part["name"].as_str().unwrap().to_string();
        part["name"] = format!("{prefix}{name}").into();
        for (_, net) in part["pins"].as_object_mut().unwrap() {
            *net = rename(net.as_str().unwrap()).into();
        }
        if name == "mcu" {
            part["firmware"] = hex.clone().into();
        }
    }
    parts
}

/// A pushbutton from `net` to `gnd`, open until a session closes it.
fn button(name: &str, net: &str) -> serde_json::Value {
    serde_json::json!({
        "name": name,
        "kind": "switch",
        "pins": { "a": net, "b": "gnd" },
        "on_resistance": { "value": 0.1, "unit": "ohm" },
        "off_resistance": { "value": 1e9, "unit": "ohm" },
        "initial": "open",
        "events": [],
        "bounce": null
    })
}

/// A session on `parts` that runs past `last_ms`.
fn open(parts: Vec<serde_json::Value>, last_ms: u64) -> Session {
    let mut nets: Vec<String> = parts
        .iter()
        .flat_map(|part| part["pins"].as_object().unwrap().values())
        .map(|net| net.as_str().unwrap().to_string())
        .collect();
    nets.sort();
    nets.dedup();
    let json = serde_json::json!({
        "version": 1,
        "seed": 0,
        "analysis": { "transient": {
            "stop_ps": (last_ms + 1) * MS,
            "max_step_ps": 10 * MS,
            "grid_ps": 10 * MS
        } },
        "ground": "gnd",
        "nets": nets,
        "parts": parts,
    });
    Session::open(netlist::parse(&serde_json::to_vec(&json).unwrap()).unwrap()).unwrap()
}

fn advance(session: &mut Session, ms: u64) {
    advance_ps(session, ms * MS);
}

fn advance_ps(session: &mut Session, ps: u64) {
    let status = session.advance_to(Time::from_ps(ps));
    assert_eq!(status, Status::Running, "{:?}", session.diagnostics());
}

/// Applies `setting` to `part` now and returns where it landed, which can be later than now.
fn set(session: &mut Session, part: &str, setting: Setting) -> u64 {
    session
        .apply(&Input {
            part: Name::new(part).unwrap(),
            at: session.now(),
            setting,
        })
        .unwrap()
        .at
        .as_ps()
}

fn press(session: &mut Session, part: &str, closed: bool) -> u64 {
    let contact = if closed {
        Contact::Closed
    } else {
        Contact::Open
    };
    set(session, part, Setting::Contact(contact))
}

/// Each line `part` printed, with the time the start bit of its first byte began.
fn lines(session: &Session, part: &str) -> Vec<(u64, String)> {
    let usarts = session.usarts();
    let (bytes, _) = session.serial_since(SerialCursor::default()).unwrap();
    let mut lines: Vec<(u64, String)> = Vec::new();
    let mut open = false;
    for byte in bytes {
        if usarts[usize::from(byte.usart)].0.as_str() != part {
            continue;
        }
        if !open {
            lines.push((byte.at.as_ps(), String::new()));
            open = true;
        }
        match byte.byte {
            b'\r' => {}
            b'\n' => open = false,
            other => lines.last_mut().unwrap().1.push(char::from(other)),
        }
    }
    lines
}

fn text(lines: &[(u64, String)]) -> Vec<&str> {
    lines.iter().map(|(_, line)| line.as_str()).collect()
}

/// The boot count in EEPROM survives a press of the reset button and a cut of the USB supply,
/// as on the bench, where EEPROM keeps its bytes with no power.
#[test]
fn a_boot_count_in_eeprom_survives_a_reset_and_a_power_cut() {
    let mut session = open(board("eeprom_boots", "", &[]), 1200);
    advance(&mut session, 200);
    assert_eq!(text(&lines(&session, "mcu")), ["boot 1"]);
    press(&mut session, "sw_reset", true);
    advance(&mut session, 250);
    press(&mut session, "sw_reset", false);
    advance(&mut session, 500);
    assert_eq!(text(&lines(&session, "mcu")), ["boot 1", "boot 2"]);
    let volts = |value: f64| Setting::Level {
        field: "voltage".to_string(),
        value: Finite::new(value).unwrap(),
    };
    set(&mut session, "usb_vbus", volts(0.0));
    advance(&mut session, 800);
    set(&mut session, "usb_vbus", volts(5.0));
    advance(&mut session, 1200);
    assert_eq!(
        text(&lines(&session, "mcu")),
        ["boot 1", "boot 2", "boot 3"]
    );
    assert_eq!(session.diagnostics(), []);
}

/// The sketch feeds the watchdog five times, 100 ms apart, then hangs. The watchdog resets the
/// chip `WDTO_250MS` after the last feed, 32K cycles of its 128 kHz oscillator (Table 11-2), and
/// the sketch starts again after the reset time-out and reads `WDRF` in `MCUSR`.
#[test]
fn the_watchdog_resets_a_hung_sketch() {
    let mut session = open(board("watchdog_hang", "", &[]), 1500);
    advance(&mut session, 1500);
    let lines = lines(&session, "mcu");
    let fed: Vec<String> = (1..=5).map(|pass| format!("fed {pass}")).collect();
    let mut want = vec!["start power-on"];
    want.extend(fed.iter().map(String::as_str));
    want.push("hang");
    want.push("start watchdog");
    want.extend(fed.iter().map(String::as_str));
    want.push("hang");
    assert_eq!(text(&lines), want);
    // `wdt_reset` comes a few dozen cycles before `Serial.print("fed 5")` starts its first
    // byte. After the reset time-out, the C start-up clears RAM and the sketch runs `init()` and
    // `Serial.begin` before its first byte, under 0.5 ms in all. A wrong timeout moves the
    // restart by 128 ms or more.
    let last_feed = lines[5].0;
    let restart = lines[7].0;
    let timeout = 32_768 * 1_000_000_000_000 / 128_000;
    let gap = restart - last_feed;
    let want = timeout + RESET_TIMEOUT_PS;
    assert!(
        (want..want + MS / 2).contains(&gap),
        "{gap} ps from the last feed to the restart, want {want} ps and under 0.5 ms more"
    );
    assert_eq!(session.diagnostics(), []);
}

/// The sketch prints `sleep` and powers down until a button pulls D2 low. Nothing runs while it
/// sleeps. The press wakes it after the crystal's 16K CK start-up (Table 9-4), and `millis()`
/// says it slept no time, because Timer0 stops in power-down (Table 10-1). Letting go puts it
/// back to sleep after its 50 ms `delay`.
#[test]
fn a_button_wakes_a_sketch_from_power_down() {
    let mut parts = board("sleep_wake", "", &[]);
    parts.push(button("sw1", "d2"));
    let mut session = open(parts, 2200);
    let mut want = vec!["sleep"];
    for press_ms in [1000, 2000] {
        advance(&mut session, press_ms);
        assert_eq!(text(&lines(&session, "mcu")), want);
        let pressed = press(&mut session, "sw1", true);
        advance(&mut session, press_ms + 100);
        want.push("woke after 0 ms");
        let printed = lines(&session, "mcu");
        assert_eq!(text(&printed), want);
        // The line starts a few hundred cycles after the start-up, the interrupt and the
        // print's.
        let lag = printed.last().unwrap().0 - pressed;
        let least = 16_384 * CYCLE_PS;
        assert!(
            (least..least + MS / 10).contains(&lag),
            "woke {lag} ps after the press, want {least} ps and under 0.1 ms more"
        );
        press(&mut session, "sw1", false);
        advance(&mut session, press_ms + 200);
        want.push("sleep");
        assert_eq!(text(&lines(&session, "mcu")), want);
    }
    assert_eq!(session.diagnostics(), []);
}

/// A button on D8 with a 10 kohm pull-up is held for set times. The sketch times each low with
/// Timer1's input capture at /8, 0.5 us a tick, and prints the width. Both edges pass the same
/// synchronizer, and each hold is a whole number of ticks, so each width is the hold exactly.
#[test]
fn input_capture_times_a_button_hold() {
    assert_times_three_holds("pulse_width");
}

/// The same holds with Timer1's noise canceler on. The sketch sets `ICNC1` while the pull-up
/// holds D8 high, so the canceler's output is already high and the first press is a falling
/// edge (§16.6.3). Both edges also pass the same four samples, so each width is still the hold.
#[test]
fn input_capture_with_the_noise_canceler_times_the_first_hold() {
    assert_times_three_holds("pulse_width_filtered");
}

fn assert_times_three_holds(sketch: &str) {
    let holds_ps: [u64; 3] = [12_500_000_000, 3_200_000_000, 1_234_500_000];
    let mut events = Vec::new();
    for (k, hold) in (0..).zip(holds_ps) {
        let at = (200 + 100 * k) * MS;
        events.push(serde_json::json!({ "t_ps": at, "state": "closed" }));
        events.push(serde_json::json!({ "t_ps": at + hold, "state": "open" }));
    }
    let mut sw1 = button("sw1", "d8");
    sw1["events"] = events.into();
    let mut parts = board(sketch, "", &[]);
    parts.push(sw1);
    parts.push(serde_json::json!({
        "name": "r_up",
        "kind": "resistor",
        "pins": { "a": "v5", "b": "d8" },
        "resistance": { "value": 10_000.0, "unit": "ohm" },
        "ratings": { "power": null }
    }));
    let mut session = open(parts, 600);
    advance(&mut session, 600);
    assert_eq!(
        text(&lines(&session, "mcu")),
        [
            "ready",
            "low for 12500.0 us",
            "low for 3200.0 us",
            "low for 1234.5 us"
        ]
    );
    assert_eq!(session.diagnostics(), []);
}

/// One Nano sends 9-bit frames on its TXD to another Nano's RXD: an address frame, with the
/// ninth bit set, then data for that address. The listener at address 2 sets `MPCM0`, so its
/// USART drops data frames until its own address clears the bit (§20.9). It keeps `Hello` from
/// ten frames and drops the eight data frames sent to addresses 1 and 3.
#[test]
fn a_listener_in_multi_processor_mode_reads_only_its_own_frames() {
    let mut parts = board("mpcm_send", "tx_", &[("d1", "line")]);
    parts.extend(board("mpcm_receive", "rx_", &[("d0", "line")]));
    let mut session = open(parts, 200);
    advance(&mut session, 200);
    assert_eq!(text(&lines(&session, "rx_mcu")), ["Hello in 10 frames"]);
    assert_eq!(session.diagnostics(), []);
}
