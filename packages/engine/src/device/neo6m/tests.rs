//! The receiver through the device contract: its sentences against the protocol's own examples,
//! both halves of the globe, the calendar, the fix, its time pulse, its supply and its commands.
//! A small host lands the device at each change of an input and at each limit, as the engine does,
//! and reads `TXD` as a serial port would.

use orbe_model::{Cx, Device, Drive, Fields, Inputs, Levels, SerialIn, SerialOut, Time, Value};

use super::model::{
    BAUD, BOOT_PS, LATENCY_PS, Neo6m, PULSE_PS, SEARCHING_A, TRACKING_A, angle, sentence,
    time_and_date,
};

const MS: u64 = 1_000_000_000;
const S: u64 = 1_000 * MS;
/// 2026-01-01 00:00:00.
const NEW_YEAR: i64 = 1_767_225_600;

struct Host {
    device: Neo6m,
    /// Latitude, longitude, altitude, speed, course and whether it sees the sky.
    world: [f64; 6],
    /// The supply and `RXD`.
    levels: [bool; 2],
    now: u64,
    port: SerialIn,
    /// Each line `TXD` sent, and when its last byte was read.
    lines: Vec<(u64, String)>,
    line: String,
    /// Each time `TIMEPULSE` changed.
    pulses: Vec<u64>,
    /// Each time the device named a command.
    commands: Vec<u64>,
}

impl Host {
    /// A receiver whose first fix takes `first_fix`, powered at `on`.
    fn new(time: i64, first_fix: u64, world: [f64; 6], on: u64) -> Host {
        let params = [
            ("time", Value::Int(time)),
            ("first_fix_ps", Value::Int(first_fix as i64)),
        ];
        let mut host = Host {
            device: Neo6m::new(&Fields::new(&params)).unwrap(),
            world,
            levels: [false, true],
            now: 0,
            port: SerialIn::new(BAUD, true),
            lines: Vec::new(),
            line: String::new(),
            pulses: Vec::new(),
            commands: Vec::new(),
        };
        host.supply(on, true);
        host
    }

    fn cx(&self) -> Cx {
        let inputs = (self.world.iter().enumerate())
            .fold(Inputs::NONE, |inputs, (k, &value)| inputs.with(k, value));
        Cx::default().with_inputs(inputs)
    }

    fn hear(&mut self, by: u64) {
        if let Some((at, byte)) = self.port.read(Time::from_ps(by)) {
            match byte {
                b'\n' => (self.lines).push((at.as_ps(), std::mem::take(&mut self.line))),
                b'\r' => {}
                byte => self.line.push(char::from(byte)),
            }
        }
    }

    fn named(&mut self, cx: &Cx) {
        for (feature, at) in cx.every_unmodeled() {
            assert_eq!(feature, "gps_command");
            self.commands.push(at.as_ps());
        }
    }

    fn run(&mut self, to: u64) {
        assert!(to >= self.now, "time moves forward");
        loop {
            let mut cx = self.cx();
            let before = self.device.drive();
            let stop = self.device.run_until(&mut cx, Time::from_ps(to));
            self.named(&cx);
            let after = self.device.drive();
            let Some(stop) = stop else {
                assert_eq!(before, after, "only a stop changes the drive");
                break;
            };
            let at = stop.at.as_ps();
            self.hear(at);
            // A pin that lets go reads high here, as with the pull-up of a serial port.
            self.port.line(stop.at, after.get(0) != Drive::Low);
            if (before.get(1) == Drive::High) != (after.get(1) == Drive::High) {
                self.pulses.push(at);
            }
        }
        self.hear(to);
        self.now = to;
    }

    fn set(&mut self, at: u64, input: usize, value: f64) {
        self.run(at);
        self.world[input] = value;
    }

    fn levels(&mut self, at: u64, levels: [bool; 2]) {
        self.run(at);
        self.levels = levels;
        let mut cx = self.cx();
        let before = self.device.drive();
        (self.device).input(&mut cx, Time::from_ps(at), Levels::from_slice(&levels));
        assert_eq!(self.device.drive(), before, "input never changes the drive");
        self.named(&cx);
    }

    fn supply(&mut self, at: u64, on: bool) {
        self.levels(at, [on, self.levels[1]]);
    }

    /// Sends `bytes` into `RXD` from `at` on.
    fn send(&mut self, at: u64, baud: u32, bytes: &[u8]) {
        let mut wire = SerialOut::new(baud);
        wire.send(Time::from_ps(at), bytes);
        while let Some(at) = wire.due() {
            wire.step();
            self.levels(at.as_ps(), [self.levels[0], wire.level()]);
        }
        self.run(self.now + 2 * MS);
    }

    /// The last whole `kind` sentence before `at`.
    fn last(&mut self, at: u64, kind: &str) -> String {
        self.run(at);
        let found = self
            .lines
            .iter()
            .rfind(|(_, line)| line[3..].starts_with(kind));
        found.unwrap_or_else(|| panic!("no {kind}")).1.clone()
    }
}

/// The protocol's own place, in the open.
const PLACE: [f64; 6] = [47.285_233, 8.565_265, 499.6, 0.0, 0.0, 1.0];

fn body(line: &str) -> &str {
    line[1..].split_once('*').unwrap().0
}

/// Sections 17, 20 and 21 of the protocol print these, checksums and all, and the others are
/// captures of firmware 7.03.
#[test]
fn a_checksum_is_the_protocols_own() {
    for line in [
        "$GPRMC,083559.00,A,4717.11437,N,00833.91522,E,0.004,77.52,091202,,,A*57",
        "$GPVTG,77.52,T,,M,0.004,N,0.008,K,A*06",
        "$GPGGA,092725.00,4717.11399,N,00833.91590,E,1,8,1.01,499.6,M,48.0,M,,0*5B",
        "$GPGSA,A,3,23,29,07,08,09,18,26,28,,,,,1.94,1.18,1.54*0D",
        "$GPGSV,3,1,10,23,38,230,44,29,71,156,47,07,29,116,41,08,09,081,36*7F",
        "$GPGSV,3,2,10,10,07,189,,05,05,220,,09,34,274,42,18,25,309,44*72",
        "$GPGSV,3,3,10,26,82,187,47,28,43,056,46*77",
        "$GPGLL,4717.11364,N,00833.91565,E,092321.00,A,A*60",
        "$GPGLL,,,,,124924.00,V,N*42",
        "$GPRMC,,V,,,,,,,,,,N*53",
        "$GPGGA,,,,,,0,00,99.99,,,,,,*48",
        "$GPTXT,01,01,02,ANTSTATUS=DONTKNOW*33",
    ] {
        let mut out = String::new();
        sentence(&mut out, body(line));
        assert_eq!(out, format!("{line}\r\n"));
    }
}

#[test]
fn an_angle_is_degrees_and_minutes_on_its_side_of_the_globe() {
    let latitude = |degrees| angle(degrees, 2, ['N', 'S']);
    let longitude = |degrees| angle(degrees, 3, ['E', 'W']);
    // The protocol, 17: 4717.112671 is 47 degrees and 17.112671 minutes.
    assert_eq!(latitude(47.0 + 17.112_671 / 60.0), "4717.11267,N");
    assert_eq!(longitude(8.0 + 33.914_843 / 60.0), "00833.91484,E");
    assert_eq!(latitude(-33.856_8), "3351.40800,S");
    assert_eq!(longitude(-70.669_3), "07040.15800,W");
    for (degrees, east) in [
        (0.0, "00000.00000,E"),
        (-0.0, "00000.00000,E"),
        (0.000_01, "00000.00060,E"),
        (-0.000_01, "00000.00060,W"),
        (-0.000_000_01, "00000.00000,E"),
        (179.999_99, "17959.99940,E"),
        (180.0, "18000.00000,E"),
        (-179.999_99, "17959.99940,W"),
        (-180.0, "18000.00000,W"),
        // Minutes that round up to 60 go on to the next degree.
        (12.999_999_99, "01300.00000,E"),
    ] {
        assert_eq!(longitude(degrees), east, "{degrees}");
    }
}

#[test]
fn midnight_the_leap_day_and_the_new_year_follow() {
    let said = |utc| {
        let (time, date) = time_and_date(utc);
        format!("{time} {date}")
    };
    for (utc, text) in [
        (NEW_YEAR - 1, "235959.00 311225"),
        (NEW_YEAR, "000000.00 010126"),
        // 2028-02-28 23:59:59 and the second after.
        (1_835_395_199, "235959.00 280228"),
        (1_835_395_200, "000000.00 290228"),
        (1_835_481_600, "000000.00 010328"),
        // 2026-02-28 23:59:59 has no leap day after it.
        (1_772_323_199, "235959.00 280226"),
        (1_772_323_200, "000000.00 010326"),
        (946_684_800, "000000.00 010100"),
        (4_102_444_799, "235959.00 311299"),
    ] {
        assert_eq!(said(utc), text, "{utc}");
    }
}

/// Firmware 7.03 in the open air, from its captures: the text, then empty fields, then a place.
#[test]
fn it_says_what_it_is_then_searches_then_finds_its_place() {
    let mut gps = Host::new(NEW_YEAR + 86_399 - 27, 27 * S, PLACE, 0);
    gps.run(2 * S);
    let text: Vec<&str> = gps.lines.iter().map(|(_, line)| line.as_str()).collect();
    assert_eq!(
        text,
        [
            "$GPTXT,01,01,02,u-blox ag - www.u-blox.com*50",
            "$GPTXT,01,01,02,HW  UBX-G60xx  00040007 FF7FFFFFp*53",
            "$GPTXT,01,01,02,ROM CORE 7.03 (45969) Mar 17 2011 16:18:34*59",
            "$GPTXT,01,01,02,ANTSUPERV=AC SD PDoS SR*20",
            "$GPTXT,01,01,02,ANTSTATUS=DONTKNOW*33",
            "$GPRMC,,V,,,,,,,,,,N*53",
            "$GPVTG,,,,,,,,,N*30",
            "$GPGGA,,,,,,0,00,99.99,,,,,,*48",
            "$GPGSA,A,1,,,,,,,,,,,,,99.99,99.99,99.99*30",
            "$GPGSV,1,1,00*79",
            "$GPGLL,,,,,,V,N*64",
        ]
    );
    // The first byte ends one frame after the start, less the half of its stop bit.
    assert!(gps.lines[0].0 > BOOT_PS + 40 * MS);
    assert_eq!(gps.device.draw().amps, SEARCHING_A);
    gps.run(27 * S - 40 * MS);
    assert!(gps.pulses.is_empty(), "no pulse without a fix");
    let before = gps.lines.len();
    gps.run(29 * S);
    assert_eq!(gps.device.draw().amps, TRACKING_A);
    let text: Vec<&str> = (gps.lines[before..].iter())
        .map(|(_, line)| body(line))
        .collect();
    assert_eq!(
        text[..9],
        [
            "GPRMC,235959.00,A,4717.11398,N,00833.91590,E,0.000,,010126,,,A",
            "GPVTG,,T,,M,0.000,N,0.000,K,A",
            "GPGGA,235959.00,4717.11398,N,00833.91590,E,1,08,1.18,499.6,M,0.0,M,,",
            "GPGSA,A,3,23,29,07,08,09,18,26,28,,,,,1.94,1.18,1.54",
            "GPGSV,3,1,10,23,38,230,44,29,71,156,47,07,29,116,41,08,09,081,36",
            "GPGSV,3,2,10,10,07,189,,05,05,220,,09,34,274,42,18,25,309,44",
            "GPGSV,3,3,10,26,82,187,47,28,43,056,46",
            "GPGLL,4717.11398,N,00833.91590,E,235959.00,A,A",
            "GPRMC,000000.00,A,4717.11398,N,00833.91590,E,0.000,,020126,,,A",
        ]
    );
    assert_eq!(gps.pulses[..2], [27 * S, 27 * S + PULSE_PS]);
}

/// A place that moves while a second's sentences are on their way shows in the next ones.
#[test]
fn a_second_holds_one_reading_and_the_next_one_the_new() {
    let mut gps = Host::new(NEW_YEAR, S, PLACE, 0);
    gps.set(5 * S + 200 * MS, 0, -33.856_8);
    gps.set(5 * S + 200 * MS, 1, -70.669_3);
    gps.set(5 * S + 200 * MS, 2, -28.04);
    gps.set(5 * S + 200 * MS, 3, 10.0);
    gps.set(5 * S + 200 * MS, 4, 359.996);
    assert!(
        gps.last(6 * S, "GLL")
            .contains("4717.11398,N,00833.91590,E,000005.00")
    );
    assert!(
        gps.last(7 * S, "GLL")
            .contains("3351.40800,S,07040.15800,W,000006.00")
    );
    assert_eq!(
        body(&gps.last(7 * S, "VTG")),
        "GPVTG,0.00,T,,M,19.438,N,36.000,K,A"
    );
    assert!(gps.last(7 * S, "GGA").contains(",1.18,-28.0,M,"));
    gps.set(7 * S + 500 * MS, 2, -0.04);
    assert!(gps.last(9 * S, "GGA").contains(",1.18,0.0,M,"));
}

#[test]
fn a_lost_sky_empties_the_place_keeps_the_time_and_comes_back_in_a_second() {
    let mut gps = Host::new(NEW_YEAR, 3 * S, PLACE, 0);
    gps.set(10 * S + 300 * MS, 5, 0.0);
    assert!(gps.last(11 * S, "RMC").contains(",A,"));
    assert_eq!(
        body(&gps.last(12 * S, "RMC")),
        "GPRMC,000011.00,V,,,,,,,010126,,,N"
    );
    assert_eq!(
        body(&gps.last(12 * S, "GGA")),
        "GPGGA,000011.00,,,,,0,00,99.99,,,,,,"
    );
    assert_eq!(gps.device.draw().amps, SEARCHING_A);
    assert_eq!(gps.pulses.last(), Some(&(10 * S + PULSE_PS)));
    gps.set(20 * S + 300 * MS, 5, 1.0);
    assert!(gps.last(22 * S, "RMC").contains("000021.00,V"));
    assert!(gps.last(23 * S, "RMC").contains("000022.00,A"));
}

/// The search for the first fix starts again with the sky, and with the power.
#[test]
fn the_first_fix_takes_its_time_under_the_sky() {
    let mut gps = Host::new(NEW_YEAR, 3 * S, PLACE, 0);
    gps.set(2 * S + 500 * MS, 5, 0.0);
    gps.set(6 * S, 5, 1.0);
    assert!(gps.last(9 * S, "RMC").starts_with("$GPRMC,,V"));
    assert!(gps.last(10 * S, "RMC").starts_with("$GPRMC,000009.00,A"));
    gps.supply(12 * S + 200 * MS, false);
    gps.supply(12 * S + 700 * MS, true);
    assert!(gps.last(16 * S, "RMC").starts_with("$GPRMC,,V"));
    assert!(gps.last(17 * S, "RMC").starts_with("$GPRMC,000016.00,A"));
}

/// The line lets go inside a byte. After the dip a whole new start follows, and no old byte.
#[test]
fn a_supply_that_goes_inside_a_byte_starts_it_again() {
    for on_for in [1, 40 * MS, 200 * MS] {
        let mut gps = Host::new(NEW_YEAR, S, PLACE, 0);
        let off = 5 * S + LATENCY_PS + 33 * MS + 200;
        gps.supply(off, false);
        gps.run(off + 1);
        assert_eq!(gps.device.drive().get(0), Drive::Off);
        assert_eq!(gps.device.drive().get(2), Drive::Off);
        let before = gps.lines.len();
        gps.line.clear();
        gps.supply(off + on_for, true);
        gps.run(off + on_for + S);
        assert!(gps.lines[before].0 > off + on_for + BOOT_PS);
        assert!(
            gps.lines[before].1.ends_with("u-blox.com*50"),
            "{:?}",
            gps.lines[before]
        );
        assert_eq!(gps.device.draw().amps, SEARCHING_A);
    }
}

#[test]
fn without_a_supply_it_does_nothing() {
    let mut gps = Host::new(NEW_YEAR, S, PLACE, 5 * S);
    assert!(gps.lines.is_empty() && gps.pulses.is_empty());
    assert!(gps.last(6 * S, "TXT").contains("DONTKNOW"));
    let first = gps.lines[0].0;
    assert!(first > 5 * S + BOOT_PS, "{first}");
}

#[test]
fn a_run_split_anywhere_is_the_same_run() {
    let run = |limits: &[u64]| {
        let mut gps = Host::new(NEW_YEAR, 2 * S, PLACE, 300 * MS + 7);
        for &limit in limits {
            gps.run(limit);
        }
        gps.set(4 * S + 60 * MS, 0, 12.0);
        for k in 0..limits.len() as u64 {
            gps.run(4 * S + 60 * MS + 1 + k * 7_777_777);
        }
        gps.set(6 * S, 5, 0.0);
        gps.run(8 * S);
        (gps.lines, gps.pulses)
    };
    let whole = run(&[]);
    // Each side of its start, of an epoch and of an edge.
    let bit = S / u64::from(BAUD);
    let boot = 300 * MS + 7 + BOOT_PS;
    let limits = [
        300 * MS + 8,
        boot - 1,
        boot,
        boot + 1,
        boot + bit,
        boot + bit + 1,
        S - 1,
        S,
        S + 1,
        S + LATENCY_PS,
        3 * S,
        3 * S + 1,
        3 * S + PULSE_PS,
    ];
    assert_eq!(run(&limits), whole);
}

/// A UBX message (CFG-RATE, 5 Hz) and a `$PUBX` line are commands. What another make's library
/// sends, one with a wrong checksum and one at another speed are none.
#[test]
fn a_command_in_its_own_protocols_is_named() {
    const RATE: [u8; 14] = [
        0xB5, 0x62, 0x06, 0x08, 0x06, 0x00, 0xC8, 0x00, 0x01, 0x00, 0x01, 0x00, 0xDE, 0x6A,
    ];
    let mut gps = Host::new(NEW_YEAR, S, PLACE, 0);
    gps.send(S, BAUD, b"$PMTK220,200*2C\r\n$PMTK314,0,1,0,1*28\r\n");
    gps.send(2 * S, 4800, &RATE);
    let mut wrong = RATE;
    wrong[13] ^= 1;
    gps.send(3 * S, BAUD, &wrong);
    gps.send(4 * S, BAUD, b"$PUBX,00*34\r\n");
    assert!(gps.commands.is_empty(), "{:?}", gps.commands);
    gps.send(5 * S, BAUD, &RATE);
    assert_eq!(gps.commands.len(), 1);
    gps.send(6 * S, BAUD, b"$PUBX,00*33\r\n");
    assert_eq!(gps.commands.len(), 2);
    // It goes on as it was.
    assert!(gps.last(8 * S, "RMC").contains("000007.00,A"));
}
