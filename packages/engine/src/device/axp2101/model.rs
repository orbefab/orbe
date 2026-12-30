//! The X-Powers AXP2101, a power chip with a charger, a fuel gauge and an I2C register file.
//!
//! "The Sheet" is X-Powers' AXP2101 Datasheet V1.4. A number with no section is from its Table 5-5
//! or from the register's own page in its 6.13.2. What the Sheet leaves open is an estimate, and
//! says so. The model runs what a board needs to start, to read its battery and USB, and to see its
//! power key.
//!
//! - `VBUS`, or `BAT` with no `VBUS`, feeds `VSYS`. `DCDC1` and `ALDO1` are switches from `VSYS`,
//!   each into a regulator beside the chip that sets the rail's voltage. The other 12 rails are
//!   registers alone.
//! - A supply on `VBUS` starts the chip, and a battery alone does not until `PWRON` is held (6.5.4).
//!   Every rail comes on at once, with the value and the state of the part's `rails`, and `PWROK`
//!   goes high after its delay. The part's rails stand in for what the chip's maker burns into it.
//! - `REG10`, a long hold of `PWRON` and a `VSYS` under 2.6 V turn the rails off.
//! - The ADC measures the pins, the charger draws its set current from `VBUS` into `BAT` until the
//!   battery is at its target, and the battery's percentage is the live input
//!   `battery_charge`.

use orbe_model::{
    Ack, Cx, Device, Dir, Draw, Drive, Drives, Error, I2cTarget, Levels, Params, Quantity, State,
    Stop, Time,
};

/// XPowersLib's address, as a 7-bit one. The Sheet's 0x68 and 0x69 are the bytes on the bus (6.2).
pub const ADDRESS: u8 = 0x34;

pub const WATCH_SCL: usize = 0;
pub const WATCH_SDA: usize = 1;
/// `VSYS` is over the 2.6 V the rails go off at.
pub const WATCH_VSYS: usize = 2;
/// `VBUS` is a supply the chip takes.
pub const WATCH_VBUS: usize = 3;
/// `BAT` can power the chip.
pub const WATCH_BAT: usize = 4;
pub const WATCH_PWRON: usize = 5;

/// Volt, where each watch goes high and where it goes low. `VBUS` runs from 3.9 V and is lost at
/// 3.75 V, a battery runs from 2.5 V and is lost at 2.4 V. The 0.1 V at `VSYS` is an estimate.
pub const VSYS_V: [f64; 2] = [2.7, 2.6];
pub const VBUS_V: [f64; 2] = [3.9, 3.75];
pub const BAT_V: [f64; 2] = [2.5, 2.4];
/// Of `SCK`, `SDA` and `PWRON`.
pub const LOGIC_V: [f64; 2] = [1.3, 0.8];

/// The eight of [`Axp2101::image`], after the host's `SDA`.
pub const OUTPUTS: usize = 8;

/// Volt that `VBUS` must be over `BAT` for the charger, `VSLEEPZ`.
pub const SLEEP_V: f64 = 0.15;

const MS: u64 = 1_000_000_000;
/// From a source that turns the chip on to its rails, also in a restart. An estimate.
const START_PS: u64 = 10 * MS;
/// From `PWROK` low to the rails off (`REG25` bit 3).
const STOP_PS: u64 = 4 * MS;
/// From a rail on to its switch closed (§6.5.4.2's soft boot). An estimate.
const SOFT_PS: u64 = 2 * MS;
/// A press or a release shorter than this is a bounce. An estimate.
const DEBOUNCE_PS: u64 = 16 * MS;
/// From one round of the ADC to the next, and from a write that asks for one to it. Estimates.
const ROUND_PS: u64 = 100 * MS;
const SETTLE_PS: u64 = MS;

const REG_STATUS1: u8 = 0x00;
const REG_STATUS2: u8 = 0x01;
const REG_COMMON: u8 = 0x10;
const REG_VBUS_MIN: u8 = 0x15;
const REG_VBUS_CURRENT: u8 = 0x16;
const REG_GAUGE_RESET: u8 = 0x17;
const REG_MODULES: u8 = 0x18;
const REG_LOW_BATTERY: u8 = 0x1A;
const REG_ON_SOURCE: u8 = 0x20;
const REG_OFF_SOURCE: u8 = 0x21;
const REG_OFF_ENABLE: u8 = 0x22;
const REG_VSYS_OFF: u8 = 0x24;
const REG_PWROK: u8 = 0x25;
const REG_SLEEP: u8 = 0x26;
const REG_KEY: u8 = 0x27;
const REG_FAST_ON: u8 = 0x2B;
const REG_ADC: u8 = 0x30;
const REG_BAT: u8 = 0x34;
const REG_TS: u8 = 0x36;
const REG_VBUS: u8 = 0x38;
const REG_VSYS: u8 = 0x3A;
const REG_DIE: u8 = 0x3C;
/// The three `IRQ` status registers. Each one's enable bits are 8 registers below it.
const REG_IRQ0: u8 = 0x48;
const REG_IRQ1: u8 = 0x49;
const REG_IRQ2: u8 = 0x4A;
const REG_JEITA: u8 = 0x58;
const REG_PRECHARGE: u8 = 0x61;
const REG_CHARGE: u8 = 0x62;
const REG_TERMINATION: u8 = 0x63;
const REG_TARGET: u8 = 0x64;
const REG_DETECT: u8 = 0x68;
const REG_DCDC: u8 = 0x80;
const REG_LDO0: u8 = 0x90;
const REG_LDO1: u8 = 0x91;
const REG_GAUGE_DATA: u8 = 0xA1;
const REG_GAUGE_CONTROL: u8 = 0xA2;
const REG_PERCENT: u8 = 0xA4;

/// Bits of `REG10`, `REG18`, `REG49` and `REG4A`.
const POWER_OFF: u8 = 0x01;
const RESTART: u8 = 0x02;
const CHARGER_ON: u8 = 0x02;
const GAUGE_ON: u8 = 0x08;
const VBUS_IN: u8 = 0x80;
const VBUS_OUT: u8 = 0x40;
const BATTERY_IN: u8 = 0x20;
const BATTERY_OUT: u8 = 0x10;
const KEY_SHORT: u8 = 0x08;
const KEY_LONG: u8 = 0x04;
const KEY_DOWN: u8 = 0x02;
const KEY_UP: u8 = 0x01;
const CHARGE_DONE: u8 = 0x10;
const CHARGE_START: u8 = 0x08;
/// What turned the chip on, in `REG20`, and off, in `REG21`.
const ON_BY_VBUS: u8 = 0x04;
const ON_BY_KEY: u8 = 0x01;
const OFF_BY_VSYS: u8 = 0x08;
const OFF_BY_SOFTWARE: u8 = 0x02;
const OFF_BY_KEY: u8 = 0x01;

/// Milliseconds `PWRON` is held to turn the chip on, for a long press and to turn it off, and the
/// delay of `PWROK`, by their two bits in `REG27` and `REG25`.
const ON_LEVEL_MS: [u64; 4] = [128, 512, 1000, 2000];
const LONG_LEVEL_MS: [u64; 4] = [1000, 1500, 2000, 2500];
const OFF_LEVEL_MS: [u64; 4] = [4000, 6000, 8000, 10_000];
const PWROK_MS: [u64; 4] = [8, 16, 32, 64];

/// Volt, the battery's target by `REG64`. The last two codes are reserved, and read as 4.4 V here.
const TARGET_V: [f64; 8] = [5.0, 4.0, 4.1, 4.2, 4.35, 4.4, 4.4, 4.4];
/// Volt under the target at which a full battery charges again.
const RECHARGE_V: f64 = 0.1;
/// A battery is there while `BAT` is over this many volts, and under this many over the target,
/// where the charger soon brings a pin with no battery. Estimates. The Sheet does not say how it
/// detects one (6.7.3.5).
const BATTERY_V: f64 = 1.0;
const NO_BATTERY_V: f64 = 0.3;
const TRICKLE_V: f64 = 2.0;
const PRECHARGE_V: f64 = 3.0;
const TRICKLE_MA: u32 = 10;

/// The charger's states, as `REG01` gives them. State 3, constant voltage, never shows: the charge
/// is done once the battery is at its target.
const TRICKLE: u8 = 0;
const PRECHARGE: u8 = 1;
const CONSTANT_CURRENT: u8 = 2;
const DONE: u8 = 4;
const NOT_CHARGING: u8 = 5;

/// `TS` with 10 kohm to `GND` and 50 uA, which is 25 °C (Table 6-3).
const TS_10K: u16 = 0x3E8;

/// What the channel of `VBUS` reads with no supply there, near the top of its 14 bits. M5Unified's
/// `AXP2101_Class.inl` at 9aac9ff has it from a CoreS3 with nothing connected. The Sheet stops at
/// 0x1FFF, 8.191 V (Table 6-5).
const NO_VBUS: u16 = 16372;

/// One register: its address, what it holds after a power-on reset, the bits a write changes, and
/// the bits that go back as the rails come on, which is the Sheet's system reset.
type Reg = (u8, u8, u8, u8);

/// The Sheet's registers. A default that the chip's maker burns in is an estimate here: a hold of
/// 512 ms turns the chip on, one past `OFFLEVEL` turns it off, `PWROK` waits 8 ms, `TS` has its
/// current, the charger is at the 300 mA of Table 6-2, and the rest is 0. `REG03` is no register of
/// the Sheet. XPowersLib tells the chip by the 0x4A in it. The bits of `REG48` to `REG4A` clear with
/// a write of 1.
const REGS: [Reg; 85] = [
    (REG_STATUS1, 0, 0, 0),
    (REG_STATUS2, 0, 0, 0),
    (0x03, 0x4A, 0, 0),
    (0x04, 0, 0xFF, 0),
    (0x05, 0, 0xFF, 0),
    (0x06, 0, 0xFF, 0),
    (0x07, 0, 0xFF, 0),
    (REG_COMMON, 0x30, 0x3C, 0),
    (0x12, 0, 0x08, 0),
    (0x13, 0x03, 0x07, 0),
    (0x14, 0x60, 0x70, 0),
    (REG_VBUS_MIN, 0x06, 0x0F, 0),
    (REG_VBUS_CURRENT, 0x04, 0x07, 0),
    (REG_MODULES, 0x0A, 0x0F, 0x07),
    (0x19, 0x06, 0x37, 0),
    (REG_LOW_BATTERY, 0xA1, 0xFF, 0),
    (REG_ON_SOURCE, 0, 0, 0),
    (REG_OFF_SOURCE, 0, 0, 0),
    (REG_OFF_ENABLE, 0x06, 0x07, 0),
    (0x23, 0x3F, 0x3F, 0),
    (REG_VSYS_OFF, 0, 0x07, 0),
    (REG_PWROK, 0x18, 0x1F, 0),
    (REG_SLEEP, 0x08, 0x1C, 0),
    (REG_KEY, 0x15, 0x3F, 0),
    (0x28, 0, 0xFF, 0),
    (0x29, 0, 0xFF, 0),
    (0x2A, 0, 0xFF, 0),
    (REG_FAST_ON, 0, 0xCF, 0),
    (REG_ADC, 0x03, 0x3F, 0),
    (REG_BAT, 0, 0xC0, 0),
    (REG_BAT + 1, 0, 0, 0),
    (REG_TS, 0x80, 0xC0, 0),
    (REG_TS + 1, 0, 0, 0),
    (REG_VBUS, 0, 0, 0),
    (REG_VBUS + 1, 0, 0, 0),
    (REG_VSYS, 0, 0, 0),
    (REG_VSYS + 1, 0, 0, 0),
    (REG_DIE, 0, 0, 0),
    (REG_DIE + 1, 0, 0, 0),
    (REG_IRQ0 - 8, 0xFF, 0xFF, 0xFF),
    (REG_IRQ1 - 8, 0xFC, 0xFF, 0xFF),
    (REG_IRQ2 - 8, 0x5F, 0xDF, 0xFF),
    (REG_IRQ0, 0, 0, 0x03),
    (REG_IRQ1, 0, 0, 0x0F),
    (REG_IRQ2, 0, 0, 0x40),
    (0x50, 0x06, 0x1F, 0),
    (0x52, 0x02, 0xFF, 0),
    (0x53, 0x01, 0xFF, 0),
    (0x54, 0x29, 0xFF, 0),
    (0x55, 0x58, 0xFF, 0),
    (0x56, 0x3E, 0xFF, 0),
    (0x57, 0x4C, 0xFF, 0),
    (REG_JEITA, 0, 0x01, 0),
    (0x59, 0x14, 0x5F, 0),
    (0x5A, 0x37, 0xFF, 0),
    (0x5B, 0x1E, 0xFF, 0),
    (0x5C, 0x02, 0x3F, 0),
    (0x5D, 0x58, 0xFF, 0),
    (REG_PRECHARGE, 0x05, 0x0F, 0),
    (REG_CHARGE, 0x09, 0x1F, 0),
    (REG_TERMINATION, 0x15, 0x1F, 0x10),
    (REG_TARGET, 0x03, 0x07, 0),
    (0x65, 0x02, 0x03, 0x03),
    (0x67, 0xE6, 0xF7, 0),
    (REG_DETECT, 0x01, 0x01, 0),
    (0x69, 0x01, 0x37, 0x30),
    (0x6A, 0x03, 0x07, 0),
    (REG_DCDC, 0, 0x7F, 0xFF),
    (0x81, 0, 0xFF, 0xFC),
    (0x82, 0, 0x1F, 0xFF),
    (0x83, 0, 0xFF, 0xFF),
    (0x84, 0, 0xFF, 0xFF),
    (0x85, 0, 0x7F, 0xFF),
    (0x86, 0, 0x3F, 0xFF),
    (REG_LDO0, 0, 0xFF, 0xFF),
    (REG_LDO1, 0, 0x01, 0xFF),
    (0x92, 0, 0x1F, 0xFF),
    (0x93, 0, 0x1F, 0xFF),
    (0x94, 0, 0x1F, 0xFF),
    (0x95, 0, 0x1F, 0xFF),
    (0x96, 0, 0x1F, 0xFF),
    (0x97, 0, 0x1F, 0xFF),
    (0x98, 0, 0x1F, 0xFF),
    (0x99, 0, 0x1F, 0xFF),
    (0x9A, 0, 0x1F, 0xFF),
];

/// One of the chip's rails.
#[derive(Debug)]
pub struct Rail {
    pub name: &'static str,
    /// The register and the bit that turn it on.
    enable: (u8, u8),
    /// The register of its voltage.
    voltage: u8,
    /// The runs of its voltage codes: the first code, its millivolts, the step and how many.
    codes: &'static [(u8, i64, i64, u8)],
}

const RAIL_LDO: &[(u8, i64, i64, u8)] = &[(0, 500, 100, 31)];
const RAIL_FINE: &[(u8, i64, i64, u8)] = &[(0, 500, 10, 71), (71, 1220, 20, 17)];

const fn rail(
    name: &'static str,
    enable: (u8, u8),
    voltage: u8,
    codes: &'static [(u8, i64, i64, u8)],
) -> Rail {
    Rail {
        name,
        enable,
        voltage,
        codes,
    }
}

/// Every rail but `RTCLDO1` and `RTCLDO2`, which no register turns off. `DLDO1` and `DLDO2` are
/// `DC1SW` and `DC4SW` in the Sheet's figures.
pub const RAILS: [Rail; 14] = [
    rail("DCDC1", (REG_DCDC, 0), 0x82, &[(0, 1500, 100, 20)]),
    rail("DCDC2", (REG_DCDC, 1), 0x83, RAIL_FINE),
    rail("DCDC3", (REG_DCDC, 2), 0x84, RAIL_FINE),
    rail(
        "DCDC4",
        (REG_DCDC, 3),
        0x85,
        &[(0, 500, 10, 71), (71, 1220, 20, 32)],
    ),
    rail(
        "DCDC5",
        (REG_DCDC, 4),
        0x86,
        &[(0, 1400, 100, 24), (0x19, 1200, 100, 1)],
    ),
    rail("ALDO1", (REG_LDO0, 0), 0x92, RAIL_LDO),
    rail("ALDO2", (REG_LDO0, 1), 0x93, RAIL_LDO),
    rail("ALDO3", (REG_LDO0, 2), 0x94, RAIL_LDO),
    rail("ALDO4", (REG_LDO0, 3), 0x95, RAIL_LDO),
    rail("BLDO1", (REG_LDO0, 4), 0x96, RAIL_LDO),
    rail("BLDO2", (REG_LDO0, 5), 0x97, RAIL_LDO),
    rail("CPUSLDO", (REG_LDO0, 6), 0x98, &[(0, 500, 50, 19)]),
    rail("DLDO1", (REG_LDO0, 7), 0x99, &[(0, 500, 100, 30)]),
    rail("DLDO2", (REG_LDO1, 0), 0x9A, &[(0, 500, 50, 19)]),
];

/// The rails with a pin, by their place in [`RAILS`].
pub const DCDC1: usize = 0;
pub const ALDO1: usize = 5;

impl Rail {
    /// The code of `mv` millivolts, for a voltage the rail has.
    pub fn code(&self, mv: i64) -> Option<u8> {
        self.codes.iter().find_map(|&(code, first, step, count)| {
            let (k, rest) = ((mv - first) / step, (mv - first) % step);
            (rest == 0 && (0..i64::from(count)).contains(&k)).then(|| code + k as u8)
        })
    }

    /// Its lowest voltage, in millivolts, which code 0 is.
    pub fn lowest(&self) -> i64 {
        self.codes[0].1
    }

    fn on(&self, mem: &[u8; 256]) -> bool {
        let (reg, bit) = self.enable;
        mem[usize::from(reg)] & 1 << bit != 0
    }
}

/// The registers after a power-on reset, with every rail off.
const POWER_ON: [u8; 256] = {
    let mut mem = [0; 256];
    let mut k = 0;
    while k < REGS.len() {
        mem[REGS[k].0 as usize] = REGS[k].1;
        k += 1;
    }
    mem
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// No supply, so the registers hold nothing.
    Dead,
    /// The rails are off.
    Off,
    /// The rails come on at this time.
    Starting(Time),
    /// The rails are on, and `PWROK` goes high at this time, or is high.
    On(Option<Time>),
    /// `PWROK` is low and the rails go off at this time, to come on again with `true`.
    Stopping(Time, bool),
}

/// The switch of a rail with a pin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Switch {
    Off,
    /// It comes on softly until this time.
    Soft(Time),
    On,
}

/// `PWRON`, with its bounces out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Key {
    down: bool,
    /// The pin has changed, which counts from this time on.
    turns: Option<Time>,
    /// When it went down.
    since: u64,
    /// The long press of this hold came, or it turned the chip on or off.
    long: bool,
    acted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Axp2101 {
    /// The registers as the rails come on.
    start: [u8; 256],
    mem: [u8; 256],
    pointer: u8,
    set_pointer: bool,
    /// The low byte that goes with the high byte read last, and its register (6.10).
    low: Option<(u8, u8)>,
    phase: Phase,
    /// What turned the chip on.
    source: u8,
    /// `DCDC1`'s and `ALDO1`'s.
    switches: [Switch; 2],
    levels: Levels,
    vbus: bool,
    battery: bool,
    key: Key,
    /// The ADC's next round.
    round: Option<Time>,
    percent: Option<u8>,
    charge: u8,
    /// What the pins do, and the charger's current, since the last stop.
    drives: Drives,
    milliamps: u32,
    /// The first time a stop may come. With `kick` it does come then.
    floor: Time,
    kick: bool,
}

impl State for Axp2101 {}

/// Whether the Sheet, or a driver, has the register.
fn has(reg: u8) -> bool {
    matches!(
        reg,
        REG_GAUGE_RESET | REG_GAUGE_DATA | REG_GAUGE_CONTROL | REG_PERCENT
    ) || REGS.iter().any(|&(of, ..)| of == reg)
}

fn after(at: Time, ps: u64) -> Time {
    Time::from_ps(at.as_ps().saturating_add(ps))
}

impl Axp2101 {
    fn reg(&self, reg: u8) -> u8 {
        self.mem[usize::from(reg)]
    }

    fn set(&mut self, reg: u8, bits: u8) {
        self.mem[usize::from(reg)] |= bits;
    }

    fn clear(&mut self, reg: u8, bits: u8) {
        self.mem[usize::from(reg)] &= !bits;
    }

    /// Whether the chip is fed from `BAT`.
    fn on_battery(&self) -> bool {
        !self.vbus && self.levels.high(WATCH_BAT)
    }

    /// With the detection off there always is one (6.7.3.5).
    fn has_battery(&self) -> bool {
        self.battery || self.reg(REG_DETECT) & 1 == 0
    }

    fn charging(&self) -> bool {
        self.charge < DONE
    }

    /// Something happened at `at` that the next stop acts on.
    fn touch(&mut self, at: Time) {
        self.floor = self.floor.max(after(at, 1));
        self.kick = true;
    }

    /// Raises `bit` of an `IRQ` status register if its enable bit is set (6.12.1), and clears
    /// `other`, its opposite.
    fn raise(&mut self, reg: u8, bit: u8, other: u8) {
        self.clear(reg, other);
        self.set(reg, bit & self.reg(reg - 8));
    }

    /// The time `PWRON` has been down long enough for what its hold does next.
    fn held(&self) -> Option<Time> {
        let level =
            |levels: [u64; 4], shift: u8| levels[usize::from(self.reg(REG_KEY) >> shift & 3)];
        let ms = match self.phase {
            _ if !self.key.down || self.key.acted => return None,
            Phase::Off => level(ON_LEVEL_MS, 0),
            Phase::On(_) if !self.key.long => level(LONG_LEVEL_MS, 4),
            Phase::On(_) if self.reg(REG_OFF_ENABLE) & 0x02 != 0 => level(OFF_LEVEL_MS, 2),
            _ => return None,
        };
        Some(Time::from_ps(self.key.since + ms * MS))
    }

    fn next(&self) -> Time {
        let phase = match self.phase {
            Phase::Starting(at) | Phase::On(Some(at)) | Phase::Stopping(at, _) => Some(at),
            Phase::Dead | Phase::Off | Phase::On(None) => None,
        };
        let kick = self.kick.then_some(self.floor);
        let [dcdc1, aldo1] = self.switches.map(|switch| match switch {
            Switch::Soft(at) => Some(at),
            Switch::Off | Switch::On => None,
        });
        let turns = self.key.turns;
        let times = [kick, phase, dcdc1, aldo1, self.round, turns, self.held()];
        let next = times.into_iter().flatten().min();
        next.map_or(Time::from_ps(u64::MAX), |at| at.max(self.floor))
    }

    /// Turns the chip on, which `source` asked for.
    fn turn_on(&mut self, at: Time, source: u8) {
        self.source = source;
        self.phase = Phase::Starting(after(at, START_PS));
    }

    /// Turns the rails off, `PWROK` first, and on again with `again`.
    fn turn_off(&mut self, at: Time, again: bool) {
        let first = self.reg(REG_PWROK) & 0x08 != 0;
        let at = after(at, if first { STOP_PS } else { 0 });
        self.phase = Phase::Stopping(at, again);
    }

    /// `VBUS` or `BAT` comes or goes. Without either the chip forgets everything.
    fn supplies(&mut self, at: Time) {
        let [vbus, bat] = [WATCH_VBUS, WATCH_BAT].map(|watch| self.levels.high(watch));
        if !vbus && !bat {
            if self.phase != Phase::Dead {
                *self = Axp2101 {
                    levels: self.levels,
                    drives: self.drives,
                    milliamps: self.milliamps,
                    floor: self.floor,
                    ..Axp2101::dead(self.start)
                };
            }
            return;
        }
        if self.phase == Phase::Dead {
            self.phase = Phase::Off;
            self.round = Some(after(at, SETTLE_PS));
        }
        if vbus != self.vbus {
            self.vbus = vbus;
            if vbus {
                self.raise(REG_IRQ1, VBUS_IN, VBUS_OUT);
                if self.phase == Phase::Off {
                    self.turn_on(at, ON_BY_VBUS);
                }
            } else {
                self.raise(REG_IRQ1, VBUS_OUT, VBUS_IN);
                self.charge = NOT_CHARGING;
            }
            self.round = Some(after(at, SETTLE_PS));
        }
    }

    fn keys(&mut self, at: Time) {
        let low = self.phase != Phase::Dead && !self.levels.high(WATCH_PWRON);
        if low == self.key.down {
            self.key.turns = None;
        } else if *(self.key.turns).get_or_insert(after(at, DEBOUNCE_PS)) <= at {
            if low {
                self.raise(REG_IRQ1, KEY_DOWN, 0);
                self.key = Key {
                    down: true,
                    since: at.as_ps() - DEBOUNCE_PS,
                    ..Key::default()
                };
            } else {
                let short = !self.key.long && !self.key.acted;
                self.raise(REG_IRQ1, KEY_UP | if short { KEY_SHORT } else { 0 }, 0);
                self.key = Key::default();
            }
        }
        if self.held().is_some_and(|due| due <= at) {
            if self.phase == Phase::Off {
                self.key.acted = true;
                self.turn_on(at, ON_BY_KEY);
            } else if self.key.long {
                self.key.acted = true;
                self.mem[usize::from(REG_OFF_SOURCE)] = OFF_BY_KEY;
                self.turn_off(at, self.reg(REG_OFF_ENABLE) & 0x01 != 0);
            } else {
                self.key.long = true;
                self.raise(REG_IRQ1, KEY_LONG, 0);
            }
        }
    }

    fn rails(&mut self, at: Time) {
        match self.phase {
            Phase::Starting(due) if due <= at => {
                for (reg, _, _, system) in REGS {
                    let reg = usize::from(reg);
                    self.mem[reg] = self.mem[reg] & !system | self.start[reg] & system;
                }
                self.mem[usize::from(REG_ON_SOURCE)] = self.source;
                let delay = PWROK_MS[usize::from(self.reg(REG_PWROK) & 3)];
                self.phase = Phase::On(Some(after(at, delay * MS)));
            }
            Phase::On(_) if !self.levels.high(WATCH_VSYS) => {
                self.mem[usize::from(REG_OFF_SOURCE)] = OFF_BY_VSYS;
                self.phase = Phase::Off;
            }
            Phase::On(Some(due)) if due <= at => self.phase = Phase::On(None),
            Phase::Stopping(due, again) if due <= at => {
                self.phase = Phase::Off;
                if again {
                    self.turn_on(at, 0);
                }
            }
            _ => {}
        }
        let on = matches!(self.phase, Phase::On(_) | Phase::Stopping(..));
        for (switch, rail) in self.switches.iter_mut().zip([DCDC1, ALDO1]) {
            *switch = match *switch {
                _ if !on || !RAILS[rail].on(&self.mem) => Switch::Off,
                Switch::Off => Switch::Soft(after(at, SOFT_PS)),
                Switch::Soft(due) if due <= at => Switch::On,
                same => same,
            };
        }
    }

    /// `VSYS` from `VBUS`, `VSYS` from `BAT`, `DCDC1` and `ALDO1` from `VSYS`, `PWRON`'s pull-up,
    /// `IRQ`, `PWROK`, and what the chip itself takes from `VSYS`.
    fn image(&self) -> Drives {
        let alive = self.phase != Phase::Dead;
        let when = |on, drive| if on { drive } else { Drive::Off };
        let [dcdc1, aldo1] = self.switches.map(|switch| match switch {
            Switch::Off => Drive::Low,
            Switch::Soft(_) => Drive::PullUp,
            Switch::On => Drive::High,
        });
        let irq = [REG_IRQ0, REG_IRQ1, REG_IRQ2].map(|reg| self.reg(reg)) != [0; 3];
        Drives::new([
            when(alive && self.vbus, Drive::High),
            when(alive && !self.vbus, Drive::High),
            dcdc1,
            aldo1,
            when(alive, Drive::PullUp),
            when(irq, Drive::Low),
            when(alive && self.phase != Phase::On(None), Drive::Low),
            Drive::Low,
        ])
    }

    /// Whether a battery is there, and the charger's state, for `bat` and `vbus` volts.
    fn charger(&mut self, bat: f64, vbus: f64) {
        let target = TARGET_V[usize::from(self.reg(REG_TARGET))];
        let battery = (BATTERY_V..target + NO_BATTERY_V).contains(&bat);
        if battery != std::mem::replace(&mut self.battery, battery) {
            let [is, was] = match battery {
                true => [BATTERY_IN, BATTERY_OUT],
                false => [BATTERY_OUT, BATTERY_IN],
            };
            self.raise(REG_IRQ1, is, was);
        }
        let runs = self.vbus
            && self.has_battery()
            && self.reg(REG_MODULES) & CHARGER_ON != 0
            && vbus >= bat + SLEEP_V;
        let now = if !runs {
            NOT_CHARGING
        } else if bat >= target || self.charge == DONE && bat > target - RECHARGE_V {
            DONE
        } else if bat < TRICKLE_V {
            TRICKLE
        } else if bat < PRECHARGE_V {
            PRECHARGE
        } else {
            CONSTANT_CURRENT
        };
        let was = std::mem::replace(&mut self.charge, now);
        if now == DONE && was != DONE {
            self.raise(REG_IRQ2, CHARGE_DONE, CHARGE_START);
        } else if now < DONE && was >= DONE {
            self.raise(REG_IRQ2, CHARGE_START, CHARGE_DONE);
        }
    }

    fn charge_milliamps(&self) -> u32 {
        // A code past the last one the Sheet gives reads as that one.
        let amps = |reg: u8, last: u8| match u32::from(self.reg(reg).min(last)) {
            code @ 0..=8 => 25 * code,
            code => 200 + 100 * (code - 8),
        };
        match self.charge {
            TRICKLE => TRICKLE_MA,
            PRECHARGE => amps(REG_PRECHARGE, 8),
            CONSTANT_CURRENT => amps(REG_CHARGE, 16),
            _ => 0,
        }
    }

    /// The percentage of a battery that is `full` from 0 to 1, and the bits of `REG48` that follow
    /// it (6.11).
    fn gauge(&mut self, full: f64) {
        let now = match self.has_battery() {
            true => (100.0 * full).round() as u8,
            false => 0,
        };
        let was = self.percent.replace(now);
        self.mem[usize::from(REG_PERCENT)] = now;
        if was.is_some_and(|was| was != now) {
            self.raise(REG_IRQ0, 0x10, 0);
        }
        let levels = self.reg(REG_LOW_BATTERY);
        for (bit, level) in [(0x80, 5 + (levels >> 4)), (0x40, levels & 0x0F)] {
            if now >= level {
                self.clear(REG_IRQ0, bit);
            } else if was.is_none_or(|was| was >= level) {
                self.raise(REG_IRQ0, bit, 0);
            }
        }
    }

    /// What a write that took the registers from `old` to these asks for and the model does not
    /// run.
    fn asks(&self, reg: u8, old: &[u8; 256]) -> Option<&'static str> {
        let is = self.reg(reg);
        let newly = |bits: u8| is & bits & !old[usize::from(reg)] != 0;
        for (k, rail) in RAILS.iter().enumerate() {
            let volts = |mem: &[u8; 256]| mem[usize::from(rail.voltage)];
            let moved = volts(&self.mem) != volts(old);
            let asks = if k == DCDC1 || k == ALDO1 {
                moved && volts(&self.mem) != volts(&self.start)
            } else {
                rail.on(&self.mem) && (moved || !rail.on(old))
            };
            if asks {
                return Some("power_rail");
            }
        }
        let charger = match reg {
            REG_VBUS_MIN => is > POWER_ON[usize::from(reg)],
            REG_VBUS_CURRENT => is < POWER_ON[usize::from(reg)],
            REG_JEITA => is != 0,
            REG_TERMINATION => is & 0x10 == 0,
            _ => false,
        };
        let other = match reg {
            REG_COMMON => newly(0x0C),
            REG_MODULES => newly(0x01),
            REG_VSYS_OFF => is != 0,
            REG_SLEEP => newly(0x10),
            REG_FAST_ON => newly(0xC0),
            REG_BAT | REG_TS => newly(0xC0),
            _ => false,
        };
        match (charger, other) {
            (true, _) => Some("power_charger"),
            (_, true) => Some("power_access"),
            _ => None,
        }
    }

    fn store(&mut self, cx: &mut Cx, at: Time, reg: u8, byte: u8) {
        if matches!(reg, REG_GAUGE_RESET | REG_GAUGE_DATA | REG_GAUGE_CONTROL) {
            if byte != 0 {
                cx.unmodeled("power_gauge", at);
            }
            return;
        }
        let Some((_, _, writable, _)) = REGS.into_iter().find(|&(of, ..)| of == reg) else {
            cx.unmodeled("power_access", at);
            return;
        };
        let old = self.mem;
        self.mem[usize::from(reg)] = old[usize::from(reg)] & !writable | byte & writable;
        if let Some(feature) = self.asks(reg, &old) {
            cx.unmodeled(feature, at);
        }
        match reg {
            REG_IRQ0 | REG_IRQ1 | REG_IRQ2 => self.clear(reg, byte),
            REG_COMMON if matches!(self.phase, Phase::On(_)) => {
                if byte & POWER_OFF != 0 {
                    self.mem[usize::from(REG_OFF_SOURCE)] = OFF_BY_SOFTWARE;
                    self.turn_off(at, false);
                } else if byte & RESTART != 0 {
                    self.turn_off(at, true);
                }
            }
            REG_SLEEP if byte & 0x03 != 0 => cx.unmodeled("power_access", at),
            REG_MODULES | REG_ADC | REG_DETECT | REG_PRECHARGE | REG_CHARGE | REG_TARGET => {
                self.round = Some(after(at, SETTLE_PS));
            }
            _ => {}
        }
        self.touch(at);
    }

    fn load(&mut self, cx: &mut Cx, at: Time, reg: u8) -> u8 {
        match reg {
            REG_STATUS1 => {
                let open = self.on_battery() || self.charging();
                u8::from(self.vbus) << 5 | u8::from(open) << 4 | u8::from(self.has_battery()) << 3
            }
            REG_STATUS2 => {
                let current = match (self.charging(), self.on_battery()) {
                    (true, _) => 0b01,
                    (false, true) => 0b10,
                    (false, false) => 0b00,
                };
                let on = matches!(self.phase, Phase::On(_) | Phase::Stopping(..));
                current << 5 | u8::from(on) << 4 | self.charge
            }
            REG_BAT | REG_TS | REG_VBUS | REG_VSYS | REG_DIE => {
                self.low = Some((reg + 1, self.reg(reg + 1)));
                self.reg(reg)
            }
            _ if !has(reg) => {
                cx.unmodeled("power_access", at);
                0
            }
            _ => match self.low.take_if(|&mut (of, _)| of == reg) {
                Some((_, low)) => low,
                None => self.reg(reg),
            },
        }
    }

    fn dead(start: [u8; 256]) -> Axp2101 {
        Axp2101 {
            start,
            mem: start,
            pointer: 0,
            set_pointer: false,
            low: None,
            phase: Phase::Dead,
            source: 0,
            switches: [Switch::Off; 2],
            levels: Levels::from_slice(&[]),
            vbus: false,
            battery: false,
            key: Key::default(),
            round: None,
            percent: None,
            charge: NOT_CHARGING,
            drives: Drives::OFF,
            milliamps: 0,
            floor: Time::ZERO,
            kick: false,
        }
    }
}

impl Device for Axp2101 {
    const WORLD: &'static [Quantity] = &[Quantity::Temperature];
    const INPUTS: &'static [&'static str] = &["battery_charge"];

    /// Each rail's `name` is its millivolts, and `on` has a bit for each rail that is on, by its
    /// place in [`RAILS`].
    fn new(params: &Params<'_>) -> Result<Axp2101, Error> {
        let mut start = POWER_ON;
        let on = params
            .int("on")
            .ok_or(Error("an axp2101 needs its rails"))?;
        for (k, rail) in RAILS.iter().enumerate() {
            let code = params.int(rail.name).and_then(|mv| rail.code(mv));
            let code = code.ok_or(Error("an axp2101's rail has no such voltage"))?;
            start[usize::from(rail.voltage)] = code;
            let (reg, bit) = rail.enable;
            start[usize::from(reg)] |= ((on >> k & 1) as u8) << bit;
        }
        let mut dev = Axp2101::dead(start);
        dev.drives = dev.image();
        Ok(dev)
    }

    fn run_until(&mut self, _cx: &mut Cx, limit: Time) -> Option<Stop> {
        let at = self.next();
        if at > limit {
            return None;
        }
        self.floor = after(at, 1);
        self.kick = false;
        self.supplies(at);
        self.keys(at);
        self.rails(at);
        let sample = self.round.is_some_and(|due| due <= at);
        if sample {
            self.round = Some(after(at, ROUND_PS));
        }
        self.drives = self.image();
        self.milliamps = self.charge_milliamps();
        Some(Stop {
            at,
            sample,
            record: false,
        })
    }

    fn drive(&self) -> Drives {
        self.drives
    }

    /// The charger's current, from `VBUS` into `BAT`.
    fn draw(&self) -> Draw {
        Draw {
            amps: f64::from(self.milliamps) / 1000.0,
            holds_above_v: SLEEP_V,
        }
    }

    fn input(&mut self, _cx: &mut Cx, at: Time, levels: Levels) {
        self.levels = levels;
        self.touch(at);
    }

    /// One round of the ADC, of the gauge and of the charger, on the volts of `BAT`, `VBUS` and
    /// `VSYS`. A channel that is off keeps what it has.
    fn sample(&mut self, cx: &mut Cx, at: Time, volts: &[f64]) {
        let millivolts = |volts: f64| (volts * 1000.0).round().clamp(0.0, 8191.0) as u16;
        // XPowersLib's scale. The Sheet gives only the 0.1 mV of a step.
        let die = 7274.0 - 20.0 * (cx.world(Quantity::Temperature) - 22.0);
        let vbus = match self.vbus {
            true => millivolts(volts[1]),
            false => NO_VBUS,
        };
        let channels = [
            (REG_BAT, millivolts(volts[0])),
            (REG_TS, TS_10K),
            (REG_VBUS, vbus),
            (REG_VSYS, millivolts(volts[2])),
            (REG_DIE, die.round() as u16),
        ];
        for (k, (reg, value)) in channels.into_iter().enumerate() {
            if self.reg(REG_ADC) & 1 << k != 0 {
                let [high, low] = value.to_be_bytes();
                self.clear(reg, 0x3F);
                self.set(reg, high);
                self.mem[usize::from(reg + 1)] = low;
            }
        }
        self.charger(volts[0], volts[1]);
        if self.reg(REG_MODULES) & GAUGE_ON != 0 {
            self.gauge(cx.input(0));
        }
        if self.image() != self.drives || self.charge_milliamps() != self.milliamps {
            self.touch(at);
        }
    }
}

impl I2cTarget for Axp2101 {
    fn start(&mut self, _cx: &mut Cx, _at: Time, dir: Dir) {
        self.set_pointer = dir == Dir::Write;
    }

    /// The first byte is the register, and each one after it goes to the next register. That a
    /// burst moves on is an estimate, as the Sheet shows one byte a transfer.
    fn write(&mut self, cx: &mut Cx, at: Time, byte: u8) -> Ack {
        if std::mem::take(&mut self.set_pointer) {
            self.pointer = byte;
        } else {
            self.store(cx, at, self.pointer, byte);
            self.pointer = self.pointer.wrapping_add(1);
        }
        Ack::Yes
    }

    fn read(&mut self, cx: &mut Cx, at: Time) -> u8 {
        let byte = self.load(cx, at, self.pointer);
        self.pointer = self.pointer.wrapping_add(1);
        byte
    }
}
