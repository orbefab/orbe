//! The shift register through its host core: edges, the storage register, `OE`,
//! clear, and a second register fed from `QHp`.

use orbe_model::{Device, Drive, Fields, Levels, Time};

use super::model::{self, DISABLE_PS, ENABLE_PS, Hc595 as DeviceHc595, LATCH_PS, SHIFT_PS};
use crate::active::native::Quiet;
use crate::active::native::{Env, Hosted, Native};
use crate::world::World;

type Core = Native<DeviceHc595, Quiet>;

const SER: usize = model::WATCH_SER;
const SRCLK: usize = model::WATCH_SRCLK;
const RCLK: usize = model::WATCH_RCLK;
const SRCLR: usize = model::WATCH_SRCLR;
const OE: usize = model::WATCH_OE;

const SUPPLY: usize = model::WATCH_SUPPLY;

fn levels(ser: bool, srclk: bool, rclk: bool, srclr: bool, oe: bool) -> [bool; 6] {
    let mut levels = [false; 6];
    levels[SER] = ser;
    levels[SRCLK] = srclk;
    levels[RCLK] = rclk;
    levels[SRCLR] = srclr;
    levels[OE] = oe;
    levels[SUPPLY] = true;
    levels
}

struct Host {
    core: Core,
    world: World,
    now: u64,
    pins: [bool; 6],
}

impl Host {
    fn new() -> Host {
        let world = World::default();
        let mut core = Native::new(
            DeviceHc595::new(&Fields::NONE).unwrap(),
            Quiet,
            model::OUTPUTS,
        );
        let pins = levels(false, false, false, true, false);
        core.supply_powered(Levels::from_slice(&pins));
        core.input(Env::world_only(&world), Time::ZERO, &pins);
        Host {
            core,
            world,
            now: 0,
            pins,
        }
    }

    fn run(&mut self, to: u64) {
        while self
            .core
            .run_until(Env::world_only(&self.world), Time::from_ps(to))
            .is_some()
        {}
        self.now = to;
    }

    fn set(&mut self, at: u64, pins: [bool; 6]) {
        assert!(at >= self.now, "time moves forward");
        self.run(at);
        self.core
            .input(Env::world_only(&self.world), Time::from_ps(at), &pins);
        self.pins = pins;
        self.now = at;
    }

    fn clock(&mut self, at: u64, ser: bool) {
        let mut high = self.pins;
        high[SER] = ser;
        high[SRCLK] = false;
        self.set(at, high);
        high[SRCLK] = true;
        self.set(at + 1_000, high);
        high[SRCLK] = false;
        self.set(at + 2_000, high);
    }

    fn latch(&mut self, at: u64) {
        let mut pins = self.pins;
        pins[RCLK] = true;
        self.set(at, pins);
        pins[RCLK] = false;
        self.set(at + 1_000, pins);
    }

    fn drives(&mut self, at: u64) -> [Drive; model::OUTPUTS] {
        self.run(at);
        let mut drives = [Drive::Off; model::OUTPUTS];
        for (index, drive) in drives.iter_mut().enumerate() {
            *drive = self.core.drive()[index];
        }
        drives
    }
}

fn settled(host: &mut Host) -> [Drive; model::OUTPUTS] {
    host.drives(host.now + SHIFT_PS + LATCH_PS + DISABLE_PS)
}

#[test]
fn a_shift_stays_off_the_pins_until_the_latch() {
    let mut host = Host::new();
    assert_eq!(host.drives(1_000), [Drive::Low; model::OUTPUTS]);
    host.clock(100_000, true);
    let after_shift = host.drives(host.now + SHIFT_PS);
    assert_eq!(after_shift[model::QA], Drive::Low);
    assert_eq!(after_shift[model::QHP], Drive::Low);
    host.latch(host.now + 100_000);
    let latched = settled(&mut host);
    assert_eq!(latched[model::QA], Drive::High);
    assert_eq!(latched[model::QH], Drive::Low);
    assert_eq!(latched[model::QHP], Drive::Low);
}

#[test]
fn qhp_feeds_the_next_register_on_the_following_clock() {
    let mut first = Host::new();
    let mut second = Host::new();
    // One 1, then zeros. QHp rises after the 8th edge, and the next register
    // samples the level QHp held at its own edge, which is the previous one.
    for n in 0..9 {
        let at = 100_000 + n * 100_000;
        let into_second = first.drives(at)[model::QHP] == Drive::High;
        first.clock(at, n == 0);
        second.clock(at, into_second);
    }
    assert_eq!(settled(&mut first)[model::QHP], Drive::Low);
    second.latch(second.now + 100_000);
    assert_eq!(settled(&mut second)[model::QA], Drive::High);
}

#[test]
fn tied_clocks_latch_the_shift_register_from_before_the_edge() {
    let mut host = Host::new();
    host.clock(10_000, true);
    host.run(host.now + SHIFT_PS);
    let mut pins = host.pins;
    pins[SER] = false;
    pins[SRCLK] = true;
    pins[RCLK] = true;
    host.set(host.now + 10_000, pins);
    let latched = settled(&mut host);
    assert_eq!(latched[model::QA], Drive::High);
    assert_eq!(latched[model::QHP], Drive::Low);
}

#[test]
fn output_enable_releases_the_pins_and_clear_drops_qhp() {
    let mut host = Host::new();
    for _ in 0..8 {
        host.clock(host.now + 100_000, true);
    }
    host.latch(host.now + 100_000);
    assert!(settled(&mut host).iter().all(|drive| *drive == Drive::High));
    let mut pins = host.pins;
    pins[OE] = true;
    host.set(host.now + 10_000, pins);
    let off = host.drives(host.now + DISABLE_PS);
    assert!(off[..8].iter().all(|drive| *drive == Drive::Off));
    assert_eq!(off[model::QHP], Drive::High);
    pins[OE] = false;
    host.set(host.now + 10_000, pins);
    assert_eq!(host.drives(host.now + ENABLE_PS)[model::QA], Drive::High);
    pins[SRCLR] = false;
    host.set(host.now + 10_000, pins);
    let cleared = settled(&mut host);
    assert_eq!(cleared[model::QHP], Drive::Low);
    assert_eq!(cleared[model::QA], Drive::High);
}

#[test]
fn a_clock_while_the_supply_is_down_does_not_shift() {
    let mut host = Host::new();
    let mut pins = host.pins;
    pins[SUPPLY] = false;
    host.set(10_000, pins);
    host.clock(host.now + 10_000, true);
    // Past the shift delay, so a clock the part accepted would already be in the register.
    host.run(host.now + 100_000);
    pins = host.pins;
    pins[SUPPLY] = true;
    host.set(host.now + 10_000, pins);
    host.latch(host.now + 100_000);
    assert_eq!(settled(&mut host)[model::QA], Drive::Low);
    host.clock(host.now + 100_000, true);
    host.latch(host.now + 100_000);
    assert_eq!(settled(&mut host)[model::QA], Drive::High);
}

#[test]
fn a_clock_while_clear_is_low_does_not_shift() {
    let mut host = Host::new();
    let mut pins = host.pins;
    pins[SRCLR] = false;
    host.set(10_000, pins);
    host.run(host.now + 20_000);
    host.clock(host.now + 10_000, true);
    host.latch(host.now + 10_000);
    assert_eq!(settled(&mut host), [Drive::Low; model::OUTPUTS]);
}

#[test]
fn supply_release_clears_registers_and_power_up_follows_oe_without_delay() {
    let mut host = Host::new();
    for _ in 0..8 {
        host.clock(host.now + 100_000, true);
    }
    host.latch(host.now + 100_000);
    assert_eq!(settled(&mut host), [Drive::High; model::OUTPUTS]);

    // Supply gate release resets the device synchronously (registers cleared, outputs off).
    host.core.supply_released();
    let expected_off = [
        Drive::Off,
        Drive::Off,
        Drive::Off,
        Drive::Off,
        Drive::Off,
        Drive::Off,
        Drive::Off,
        Drive::Off,
        Drive::Low,
    ];
    assert_eq!(host.core.drive(), &expected_off);

    // Supply returns with OE high: QA-QH stay Off immediately (no 23 ns low drive), QHp drives Low.
    let mut pins = host.pins;
    pins[OE] = true;
    pins[SUPPLY] = true;
    host.core.supply_powered(Levels::from_slice(&pins));
    assert_eq!(host.core.drive(), &expected_off);
    host.set(host.now + 10_000, pins);
    assert_eq!(host.drives(host.now + 1_000), expected_off);
    assert_eq!(host.drives(host.now + DISABLE_PS), expected_off);

    // Lowering OE after power-up enables QA-QH after ENABLE_PS (15 ns) with cleared storage.
    pins[OE] = false;
    host.set(host.now + 10_000, pins);
    assert_eq!(host.drives(host.now + ENABLE_PS - 1), expected_off);
    assert_eq!(
        host.drives(host.now + ENABLE_PS),
        [Drive::Low; model::OUTPUTS]
    );

    // Release again, then power up with OE low: outputs come up driven Low immediately (no delay),
    // and latching without shifting keeps QA-QH low because the shift register was cleared too.
    host.core.supply_released();
    pins[OE] = false;
    pins[SUPPLY] = true;
    host.core.supply_powered(Levels::from_slice(&pins));
    assert_eq!(host.core.drive(), &[Drive::Low; model::OUTPUTS]);
    host.set(host.now + 10_000, pins);
    assert_eq!(host.drives(host.now + 1_000), [Drive::Low; model::OUTPUTS]);
    host.latch(host.now + 100_000);
    assert_eq!(settled(&mut host), [Drive::Low; model::OUTPUTS]);

    // Shifting after power-up works normally.
    host.clock(host.now + 100_000, true);
    host.latch(host.now + 100_000);
    assert_eq!(settled(&mut host)[model::QA], Drive::High);
}

#[test]
fn supply_drop_through_input_clears_registers_one_picosecond_later() {
    let mut host = Host::new();
    for _ in 0..8 {
        host.clock(host.now + 100_000, true);
    }
    host.latch(host.now + 100_000);
    assert_eq!(settled(&mut host), [Drive::High; model::OUTPUTS]);

    // Drop SUPPLY through input() directly (without a supply gate calling supply_released).
    let mut pins = host.pins;
    pins[SUPPLY] = false;
    let dropped = host.now + 10_000;
    host.set(dropped, pins);
    // input() itself must not change drive(); 1 ps later run_until clears the registers and outputs.
    assert_eq!(host.core.drive(), &[Drive::High; model::OUTPUTS]);
    let after_drop = host.drives(dropped + 1);
    assert!(after_drop[..8].iter().all(|&d| d == Drive::Off));
    assert_eq!(after_drop[model::QHP], Drive::Low);

    pins[SUPPLY] = true;
    host.set(host.now + 10_000, pins);
    host.latch(host.now + 100_000);
    assert_eq!(settled(&mut host), [Drive::Low; model::OUTPUTS]);
}

const BITS: [bool; 8] = [true, false, true, true, false, false, false, true];

impl Host {
    fn take_bits(&mut self, at: u64, bits: &[bool]) {
        self.run(at);
        self.core.hosting().call(
            Env::world_only(&self.world),
            Time::from_ps(at),
            |device, _| {
                device.take_bits(Time::from_ps(at), bits.iter().copied());
            },
        );
    }
}

#[test]
fn a_record_shifts_the_register_as_its_clocks_do() {
    let mut clocked = Host::new();
    for bit in BITS {
        clocked.clock(clocked.now + 100_000, bit);
    }
    clocked.run(clocked.now + SHIFT_PS);

    let mut recorded = Host::new();
    let at = 1_000_000;
    recorded.take_bits(at, &BITS);
    assert_eq!(
        recorded.core.device().registers(),
        clocked.core.device().registers()
    );
    // QHp shows the old last stage until the shift delay past the record, as after a clock.
    assert_eq!(recorded.drives(at + SHIFT_PS - 1)[model::QHP], Drive::Low);
    assert_eq!(recorded.drives(at + SHIFT_PS)[model::QHP], Drive::High);

    clocked.latch(clocked.now + 100_000);
    recorded.latch(recorded.now + 100_000);
    assert_eq!(settled(&mut recorded), settled(&mut clocked));
}

/// A rise of `SRCLK` the host shows after a record whose bits already hold it shifts nothing,
/// and the rises after it shift as ever.
#[test]
fn a_rise_a_record_already_holds_shifts_nothing() {
    let mut clocked = Host::new();
    for bit in BITS.into_iter().chain([true]) {
        clocked.clock(clocked.now + 100_000, bit);
    }
    clocked.run(clocked.now + SHIFT_PS);

    let mut recorded = Host::new();
    recorded.take_bits(1_000_000, &BITS);
    let at = recorded.now;
    recorded.core.hosting().call(
        Env::world_only(&recorded.world),
        Time::from_ps(at),
        |device, _| device.hold_rise(),
    );
    // The clock rises late with `SER` low, which a clock would shift in.
    let mut pins = recorded.pins;
    pins[SRCLK] = true;
    recorded.set(at + 100_000, pins);
    pins[SRCLK] = false;
    recorded.set(at + 200_000, pins);
    recorded.clock(recorded.now + 100_000, true);
    recorded.run(recorded.now + SHIFT_PS);
    assert_eq!(
        recorded.core.device().registers(),
        clocked.core.device().registers()
    );
}

#[test]
fn a_record_while_clear_is_low_or_the_supply_is_down_takes_nothing() {
    for pin in [SRCLR, SUPPLY] {
        let mut host = Host::new();
        let mut pins = host.pins;
        pins[pin] = false;
        host.set(10_000, pins);
        host.run(host.now + 100_000);
        host.take_bits(host.now + 10_000, &BITS);
        host.run(host.now + 100_000);
        assert_eq!(host.core.device().registers(), (0, 0), "pin {pin}");
        pins[pin] = true;
        host.set(host.now + 10_000, pins);
        host.latch(host.now + 100_000);
        assert_eq!(settled(&mut host)[model::QA], Drive::Low, "pin {pin}");
    }
}
