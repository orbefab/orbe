//! The 74HC595 as a device: an 8-bit shift register, a storage register, and
//! push-pull outputs. TI SNx4HC595, SCLS041J.
//!
//! `SRCLK` rising shifts `SER` into the first stage. `RCLK` rising copies the
//! shift register into storage, which drives `QA` to `QH`. When both clocks
//! rise together the storage register takes the shift register as it was, so
//! the shift register stays one clock ahead (section 8.1). `SRCLR` low clears
//! the shift register and leaves storage alone (table 8-1). `OE` high turns
//! `QA` to `QH` off. `QHp` is the shift register's last stage and stays driven.
//!
//! Each delay is the typical at VCC = 4.5 V, CL = 50 pF and 25 C, section 6.7.
//! A drive changes in `run_until`, after the edge that caused it.
//!
//! A host that runs the part's bus as records hands it the bits its `SER` took at each rise of
//! `SRCLK`, as its clocks would have shifted them: [`Hc595::take_bits`].
//!
//! Once the supply rises to [`MIN_VCC_V`] the host drives the outputs and the device reads its
//! inputs: at power-up (`t = 0` and every re-power), `QA` to `QH` follow the `OE` level read at
//! that moment with no propagation delay (off while `OE` is high, driven low while `OE` is low),
//! and `QHp` drives low. Once the supply falls below [`RELEASE_VCC_V`] the host releases every
//! output, the device ignores its inputs, and its shift and storage registers clear back to
//! [`Hc595::power_on`] so register contents do not survive a power loss. SCLS041J specifies no
//! power-on reset (a real chip's flip-flop state after power-up is undefined); the model powers
//! on cleared.

use orbe_model::{Cx, Device, Drive, Drives, Error, Levels, Params, Shifted, State, Stop, Time};

/// Watch order.
pub const WATCH_SER: usize = 0;
pub const WATCH_SRCLK: usize = 1;
pub const WATCH_RCLK: usize = 2;
pub const WATCH_SRCLR: usize = 3;
pub const WATCH_OE: usize = 4;
pub const WATCH_SUPPLY: usize = 5;
/// The logic levels in `prev`. The supply watch is not one of them.
const LOGIC: usize = 5;

/// `QA` through `QH`, then `QHp`.
pub const OUTPUTS: usize = 9;
pub const QA: usize = 0;
pub const QH: usize = 7;
pub const QHP: usize = 8;

/// `SRCLK` to `QHp`, tpd typical.
pub const SHIFT_PS: u64 = 17_000;
/// `RCLK` to `QA`–`QH`, tpd typical.
pub const LATCH_PS: u64 = 17_000;
/// `SRCLR` low to `QHp`, tPHL typical.
pub const CLEAR_PS: u64 = 18_000;
/// `OE` low to the outputs on, ten typical.
pub const ENABLE_PS: u64 = 15_000;
/// `OE` high to the outputs off, tdis typical.
pub const DISABLE_PS: u64 = 23_000;
/// Recommended minimum supply, section 6.3. The chip powers up once its supply rises to it.
pub const MIN_VCC_V: f64 = 2.0;
/// The chip powers down once its supply falls below this. The sheet gives no power-on reset or
/// hysteresis, so the 0.2 V band is a guess.
pub const RELEASE_VCC_V: f64 = 1.8;

/// Bit 0 is the first stage (`QA`). Bit 7 is the last (`QH` and `QHp`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hc595 {
    shift: u8,
    storage: u8,
    /// `QA`–`QH` follow `storage`. `OE` high turns them off.
    enabled: bool,
    prev: Option<[bool; LOGIC]>,
    /// The bit `SER` held at the rising edge, shifted in at this time.
    shift_due: Option<(Time, bool)>,
    /// The shift register captured at the rising edge, stored at this time.
    latch_due: Option<(Time, u8)>,
    clear_due: Option<Time>,
    /// Whether the outputs are enabled at this time.
    oe_due: Option<(Time, bool)>,
    /// Clears registers and output enable 1 ps after `WATCH_SUPPLY` falls when `input()`
    /// runs without an immediate `supply_released()` call.
    reset_due: Option<Time>,
    /// The shift register `QHp` still shows after a record shifted it, until `SHIFT_PS` past
    /// the record, as after the last clock that shifted it.
    shown_due: Option<(Time, u8)>,
    /// The next rise of `SRCLK` is one a record already shifted in, which the host shows late.
    held_rise: bool,
    shifted: Shifted,
}

impl State for Hc595 {}

impl Hc595 {
    /// Single source of truth for the cleared power-up / power-off state. With `levels`, the chip
    /// is powering up now: `prev` records the logic pins and `enabled` follows `!OE` immediately
    /// with no propagation delay. Without `levels` (before power-up or on supply release), `prev`
    /// is `None` and `enabled` is `false`.
    fn power_on(levels: Option<Levels>) -> Hc595 {
        let prev = levels.map(|levels| [0, 1, 2, 3, 4].map(|watch| levels.high(watch)));
        Hc595 {
            shift: 0,
            storage: 0,
            enabled: prev.is_some_and(|pins| !pins[WATCH_OE]),
            prev,
            shift_due: None,
            latch_due: None,
            clear_due: None,
            oe_due: None,
            reset_due: None,
            shown_due: None,
            held_rise: false,
            shifted: Shifted::default(),
        }
    }

    /// Goes back to [`Hc595::power_on`] and keeps the count of the bits it took.
    fn restart(&mut self, levels: Option<Levels>) {
        self.shifted.clear();
        let shifted = self.shifted;
        *self = Hc595 {
            shifted,
            ..Hc595::power_on(levels)
        };
    }

    fn due(&self) -> Option<Time> {
        let mut due = None;
        let mut keep = |time: Time| due = Some(due.map_or(time, |old: Time| old.min(time)));
        if let Some(time) = self.reset_due {
            keep(time);
        }
        if let Some((time, _)) = self.shift_due {
            keep(time);
        }
        if let Some((time, _)) = self.latch_due {
            keep(time);
        }
        if let Some(time) = self.clear_due {
            keep(time);
        }
        if let Some((time, _)) = self.oe_due {
            keep(time);
        }
        if let Some((time, _)) = self.shown_due {
            keep(time);
        }
        due
    }

    fn later(at: Time, delay: u64) -> Time {
        Time::from_ps(at.as_ps().saturating_add(delay))
    }

    /// Shifts `bits` in as a host's SPI record carries them, the levels `SER` took at the rises
    /// of `SRCLK`, oldest first, as those clocks would have shifted the register. `QHp` shows
    /// the last stage `SHIFT_PS` past `at`, as after the last clock. An unpowered part takes
    /// nothing, as it ignores its clocks, and so does one whose `SRCLR` is low, which holds the
    /// register clear.
    pub fn take_bits(&mut self, at: Time, bits: impl IntoIterator<Item = bool>) {
        let Some(prev) = self.prev else {
            return;
        };
        if !prev[WATCH_SRCLR] {
            return;
        }
        let before = self.shown_due.map_or(self.shift, |(_, shown)| shown);
        for bit in bits {
            self.shift = (self.shift << 1) | u8::from(bit);
            self.shifted.bits += 1;
        }
        self.shown_due = Some((Self::later(at, SHIFT_PS), before));
    }

    /// Takes the next rise of `SRCLK` as one a record already shifted in: the host shows the
    /// clock rising after the record whose bits hold that rise, so it shifts nothing then. An
    /// unpowered part takes nothing, as it ignores its clocks.
    pub fn hold_rise(&mut self) {
        self.held_rise = self.prev.is_some();
    }

    #[cfg(test)]
    pub(crate) fn registers(&self) -> (u8, u8) {
        (self.shift, self.storage)
    }
}

impl Device for Hc595 {
    const MIN_SUPPLY_V: Option<f64> = Some(MIN_VCC_V);
    const RELEASE_SUPPLY_V: Option<f64> = Some(RELEASE_VCC_V);

    fn new(_params: &Params<'_>) -> Result<Hc595, Error> {
        Ok(Hc595::power_on(None))
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        let at = self.due().filter(|&at| at <= limit)?;
        if self.reset_due == Some(at) {
            self.restart(None);
        }
        if self.shown_due.is_some_and(|(time, _)| time == at) {
            self.shown_due = None;
        }
        if self.clear_due == Some(at) {
            self.shift = 0;
            self.shifted.clear();
            self.clear_due = None;
            self.shown_due = None;
            if self.shift_due.is_some_and(|(time, _)| time == at) {
                self.shift_due = None;
            }
        }
        if let Some((time, bit)) = self.shift_due
            && time == at
        {
            self.shift = (self.shift << 1) | u8::from(bit);
            self.shift_due = None;
        }
        if let Some((time, bits)) = self.latch_due
            && time == at
        {
            self.storage = bits;
            self.latch_due = None;
        }
        if let Some((time, enabled)) = self.oe_due
            && time == at
        {
            self.enabled = enabled;
            self.oe_due = None;
        }
        Some(Stop {
            at,
            sample: false,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        let mut drives = [Drive::Off; OUTPUTS];
        if self.enabled {
            for (stage, drive) in drives[QA..QHP].iter_mut().enumerate() {
                *drive = if self.storage & (1 << stage) == 0 {
                    Drive::Low
                } else {
                    Drive::High
                };
            }
        }
        let shown = self.shown_due.map_or(self.shift, |(_, shown)| shown);
        drives[QHP] = if shown & (1 << QH) == 0 {
            Drive::Low
        } else {
            Drive::High
        };
        Drives::new(drives)
    }

    fn supply_released(&mut self) {
        self.restart(None);
    }

    fn supply_powered(&mut self, levels: Levels) {
        self.restart(Some(levels));
    }

    fn shifted(&self) -> Option<Shifted> {
        Some(self.shifted)
    }

    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        // Below the release supply the part loses its flip-flop state and ignores its inputs.
        // In a circuit run `supply_released` clears the state immediately on the gate switch;
        // scheduling `reset_due` 1 ps later covers a direct `input` without a supply gate while
        // keeping `drive()` unchanged during `input()`.
        if !levels.high(WATCH_SUPPLY) {
            self.prev = None;
            self.shift_due = None;
            self.latch_due = None;
            self.clear_due = None;
            self.oe_due = None;
            self.shown_due = None;
            self.held_rise = false;
            if self.shift != 0 || self.storage != 0 || self.enabled {
                self.reset_due = Some(Self::later(at, 1));
            }
            return;
        }
        let now = [0, 1, 2, 3, 4].map(|watch| levels.high(watch));
        let Some(prev) = self.prev else {
            // Only reached when a caller drives `input()` without a supply-gate `supply_powered`.
            self.prev = Some(now);
            let enabled = !now[WATCH_OE];
            if self.enabled != enabled {
                self.oe_due = Some((Self::later(at, 1), enabled));
            }
            return;
        };
        self.prev = Some(now);
        let rise = |watch: usize| !prev[watch] && now[watch];
        let fall = |watch: usize| prev[watch] && !now[watch];
        if fall(WATCH_SRCLR) {
            self.clear_due = Some(Self::later(at, CLEAR_PS));
        }
        // A rise a record already shifted in moves nothing, and the clock reading high ends the
        // wait for it.
        let held = self.held_rise;
        if now[WATCH_SRCLK] {
            self.held_rise = false;
        }
        if rise(WATCH_SRCLK) && !held && now[WATCH_SRCLR] {
            self.shift_due = Some((Self::later(at, SHIFT_PS), now[WATCH_SER]));
            self.shifted.bits += 1;
        }
        if rise(WATCH_RCLK) {
            // A bit still on its way into the register is not in what the latch takes.
            self.shifted.latched = self.shifted.bits - u64::from(self.shift_due.is_some());
            self.latch_due = Some((Self::later(at, LATCH_PS), self.shift));
        }
        if prev[WATCH_OE] != now[WATCH_OE] {
            let enabled = !now[WATCH_OE];
            let delay = if enabled { ENABLE_PS } else { DISABLE_PS };
            self.oe_due = Some((Self::later(at, delay), enabled));
        }
    }
}
