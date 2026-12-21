//! SPI master bytes as records. A host that arms [`Bridge::hold_spi`] takes each burst on one
//! chip select as one `Spi` record, ending at the next drive change, while `SCK` and `MOSI` stay
//! where they are. Every other pin, and the firmware, keep the cycles the edges give them.

use crate::common::{cbi, in_io, ldi, out, sbi, sbrs, spin};

use orbe_mcu::{Fault, Mcu, Sent, SentKind, Setting, SpiPins};
use orbe_microchip::{Bootloader, Bridge, FuseBytes, Pad, Port, SPI_IDLE_MS, port_index};
use orbe_model::{Cs, Drive, Lanes, Miso, Spi, Time};

const DDRB_IO: u16 = 0x04;
const PORTB_IO: u16 = 0x05;
const SPCR_IO: u16 = 0x2C;
const SPSR_IO: u16 = 0x2D;
const SPDR_IO: u16 = 0x2E;

const SPE: u16 = 1 << 6;
const DORD: u16 = 1 << 5;
const MSTR: u16 = 1 << 4;
const CPOL: u16 = 1 << 3;
const CPHA: u16 = 1 << 2;
const SPI2X: u16 = 1 << 0;

/// Picoseconds in one cycle of the 16 MHz crystal.
const CYCLE_PS: u64 = 62_500;

const DC: Pad = Pad::Port(Port::B, 1);
const CS: Pad = Pad::Port(Port::B, 2);
const MOSI: Pad = Pad::Port(Port::B, 3);
const MISO: Pad = Pad::Port(Port::B, 4);
const SCK: Pad = Pad::Port(Port::B, 5);

/// `rjmp .-6`, back to the `in` two words before it.
const BACK_TO_POLL: u16 = 0xCFFD;

/// Writes `byte` to `SPDR`, then polls `SPIF`.
fn send(byte: u8) -> [u16; 5] {
    [
        ldi(16, u16::from(byte)),
        out(16, SPDR_IO),
        in_io(17, SPSR_IO),
        sbrs(17, 7),
        BACK_TO_POLL,
    ]
}

/// `DC`, `CS`, `MOSI` and `SCK` outputs, `CS` high, the master on in `spcr`'s mode at `fosc/2`,
/// then `CS` low.
fn setup(spcr: u16) -> Vec<u16> {
    vec![
        ldi(16, 0b0010_1110),
        out(16, DDRB_IO),
        sbi(PORTB_IO, 2),
        ldi(16, SPE | MSTR | spcr),
        out(16, SPCR_IO),
        ldi(16, SPI2X),
        out(16, SPSR_IO),
        cbi(PORTB_IO, 2),
    ]
}

/// A command byte with `DC` low, then three data bytes with `DC` high, then `CS` high.
fn command_then_data(spcr: u16) -> Vec<u16> {
    let mut words = setup(spcr);
    words.extend(send(0x2C));
    words.push(sbi(PORTB_IO, 1));
    for byte in [0x11, 0x22, 0x33] {
        words.extend(send(byte));
    }
    words.push(sbi(PORTB_IO, 2));
    words.push(spin());
    words
}

fn bridge(words: &[u16]) -> Bridge {
    let flash: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let fuses = FuseBytes {
        low: 0xFF,
        high: 0xDE,
        extended: 0xFD,
    };
    Bridge::new(16_000_000, fuses, Bootloader::None, &flash)
}

fn armed(words: &[u16]) -> Bridge {
    let mut bridge = bridge(words);
    bridge.hold_spi(&[port_index(CS)], false);
    bridge
}

/// Every stop with the drives it leaves, and the records it hands over.
#[derive(Debug, Default, PartialEq)]
struct Run {
    stops: Vec<(Time, Vec<Drive>)>,
    records: Vec<Sent>,
}

/// Runs to `cycles`, `step` cycles a call.
fn run(mut bridge: Bridge, cycles: u64, step: u64) -> Run {
    let mut out = Run::default();
    let mut limit = 0;
    while limit < cycles {
        limit = (limit + step).min(cycles);
        while let Some(stop) = bridge.run_until(Time::from_ps(limit * CYCLE_PS)) {
            out.stops.push((stop.at, bridge.drive().to_vec()));
            if stop.record {
                bridge.take_sent(|sent| out.records.push(sent));
            } else {
                bridge.take_sent(|sent| panic!("a record at a stop without one: {sent:?}"));
            }
        }
    }
    out
}

/// Runs `bridge` to `cycles` in one call, or to the stop that refuses.
fn run_refused(bridge: &mut Bridge, cycles: u64) -> Run {
    let mut out = Run::default();
    while let Some(stop) = bridge.run_until(Time::from_ps(cycles * CYCLE_PS)) {
        out.stops.push((stop.at, bridge.drive().to_vec()));
        if stop.record {
            bridge.take_sent(|sent| out.records.push(sent));
        }
        if bridge.fault().is_some() {
            break;
        }
    }
    out
}

/// The stops where a pin other than `SCK` and `MOSI` changed, with every pin but those two.
fn other_pins(run: &Run) -> Vec<(Time, Vec<Drive>)> {
    let skip = [port_index(SCK), port_index(MOSI)];
    let mut out: Vec<(Time, Vec<Drive>)> = Vec::new();
    let mut last: Option<Vec<Drive>> = None;
    for (at, drives) in &run.stops {
        let kept: Vec<Drive> = drives
            .iter()
            .enumerate()
            .filter(|(k, _)| !skip.contains(k))
            .map(|(_, &drive)| drive)
            .collect();
        if last.as_ref() != Some(&kept) {
            out.push((*at, kept.clone()));
            last = Some(kept);
        }
    }
    out
}

/// How many times `pad` changed drive across the run's stops.
fn changes(run: &Run, pad: Pad) -> usize {
    let k = port_index(pad);
    run.stops
        .windows(2)
        .filter(|pair| pair[0].1[k] != pair[1].1[k])
        .count()
}

/// The last stop where `pad` changed to `drive`.
fn when(run: &Run, pad: Pad, drive: Drive) -> Time {
    let k = port_index(pad);
    run.stops
        .windows(2)
        .rfind(|pair| pair[0].1[k] != drive && pair[1].1[k] == drive)
        .map(|pair| pair[1].0)
        .expect("the pin changed")
}

fn spi(record: &Sent) -> &Spi {
    let SentKind::Spi { spi, .. } = &record.kind else {
        panic!("an SPI record: {record:?}");
    };
    spi
}

#[test]
fn a_burst_is_one_record_for_each_cs_and_dc_window() {
    let words = command_then_data(0);
    let run = run(armed(&words), 2_000, 2_000);
    let dc_high = when(&run, DC, Drive::High);
    let cs_high = when(&run, CS, Drive::High);
    assert_eq!(run.records.len(), 2, "{:?}", run.records);
    let [command, data] = &run.records[..] else {
        unreachable!()
    };
    let expected = |bytes: &[u8], cs| Spi {
        phases: Vec::new(),
        lanes: Lanes::One,
        data: bytes.into(),
        clock_hz: 8_000_000,
        cs,
        miso: Miso::None,
    };
    assert_eq!(spi(command), &expected(&[0x2C], Cs::Held));
    assert_eq!(spi(data), &expected(&[0x11, 0x22, 0x33], Cs::Released));
    assert_eq!((command.end, data.end), (dc_high, cs_high));
    assert!(command.start < command.end && dc_high < data.start);
    assert_eq!((command.peripheral, command.pin), ("SPI", "PB2"));
    let SentKind::Spi { pins, .. } = &data.kind else {
        unreachable!()
    };
    assert_eq!(
        *pins,
        SpiPins {
            cs: Some(port_index(CS)),
            sclk: Some(port_index(SCK)),
            data: [Some(port_index(MOSI)), Some(port_index(MISO)), None, None],
        }
    );
    assert_eq!((changes(&run, SCK), changes(&run, MOSI)), (0, 0));
}

/// A target whose `CS` is tied low, as a display wired with `CS` to ground is, takes the bytes
/// no pin of the chip selects. Each burst still ends at a drive change, here `DC` and then the
/// pin the firmware toggles as its `CS`, and names no `CS` of its own, which it never releases.
#[test]
fn a_bus_with_a_tied_target_sends_the_bytes_no_pin_selects() {
    let words = command_then_data(0);
    let mut tied = bridge(&words);
    tied.hold_spi(&[], true);
    let held = run(tied, 2_000, 2_000);
    let dc_high = when(&held, DC, Drive::High);
    let cs_high = when(&held, CS, Drive::High);
    let [command, data] = &held.records[..] else {
        panic!("two records: {:?}", held.records);
    };
    let bytes = |record: &Sent| (spi(record).data.to_vec(), spi(record).cs);
    assert_eq!(bytes(command), (vec![0x2C], Cs::Held));
    assert_eq!(bytes(data), (vec![0x11, 0x22, 0x33], Cs::Held));
    assert_eq!((command.end, data.end), (dc_high, cs_high));
    assert_eq!((command.peripheral, command.pin), ("SPI", "PB5"));
    let SentKind::Spi { pins, .. } = &data.kind else {
        unreachable!()
    };
    assert_eq!(pins.cs, None);
    assert_eq!((changes(&held, SCK), changes(&held, MOSI)), (0, 0));

    let mut disarmed = bridge(&words);
    disarmed.hold_spi(&[], false);
    let edges = run(disarmed, 2_000, 2_000);
    assert!(edges.records.is_empty(), "{:?}", edges.records);
    assert!(changes(&edges, SCK) > 0);
}

/// A sketch for a display with `CS` tied, as `Adafruit_ST7789 tft(-1, DC, -1)` is, drives no
/// pin after its last bytes. The burst still ends, once the bus has sat idle for
/// [`SPI_IDLE_MS`], so the target takes every byte. It once waited for a drive change that
/// never came, and the last bytes the sketch sent reached no target. A burst that ends this way
/// gives the same stops and records however the run is split.
#[test]
fn a_burst_no_drive_change_ends_ends_once_the_bus_is_idle() {
    let mut words = setup(0);
    for byte in [0x2C, 0x11, 0x22] {
        words.extend(send(byte));
    }
    words.push(spin());
    let idle = 16_000_000 * SPI_IDLE_MS / 1000;
    let cycles = 3 * idle;
    let tied = || {
        let mut bridge = bridge(&words);
        bridge.hold_spi(&[], true);
        bridge
    };
    let whole = run(tied(), cycles, cycles);
    let [record] = &whole.records[..] else {
        panic!("one record: {:?}", whole.records);
    };
    assert_eq!(spi(record).data.to_vec(), [0x2C, 0x11, 0x22]);
    assert_eq!(spi(record).cs, Cs::Held);
    // The last byte's `SPIF` is 16 cycles after its `SPDR` write at `fosc/2`, and the record
    // ends the idle wait after it.
    let last = record.end.as_ps() / CYCLE_PS - idle;
    assert!(
        record.start.as_ps() / CYCLE_PS < last && last < 200,
        "{record:?}"
    );
    for step in [1_000, 7_777, idle, idle + 1] {
        assert_eq!(run(tied(), cycles, step), whole, "step {step}");
    }
}

#[test]
fn held_bytes_keep_every_other_pin_and_the_firmware_on_their_cycles() {
    let words = command_then_data(0);
    let held = run(armed(&words), 2_000, 2_000);
    let edges = run(bridge(&words), 2_000, 2_000);
    assert!(edges.records.is_empty());
    assert_eq!(changes(&edges, SCK), 4 * 16);
    assert_eq!(other_pins(&held), other_pins(&edges));
}

#[test]
fn a_byte_that_cannot_be_a_record_on_an_armed_bus_is_refused() {
    // Mode 1 samples on the falling edge.
    let falling = armed(&command_then_data(CPHA));
    // `DC` is low with `CS` under the command byte, so two chip selects are low.
    let mut two = bridge(&command_then_data(0));
    two.hold_spi(&[port_index(CS), port_index(DC)], false);
    for (label, mut bridge, what) in [
        ("mode 1", falling, "mode 1 or 2"),
        ("two selects", two, "two chip selects"),
    ] {
        let run = run_refused(&mut bridge, 2_000);
        assert!(run.records.is_empty(), "{label}: {:?}", run.records);
        let (_, fault) = bridge.fault().unwrap_or_else(|| panic!("{label} refuses"));
        assert!(
            matches!(
                fault,
                Fault::UnsupportedSetting {
                    peripheral: "SPI",
                    setting: Setting::Unsimulated(text),
                    ..
                } if text.contains(what)
            ),
            "{label}: {fault:?}"
        );
    }
}

#[test]
fn a_byte_in_mode_1_on_a_bus_that_is_not_armed_goes_on_its_edges() {
    let mut bridge = bridge(&command_then_data(CPHA));
    let run = run_refused(&mut bridge, 2_000);
    assert!(bridge.fault().is_none());
    assert_eq!(changes(&run, SCK), 4 * 16);
}

#[test]
fn mode_3_and_lsb_first_hold_as_a_target_reads_them() {
    let run = run(armed(&command_then_data(CPOL | CPHA | DORD)), 2_000, 2_000);
    let data: Vec<&[u8]> = run.records.iter().map(|r| &spi(r).data[..]).collect();
    assert_eq!(data, [&[0x34][..], &[0x88, 0x44, 0xCC][..]]);
    // `SCK` rises once, to its idle level as the master starts.
    assert_eq!((changes(&run, SCK), changes(&run, MOSI)), (1, 0));
}

#[test]
fn split_runs_give_the_same_stops_and_records() {
    let words = command_then_data(0);
    let whole = run(armed(&words), 2_000, 2_000);
    for step in [1, 3, 7, 16] {
        assert_eq!(run(armed(&words), 2_000, step), whole, "step {step}");
    }
}

#[test]
fn a_byte_its_cs_rises_under_reaches_no_target() {
    let mut words = setup(0);
    // `CS` rises one cycle into the byte, before `SPIF`.
    words.extend([
        ldi(16, 0xAA),
        out(16, SPDR_IO),
        sbi(PORTB_IO, 2),
        in_io(17, SPSR_IO),
        sbrs(17, 7),
        BACK_TO_POLL,
    ]);
    words.push(cbi(PORTB_IO, 2));
    words.extend(send(0x55));
    words.push(sbi(PORTB_IO, 2));
    words.push(spin());
    let run = run(armed(&words), 2_000, 2_000);
    let data: Vec<&[u8]> = run.records.iter().map(|r| &spi(r).data[..]).collect();
    assert_eq!(data, [&[0x55][..]]);
}

#[test]
fn the_hold_outlasts_the_power_on_reset() {
    let words = command_then_data(0);
    let mut bridge = armed(&words);
    bridge.power_on();
    // Table 9-4 with `CKSEL0` 1 and `SUT` 11: 16K CK, 14 CK and 65 ms, then the program.
    let start = 16_384 + 14 + 1_040_000;
    let run = run(bridge, start + 2_000, start + 2_000);
    assert_eq!(run.records.len(), 2, "{:?}", run.records);
    // `SCK` goes from the reset's off to low once, as `DDRB` makes it an output.
    assert_eq!(changes(&run, SCK), 1);
}

/// `CS` as the latch of a chain of shift registers, which the host arms with
/// [`Bridge::hold_shift_spi`].
fn latched(words: &[u16]) -> Bridge {
    let mut bridge = bridge(words);
    bridge.hold_shift_spi(&[port_index(CS)], [false; 2]);
    bridge
}

#[test]
fn a_latch_ends_each_record_on_a_bus_into_shift_registers() {
    let mut words = setup(0);
    words.extend(send(0x0C));
    words.extend(send(0x01));
    words.extend([sbi(PORTB_IO, 2), cbi(PORTB_IO, 2)]);
    words.extend(send(0x0A));
    words.extend(send(0x03));
    words.extend([sbi(PORTB_IO, 2), spin()]);
    let mut bridge = latched(&words);
    let run = run_refused(&mut bridge, 2_000);
    assert!(bridge.fault().is_none(), "{:?}", bridge.fault());
    let data: Vec<&[u8]> = run.records.iter().map(|r| &spi(r).data[..]).collect();
    assert_eq!(data, [&[0x0C, 0x01][..], &[0x0A, 0x03][..]]);
    assert!(changes(&run, SCK) <= 1);
}

/// A latch that rises while a byte shifts latches part of that byte into a shift register,
/// which no record carries. A bus into shift registers refuses it where a display's bus drops
/// the byte its `CS` rose under.
#[test]
fn a_latch_that_rises_while_a_byte_shifts_is_refused() {
    let mut words = setup(0);
    words.extend([
        ldi(16, 0xAA),
        out(16, SPDR_IO),
        sbi(PORTB_IO, 2),
        in_io(17, SPSR_IO),
        sbrs(17, 7),
        BACK_TO_POLL,
        spin(),
    ]);
    let mut bridge = latched(&words);
    let run = run_refused(&mut bridge, 2_000);
    assert!(run.records.is_empty(), "{:?}", run.records);
    let (_, fault) = bridge.fault().expect("the latch refuses");
    assert!(
        matches!(
            fault,
            Fault::UnsupportedSetting {
                peripheral: "SPI",
                setting: Setting::Register("records_latch"),
                ..
            }
        ),
        "{fault:?}"
    );
}

/// Each stop's time, the held lines' shares there and `MOSI`'s drive, and the records, run to
/// `cycles` `step` cycles a call.
fn run_shares(mut bridge: Bridge, cycles: u64, step: u64) -> (Vec<(Time, Vec<f64>, Drive)>, Run) {
    let mut shares = Vec::new();
    let mut out = Run::default();
    let mut limit = 0;
    while limit < cycles {
        limit = (limit + step).min(cycles);
        while let Some(stop) = bridge.run_until(Time::from_ps(limit * CYCLE_PS)) {
            let mosi = bridge.drive()[port_index(MOSI)];
            shares.push((stop.at, bridge.held_shares().to_vec(), mosi));
            out.stops.push((stop.at, bridge.drive().to_vec()));
            if stop.record {
                bridge.take_sent(|sent| out.records.push(sent));
            }
        }
    }
    (shares, out)
}

/// Two bytes into a latched bus in `spcr`'s mode, then the latch, on a bus whose `SCK` and
/// `MOSI` each feed a load that draws from the supply.
fn drawn(spcr: u16) -> Bridge {
    let mut words = setup(spcr);
    words.extend(send(0x0D));
    words.extend(send(0x02));
    words.extend([sbi(PORTB_IO, 2), spin()]);
    let mut bridge = bridge(&words);
    bridge.hold_shift_spi(&[port_index(CS)], [true, true]);
    bridge
}

/// On a bus of shift registers `MOSI` shows each held byte's last bit from its `SPIF`, as its
/// edges leave it, and that change alone ends no burst. Each held byte says, from its start to
/// its `SPIF`, how much more of the time `SCK` and `MOSI` would spend high on their edges than
/// at the level they hold: in mode 0 `SCK` is high for half the byte and idles low, and `MOSI`
/// shows each bit for two of the 16 half periods from the start.
#[test]
fn a_held_byte_leaves_its_last_bit_on_mosi_and_says_its_shares() {
    let (shares, run) = run_shares(drawn(0), 2_000, 2_000);
    let data: Vec<&[u8]> = run.records.iter().map(|r| &spi(r).data[..]).collect();
    assert_eq!(data, [&[0x0D, 0x02][..]]);
    assert_eq!(changes(&run, MOSI), 2);
    assert!(changes(&run, SCK) <= 1);
    // 0x0D has 3 bits set over a low `MOSI`, and ends high. 0x02 has 1 over that high.
    let said: Vec<(Vec<f64>, Drive)> = shares
        .iter()
        .filter(|(_, shares, _)| !shares.is_empty())
        .map(|(_, shares, mosi)| (shares.clone(), *mosi))
        .collect();
    let starts: Vec<&(Vec<f64>, Drive)> = said.iter().filter(|(s, _)| s[0] != 0.0).collect();
    assert_eq!(
        starts,
        [
            &(vec![0.5, 3.0 / 8.0], Drive::Low),
            &(vec![0.5, 1.0 / 8.0 - 1.0], Drive::High)
        ]
    );
    // Each byte's shares end at its `SPIF`, 16 cycles at `fosc/2` after it starts.
    let windows: Vec<u64> = shares
        .windows(2)
        .filter(|pair| pair[0].1.first().is_some_and(|&s| s != 0.0))
        .map(|pair| (pair[1].0.as_ps() - pair[0].0.as_ps()) / CYCLE_PS)
        .collect();
    assert_eq!(windows, [16, 16]);
    assert_eq!(
        shares.last().map(|(_, s, _)| s.clone()),
        Some(vec![0.0, 0.0])
    );
}

/// In mode 3 `SCK` idles high, so it would spend half of each byte lower than it holds, and
/// `MOSI` takes each bit from the first edge, so its level from before shows for one half period
/// and the last bit for one.
#[test]
fn a_held_byte_in_mode_3_says_its_shares() {
    let (shares, _) = run_shares(drawn(CPOL | CPHA), 2_000, 2_000);
    let starts: Vec<Vec<f64>> = shares
        .iter()
        .map(|(_, shares, _)| shares.clone())
        .filter(|shares| shares.first().is_some_and(|&s| s != 0.0))
        .collect();
    assert_eq!(
        starts,
        [vec![-0.5, 5.0 / 16.0], vec![-0.5, 3.0 / 16.0 - 1.0]]
    );
}

/// A bus armed with no load that draws says no share, and stops for none.
#[test]
fn a_bus_with_no_load_says_no_share() {
    let mut words = setup(0);
    words.extend(send(0x0D));
    words.extend([sbi(PORTB_IO, 2), spin()]);
    let (shares, _) = run_shares(latched(&words), 2_000, 2_000);
    assert!(
        shares.iter().all(|(_, s, _)| s.iter().all(|&s| s == 0.0)),
        "{shares:?}"
    );
}

#[test]
fn split_runs_give_the_same_shares() {
    for spcr in [0, CPOL | CPHA] {
        let whole = run_shares(drawn(spcr), 2_000, 2_000);
        for step in [1, 3, 7, 16] {
            assert_eq!(run_shares(drawn(spcr), 2_000, step), whole, "step {step}");
        }
    }
}

/// The shift registers of a bus with latches watch their pins, so a byte in mode 1 or 2, or
/// while a pin-change interrupt watches `SCK` or `MOSI`, goes on its edges there, as with no
/// records, and the run goes on.
#[test]
fn a_byte_that_cannot_be_held_on_a_bus_of_shift_registers_goes_on_its_edges() {
    // `sts k, r16`.
    let sts = |addr: u16| [0x9200 | (16 << 4), addr];
    // `PCINT5`, on `SCK`, in `PCMSK0`, with its group on in `PCICR`.
    let mut watched = vec![ldi(16, 1), sts(0x68)[0], sts(0x68)[1], ldi(16, 1 << 5)];
    watched.extend(sts(0x6B));
    for (spcr, before) in [(CPHA, Vec::new()), (CPOL, Vec::new()), (0, watched)] {
        let mut words = before;
        words.extend(setup(spcr));
        words.extend(send(0xA5));
        words.extend([sbi(PORTB_IO, 2), spin()]);
        let mut bridge = latched(&words);
        let run = run_refused(&mut bridge, 2_000);
        assert!(bridge.fault().is_none(), "{:?}", bridge.fault());
        assert!(run.records.is_empty(), "{:?}", run.records);
        // 16 edges, past the rise to a high idle as the master starts in mode 2.
        let idle = usize::from(spcr & CPOL != 0);
        assert_eq!(changes(&run, SCK), 16 + idle, "spcr {spcr:#x}");
    }
}
