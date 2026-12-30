//! The u-blox NEO-6M GPS receiver on its serial port: what it sends each second, when it finds
//! its place and what it says without one.
//!
//! "The sheet" is u-blox "NEO-6 Data Sheet", GPS.G6-HW-09005-E, and "the protocol" is "u-blox 6
//! Receiver Description including Protocol Specification", GPS.G6-SW-10018-F. The order of the
//! sentences and the text at power-up are in neither. They are as captures of firmware 7.03 show
//! them (forum.arduino.cc topics 656789 and 1122999, redmine.org attachment 15026).
//!
//! It keeps the settings it leaves the factory with (the sheet, Table 15). What a sketch asks of
//! it, in UBX or in a `$PUBX` line, it hears and does not do.
//!
//! It reads its live inputs as each second of UTC begins, and the second's sentences hold that one
//! reading. Its place is exact, and its ten satellites are those of the protocol's own examples.

use std::fmt::Write;

use orbe_model::{
    Cx, Device, Draw, Drive, Drives, Error, Levels, Params, SerialIn, SerialOut, State, Stop, Time,
};

/// High once `VCC` reaches [`VCC_MIN_V`], low once it falls below [`VCC_RELEASE_V`].
pub const WATCH_SUPPLY: usize = 0;
pub const WATCH_RXD: usize = 1;

// Live inputs, in [`Device::INPUTS`] order.
const LATITUDE: usize = 0;
const LONGITUDE: usize = 1;
const ALTITUDE: usize = 2;
const SPEED: usize = 3;
const COURSE: usize = 4;
const FIX: usize = 5;

/// `TXD`, `TIMEPULSE` and the pull-up on `RXD`.
pub const OUTPUTS: usize = 3;

/// The sheet, Table 10: the least `VCC` of a NEO-6M.
pub const VCC_MIN_V: f64 = 2.7;
/// The sheet gives no level at which it stops. A guess, 90 % of its minimum.
pub const VCC_RELEASE_V: f64 = 0.9 * VCC_MIN_V;
/// The sheet, Table 11: acquisition, and tracking at maximum performance, both typical.
pub const SEARCHING_A: f64 = 47e-3;
pub const TRACKING_A: f64 = 39e-3;

const S: u64 = 1_000_000_000_000;
const MS: u64 = 1_000_000_000;

/// The sheet, Table 15.
pub const BAUD: u32 = 9600;
/// From power to the first line. No source gives it, so this is a guess.
pub const BOOT_PS: u64 = 100 * MS;
/// From the start of a second to its first sentence. No source gives it, so this is a guess.
pub const LATENCY_PS: u64 = 50 * MS;
/// The sheet, Table 2: a cold start of a NEO-6M, the default of `first_fix`, and a hot start,
/// which finds its place again once it had one since power-up.
pub const COLD_START_PS: u64 = 27 * S;
pub const HOT_START_PS: u64 = S;
/// No start takes longer than this.
pub const FIRST_FIX_MAX_PS: u64 = 3_600 * S;
/// The sheet, Table 15: `TIMEPULSE` rises as the second begins and stays high for 100 ms. The
/// protocol, A.16: "no time pulse in case of no fix".
pub const PULSE_PS: u64 = 100 * MS;
/// The protocol, 2.5: under this the course is frozen, and RMC and VTG leave it out.
const COURSE_MIN_M_PER_S: f64 = 0.1;

const BANNER: [&str; 5] = [
    "GPTXT,01,01,02,u-blox ag - www.u-blox.com",
    "GPTXT,01,01,02,HW  UBX-G60xx  00040007 FF7FFFFFp",
    "GPTXT,01,01,02,ROM CORE 7.03 (45969) Mar 17 2011 16:18:34",
    "GPTXT,01,01,02,ANTSUPERV=AC SD PDoS SR",
    "GPTXT,01,01,02,ANTSTATUS=DONTKNOW",
];

/// The protocol's examples of GSA and GSV (20.7 and 20.9), which show one and the same sky.
const SATELLITES: [&str; 4] = [
    "GPGSA,A,3,23,29,07,08,09,18,26,28,,,,,1.94,1.18,1.54",
    "GPGSV,3,1,10,23,38,230,44,29,71,156,47,07,29,116,41,08,09,081,36",
    "GPGSV,3,2,10,10,07,189,,05,05,220,,09,34,274,42,18,25,309,44",
    "GPGSV,3,3,10,26,82,187,47,28,43,056,46",
];
const NO_SATELLITES: [&str; 2] = ["GPGSA,A,1,,,,,,,,,,,,,99.99,99.99,99.99", "GPGSV,1,1,00"];

fn after(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

/// Adds `body` as a sentence. Its checksum is the exclusive or of what stands between `$` and `*`
/// (the protocol, 16).
pub fn sentence(out: &mut String, body: &str) {
    let sum = body.bytes().fold(0, |sum, byte| sum ^ byte);
    write!(out, "${body}*{sum:02X}\r\n").expect("a String takes all");
}

/// `degrees` as the protocol's 17 writes it, in whole degrees of `digits` and in minutes to five
/// places, then its side.
pub fn angle(degrees: f64, digits: usize, sides: [char; 2]) -> String {
    let steps = (degrees.abs() * 6e6).round() as u64;
    let side = sides[usize::from(degrees < 0.0 && steps > 0)];
    let (whole, minutes) = (steps / 6_000_000, steps % 6_000_000);
    let (minute, part) = (minutes / 100_000, minutes % 100_000);
    format!("{whole:0digits$}{minute:02}.{part:05},{side}")
}

/// `hhmmss.ss` and `ddmmyy` of a second counted from 1970-01-01.
pub fn time_and_date(utc: i64) -> (String, String) {
    let (days, second) = (utc.div_euclid(86_400), utc.rem_euclid(86_400));
    let time = format!(
        "{:02}{:02}{:02}.00",
        second / 3600,
        second / 60 % 60,
        second % 60
    );
    // Years that begin on the 1st of March, so a leap day is a year's last.
    let day = days + 719_468;
    let (era, day) = (day.div_euclid(146_097), day.rem_euclid(146_097));
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let date = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 {
        (month + 3, 0)
    } else {
        (month - 9, 1)
    };
    let year = era * 400 + year + next;
    (time, format!("{date:02}{month:02}{:02}", year % 100))
}

/// The most bytes of a message the receiver is asked to take, a few times those of any setting.
const MESSAGE_MAX: usize = 1024;

/// Whether `bytes`, from a message's first one on, are a whole command with a right checksum: a UBX
/// message (the protocol, 24 and 27) or a `$PUBX` line (21). `None` while more may follow. It takes
/// no other line, such as a `$PMTK` one for another make.
fn command(bytes: &[u8]) -> Option<bool> {
    const PUBX: &[u8] = b"$PUBX,";
    match bytes {
        [0xB5] | [0xB5, 0x62] => None,
        [0xB5, 0x62, body @ ..] => {
            let &[_, _, low, high, ..] = body else {
                return None;
            };
            let length = 4 + usize::from(u16::from_le_bytes([low, high]));
            if length < MESSAGE_MAX && body.len() < length + 2 {
                return None;
            }
            let (a, b) = body[..body.len() - 2]
                .iter()
                .fold((0u8, 0u8), |(a, b), &byte| {
                    let a = a.wrapping_add(byte);
                    (a, b.wrapping_add(a))
                });
            Some(body[body.len() - 2..] == [a, b])
        }
        _ if !bytes.starts_with(&PUBX[..bytes.len().min(PUBX.len())]) => Some(false),
        [line @ .., b'*', high, low] => {
            let sum = line[1..].iter().fold(0, |sum, byte| sum ^ byte);
            Some(format!("{sum:02X}").as_bytes() == [*high, *low])
        }
        _ if bytes.len() == MESSAGE_MAX => Some(false),
        _ => None,
    }
}

/// The receiver since its supply came up.
#[derive(Clone, Debug)]
struct Running {
    /// When it says what it is, `None` once it did.
    banner: Option<Time>,
    /// The next whole second.
    second: Time,
    /// Since when it has looked for its place with the sky in sight.
    searching: Option<Time>,
    /// How long that takes.
    search: u64,
    fixed: bool,
    /// It had its place since power-up, so it knows the time.
    knows_time: bool,
    /// When `TIMEPULSE` falls.
    pulse: Option<Time>,
    out: SerialOut,
    heard: SerialIn,
    /// The bytes since a message began.
    message: Vec<u8>,
}

impl Running {
    /// The change that comes next by itself.
    fn due(&self) -> Time {
        [self.banner, self.pulse, self.out.due()]
            .into_iter()
            .flatten()
            .fold(self.second, Time::min)
    }

    fn act(&mut self, cx: &Cx, at: Time, start: i64) {
        if self.out.due() == Some(at) {
            self.out.step();
        }
        if self.pulse == Some(at) {
            self.pulse = None;
        }
        if self.banner == Some(at) {
            self.banner = None;
            let mut text = String::new();
            for line in BANNER {
                sentence(&mut text, line);
            }
            self.out.send(at, text.as_bytes());
        }
        if self.second == at {
            self.second = after(at, S);
            self.fixed =
                (self.searching).is_some_and(|since| self.fixed || at >= after(since, self.search));
            if self.fixed {
                self.knows_time = true;
                self.search = HOT_START_PS;
                self.pulse = Some(after(at, PULSE_PS));
            }
            let text = self.report(cx, start + (at.as_ps() / S) as i64);
            self.out.send(after(at, LATENCY_PS), text.as_bytes());
        }
    }

    /// The sentences of the second `utc` (the protocol, 18 and 20).
    fn report(&self, cx: &Cx, utc: i64) -> String {
        let mut out = String::with_capacity(512);
        let (time, date) = if self.knows_time {
            time_and_date(utc)
        } else {
            Default::default()
        };
        if !self.fixed {
            sentence(&mut out, &format!("GPRMC,{time},V,,,,,,,{date},,,N"));
            sentence(&mut out, "GPVTG,,,,,,,,,N");
            sentence(&mut out, &format!("GPGGA,{time},,,,,0,00,99.99,,,,,,"));
            for line in NO_SATELLITES {
                sentence(&mut out, line);
            }
            sentence(&mut out, &format!("GPGLL,,,,,{time},V,N"));
            return out;
        }
        let latitude = angle(cx.input(LATITUDE), 2, ['N', 'S']);
        let longitude = angle(cx.input(LONGITUDE), 3, ['E', 'W']);
        let speed = cx.input(SPEED);
        let (knots, kmh) = (speed * 3600.0 / 1852.0, speed * 3.6);
        let course = if speed < COURSE_MIN_M_PER_S {
            String::new()
        } else {
            let hundredths = (cx.input(COURSE) * 100.0).round() as u32 % 36_000;
            format!("{}.{:02}", hundredths / 100, hundredths % 100)
        };
        // Adding 0 turns a -0 into a 0.
        let altitude = (cx.input(ALTITUDE) * 10.0).round() / 10.0 + 0.0;
        sentence(
            &mut out,
            &format!("GPRMC,{time},A,{latitude},{longitude},{knots:.3},{course},{date},,,A"),
        );
        sentence(
            &mut out,
            &format!("GPVTG,{course},T,,M,{knots:.3},N,{kmh:.3},K,A"),
        );
        sentence(
            &mut out,
            &format!("GPGGA,{time},{latitude},{longitude},1,08,1.18,{altitude:.1},M,0.0,M,,"),
        );
        for line in SATELLITES {
            sentence(&mut out, line);
        }
        sentence(
            &mut out,
            &format!("GPGLL,{latitude},{longitude},{time},A,A"),
        );
        out
    }

    /// Reads `RXD` up to `by`.
    fn listen(&mut self, cx: &mut Cx, by: Time) {
        let Some((at, byte)) = self.heard.read(by) else {
            return;
        };
        self.message.push(byte);
        if let Some(whole) = command(&self.message) {
            self.message.clear();
            if whole {
                cx.unmodeled("gps_command", at);
            } else if matches!(byte, 0xB5 | b'$') {
                self.message.push(byte);
            }
        }
    }
}

/// The receiver.
#[derive(Clone, Debug)]
pub struct Neo6m {
    /// UTC at t = 0, in seconds from 1970-01-01.
    start: i64,
    first_fix: u64,
    /// `None` without a supply.
    on: Option<Running>,
    /// Its pins and its current since its last stop.
    shown: (Drives, f64),
    /// The last time `run_until` reached.
    reached: Time,
}

impl State for Neo6m {}

impl Neo6m {
    fn now(&self) -> (Drives, f64) {
        let Some(on) = &self.on else {
            return (Drives::OFF, SEARCHING_A);
        };
        let drive = |high| if high { Drive::High } else { Drive::Low };
        let pins = [
            drive(on.out.level()),
            drive(on.pulse.is_some()),
            Drive::PullUp,
        ];
        let amps = if on.fixed { TRACKING_A } else { SEARCHING_A };
        (Drives::new(pins), amps)
    }
}

impl Device for Neo6m {
    const INPUTS: &'static [&'static str] = &[
        "latitude",
        "longitude",
        "altitude",
        "speed",
        "course",
        "fix",
    ];

    /// `time`, UTC at t = 0 in seconds from 1970-01-01, and `first_fix_ps`.
    fn new(params: &Params<'_>) -> Result<Neo6m, Error> {
        let first_fix = match params.int("first_fix_ps") {
            None => COLD_START_PS,
            Some(ps) => u64::try_from(ps).map_err(|_| Error("neo6m first_fix is negative"))?,
        };
        Ok(Neo6m {
            start: params.int("time").unwrap_or(0),
            first_fix,
            on: None,
            shown: (Drives::OFF, SEARCHING_A),
            reached: Time::ZERO,
        })
    }

    fn run_until(&mut self, cx: &mut Cx, limit: Time) -> Option<Stop> {
        let mut stop = None;
        let next = after(self.reached, 1);
        if self.now() != self.shown && next <= limit {
            // The supply came or went at `reached`. The pins follow 1 ps later.
            stop = Some(next);
        } else {
            if let Some(on) = &mut self.on {
                // The sky changed at `reached`, where the host landed this device.
                let sky = cx.input(FIX) != 0.0;
                on.searching = sky.then(|| on.searching.unwrap_or(self.reached));
            }
            while stop.is_none()
                && let Some(on) = &mut self.on
            {
                let at = on.due();
                if at > limit {
                    break;
                }
                on.act(cx, at, self.start);
                self.reached = at;
                stop = (self.now() != self.shown).then_some(at);
            }
        }
        self.reached = stop.unwrap_or(limit);
        if stop.is_some() {
            self.shown = self.now();
        }
        if let Some(on) = &mut self.on {
            on.listen(cx, self.reached);
        }
        stop.map(|at| Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        self.shown.0
    }

    fn draw(&self) -> Draw {
        Draw {
            amps: self.shown.1,
            holds_above_v: VCC_MIN_V,
        }
    }

    fn input(&mut self, cx: &mut Cx, at: Time, levels: Levels) {
        let line = levels.high(WATCH_RXD);
        match (&mut self.on, levels.high(WATCH_SUPPLY)) {
            (Some(on), true) => {
                on.listen(cx, at);
                on.heard.line(at, line);
            }
            (None, true) => {
                let banner = after(at, BOOT_PS);
                self.on = Some(Running {
                    banner: Some(banner),
                    second: Time::from_ps(banner.as_ps().div_ceil(S) * S),
                    searching: (cx.input(FIX) != 0.0).then_some(at),
                    search: self.first_fix,
                    fixed: false,
                    knows_time: false,
                    pulse: None,
                    out: SerialOut::new(BAUD),
                    heard: SerialIn::new(BAUD, line),
                    message: Vec::new(),
                });
            }
            (_, false) => self.on = None,
        }
    }
}
