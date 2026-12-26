//! An HD44780U 16×2 character LCD on its own parallel bus, the device of the `hd44780` kind.
//!
//! The pins are the module's: `RS`, `R/W`, `E` and `DB0..DB7`, 4-bit or 8-bit, after Hitachi
//! ADE-207-272. An `E` pulse, a rise then a fall, is one bus cycle. A write latches `RS` and
//! the data on the fall. A read with `R/W` high drives the busy flag and address, or the data,
//! from `tDDR` after the rise to `tDHR` after the fall: `DB7..DB4` in 4-bit mode and all eight
//! lines in 8-bit mode. Each cycle checks the bus timing of the sheet's table for the supply,
//! p. 52 at 4.5 V and above and p. 49 below. A cycle that breaks one still runs and warns:
//! `enable_cycle` (tcycE), `enable_width` (PWEH), `setup` (tAS, tDSW) or `hold` (tAH, tH).
//!
//! `E` has no pull-up. While nothing drives it, as when the microcontroller is held in reset, it
//! keeps the level it was last driven to, since only leakage moves its charge. The leakage of the
//! simulated pins would take it to half the supply at once, past the part's `VIH`. Bus lines that
//! move meanwhile, pulled up by the part itself, break no timing.
//!
//! `DB0..DB7`, `RS` and `R/W` hold their MOS pull-ups (p. 51), so lines a 4-bit circuit leaves
//! open read high. The glass shows text only while the backlight is lit and `VDD - V0` is at
//! least the LCD voltage floor, VLCD1 (p. 51). The display on below that warns `contrast`, or
//! `contrast_knob` when a knob sets `V0` and the supply is high enough for a turn of it to bring
//! the text back. A knob on a supply under that waits until the supply holds still, so one that
//! is only on its way up or down is not judged by a level it passes. The
//! backlight is its own LED from `A` to `K`, lit whatever the controller's supply. A bus cycle
//! with `VDD` under the module's minimum operating voltage runs and warns `chip.supply_low`.
//!
//! [`controller`] is the HD44780U itself, and [`backpack`] the `hd44780_i2c` front end on it.

#[path = "backpack.rs"]
pub mod backpack;
#[path = "controller.rs"]
pub mod controller;

use orbe_model::{
    Cx, Device, Draw, Drive, Drives, Error, Levels, Panel, Params, Settings, Shows, State, Stop,
    Time, View,
};

use controller::{Controller, HEIGHT, WIDTH};

/// Watch order: `RS`, `R/W`, `E`, `DB0..DB7`, then the supply watch, high from 2.7 V rising to
/// 2.4 V falling, the 4.5 V supply comparator,
/// `VDD - V0` at the LCD voltage floor, the backlight's `A - K` at its lit voltage, `VDD` at the
/// module's minimum operating voltage, whether anything drives `E`, and `VDD` at the least supply
/// a contrast knob can work at, low at every supply without a knob.
pub const WATCH_RS: usize = 0;
pub const WATCH_RW: usize = 1;
pub const WATCH_E: usize = 2;
pub const WATCH_DB0: usize = 3;
pub const WATCH_VDD: usize = 11;
pub const WATCH_VDD_4V5: usize = 12;
pub const WATCH_CONTRAST: usize = 13;
pub const WATCH_BACKLIGHT: usize = 14;
pub const WATCH_OPERATING: usize = 15;
pub const WATCH_E_DRIVEN: usize = 16;
pub const WATCH_KNOB: usize = 17;
/// The bus levels in `prev`: `RS`, `R/W`, `E` and `DB0..DB7`.
const BUS: usize = 11;

/// `DB0..DB7`, then `RS` and `R/W`, each with its pull-up.
pub const OUTPUTS: usize = 10;
const OUT_RS: usize = 8;
const OUT_RW: usize = 9;

/// Hitachi ADE-207-272 Table 6, operating voltage minimum, 2.7 V.
pub const MIN_VDD_V: f64 = 2.7;
/// The controller stops once `VDD` falls below this, until it rises to [`MIN_VDD_V`] again. The
/// sheet gives no falling threshold for the controller, so the 0.3 V band is a guess.
pub const RELEASE_VDD_V: f64 = 2.4;

/// How long the supply has to hold still before a knob on too low a supply warns `contrast`, and
/// how far it may drift meanwhile. The 10 ms and 0.1 % are the ones `chip.input_level` holds a
/// steady level to.
pub const SETTLE_PS: u64 = 10_000_000_000;
const SETTLE_DRIFT: f64 = 1e-3;

/// Rule names reported via `Cx::broke`.
const ENABLE_CYCLE: &str = "enable_cycle";
const ENABLE_WIDTH: &str = "enable_width";
const SETUP: &str = "setup";
const HOLD: &str = "hold";
const CONTRAST: &str = "contrast";
const CONTRAST_KNOB: &str = "contrast_knob";
/// The work reported via `Cx::supply_low`.
const BUS_CYCLE: &str = "bus_cycle";

/// Panel settings, in [`Hd44780::settings`] order.
pub const SETTINGS: [&str; 9] = [
    "backlight",
    "cursor",
    "blink",
    "two_line",
    "shift",
    "ac",
    "in_cgram",
    "powered",
    "contrast",
];

/// Bus timing minimums and the read's data delay maximum, in picoseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Timing {
    /// tcycE.
    cycle: u64,
    /// PWEH.
    width: u64,
    /// tAS, `RS` and `R/W` to `E` rising.
    address_setup: u64,
    /// tAH, after `E` falls.
    address_hold: u64,
    /// tDSW, data to `E` falling.
    data_setup: u64,
    /// tH, data after `E` falls on a write.
    data_hold: u64,
    /// tDDR maximum, `E` rising to data out on a read.
    data_delay: u64,
    /// tDHR, data out held after `E` falls on a read.
    read_hold: u64,
}

/// Bus Timing Characteristics at VCC = 4.5 to 5.5 V, p. 52.
const FAST: Timing = Timing {
    cycle: 500_000,
    width: 230_000,
    address_setup: 40_000,
    address_hold: 10_000,
    data_setup: 80_000,
    data_hold: 10_000,
    data_delay: 160_000,
    read_hold: 5_000,
};

/// Bus Timing Characteristics at VCC = 2.7 to 4.5 V, p. 49.
const SLOW: Timing = Timing {
    cycle: 1_000_000,
    width: 450_000,
    address_setup: 60_000,
    address_hold: 20_000,
    data_setup: 195_000,
    data_hold: 10_000,
    data_delay: 360_000,
    read_hold: 5_000,
};

/// A knob's glass blank on a supply under what the knob needs.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Dim {
    since: Time,
    /// The least and the most supply sampled since then.
    seen: Option<(f64, f64)>,
    /// The next supply sample. `None` once the supply held still and the rule warned.
    due: Option<Time>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hd44780 {
    controller: Controller,
    logic_amps: f64,
    holds_above_v: f64,
    /// Whether a knob sets `V0`.
    knob: bool,
    /// Whether the supply is high enough for a turn of that knob to bring the text back.
    knob_works: bool,
    dim: Option<Dim>,
    /// The bus levels at the last input while powered.
    prev: Option<[bool; BUS]>,
    /// When each bus level last changed.
    changed: [Time; BUS],
    /// The last `E` rise while powered.
    rose: Option<Time>,
    /// The last `E` fall that ended a cycle, and whether that cycle wrote.
    fell: Option<(Time, bool)>,
    /// Whether `VDD` is at 4.5 V, which selects the faster table.
    fast: bool,
    /// Whether `VDD - V0` is at the LCD voltage floor.
    contrast: bool,
    /// Whether the backlight's `A - K` is at its lit voltage, the LED's lit current.
    backlight: bool,
    /// Whether `VDD` is at the module's minimum operating voltage.
    operating: bool,
    /// Whether anything drives `E`.
    e_driven: bool,
    /// The byte a read drives, and whether only `DB7..DB4` carry it. `None` while released.
    out: Option<(u8, bool)>,
    /// A read's drive turns on (`true`) or off at this time.
    due: Option<(Time, bool)>,
}

impl State for Hd44780 {}

impl Device for Hd44780 {
    const SHOWS: Shows = Shows::Screen {
        kind: "hd44780",
        width: WIDTH,
        height: HEIGHT,
        format: "hd44780",
    };

    const MIN_SUPPLY_V: Option<f64> = Some(MIN_VDD_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_VDD_V);

    fn new(params: &Params<'_>) -> Result<Hd44780, Error> {
        let logic_amps = match params.int("logic_na").unwrap_or(0) {
            nanoamps @ 0.. => nanoamps as f64 * 1e-9,
            _ => return Err(Error("a draw is 0 or more nanoamperes")),
        };
        let holds_above_v = match params.int("holds_above_mv").unwrap_or(2_700) {
            millivolts @ 1.. => millivolts as f64 * 1e-3,
            _ => return Err(Error("holds_above_mv is more than 0")),
        };
        Ok(Hd44780 {
            controller: Controller::new(true),
            logic_amps,
            holds_above_v,
            knob: params.int("contrast_knob").unwrap_or(0) != 0,
            knob_works: false,
            dim: None,
            prev: None,
            changed: [Time::ZERO; BUS],
            rose: None,
            fell: None,
            fast: false,
            contrast: false,
            backlight: false,
            operating: false,
            e_driven: false,
            out: None,
            due: None,
        })
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        let read = self.due.filter(|&(at, _)| at <= limit);
        let blink = self.controller.next_blink().filter(|&at| at <= limit);
        let sample = self.dim.and_then(|dim| dim.due).filter(|&due| due <= limit);
        let at = [read.map(|(at, _)| at), blink, sample]
            .into_iter()
            .flatten()
            .min()?;
        if blink == Some(at) {
            self.controller.blink_at(at);
        }
        if let Some((_, on)) = read.filter(|&(read, _)| read == at) {
            self.due = None;
            self.out = on.then(|| (self.controller.read_bus(at), self.controller.four_bit()));
        }
        if sample == Some(at)
            && let Some(dim) = &mut self.dim
        {
            dim.due = None;
        }
        Some(Stop {
            at,
            sample: sample == Some(at),
            record: false,
        })
    }

    /// `VDD - VSS` at a stop [`Dim`] asked for.
    fn sample(&mut self, cx: &mut Cx, at: Time, volts: &[f64]) {
        let (Some(dim), Some(&volts)) = (&mut self.dim, volts.first()) else {
            return;
        };
        let (least, most) = dim.seen.unwrap_or((volts, volts));
        let still = volts >= least * (1.0 - SETTLE_DRIFT) && volts <= most * (1.0 + SETTLE_DRIFT);
        if dim.seen.is_some() && still {
            cx.broke(CONTRAST, dim.since);
        } else {
            dim.seen = Some((least.min(volts), most.max(volts)));
            dim.due = Some(later(at, SETTLE_PS));
        }
    }

    fn drive(&self) -> Drives {
        let mut drives = [Drive::PullUp; OUTPUTS];
        if let Some((byte, four_bit)) = self.out {
            let first = if four_bit { 4 } else { 0 };
            for (line, drive) in drives.iter_mut().enumerate().take(8).skip(first) {
                *drive = if byte & (1 << line) == 0 {
                    Drive::Low
                } else {
                    Drive::High
                };
            }
        }
        drives[OUT_RS] = Drive::PullUp;
        drives[OUT_RW] = Drive::PullUp;
        Drives::new(drives)
    }

    fn input(&mut self, cx: &mut Cx, at: Time, levels: Levels) {
        let powered = levels.high(WATCH_VDD);
        if self
            .controller
            .supply(at, powered, levels.high(WATCH_VDD_4V5))
        {
            self.prev = None;
            self.rose = None;
            self.fell = None;
            if self.out.is_some() || self.due.is_some() {
                self.due = Some((later(at, 1), false));
            }
        }
        self.fast = powered && levels.high(WATCH_VDD_4V5);
        self.contrast = levels.high(WATCH_CONTRAST);
        self.backlight = levels.high(WATCH_BACKLIGHT);
        self.operating = levels.high(WATCH_OPERATING);
        self.e_driven = levels.high(WATCH_E_DRIVEN);
        self.knob_works = levels.high(WATCH_KNOB);
        if !powered {
            self.dim = None;
            return;
        }
        let mut now: [bool; BUS] = std::array::from_fn(|watch| levels.high(watch));
        if let Some(prev) = self.prev.filter(|_| !self.e_driven) {
            now[WATCH_E] = prev[WATCH_E];
        }
        let Some(prev) = self.prev.replace(now) else {
            self.changed = [at; BUS];
            self.check_contrast(cx, at);
            return;
        };
        let rise = !prev[WATCH_E] && now[WATCH_E];
        let fall = prev[WATCH_E] && !now[WATCH_E];
        if fall {
            self.e_fall(cx, at, &prev);
        }
        self.changes(cx, at, &prev, &now);
        if rise {
            self.e_rise(cx, at, &now);
        }
        self.check_contrast(cx, at);
    }

    fn draw(&self) -> Draw {
        Draw {
            amps: self.logic_amps,
            holds_above_v: self.holds_above_v,
        }
    }

    fn supply_released(&mut self) {
        self.controller.supply(Time::ZERO, false, false);
        self.fast = false;
        self.dim = None;
        self.prev = None;
        self.rose = None;
        self.fell = None;
        self.out = None;
        self.due = None;
    }

    fn view(&self) -> View<'_> {
        let powered = self.controller.powered();
        let display_on = self.controller.display_on();
        View::Screen {
            frame: self.controller.ram(),
            generation: None,
            panel: Panel {
                on: powered && display_on,
                inverted: false,
                reset: !powered,
                asleep: !powered || !display_on,
                settings: self.settings(),
                registers: 0,
                backlight: None,
            },
        }
    }
}

/// The `blink` setting: 0 with `B = 0`, 1 while the cursor's character shows all its dots, and
/// 2 otherwise.
pub(crate) fn blink(c: &Controller) -> u32 {
    match (c.blink_on(), c.blink_block()) {
        (false, _) => 0,
        (true, true) => 1,
        (true, false) => 2,
    }
}

fn later(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

fn since(at: Time, then: Time) -> u64 {
    at.as_ps().saturating_sub(then.as_ps())
}

impl Hd44780 {
    fn timing(&self) -> Timing {
        if self.fast { FAST } else { SLOW }
    }

    /// The bus lines that changed at `at`. A line that moves within its hold after the last
    /// fall breaks `hold`, and so does `RS` or `R/W` moving while `E` is high. `E` high with
    /// no rise since power-on is an undriven pin, as at a sketch's start, not a cycle. While
    /// nothing drives `E`, a line that moves is one its own pull-up takes, and breaks nothing.
    fn changes(&mut self, cx: &mut Cx, at: Time, prev: &[bool; BUS], now: &[bool; BUS]) {
        let timing = self.timing();
        for watch in 0..BUS {
            if watch == WATCH_E || prev[watch] == now[watch] {
                continue;
            }
            let address = watch == WATCH_RS || watch == WATCH_RW;
            let hold = match self.fell {
                Some((_, _)) if address => timing.address_hold,
                Some((_, true)) => timing.data_hold,
                _ => 0,
            };
            if self.e_driven
                && (self.fell.is_some_and(|(fell, _)| since(at, fell) < hold)
                    || (address && prev[WATCH_E] && now[WATCH_E] && self.rose.is_some()))
            {
                cx.broke(HOLD, at);
            }
            if watch == WATCH_RW && prev[WATCH_E] && now[WATCH_E] && self.out.is_some() {
                self.due = Some((later(at, timing.read_hold), false));
            }
            self.changed[watch] = at;
        }
    }

    fn e_rise(&mut self, cx: &mut Cx, at: Time, now: &[bool; BUS]) {
        let timing = self.timing();
        let address = self.changed[WATCH_RS].max(self.changed[WATCH_RW]);
        if since(at, address) < timing.address_setup {
            cx.broke(SETUP, at);
        }
        if self.rose.is_some_and(|rose| since(at, rose) < timing.cycle) {
            cx.broke(ENABLE_CYCLE, at);
        }
        self.rose = Some(at);
        if !self.operating {
            cx.supply_low(BUS_CYCLE, at);
        }
        if now[WATCH_RW] {
            self.controller.read_rise(cx, at, now[WATCH_RS]);
            self.due = Some((later(at, timing.data_delay), true));
        }
    }

    /// `E` fell at `at`. `prev` holds the levels just before. A fall with no rise seen since
    /// power-on is a line settling, not a cycle.
    fn e_fall(&mut self, cx: &mut Cx, at: Time, prev: &[bool; BUS]) {
        let Some(rose) = self.rose else {
            return;
        };
        let timing = self.timing();
        if since(at, rose) < timing.width {
            cx.broke(ENABLE_WIDTH, at);
        }
        let rs = prev[WATCH_RS];
        let rw = prev[WATCH_RW];
        let first = if self.controller.four_bit() { 4 } else { 0 };
        let mut bus = 0u8;
        for line in 0..8 {
            if prev[WATCH_DB0 + line] {
                bus |= 1 << line;
            }
        }
        if rw {
            self.due = Some((later(at, timing.read_hold), false));
        } else {
            let data = (first..8)
                .map(|line| self.changed[WATCH_DB0 + line])
                .max()
                .unwrap_or(Time::ZERO);
            if since(at, data) < timing.data_setup {
                cx.broke(SETUP, at);
            }
            if !rs {
                // An instruction ends the run of RAM writes before it.
                self.controller.close_run(cx);
            }
        }
        self.controller.e_fall(cx, at, rs, rw, bus);
        self.fell = Some((at, !rw));
    }

    /// The display on, powered, with `VDD - V0` under the LCD voltage floor shows nothing.
    fn check_contrast(&mut self, cx: &mut Cx, at: Time) {
        let blank = self.controller.powered() && self.controller.display_on() && !self.contrast;
        if blank && self.knob && !self.knob_works {
            self.dim.get_or_insert(Dim {
                since: at,
                seen: None,
                due: Some(later(at, 1)),
            });
            return;
        }
        self.dim = None;
        if blank && cx.broken().is_none() {
            cx.broke(if self.knob { CONTRAST_KNOB } else { CONTRAST }, at);
        }
    }

    /// The backlight LED lights from its own current, with or without the controller's supply.
    pub fn backlight_on(&self) -> bool {
        self.backlight
    }

    fn settings(&self) -> Settings {
        let c = &self.controller;
        Settings::new(
            &SETTINGS,
            [
                u32::from(self.backlight_on()),
                u32::from(c.cursor_on()),
                blink(c),
                u32::from(c.two_line()),
                u32::from(c.shift()),
                u32::from(c.current_ac()),
                u32::from(c.in_cgram()),
                u32::from(c.powered()),
                u32::from(self.contrast),
            ],
        )
    }

    #[cfg(test)]
    pub(crate) fn ddram(&self) -> &[u8] {
        &self.controller.ram()[..controller::DDRAM_BYTES]
    }

    #[cfg(test)]
    pub(crate) fn is_four_bit(&self) -> bool {
        self.controller.four_bit()
    }
}
