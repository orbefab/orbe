//! `chip.floating_input` on `packages/engine/tests/circuits/atmega-button`: PD2 reads a button
//! to ground. `button.S` turns PD2's pull-up on; with that `SBI` made a `CBI`, the pull-up stays
//! off and nothing but the chip's own leakage holds PD2's net while the button is open.

use std::fs;

use crate::runs::common::repo;
use orbe_engine::diagnostic::Diagnostic;
use orbe_engine::timestamp::Timestamp;

/// `button.hex` with `SBI PORTD,2` (`0x9A5A`) made `CBI PORTD,2` (`0x985A`), its checksum 2 up.
const NO_PULL_UP: &str =
    ":1000000052985A98259A09B1009502FB15B115F935\n:0400100015B9F9CF56\n:00000001FF\n";

/// `ldi r24,0`, `ldi r25,0`, then `adiw r24,1` and `brne` 65,536 times, 4 cycles each, then
/// `in r16,PIND` on a loop: the first read of PD2 is at cycle 262,148, 16.38 ms in, and no
/// drive ever changes.
const LATE_READ: &str = ":0C00000080E090E00196F1F709B1FECF1E\n:00000001FF\n";

const MS: u64 = 1_000_000_000;

/// The fixture cut to 60 ms with the button held `initial` until `release_ps`, if ever.
fn netlist(pull_up: bool, initial: &str, release_ps: Option<u64>) -> serde_json::Value {
    let events: Vec<_> = release_ps.map(|t_ps| (t_ps, "open")).into_iter().collect();
    moved(pull_up, initial, &events, 60 * MS)
}

/// The fixture cut to `stop_ps` with the button held `initial` and then in each state of
/// `events` from its time.
fn moved(pull_up: bool, initial: &str, events: &[(u64, &str)], stop_ps: u64) -> serde_json::Value {
    let text = fs::read_to_string(repo(
        "packages/engine/tests/circuits/atmega-button/netlist.json",
    ))
    .unwrap();
    let mut netlist: serde_json::Value = serde_json::from_str(&text).unwrap();
    netlist["analysis"]["transient"] = serde_json::json!({
        "stop_ps": stop_ps, "max_step_ps": 100_000_000u64, "grid_ps": 100_000_000u64
    });
    let events: Vec<_> = (events.iter())
        .map(|(t_ps, state)| serde_json::json!({ "t_ps": t_ps, "state": state }))
        .collect();
    let switch = part(&mut netlist, "sw1");
    switch["initial"] = initial.into();
    switch["events"] = events.into();
    switch["bounce"] = serde_json::Value::Null;
    if !pull_up {
        part(&mut netlist, "u1")["firmware"] = NO_PULL_UP.into();
    }
    netlist
}

fn part<'n>(netlist: &'n mut serde_json::Value, name: &str) -> &'n mut serde_json::Value {
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|part| part["name"] == name)
        .unwrap()
}

fn resistor(netlist: &mut serde_json::Value, a: &str, b: &str) {
    netlist["parts"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!({
            "name": "r2", "kind": "resistor", "pins": { "a": a, "b": b },
            "resistance": { "value": 10_000.0, "unit": "ohm" },
            "ratings": { "power": null }
        }));
}

fn floating(netlist: &serde_json::Value) -> Vec<Diagnostic> {
    orbe_engine::run(
        netlist.to_string().as_bytes(),
        Timestamp::from_unix_seconds(0),
    )
    .results
    .diagnostics()
    .iter()
    .filter(|d| d.code() == "chip.floating_input")
    .cloned()
    .collect()
}

#[test]
fn a_read_input_with_its_pull_up_off_and_its_button_open_warns_once_naming_its_pin() {
    let found = floating(&netlist(false, "open", None));
    assert_eq!(found.len(), 1, "{found:?}");
    let refs: Vec<String> = found[0].refs().iter().map(ToString::to_string).collect();
    assert_eq!(refs, ["#u1.pin.PD2", "#net.pd2"]);
    // The loop's first `IN PIND` is at cycle 6 at 16 MHz; the warning names the step after it.
    let at = found[0].at().unwrap().as_ps();
    assert!((375_000..100_000_000).contains(&at), "at {at} ps");
    let json = serde_json::to_value(&found[0]).unwrap();
    assert_eq!(json["severity"], "warning");
    let message = json["message"].as_str().unwrap();
    assert!(
        message.starts_with(&format!(
            "#u1.pin.PD2 floats on #net.pd2 at {at} ps, and the firmware has taken in its level since the pin last became an input with its pull-up off"
        )),
        "{message}"
    );
    assert!(
        message.ends_with("add a pull-up or a pull-down resistor, or turn the pin's pull-up on")
    );
}

/// A landing commits only a core that stops there, so the copy that answers when the
/// firmware first read a pin is the one run ahead.
#[test]
fn a_read_long_after_the_last_drive_change_warns_at_that_read() {
    let mut netlist = netlist(true, "open", None);
    part(&mut netlist, "u1")["firmware"] = LATE_READ.into();
    netlist["analysis"]["transient"]["stop_ps"] = (80 * MS).into();
    netlist["analysis"]["transient"]["max_step_ps"] = 1_000_000_000u64.into();
    let found = floating(&netlist);
    assert_eq!(found.len(), 1, "{found:?}");
    let first_read = 262_148 * 62_500;
    let at = found[0].at().unwrap().as_ps();
    assert!(
        (first_read..first_read + 1_000_000_000).contains(&at),
        "at {at} ps"
    );
}

/// `button.S` drives PB5 low from cycle 6, so a resistor from PD2 to PB5 pulls PD2 down.
#[test]
fn a_resistor_to_a_pin_the_chip_drives_keeps_it_quiet() {
    let mut netlist = netlist(false, "open", None);
    resistor(&mut netlist, "pd2", "pb5");
    assert!(floating(&netlist).is_empty());
}

/// `in r16,PIND`, `andi r16,K`, `out PORTB,r16`, `rjmp .-8`. PD2 is read when the mask keeps
/// its bit, and not when the sketch reads PD3 alone.
#[test]
fn a_pin_the_firmware_masks_out_of_its_port_is_not_read() {
    for (hex, read) in [
        (":0800000009B1047005B9FCCF41\n:00000001FF\n", 1),
        (":0800000009B1087005B9FCCF3D\n:00000001FF\n", 0),
    ] {
        let mut netlist = netlist(false, "open", None);
        part(&mut netlist, "u1")["firmware"] = hex.into();
        assert_eq!(floating(&netlist).len(), read, "{hex}");
    }
}

/// A closed button joins PD2 to ground. Once it has stayed open the warning names the step after
/// it opened.
#[test]
fn a_closed_button_holds_the_input_until_it_opens() {
    assert!(floating(&netlist(false, "closed", None)).is_empty());
    let found = floating(&netlist(false, "closed", Some(500_000_000)));
    assert_eq!(found.len(), 1, "{found:?}");
    let at = found[0].at().unwrap().as_ps();
    assert!((500_000_000..600_000_000).contains(&at), "at {at} ps");
}

/// `sbi PORTD,2`, `in r16,PIND`, `cbi PORTD,2`, `rjmp .`: the only read of PD2 is while its
/// pull-up is on, and the pull-up then turns off for good.
const READ_UNDER_PULL_UP: &str = ":080000005A9A09B15A98FFCF8A\n:00000001FF\n";

/// `in r16,PIND`, `sbi PORTD,2`, `rjmp .`: PD2 is read while its pull-up is still off, then
/// the pull-up turns on.
const READ_THEN_PULL_UP: &str = ":0600000009B15A9AFFCF7E\n:00000001FF\n";

/// `in r16,PIND`, `sbi PORTD,2`, `cbi PORTD,2`, `rjmp .`: PD2 is read with its pull-up off,
/// then the pull-up turns on and off again, and PD2 is never read after.
const READ_THEN_PULL_UP_ON_AND_OFF: &str = ":0800000009B15A9A5A98FFCF8A\n:00000001FF\n";

/// A read under the pull-up reads a held level. Once the pull-up turns off nothing reads PD2,
/// so the open button warns of nothing.
#[test]
fn a_read_under_the_pull_up_is_no_read_once_the_pull_up_turns_off() {
    let mut netlist = netlist(false, "open", None);
    part(&mut netlist, "u1")["firmware"] = READ_UNDER_PULL_UP.into();
    assert_eq!(floating(&netlist), []);
}

/// PD2 is read while it floats, but its pull-up holds it a cycle later.
#[test]
fn a_read_just_before_the_pull_up_turns_on_is_quiet() {
    let mut netlist = netlist(false, "open", None);
    part(&mut netlist, "u1")["firmware"] = READ_THEN_PULL_UP.into();
    assert_eq!(floating(&netlist), []);
}

/// The closed button holds PD2 at its only read. The pull-up turns on and off after it, so
/// once the button opens at 0.5 ms PD2 floats with no read since its pull-up went off.
#[test]
fn a_read_before_the_pull_up_turned_on_and_off_is_no_read_of_the_later_float() {
    let mut netlist = netlist(false, "closed", Some(500_000_000));
    part(&mut netlist, "u1")["firmware"] = READ_THEN_PULL_UP_ON_AND_OFF.into();
    assert_eq!(floating(&netlist), []);
}

/// A contact on the move leaves PD2 open for 50 ms at most. Two moves with PD2 joined between them
/// are two short floats, and one that lasts any longer warns, at the step after it began.
#[test]
fn only_a_float_longer_than_a_contacts_move_warns() {
    const NONE: [u64; 0] = [];
    let warned = |events: &[(u64, &str)], stop_ps: u64| {
        let found = floating(&moved(false, "closed", events, stop_ps));
        (found.iter().map(|d| d.at().unwrap().as_ps()))
            .map(|at| at / MS)
            .collect::<Vec<_>>()
    };
    let end = 120 * MS;
    let (open, closed) = ("open", "closed");
    assert_eq!(warned(&[(5 * MS, open), (55 * MS, closed)], end), NONE);
    assert_eq!(warned(&[(5 * MS, open), (56 * MS, closed)], end), [5]);
    let twice = [
        (5 * MS, open),
        (45 * MS, closed),
        (46 * MS, open),
        (86 * MS, closed),
    ];
    assert_eq!(warned(&twice, end), NONE);
    // It stays open after two short floats, and the warning names the one that lasted.
    assert_eq!(warned(&twice[..3], end), [46]);
    // The run ends before the time is up.
    assert_eq!(warned(&[(5 * MS, open)], 55 * MS), NONE);
}

/// `in r16,PIND`, then `rjmp .`, or `ldi r17,5`, `out SMCR,r17`, `sleep` before it. One read is
/// enough, and the time runs on while the chip sleeps in power-down.
#[test]
fn a_pin_read_once_warns_though_the_chip_never_reads_again_or_sleeps() {
    for hex in [
        ":0400000009B1FFCF74\n:00000001FF\n",
        ":0A00000009B115E013BF8895FFCF8A\n:00000001FF\n",
    ] {
        let mut netlist = netlist(false, "open", None);
        part(&mut netlist, "u1")["firmware"] = hex.into();
        let found = floating(&netlist);
        assert_eq!(found.len(), 1, "{hex}: {found:?}");
        assert!(found[0].at().unwrap().as_ps() < MS, "{hex}: {found:?}");
    }
}
