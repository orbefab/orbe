//! Bit-banged bytes as records. A host that arms [`Bridge::hold_bang`] on a clock and a data
//! pin takes the bits a sketch shifts out on them by toggling port bits, as `shiftOut` does, as
//! records, while both pins show the host the levels they held before. Each record carries the
//! bits the edges give, read at each rise of the clock, and every other pin keeps its cycles.

use crate::common::{cbi, ldi, out, sbi, spin, sts};

use orbe_mcu::{BangClock, Mcu, Sent, SentKind, SpiPins};
use orbe_microchip::{Bootloader, Bridge, FuseBytes, Pad, Port, SPI_IDLE_MS, port_index};
use orbe_model::{Cs, Drive, Lanes, Miso, Time};

const DDRB_IO: u16 = 0x04;
const PORTB_IO: u16 = 0x05;
const DDRD_IO: u16 = 0x0A;
const PORTD_IO: u16 = 0x0B;

/// Picoseconds in one cycle of the 16 MHz crystal.
const CYCLE_PS: u64 = 62_500;
/// Cycles of [`SPI_IDLE_MS`].
const IDLE: u64 = 16_000_000 * SPI_IDLE_MS / 1000;

/// A bus on one port: its clock, data and latch bits.
#[derive(Clone, Copy)]
struct Bus {
    ddr: u16,
    port: u16,
    clock: u16,
    data: u16,
    latch: u16,
}

const B: Bus = Bus {
    ddr: DDRB_IO,
    port: PORTB_IO,
    clock: 0,
    data: 1,
    latch: 2,
};
const D: Bus = Bus {
    ddr: DDRD_IO,
    port: PORTD_IO,
    clock: 2,
    data: 3,
    latch: 4,
};
/// A pin no bus holds.
const OTHER: Pad = Pad::Port(Port::B, 4);

impl Bus {
    fn pad(self, bit: u16) -> Pad {
        let port = if self.port == PORTB_IO {
            Port::B
        } else {
            Port::D
        };
        Pad::Port(port, bit as u8)
    }

    fn pins(self) -> [Pad; 3] {
        [self.clock, self.data, self.latch].map(|bit| self.pad(bit))
    }

    /// The clock at its idle level, then its pins outputs, then the latch high.
    fn setup(self, words: &mut Vec<u16>, idle_high: bool) {
        if idle_high {
            words.push(sbi(self.port, self.clock));
        }
        let mask = (1 << self.clock) | (1 << self.data) | (1 << self.latch) | (1 << 4);
        words.extend([ldi(16, mask), out(16, self.ddr), sbi(self.port, self.latch)]);
    }

    /// `byte` as `shiftOut` sends it: each bit on the data pin, then a pulse of the clock away
    /// from its idle level and back, so the clock rises once per bit.
    fn shift(self, words: &mut Vec<u16>, byte: u8, lsb_first: bool, idle_high: bool) {
        for k in 0..8 {
            let bit = if lsb_first {
                byte >> k & 1
            } else {
                byte >> (7 - k) & 1
            };
            if idle_high {
                words.push(cbi(self.port, self.clock));
            }
            words.push(if bit == 1 {
                sbi(self.port, self.data)
            } else {
                cbi(self.port, self.data)
            });
            words.push(sbi(self.port, self.clock));
            if !idle_high {
                words.push(cbi(self.port, self.clock));
            }
        }
    }

    fn arm(self, bridge: &mut Bridge, slots: [Option<usize>; 2]) {
        let [clock, data, latch] = self.pins().map(port_index);
        bridge.hold_bang([clock, data], &[latch], slots);
    }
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

/// `bytes` into `B` between a fall and a rise of its latch.
fn latched(bytes: &[u8], lsb_first: bool, idle_high: bool) -> Vec<u16> {
    let mut words = Vec::new();
    B.setup(&mut words, idle_high);
    words.push(cbi(PORTB_IO, B.latch));
    for &byte in bytes {
        B.shift(&mut words, byte, lsb_first, idle_high);
    }
    words.extend([sbi(PORTB_IO, B.latch), spin()]);
    words
}

fn armed(words: &[u16]) -> Bridge {
    let mut bridge = bridge(words);
    B.arm(&mut bridge, [None; 2]);
    bridge
}

/// Every stop with the drives it leaves, and the records it hands over.
#[derive(Debug, Default, PartialEq)]
struct Run {
    stops: Vec<(Time, Vec<Drive>)>,
    records: Vec<Sent>,
}

/// Runs to `cycles`, `step` cycles a call, or to the stop that refuses.
fn run(mut bridge: Bridge, cycles: u64, step: u64) -> (Run, Bridge) {
    let mut out = Run::default();
    let mut limit = 0;
    while limit < cycles && bridge.fault().is_none() {
        limit = (limit + step).min(cycles);
        while let Some(stop) = bridge.run_until(Time::from_ps(limit * CYCLE_PS)) {
            out.stops.push((stop.at, bridge.drive().to_vec()));
            if stop.record {
                bridge.take_sent(|sent| out.records.push(sent));
            } else {
                bridge.take_sent(|sent| panic!("a record at a stop without one: {sent:?}"));
            }
            if bridge.fault().is_some() {
                break;
            }
        }
    }
    (out, bridge)
}

/// The bits the edges of `bus` give: the data pin's level at each rise of its clock.
fn edge_bits(run: &Run, bus: Bus) -> Vec<bool> {
    let [clock, data, _] = bus.pins().map(port_index);
    (run.stops.windows(2))
        .filter(|pair| pair[0].1[clock] == Drive::Low && pair[1].1[clock] == Drive::High)
        .map(|pair| pair[1].1[data] == Drive::High)
        .collect()
}

/// The bits a record carries, in the order they went.
fn record_bits(record: &Sent) -> Vec<bool> {
    let SentKind::Spi { spi, .. } = &record.kind else {
        panic!("an SPI record: {record:?}");
    };
    let mut bits = Vec::new();
    for phase in &spi.phases {
        assert_eq!(phase.lanes, Lanes::One);
        bits.extend((0..phase.bits).rev().map(|k| phase.value >> k & 1 == 1));
    }
    for byte in spi.data.iter() {
        bits.extend((0..8).rev().map(|k| byte >> k & 1 == 1));
    }
    bits
}

fn all_bits(run: &Run) -> Vec<bool> {
    run.records.iter().flat_map(record_bits).collect()
}

/// The stops where a pin no bus holds changed, with each such pin's drive.
fn other_pins(run: &Run, buses: &[Bus]) -> Vec<(Time, Vec<Drive>)> {
    let skip: Vec<usize> = (buses.iter())
        .flat_map(|bus| [bus.clock, bus.data].map(|bit| port_index(bus.pad(bit))))
        .collect();
    let mut out: Vec<(Time, Vec<Drive>)> = Vec::new();
    for (at, drives) in &run.stops {
        let kept: Vec<Drive> = (drives.iter().enumerate())
            .filter(|(k, _)| !skip.contains(k))
            .map(|(_, &drive)| drive)
            .collect();
        if out.last().is_none_or(|(_, last)| *last != kept) {
            out.push((*at, kept));
        }
    }
    out
}

/// How many times `pad` changed drive across the run's stops.
fn changes(run: &Run, pad: Pad) -> usize {
    let k = port_index(pad);
    (run.stops.windows(2))
        .filter(|pair| pair[0].1[k] != pair[1].1[k])
        .count()
}

/// The last stop where `pad` changed to `drive`.
fn when(run: &Run, pad: Pad, drive: Drive) -> Time {
    let k = port_index(pad);
    (run.stops.windows(2))
        .rfind(|pair| pair[0].1[k] != drive && pair[1].1[k] == drive)
        .map(|pair| pair[1].0)
        .expect("the pin changed")
}

/// `shiftOut` MSB first and LSB first, with the clock idling low and high, gives the bits the
/// edges give, in one record from the latch's fall to its rise, while the clock shows no edge
/// and every other pin keeps its stops.
#[test]
fn shifted_bytes_hold_the_bits_the_edges_give() {
    for (lsb_first, idle_high) in [(false, false), (true, false), (false, true), (true, true)] {
        let label = format!("lsb first {lsb_first}, idle high {idle_high}");
        let words = latched(&[0xA5, 0x3C, 0x01], lsb_first, idle_high);
        let (held, _) = run(armed(&words), 1_000, 1_000);
        let (edges, _) = run(bridge(&words), 1_000, 1_000);
        assert!(edges.records.is_empty());
        assert_eq!(edge_bits(&edges, B).len(), 24, "{label}");
        let [record] = &held.records[..] else {
            panic!("{label}: one record: {:?}", held.records);
        };
        assert_eq!(record_bits(record), edge_bits(&edges, B), "{label}");
        let SentKind::Spi { spi, pins, .. } = &record.kind else {
            unreachable!()
        };
        assert!(spi.phases.is_empty(), "{label}");
        assert_eq!((spi.cs, spi.miso), (Cs::Released, Miso::None), "{label}");
        let [clock, data, latch] = B.pins();
        assert_eq!(
            *pins,
            SpiPins {
                cs: Some(port_index(latch)),
                sclk: Some(port_index(clock)),
                data: [Some(port_index(data)), None, None, None],
            }
        );
        assert_eq!((record.peripheral, record.pin), ("GPIO", "PB2"));
        assert_eq!(record.end, when(&held, latch, Drive::High), "{label}");
        // A clock that idles high is set before its pins become outputs, so the first stop
        // shows its pull-up, and the data pin still off.
        let setup = usize::from(idle_high);
        assert_eq!(changes(&held, clock), setup, "{label}");
        // The data pin shows the last bit at the latch's rise.
        assert!(changes(&held, data) <= 1 + setup, "{label}");
        assert_eq!(other_pins(&held, &[B]), other_pins(&edges, &[B]), "{label}");
    }
}

/// A store to another pin in the middle of a byte ends the burst there, so a target takes the
/// bits before it lands. The bits before the first whole byte go as a phase of their own.
#[test]
fn a_change_of_another_pin_mid_byte_splits_the_burst() {
    let mut words = Vec::new();
    B.setup(&mut words, false);
    words.push(cbi(PORTB_IO, B.latch));
    let mut first = Vec::new();
    B.shift(&mut first, 0xA5, false, false);
    // Three bits, then the other pin, then the rest.
    words.extend(&first[..9]);
    words.push(sbi(PORTB_IO, 4));
    words.extend(&first[9..]);
    B.shift(&mut words, 0x5A, false, false);
    words.extend([sbi(PORTB_IO, B.latch), spin()]);
    let (held, _) = run(armed(&words), 1_000, 1_000);
    let (edges, _) = run(bridge(&words), 1_000, 1_000);
    let [one, two] = &held.records[..] else {
        panic!("two records: {:?}", held.records);
    };
    let spi = |record: &Sent| match &record.kind {
        SentKind::Spi { spi, .. } => spi.clone(),
        _ => unreachable!(),
    };
    assert_eq!(spi(one).phases.len(), 1);
    assert_eq!(
        (spi(one).phases[0].bits, spi(one).phases[0].value),
        (3, 0b101)
    );
    assert!(spi(one).data.is_empty());
    assert_eq!(spi(one).cs, Cs::Held);
    assert_eq!(
        (spi(two).phases[0].bits, spi(two).data.to_vec()),
        (5, vec![0x5A])
    );
    assert_eq!(spi(two).cs, Cs::Released);
    assert_eq!(one.end, when(&held, OTHER, Drive::High));
    assert_eq!(all_bits(&held), edge_bits(&edges, B));
    assert_eq!(other_pins(&held, &[B]), other_pins(&edges, &[B]));
}

/// Two buses on their own pins each send their own records.
#[test]
fn two_buses_each_send_their_bits() {
    let mut words = Vec::new();
    B.setup(&mut words, false);
    D.setup(&mut words, false);
    words.extend([cbi(PORTB_IO, B.latch), cbi(PORTD_IO, D.latch)]);
    B.shift(&mut words, 0x81, false, false);
    D.shift(&mut words, 0x7E, true, false);
    words.extend([sbi(PORTB_IO, B.latch), sbi(PORTD_IO, D.latch), spin()]);
    let mut held = bridge(&words);
    B.arm(&mut held, [None; 2]);
    D.arm(&mut held, [None; 2]);
    let (held, _) = run(held, 1_000, 1_000);
    let (edges, _) = run(bridge(&words), 1_000, 1_000);
    let by_bus = [B, D].map(|bus| {
        let latch = port_index(bus.pad(bus.latch));
        (held.records.iter())
            .filter(|record| match &record.kind {
                SentKind::Spi { pins, .. } => pins.cs == Some(latch),
                _ => false,
            })
            .flat_map(record_bits)
            .collect::<Vec<_>>()
    });
    assert_eq!(by_bus[0], edge_bits(&edges, B));
    assert_eq!(by_bus[1], edge_bits(&edges, D));
    assert_eq!(other_pins(&held, &[B, D]), other_pins(&edges, &[B, D]));
}

/// A burst no drive change ends goes once its bus has sat idle for [`SPI_IDLE_MS`] after its
/// last held move, with no `CS`, and one still open where a run ends goes nowhere yet. Where
/// the run is split moves neither.
#[test]
fn a_burst_no_drive_change_ends_goes_once_the_bus_is_idle() {
    let mut words = Vec::new();
    B.setup(&mut words, false);
    B.shift(&mut words, 0xC3, false, false);
    B.shift(&mut words, 0x0F, false, false);
    words.push(spin());
    let cycles = 3 * IDLE;
    let (whole, _) = run(armed(&words), cycles, cycles);
    let [record] = &whole.records[..] else {
        panic!("one record: {:?}", whole.records);
    };
    let SentKind::Spi { spi, pins, .. } = &record.kind else {
        unreachable!()
    };
    assert_eq!(
        (spi.data.to_vec(), spi.cs, pins.cs),
        (vec![0xC3, 0x0F], Cs::Held, None)
    );
    let last = record.end.as_ps() / CYCLE_PS - IDLE;
    assert!(
        record.start.as_ps() / CYCLE_PS < last && last < 200,
        "{record:?}"
    );
    for step in [1_000, 7_777, IDLE, IDLE + 1] {
        assert_eq!(run(armed(&words), cycles, step).0, whole, "step {step}");
    }
    let (open, _) = run(armed(&words), IDLE, IDLE);
    assert!(open.records.is_empty(), "{:?}", open.records);
}

/// Where a run is split moves no stop and no record, across a byte split by another pin and a
/// latch.
#[test]
fn split_runs_give_the_same_stops_and_records() {
    let mut words = latched(&[0xA5], false, false);
    words.pop();
    words.push(cbi(PORTB_IO, B.latch));
    let mut tail = Vec::new();
    B.shift(&mut tail, 0x96, true, false);
    words.extend(&tail[..13]);
    words.push(sbi(PORTB_IO, 4));
    words.extend(&tail[13..]);
    words.extend([sbi(PORTB_IO, B.latch), spin()]);
    let whole = run(armed(&words), 1_000, 1_000).0;
    assert_eq!(whole.records.len(), 3);
    for step in [1, 2, 3, 7, 16, 61] {
        assert_eq!(run(armed(&words), 1_000, step).0, whole, "step {step}");
    }
}

/// The bang record's word on its clock.
fn bang(record: &Sent) -> BangClock {
    let SentKind::Spi { bang, .. } = &record.kind else {
        panic!("an SPI record: {record:?}");
    };
    bang.expect("a bit-banged record")
}

/// A clock that rises and then becomes an input with its pull-up shows the host that rise as it
/// lands, and the record that holds the rise's bit says so, so its targets take the bit once.
#[test]
fn a_clock_that_rises_then_turns_into_a_pulled_up_input_shows_its_rise() {
    let mut words = Vec::new();
    B.setup(&mut words, false);
    words.extend([sbi(PORTB_IO, B.data), sbi(PORTB_IO, B.clock)]);
    words.extend([cbi(DDRB_IO, B.clock), spin()]);
    let (held, bridge) = run(armed(&words), 1_000, 1_000);
    assert!(bridge.fault().is_none(), "{:?}", bridge.fault());
    let (edges, _) = run(self::bridge(&words), 1_000, 1_000);
    let [record] = &held.records[..] else {
        panic!("one record: {:?}", held.records);
    };
    assert_eq!(record_bits(record), [true]);
    assert_eq!(all_bits(&held), edge_bits(&edges, B));
    assert!(bang(record).shown_rise);
    assert_eq!(record.end, when(&held, B.pad(B.clock), Drive::PullUp));
}

/// A clock set high after it becomes an output, so it idles high, shows the host that level at
/// the next drive change, as the record that holds the rise says. Released at that idle level
/// and made an output again, it takes the bits its edges take, however the run is split.
#[test]
fn a_clock_that_idles_high_after_it_became_an_output_is_released_at_its_idle_level() {
    let mut words = Vec::new();
    B.setup(&mut words, false);
    // `digitalWrite(clock, HIGH)` after `pinMode`, a rise that takes a bit.
    words.push(sbi(PORTB_IO, B.clock));
    words.push(cbi(PORTB_IO, B.latch));
    B.shift(&mut words, 0xA5, false, true);
    words.push(sbi(PORTB_IO, B.latch));
    // `pinMode(clock, INPUT)` at the idle high, then `pinMode(clock, OUTPUT)` and
    // `digitalWrite(clock, HIGH)`, whose rise takes a bit.
    words.extend([cbi(DDRB_IO, B.clock), cbi(PORTB_IO, B.clock)]);
    words.extend([sbi(DDRB_IO, B.clock), sbi(PORTB_IO, B.clock)]);
    words.push(cbi(PORTB_IO, B.latch));
    B.shift(&mut words, 0x3C, false, true);
    words.extend([sbi(PORTB_IO, B.latch), spin()]);
    let (held, bridge) = run(armed(&words), 1_000, 1_000);
    assert!(bridge.fault().is_none(), "{:?}", bridge.fault());
    let (edges, _) = run(self::bridge(&words), 1_000, 1_000);
    assert_eq!(edge_bits(&edges, B).len(), 18);
    assert_eq!(all_bits(&held), edge_bits(&edges, B));
    // The rise after `pinMode` shows at the latch's fall, and the one after the release at the
    // next latch's fall, each in a record that says so.
    let rises: Vec<bool> = held.records.iter().map(|r| bang(r).shown_rise).collect();
    assert_eq!(rises, [true, false, true, false], "{:?}", held.records);
    assert_eq!(other_pins(&held, &[B]), other_pins(&edges, &[B]));
    for step in [1, 2, 3, 7, 61] {
        assert_eq!(run(armed(&words), 1_000, step).0, held, "step {step}");
    }
}

/// The bits a target on `bus` takes, in order: each record's, then the data pin's level at each
/// rise of the clock the host sees, to high or to its pull-up, but a rise a record at the same
/// stop says it holds. On a run with no records these are the bits its edges give.
fn taken_bits(run: &Run, bus: Bus) -> Vec<bool> {
    let [clock, data, _] = bus.pins().map(port_index);
    let high = |drive: Drive| matches!(drive, Drive::High | Drive::PullUp);
    let mut bits = Vec::new();
    let mut last = Drive::Off;
    for (at, drives) in &run.stops {
        let mut skip = false;
        for record in run.records.iter().filter(|r| r.end == *at) {
            bits.extend(record_bits(record));
            skip |= bang(record).shown_rise;
        }
        if !high(last) && high(drives[clock]) && !skip {
            bits.push(high(drives[data]));
        }
        last = drives[clock];
    }
    bits
}

/// A clock that falls in the middle of a bit, unseen, and then becomes an input with no pull-up
/// shows the host that fall where the drive changes, and the input one cycle later, so the host
/// never shows a high the core left.
#[test]
fn a_clock_that_stops_being_an_output_mid_bit_shows_its_fall_first() {
    let mut words = Vec::new();
    B.setup(&mut words, true);
    words.extend([sbi(PORTB_IO, B.data), cbi(PORTB_IO, B.clock)]);
    words.extend([cbi(DDRB_IO, B.clock), spin()]);
    let (held, bridge) = run(armed(&words), 1_000, 1_000);
    assert!(bridge.fault().is_none(), "{:?}", bridge.fault());
    assert!(held.records.is_empty(), "{:?}", held.records);
    let clock = B.pad(B.clock);
    let low = when(&held, clock, Drive::Low);
    assert_eq!(
        when(&held, clock, Drive::Off).as_ps(),
        low.as_ps() + CYCLE_PS
    );
    for step in [1, 2, 3, 7] {
        assert_eq!(run(armed(&words), 1_000, step).0, held, "step {step}");
    }
}

/// A clock run open-drain style on every other bit, a release to its pull-up for the rise, then
/// an output that starts high and a store that pulls it low, gives the bits its edges give. A
/// release that comes after a fall the host has not seen shows that fall first.
#[test]
fn an_open_drain_clock_takes_the_bits_its_edges_take() {
    let byte: u8 = 0xA5;
    let mut words = Vec::new();
    B.setup(&mut words, false);
    words.push(cbi(PORTB_IO, B.latch));
    for k in 0..8 {
        let bit = byte >> (7 - k) & 1 == 1;
        words.push(if bit {
            sbi(PORTB_IO, B.data)
        } else {
            cbi(PORTB_IO, B.data)
        });
        if k % 2 == 1 {
            // `pinMode(clock, INPUT_PULLUP)`, `pinMode(clock, OUTPUT)`, `digitalWrite(LOW)`.
            words.extend([cbi(DDRB_IO, B.clock), sbi(PORTB_IO, B.clock)]);
            words.extend([sbi(DDRB_IO, B.clock), cbi(PORTB_IO, B.clock)]);
        } else {
            words.extend([sbi(PORTB_IO, B.clock), cbi(PORTB_IO, B.clock)]);
        }
    }
    words.extend([sbi(PORTB_IO, B.latch), spin()]);
    let (held, bridge) = run(armed(&words), 1_000, 1_000);
    assert!(bridge.fault().is_none(), "{:?}", bridge.fault());
    assert!(!held.records.is_empty());
    let (edges, _) = run(self::bridge(&words), 1_000, 1_000);
    let bits: Vec<bool> = (0..8).map(|k| byte >> (7 - k) & 1 == 1).collect();
    assert_eq!(taken_bits(&edges, B), bits);
    assert_eq!(taken_bits(&held, B), bits);
    assert_eq!(other_pins(&held, &[B]), other_pins(&edges, &[B]));
    for step in [1, 2, 3, 7, 61] {
        assert_eq!(run(armed(&words), 1_000, step).0, held, "step {step}");
    }
}

/// A record says whether its data pin moved: one whose bits all sit at the level the data pin
/// held moves nothing on its edges.
#[test]
fn a_record_says_whether_its_data_pin_moved() {
    for (byte, moved) in [(0x00, false), (0x01, true), (0x80, true)] {
        let (held, _) = run(armed(&latched(&[byte], false, false)), 1_000, 1_000);
        let [record] = &held.records[..] else {
            panic!("one record: {:?}", held.records);
        };
        assert_eq!(bang(record).data_moved, moved, "{byte:#04x}");
    }
}

/// A data pin a timer drives, as `analogWrite` leaves it, keeps its bus on its edges: the clock's
/// stores show as ever, and the bus does not run as records.
#[test]
fn a_bus_whose_data_pin_a_timer_drives_goes_on_its_edges() {
    let mut words = Vec::new();
    B.setup(&mut words, false);
    // Timer1 in 8-bit phase-correct PWM, `OC1A` (`PB1`, the data pin) at a quarter duty.
    words.extend(sts_words(16, 0x40, OCR1AL));
    words.extend(sts_words(16, 0x81, TCCR1A));
    words.extend(sts_words(16, 0x01, TCCR1B));
    B.shift(&mut words, 0xA5, false, false);
    words.push(spin());
    let mut bridge = armed(&words);
    let mut stops = 0;
    while let Some(_stop) = bridge.run_until(Time::from_ps(40 * CYCLE_PS)) {
        stops += 1;
    }
    assert!(stops > 0);
    assert!(bridge.bang_running().is_empty());
    let (held, bridge) = run(armed(&words), 1_000, 1_000);
    assert!(bridge.fault().is_none());
    assert!(held.records.is_empty(), "{:?}", held.records);
    assert_eq!(changes(&held, B.pad(B.clock)), 16);
}

const TCCR1A: u16 = 0x80;
const TCCR1B: u16 = 0x81;
const OCR1AL: u16 = 0x88;

/// `ldi r<reg>, value` then `sts addr, r<reg>`.
fn sts_words(reg: u16, value: u16, addr: u16) -> [u16; 3] {
    let [a, b] = sts(reg, addr);
    [ldi(reg, value), a, b]
}

/// While the data pin is an input the host alone knows its level, so the clock moves on its
/// edges then, and the edges carry the bits.
#[test]
fn a_bus_whose_data_pin_is_an_input_goes_on_its_edges() {
    let mut words = Vec::new();
    B.setup(&mut words, false);
    words.push(cbi(DDRB_IO, B.data));
    B.shift(&mut words, 0xA5, false, false);
    words.push(spin());
    let (held, bridge) = run(armed(&words), 1_000, 1_000);
    assert!(bridge.fault().is_none());
    assert!(held.records.is_empty(), "{:?}", held.records);
    assert_eq!(changes(&held, B.pad(B.clock)), 16);
}

/// The drive each stop of `run` leaves on output `k` at each cycle up to `cycles`.
fn drive_at(run: &Run, k: usize, cycles: u64) -> Vec<Drive> {
    let mut out = Vec::with_capacity(cycles as usize);
    let mut stops = run.stops.iter().peekable();
    let mut drive = Drive::Off;
    for cycle in 0..cycles {
        while let Some((_, drives)) = stops.next_if(|(at, _)| at.as_ps() <= cycle * CYCLE_PS) {
            drive = drives[k];
        }
        out.push(drive);
    }
    out
}

/// A load on a held pin, such as a board's LED, draws by how much more of the time the core
/// holds the pin high than the host shows it, cycle by cycle, however the run is split.
#[test]
fn a_load_on_a_held_pin_draws_by_the_level_the_core_holds() {
    let words = latched(&[0xA5, 0x3C], false, false);
    let cycles = 600;
    let drawn = || {
        let mut bridge = bridge(&words);
        B.arm(&mut bridge, [Some(0), Some(1)]);
        bridge
    };
    let (edges, _) = run(bridge(&words), cycles, cycles);
    let [clock, data] = [B.clock, B.data].map(|bit| port_index(B.pad(bit)));
    let high = |drive: Drive| f64::from(u8::from(drive == Drive::High));
    for step in [cycles, 1, 7] {
        let (held, bridge) = run(drawn(), cycles, step);
        assert!(bridge.runs_held());
        let core = [clock, data].map(|k| drive_at(&edges, k, cycles));
        let shown = [clock, data].map(|k| drive_at(&held, k, cycles));
        for cycle in 0..cycles {
            let at = Time::from_ps(cycle * CYCLE_PS);
            let c = cycle as usize;
            let expected = [0, 1].map(|k| high(core[k][c]) - high(shown[k][c]));
            assert_eq!(
                bridge.held_shares(at, at),
                expected,
                "step {step}, cycle {cycle}"
            );
        }
        assert_eq!(
            drive_at(&held, clock, cycles)[cycles as usize - 1],
            Drive::Low
        );
    }
}
