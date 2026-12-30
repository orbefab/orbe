//! SPI master bursts as records. With only record targets on its bus, the ATmega328P sends each
//! burst on one CS as one `Spi` record that ends where CS or DC changes, and holds `SCK` and
//! `MOSI`. `spi_burst.S` writes a command and four bytes, then a command and six pixel bytes;
//! `spi_fill.S` writes a command and a 240 x 240 RGB565 frame.

use orbe_model::Time;

use super::active::{US, capacitor, resistor, scripted};
use super::avr::{FUSES, MHZ_16, atmega, stepped_board};
use super::fixtures::open;
use crate::active::script::{self, Taken};
use crate::active::{self, Core, SpiTarget};
use crate::diagnostic::{Diagnostic, Feature, LinkLimit, ProtocolRule};
use crate::logic::Level;
use crate::name::Ref;
use crate::netlist::Netlist;
use crate::session::{BUDGET, Session};
use crate::trace::Trace;

use super::active::net;
use super::session::finish as results;
use crate::run_folder;
use crate::timestamp::Timestamp;

const SPI_BURST: &str = include_str!("../../../tests/firmware/spi_burst.hex");
const SPI_FILL: &str = include_str!("../../../tests/firmware/spi_fill.hex");

/// The ATmega328P running `hex`, and a `rx` net with 1 kohm to ground for the target's output,
/// with `parts` added.
fn netlist(hex: &str, stop_ps: u64, max_step_ps: u64, parts: &[String]) -> Netlist {
    let mut parts = parts.to_vec();
    parts.push(resistor("rrx", "rx", "gnd", 1000.0));
    stepped_board(
        stop_ps,
        max_step_ps,
        &["rx"],
        &parts,
        atmega("vcc", hex, MHZ_16, FUSES),
    )
}

/// A test-only target that takes each `Spi` record on CS `PB2` and SCLK `PB5`, as a display
/// does, and watches `DC` on `PB1`. It is no netlist part, so nothing of it sits on the nets.
fn target(netlist: &Netlist) -> active::Chip {
    script::receiver(
        scripted(netlist, "rx", "pb1", &[], None),
        SpiTarget {
            cs: net(netlist, "pb2"),
            sclk: net(netlist, "pb5"),
            pins: None,
            shifts: None,
            cs_watch: None,
            reset_watch: None,
            edges: false,
        },
    )
}

/// The ATmega328P's slot, then the target's. The crystal pins' nets float, as in every board
/// here, so the warnings at the start are cleared.
fn session(netlist: &Netlist) -> Session {
    let mut session = open(netlist, vec![target(netlist)], BUDGET);
    session.warnings.clear();
    session
}

fn taken(session: &Session) -> Vec<Taken> {
    let Core::Script(core) = &session.actives.cores()[1] else {
        panic!("the target is a script");
    };
    core.taken().to_vec()
}

fn data(taken: &[Taken]) -> Vec<&[u8]> {
    taken.iter().map(|(_, data, _)| &data[..]).collect()
}

fn signal(session: &Session, pin: &str) -> usize {
    let signal: Ref = format!("#u1.logic.{pin}").parse().unwrap();
    session.signals().iter().position(|s| *s == signal).unwrap()
}

/// What a finished run took, its trace, and its diagnostics.
fn finish(mut session: Session, stop_ps: u64) -> (Vec<Taken>, Trace, Vec<Diagnostic>) {
    session.advance_to(Time::from_ps(stop_ps));
    let taken = taken(&session);
    let mut diagnostics = Vec::new();
    let trace = session.outcome(&mut diagnostics).trace.unwrap();
    (taken, trace, diagnostics)
}

/// Each change of `#u1.logic.<pin>` after t = 0: its picosecond, and whether it reads high.
fn edges(trace: &Trace, pin: &str) -> Vec<(u64, bool)> {
    let signal: Ref = format!("#u1.logic.{pin}").parse().unwrap();
    let logic = trace.logic().unwrap();
    let index = logic.signals().iter().position(|s| *s == signal).unwrap();
    logic
        .changes()
        .iter()
        .filter(|change| change.signal == index)
        .map(|change| (change.at.as_ps(), change.level == Level::High))
        .collect()
}

const BURST_STOP: u64 = 40 * US;

/// The records as `traces/link.csv` writes them, the same bytes on every target.
#[test]
fn the_records_are_the_rows_of_link_csv() {
    let netlist = netlist(SPI_BURST, BURST_STOP, US, &[]);
    let mut session = session(&netlist);
    session.advance_to(Time::from_ps(BURST_STOP));
    let folder = run_folder::render(
        b"{}",
        Some(&netlist),
        &results(session),
        Timestamp::from_unix_seconds(0),
    );
    let csv = String::from_utf8(folder.file("traces/link.csv").unwrap().to_vec()).unwrap();
    let rows = [
        "t_ps,start_ps,part,pin,kind,cs,phases,bytes,hash,lanes",
        "2812500,1250000,u1,PB2,spi,held,,1,684888c0ebb17f37,1",
        "10187500,3375000,u1,PB2,spi,released,,4,87230ca20b237068,1",
        "12500000,10937500,u1,PB2,spi,held,,1,d03502c43d74a30b,1",
        "23375000,13062500,u1,PB2,spi,released,,6,96f1fcbf785b32aa,1",
    ];
    assert_eq!(csv.lines().collect::<Vec<_>>(), rows);
}

/// A capacitor on `SCK` charges on each edge, which a record does not carry.
#[test]
fn a_part_on_sck_that_is_no_target_keeps_the_edges() {
    let capacitor = capacitor("csck", "pb5", 100e-12);
    let netlist = netlist(SPI_BURST, BURST_STOP, US, &[capacitor]);
    let (taken, trace, diagnostics) = finish(session(&netlist), BURST_STOP);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert!(taken.is_empty(), "{taken:?}");
    assert_eq!(edges(&trace, "PB5").len(), 16 * 12);
}

/// An LED from `anode` to `cathode`, as the Nano's L LED is.
pub(super) fn led(name: &str, anode: &str, cathode: &str) -> String {
    format!(
        r#"{{ "name": "{name}", "kind": "led", "pins": {{ "anode": "{anode}", "cathode": "{cathode}" }},
          "saturation_current": {{ "value": 6.711e-10, "unit": "A" }},
          "emission_coefficient": {{ "value": 4.427, "unit": "1" }},
          "series_resistance": {{ "value": 2.115, "unit": "ohm" }},
          "ratings": {{ "current": null, "power": null }} }}"#
    )
}

/// The same LED with a second path off the net between it and its resistor is no longer a
/// load alone, and the bus keeps its edges.
#[test]
fn an_led_whose_resistor_net_reaches_another_part_keeps_the_edges() {
    let parts = [
        resistor("rrx", "rx", "gnd", 1000.0),
        resistor("rl", "pb5", "l", 1000.0),
        led("ledl", "l", "gnd"),
        resistor("rtap", "l", "gnd", 10e3),
    ];
    let mcu = atmega("vcc", SPI_BURST, MHZ_16, FUSES);
    let netlist = stepped_board(BURST_STOP, US, &["rx", "l"], &parts, mcu);
    let (taken, trace, _) = finish(session(&netlist), BURST_STOP);
    assert!(taken.is_empty(), "{taken:?}");
    assert_eq!(edges(&trace, "PB5").len(), 16 * 12);
}

#[test]
fn another_pin_of_the_chip_on_sck_keeps_the_edges() {
    let mut mcu: serde_json::Value =
        serde_json::from_str(&atmega("vcc", SPI_BURST, MHZ_16, FUSES)).unwrap();
    mcu["pins"]["PD2"] = "pb5".into();
    let parts = [resistor("rrx", "rx", "gnd", 1000.0)];
    let netlist = stepped_board(BURST_STOP, US, &["rx"], &parts, mcu.to_string());
    let (taken, trace, _) = finish(session(&netlist), BURST_STOP);
    assert!(taken.is_empty(), "{taken:?}");
    assert_eq!(edges(&trace, "PB5").len(), 16 * 12);
}

/// An `st7789` on a 3.3 V supply beside the 5 V chip takes the records, as a 3.3 V display
/// wired to a Nano's `3V3` does. The 5 V highs on `SCLK` and `DIN` pass the panel's input
/// rating, so each of those lines warns. Once a target on another supply kept every byte on its
/// edges, an analog solve for each, which took minutes for one frame.
#[test]
fn a_panel_on_another_supply_takes_the_records_and_warns_past_its_rating() {
    let supply = r#"{ "name": "v2", "kind": "voltage_source", "pins": { "p": "v33", "n": "gnd" },
          "voltage": { "value": 3.3, "unit": "V" } }"#;
    let panel = r#"{ "name": "lcd1", "kind": "st7789",
          "pins": { "VCC": "v33", "GND": "gnd", "CS": "pb2", "SCLK": "pb5", "DIN": "pb3",
                    "DC": "pb1", "RST": "v33", "BL": "v33" },
          "input_threshold": { "low": { "value": 0.3, "unit": "1" },
                               "high": { "value": 0.7, "unit": "1" } },
          "ratings": { "rail_margin": { "value": 0.3, "unit": "V" },
                       "supply_voltage": { "value": 4.6, "unit": "V" } } }"#;
    let netlist = stepped_board(
        BURST_STOP,
        US,
        &["v33"],
        &[supply.to_string(), panel.to_string()],
        atmega("vcc", SPI_BURST, MHZ_16, FUSES),
    );
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.warnings.clear();
    session.advance_to(Time::from_ps(BURST_STOP));
    let mut diagnostics = Vec::new();
    let trace = session.outcome(&mut diagnostics).trace.unwrap();
    assert!(
        edges(&trace, "PB5").len() <= 1,
        "SCK holds: the bytes went as records"
    );
    let warned = |net: &str, limit: LinkLimit| {
        diagnostics.iter().any(|diagnostic| {
            matches!(diagnostic, Diagnostic::ChipLinkLevels(levels)
                if levels.limit == limit && levels.net.to_string() == net)
        })
    };
    for net in ["#net.pb3", "#net.pb5"] {
        assert!(warned(net, LinkLimit::Max), "{net} warns: {diagnostics:?}");
        assert!(
            !warned(net, LinkLimit::Vih),
            "{net} reads its high: {diagnostics:?}"
        );
    }
}

/// An `st7789` on 3.3 V wired as its sheet asks of a 5 V host. 1 kohm and 2 kohm dividers bring
/// `SCK`, `MOSI` and `DC` down to its levels, and its `CS` is tied to ground. The bytes go as
/// records, held to the divided levels, which it reads with no level warning. `spi_burst.S`
/// sends its first command inside the panel's wait after power-on, so the panel warns rule
/// `timing`, which shows it read the command. With a 4.7 kohm top the
/// divided high falls under its VIH, so it warns and takes nothing. 1 Mohm and 2 Mohm divide
/// the same, but with the panel's input on them the line could not settle inside half of the
/// 8 MHz clock, so the panel warns that it would not read the high and takes nothing, as it
/// draws nothing on the bench. Once any resistor kept every byte on its edges, which the panel
/// cannot read, so it warned rule `bus` and drew nothing, after minutes of an analog solve for
/// each edge, and then the 1 Mohm divider read as cleanly as the 1 kohm one.
#[test]
fn a_panel_behind_dividers_with_cs_tied_low_takes_the_records() {
    let supply = r#"{ "name": "v2", "kind": "voltage_source", "pins": { "p": "v33", "n": "gnd" },
          "voltage": { "value": 3.3, "unit": "V" } }"#;
    let panel = r#"{ "name": "lcd1", "kind": "st7789",
          "pins": { "VCC": "v33", "GND": "gnd", "CS": "gnd", "SCLK": "clk", "DIN": "din",
                    "DC": "dc", "RST": "v33", "BL": "v33" },
          "input_threshold": { "low": { "value": 0.3, "unit": "1" },
                               "high": { "value": 0.7, "unit": "1" } },
          "ratings": { "rail_margin": { "value": 0.3, "unit": "V" },
                       "supply_voltage": { "value": 4.6, "unit": "V" } } }"#;
    for (top, bottom, reads) in [(1e3, 2e3, true), (4.7e3, 2e3, false), (1e6, 2e6, false)] {
        let mut parts = vec![supply.to_string(), panel.to_string()];
        for (pin, line) in [("pb5", "clk"), ("pb3", "din"), ("pb1", "dc")] {
            parts.push(resistor(&format!("rt{line}"), pin, line, top));
            parts.push(resistor(&format!("rb{line}"), line, "gnd", bottom));
        }
        let netlist = stepped_board(
            BURST_STOP,
            US,
            &["v33", "clk", "din", "dc"],
            &parts,
            atmega("vcc", SPI_BURST, MHZ_16, FUSES),
        );
        let mut session = open(&netlist, Vec::new(), BUDGET);
        session.warnings.clear();
        session.advance_to(Time::from_ps(BURST_STOP));
        let mut diagnostics = Vec::new();
        let trace = session.outcome(&mut diagnostics).trace.unwrap();
        let sck = edges(&trace, "PB5");
        assert!(
            sck.len() <= 1,
            "{top}: SCK holds, the bytes went as records: {sck:?}"
        );
        let vih = |net: &str| {
            diagnostics.iter().any(|diagnostic| {
                matches!(diagnostic, Diagnostic::ChipLinkLevels(levels)
                    if levels.limit == LinkLimit::Vih && levels.net.to_string() == net)
            })
        };
        if reads {
            let read = |diagnostic: &Diagnostic| {
                matches!(diagnostic, Diagnostic::ChipProtocol { rule, .. }
                    if *rule == ProtocolRule::Timing)
                    || matches!(diagnostic, Diagnostic::ChipUnmodeledFeature { feature, .. }
                        if *feature == Feature::PixelFormat)
            };
            assert!(
                !diagnostics.is_empty() && diagnostics.iter().all(read),
                "{top}: {diagnostics:?}"
            );
        } else {
            assert!(vih("#net.din") && vih("#net.clk"), "{top}: {diagnostics:?}");
        }
    }
}

/// An `st7789` on 3.3 V, with its `CS` wired as `cs` and `parts` beside it on the nets `extra`
/// as well: 1 kohm and 2 kohm dividers bring `SCK`, `MOSI` and `DC` down to it, as its sheet
/// asks of a 5 V host.
fn divided_panel(cs: &str, extra: &[&str], parts: &[String], mcu: String) -> Netlist {
    let supply = r#"{ "name": "v2", "kind": "voltage_source", "pins": { "p": "v33", "n": "gnd" },
          "voltage": { "value": 3.3, "unit": "V" } }"#;
    let panel = format!(
        r#"{{ "name": "lcd1", "kind": "st7789",
          "pins": {{ "VCC": "v33", "GND": "gnd", "CS": "{cs}", "SCLK": "clk", "DIN": "din",
                    "DC": "dc", "RST": "v33", "BL": "v33" }},
          "input_threshold": {{ "low": {{ "value": 0.3, "unit": "1" }},
                               "high": {{ "value": 0.7, "unit": "1" }} }},
          "ratings": {{ "rail_margin": {{ "value": 0.3, "unit": "V" }},
                       "supply_voltage": {{ "value": 4.6, "unit": "V" }} }} }}"#
    );
    let mut all = vec![supply.to_string(), panel];
    for (pin, line) in [("pb5", "clk"), ("pb3", "din"), ("pb1", "dc")] {
        all.push(resistor(&format!("rt{line}"), pin, line, 1e3));
        all.push(resistor(&format!("rb{line}"), line, "gnd", 2e3));
    }
    all.extend_from_slice(parts);
    let mut nets = vec!["v33", "clk", "din", "dc"];
    nets.extend_from_slice(extra);
    stepped_board(BURST_STOP, US, &nets, &all, mcu)
}

/// A run of `netlist` with no target of the test's own, its trace and diagnostics.
fn run_panel(netlist: &Netlist) -> (Trace, Vec<Diagnostic>) {
    let mut session = open(netlist, Vec::new(), BUDGET);
    session.warnings.clear();
    session.advance_to(Time::from_ps(BURST_STOP));
    let mut diagnostics = Vec::new();
    let trace = session.outcome(&mut diagnostics).trace.unwrap();
    (trace, diagnostics)
}

/// An LED that hangs on the panel's divided `CS` reads no record, and the bus has no pin of its
/// own there for a record to light it from, so the bus keeps its edges and the run goes on. The
/// bus once took records anyway, and the first one ended the run with
/// `chip.link_unsupported`, as the LED sat on the line of `CS`.
#[test]
fn an_led_on_a_divided_cs_keeps_the_edges() {
    let parts = [
        resistor("rtcs", "pb2", "cs", 1e3),
        resistor("rbcs", "cs", "gnd", 2e3),
        resistor("rled", "cs", "lcs", 1e3),
        led("ledcs", "lcs", "gnd"),
    ];
    let netlist = divided_panel(
        "cs",
        &["cs", "lcs"],
        &parts,
        atmega("vcc", SPI_BURST, MHZ_16, FUSES),
    );
    let (trace, diagnostics) = run_panel(&netlist);
    assert!(
        !(diagnostics.iter()).any(|d| matches!(d, Diagnostic::ChipLinkUnsupported { .. })),
        "{diagnostics:?}"
    );
    assert_eq!(edges(&trace, "PB5").len(), 16 * 12);
}

/// The burst at 8 MHz into a 5 V `st7789`, with an ohm in series and a farad to ground on its clock
/// and on its data line, each none at 0. With
/// `edges` another pin of the chip is on the clock too, which keeps the bus on its edges. How many
/// edges `SCK` has, and each warning. The burst comes too soon after power-on, in a pixel format
/// the panel does not take, and it warns of each only when it reads the command and the pixels.
fn loaded_panel(
    [clock, data]: [(f64, f64); 2],
    edges_too: bool,
) -> (usize, Vec<(&'static str, String)>) {
    let panel = r#"{ "name": "lcd1", "kind": "st7789",
          "pins": { "VCC": "vcc", "GND": "gnd", "CS": "pb2", "SCLK": "pb5", "DIN": "pb3",
                    "DC": "pb1", "RST": "vcc", "BL": "vcc" },
          "input_threshold": { "low": { "value": 0.3, "unit": "1", "typical": { "value": 0.5, "unit": "1" } },
                               "high": { "value": 0.7, "unit": "1", "typical": { "value": 0.5, "unit": "1" } } } }"#;
    let mut panel = panel.to_string();
    let mut parts = Vec::new();
    let mut nets = Vec::new();
    for (line, net, pin) in [(clock, "sck", "pb5"), (data, "mosi", "pb3")] {
        let (ohm, farads) = line;
        let far = if ohm > 0.0 { net } else { pin };
        if ohm > 0.0 {
            panel = panel.replace(&format!("\"{pin}\""), &format!("\"{net}\""));
            parts.push(resistor(&format!("r{net}"), pin, net, ohm));
            nets.push(net);
        }
        if farads > 0.0 {
            parts.push(capacitor(&format!("c{net}"), far, farads));
        }
    }
    parts.push(panel);
    let mut mcu: serde_json::Value = serde_json::from_str(&rated_atmega()).unwrap();
    if edges_too {
        mcu["pins"]["PD2"] = "pb5".into();
    }
    let netlist = stepped_board(BURST_STOP, US, &nets, &parts, mcu.to_string());
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.warnings.clear();
    session.advance_to(Time::from_ps(BURST_STOP));
    let recorded = results(session);
    let trace = recorded.trace().unwrap();
    let warned = (recorded.diagnostics().iter())
        .map(|d| match d {
            Diagnostic::ChipInputLevel(_) => (d.code(), d.message_with(&|r| r.to_string())),
            _ => (d.code(), format!("{:?}", d.refs())),
        })
        .collect();
    (edges(trace, "PB5").len(), warned)
}

/// Past a capacitor the line settles through, the panel reads from the records what it reads from
/// its edges. One too large for a record keeps the edges, and the panel reads those that come
/// through, 1 nF's without a word. Where the clock or the data line never gets to a level in time,
/// as on the bench, the panel names that line, how far it came and why.
#[test]
fn a_panel_reads_the_same_past_a_capacitor_from_records_and_edges() {
    let bare = loaded_panel([(0.0, 0.0); 2], false);
    assert_eq!(bare.1.len(), 2, "{bare:?}");
    for farads in [0.0, 22e-12, 100e-12] {
        let (records, edges) = {
            let lines = [(0.0, farads); 2];
            (loaded_panel(lines, false), loaded_panel(lines, true))
        };
        assert!(records.0 <= 1, "{farads} F: the bytes went as records");
        assert_eq!(edges.0, 16 * 12, "{farads} F");
        assert_eq!((&records.1, &edges.1), (&bare.1, &bare.1), "{farads} F");
    }
    let (sck, warned) = loaded_panel([(0.0, 1e-9); 2], false);
    assert!(sck > 1, "1 nF: the bus keeps its edges");
    assert_eq!(warned, bare.1, "1 nF");
    for slow in [(0.0, 10e-9), (1e3, 100e-12), (100.0, 1e-9)] {
        for (lines, pin) in [([slow, (0.0, 0.0)], "SCLK"), ([(0.0, 0.0), slow], "DIN")] {
            let (_, warned) = loaded_panel(lines, false);
            let levels: Vec<_> = (warned.iter())
                .filter(|(code, _)| *code == "chip.input_level")
                .collect();
            assert_eq!(levels.len(), 1, "{lines:?}: {warned:?}");
            let said = &levels[0].1;
            assert!(
                said.starts_with(&format!("#lcd1.pin.{pin} rose only to "))
                    && said.contains("too much for this clock"),
                "{said}"
            );
        }
    }
}

/// A panel's `CS` on a net that reaches no rail floats, so it is not tied low, and the bus
/// keeps its edges. It once took the bytes as if `CS` were tied
/// low, and drew the frame.
#[test]
fn a_floating_cs_is_not_tied() {
    let netlist = divided_panel("cs", &["cs"], &[], atmega("vcc", SPI_BURST, MHZ_16, FUSES));
    let (trace, _) = run_panel(&netlist);
    assert_eq!(edges(&trace, "PB5").len(), 16 * 12);
    // Pulled to ground through a resistor, it is tied, and the bytes go as records.
    let pull = [resistor("rcs", "cs", "gnd", 10e3)];
    let netlist = divided_panel(
        "cs",
        &["cs"],
        &pull,
        atmega("vcc", SPI_BURST, MHZ_16, FUSES),
    );
    let (trace, _) = run_panel(&netlist);
    assert!(edges(&trace, "PB5").len() <= 1);
}

/// The ATmega328P with its absolute maximum pin current and supply, DS40002061B §29.1.
fn rated_atmega() -> String {
    let mut mcu: serde_json::Value =
        serde_json::from_str(&atmega("vcc", SPI_BURST, MHZ_16, FUSES)).unwrap();
    mcu["ratings"] = serde_json::json!({
        "pin_current": { "value": 0.04, "unit": "A" },
        "supply_current": null,
        "rail_margin": null,
        "reset_voltage": null,
        "supply_voltage": { "value": 6.0, "unit": "V" },
    });
    mcu.to_string()
}

/// An LED load on `MOSI` through 1 kohm, as the Nano's L LED is on `SCK`, draws a few mA at
/// most, so the bus sends records. Through 5 ohm it could draw far past the pin's 40 mA and the
/// LED's own rating at the level a record never puts on the line, so the bus keeps its edges,
/// where the run solves that level and checks the ratings on it. It once sent records, and the
/// run warned of neither rating, and read a high under the panel's VIH as a high.
#[test]
fn an_led_load_that_could_pass_a_rating_keeps_the_edges() {
    for (ohm, records) in [(1e3, true), (5.0, false)] {
        let parts = [resistor("rled", "pb3", "l", ohm), led("ledm", "l", "gnd")];
        let netlist = divided_panel("gnd", &["l"], &parts, rated_atmega());
        let (trace, _) = run_panel(&netlist);
        let sck = edges(&trace, "PB5").len();
        assert_eq!(sck <= 1, records, "{ohm} ohm: {sck} SCK edges");
    }
}

/// A 0.1 W resistor of 330 ohm and a 75 mW LED, as on a Pro Mini, share the 6 V. Neither gets all
/// of it, which would pass the rating of each, so the bus sends records. A resistor of 140 ohm
/// passes its rating on its share too, so the bus keeps its edges.
#[test]
fn an_led_and_its_resistor_are_each_held_to_their_share() {
    for (ohm, records) in [(330.0, true), (140.0, false)] {
        let mut rled: serde_json::Value =
            serde_json::from_str(&resistor("rled", "pb3", "l", ohm)).unwrap();
        rled["ratings"] = serde_json::json!({ "power": { "value": 0.1, "unit": "W" } });
        let mut ledm: serde_json::Value = serde_json::from_str(&led("ledm", "l", "gnd")).unwrap();
        ledm["ratings"] = serde_json::json!({
            "current": { "value": 0.03, "unit": "A" }, "power": { "value": 0.075, "unit": "W" }
        });
        let parts = [rled.to_string(), ledm.to_string()];
        let netlist = divided_panel("gnd", &["l"], &parts, rated_atmega());
        let (trace, _) = run_panel(&netlist);
        let sck = edges(&trace, "PB5").len();
        assert_eq!(sck <= 1, records, "{ohm} ohm: {sck} SCK edges");
    }
}

/// A 5 V `st7789` straight on the pins, with an LED through 330 ohm on `MOSI`, and a high
/// stage of 400 ohm, so the LED's current pulls the high down under the panel's VIH. The
/// record's level check solves the LED with its own law, so it warns at the high the pin
/// holds, and the panel takes nothing. It once left the LED out and read the full 5 V.
#[test]
fn an_led_load_on_mosi_holds_the_high_the_line_reaches() {
    let mut mcu: serde_json::Value =
        serde_json::from_str(&atmega("vcc", SPI_BURST, MHZ_16, FUSES)).unwrap();
    mcu["output"]["high_resistance"]["value"] = 400.0.into();
    let panel = r#"{ "name": "lcd1", "kind": "st7789",
          "pins": { "VCC": "vcc", "GND": "gnd", "CS": "pb2", "SCLK": "pb5", "DIN": "pb3",
                    "DC": "pb1", "RST": "vcc", "BL": "vcc" },
          "input_threshold": { "low": { "value": 0.3, "unit": "1" },
                               "high": { "value": 0.7, "unit": "1" } },
          "ratings": { "rail_margin": { "value": 0.3, "unit": "V" },
                       "supply_voltage": { "value": 6.0, "unit": "V" } } }"#;
    let parts = [
        panel.to_string(),
        resistor("rled", "pb3", "l", 330.0),
        led("ledm", "l", "gnd"),
    ];
    let netlist = stepped_board(BURST_STOP, US, &["l"], &parts, mcu.to_string());
    let (trace, diagnostics) = run_panel(&netlist);
    assert!(edges(&trace, "PB5").len() <= 1, "the bytes went as records");
    let high = (diagnostics.iter())
        .find_map(|diagnostic| match diagnostic {
            Diagnostic::ChipLinkLevels(levels)
                if levels.limit == LinkLimit::Vih && levels.net.to_string() == "#net.pb3" =>
            {
                Some(levels.volts)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("MOSI warns its high: {diagnostics:?}"));
    // The pin's high, from the LED's law: 5 V less 400 ohm of the current the LED draws
    // through 330 ohm and its series resistance, which the junction's voltage sets.
    let (is, n, rs) = (6.711e-10, 4.427, 2.115);
    let nvt = n * crate::semiconductor::junction::Junction::VT;
    let (mut lo, mut hi) = (0.0, 5.0 / 730.0);
    for _ in 0..200 {
        let i = 0.5 * (lo + hi);
        let vj = nvt * libm::log(1.0 + i / is);
        if 5.0 - i * (400.0 + 330.0 + rs) - vj > 0.0 {
            lo = i;
        } else {
            hi = i;
        }
    }
    let pin = 5.0 - 400.0 * lo;
    assert!((3.0..3.5).contains(&pin), "{pin} V");
    // It reaches all but a little of that inside half the 8 MHz clock.
    assert!(high < pin && pin - high < 0.01, "{high} V against {pin} V");
}

#[test]
fn only_sck_and_mosi_of_a_bus_that_runs_as_records_say_so() {
    let netlist = netlist(SPI_BURST, BURST_STOP, US, &[]);
    let mut session = session(&netlist);
    // Only once the firmware sets `SPE` and `MSTR`, which it has by 10 us. Before that the pins
    // are plain port pins.
    for (until, on) in [(0, false), (10 * US, true)] {
        session.advance_to(Time::from_ps(until));
        for (pin, records) in [("PB5", on), ("PB3", on), ("PB0", false), ("PB2", false)] {
            let k = signal(&session, pin);
            assert_eq!(
                session.runs_as_records(k),
                records.then_some("SPI"),
                "{pin} at {until} ps"
            );
        }
    }
    // With no target, the bus is not armed and runs on its edges.
    let unarmed = open(&netlist, Vec::new(), BUDGET);
    assert_eq!(unarmed.runs_as_records(signal(&unarmed, "PB5")), None);
}

#[test]
fn records_and_edges_keep_the_firmware_on_the_same_cycles() {
    let netlist = netlist(SPI_BURST, BURST_STOP, US, &[]);
    let (_, records, _) = finish(session(&netlist), BURST_STOP);
    let mut unarmed = open(&netlist, Vec::new(), BUDGET);
    unarmed.advance_to(Time::from_ps(BURST_STOP));
    let on_edges = unarmed.outcome(&mut Vec::new()).trace.unwrap();
    assert_eq!(edges(&on_edges, "PB5").len(), 16 * 12);
    for pin in ["PB0", "PB1", "PB2"] {
        assert_eq!(edges(&records, pin), edges(&on_edges, pin), "{pin}");
    }
    assert_eq!(edges(&records, "PB0").len(), 1, "the firmware finished");
}

const FILL_STOP: u64 = 200_000 * US;

/// A 240 x 240 RGB565 frame is one record after its command's.
#[test]
fn a_full_frame_is_one_record() {
    let netlist = netlist(SPI_FILL, FILL_STOP, 100 * US, &[]);
    let (taken, trace, diagnostics) = finish(session(&netlist), FILL_STOP);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    assert_eq!(taken.len(), 2);
    assert_eq!(data(&taken)[0], [0x2C]);
    let frame: Vec<u8> = (0..225)
        .flat_map(|_| (1..=512u16).rev().map(|n| n.to_le_bytes()[0]))
        .collect();
    assert_eq!(data(&taken)[1], frame);
    assert_eq!(edges(&trace, "PB0").len(), 1, "the firmware finished");
}

/// An `st7789` whose bus keeps its edges has its `SCLK` line judged by the edge check as a
/// clock, and its `DIN` line against that clock, though the panel names neither as a signal.
/// 1 uF of wiring on each takes each edge past a quarter of the 8 MHz clock's gap, so each warns
/// `net.slow_edge`.
#[test]
fn a_panels_sclk_and_din_lines_are_judged_against_its_clock() {
    let panel = r#"{ "name": "lcd1", "kind": "st7789",
          "pins": { "VCC": "vcc", "GND": "gnd", "CS": "pb2", "SCLK": "pb5", "DIN": "pb3",
                    "DC": "pb1", "RST": "vcc", "BL": "vcc" },
          "input_threshold": { "low": { "value": 0.3, "unit": "1" },
                               "high": { "value": 0.7, "unit": "1" } } }"#;
    let mut mcu: serde_json::Value =
        serde_json::from_str(&atmega("vcc", SPI_BURST, MHZ_16, FUSES)).unwrap();
    mcu["pins"]["PD2"] = "pb5".into();
    let mut netlist = stepped_board(BURST_STOP, US, &[], &[panel.to_string()], mcu.to_string());
    for name in ["pb5", "pb3"] {
        let id = net(&netlist, name);
        netlist.set_wiring(id, 1e-6);
    }
    let mut session = open(&netlist, Vec::new(), BUDGET);
    session.warnings.clear();
    session.advance_to(Time::from_ps(BURST_STOP));
    let mut diagnostics = Vec::new();
    let trace = session.outcome(&mut diagnostics).trace.unwrap();
    assert_eq!(
        edges(&trace, "PB5").len(),
        16 * 12,
        "the bus keeps its edges"
    );
    let slow: Vec<String> = (diagnostics.iter())
        .filter_map(|diagnostic| match diagnostic {
            Diagnostic::NetSlowEdge(edge) => Some(edge.net.to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(slow, ["#net.pb5", "#net.pb3"], "{diagnostics:?}");
}

/// An SD card takes records where a port pin of its own selects it on a bus with nothing else.
/// It reads its pins on every other bus of an ATmega328P: with a capacitor on `SCK`, with its
/// `CS` tied, and on pins a sketch toggles by hand.
#[test]
fn an_sd_card_reads_its_pins_where_no_record_reaches_it() {
    let card = |cs: &str, sclk: &str| {
        format!(
            r#"{{ "name": "sd", "kind": "sd_card",
              "pins": {{ "VCC": "vcc", "GND": "gnd", "CS": "{cs}", "SCLK": "{sclk}",
                        "DI": "pb3", "DO": "pb4" }},
              "output": {{ "high_drop": {{ "value": 0.0, "unit": "V" }},
                          "high_resistance": {{ "value": 50.0, "unit": "ohm" }},
                          "low_drop": {{ "value": 0.0, "unit": "V" }},
                          "low_resistance": {{ "value": 50.0, "unit": "ohm" }} }},
              "input_threshold": {{ "low": {{ "value": 0.25, "unit": "1" }},
                                   "high": {{ "value": 0.625, "unit": "1" }} }},
              "blocks": 1024 }}"#
        )
    };
    let load = capacitor("csck", "pb5", 100e-12);
    for (label, parts, records) in [
        ("its own pin", vec![card("pb2", "pb5")], true),
        ("a capacitor", vec![card("pb2", "pb5"), load], false),
        ("tied", vec![card("gnd", "pb5")], false),
        ("by hand", vec![card("pb2", "pd3")], false),
    ] {
        let netlist = netlist(SPI_BURST, BURST_STOP, US, &parts);
        let circuit = crate::newton::Circuit::new(netlist).unwrap();
        let card = (circuit.actives.iter())
            .find(|chip| matches!(chip.core, Core::Device(_)))
            .unwrap();
        assert_eq!(card.takes.spi.is_some(), records, "{label}");
    }
}
