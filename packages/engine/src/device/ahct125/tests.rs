//! The buffer through its host core: the delays, the output enable, a pulse shorter than the
//! delay, and power.

use orbe_model::{Device, Drive, Fields, Levels, Time, Value};

use super::Quiet;
use super::model::{self, Ahct125 as DeviceAhct125, GATES, WATCH_A, WATCH_OE, WATCH_SUPPLY};
use crate::active::native::{Env, Hosted, Native};
use crate::world::World;

type Core = Native<DeviceAhct125, Quiet>;

const DELAY: u64 = 3_800;
const ENABLE: u64 = 3_600;
const DISABLE: u64 = 4_600;

fn fields(delay: i64, enable: i64, disable: i64) -> [(&'static str, Value); 3] {
    [
        ("delay_ps", Value::Int(delay)),
        ("enable_ps", Value::Int(enable)),
        ("disable_ps", Value::Int(disable)),
    ]
}

/// Every input low and every enable low, powered.
fn pins() -> [bool; 9] {
    let mut pins = [false; 9];
    pins[WATCH_SUPPLY] = true;
    pins
}

struct Host {
    core: Core,
    world: World,
    now: u64,
    pins: [bool; 9],
}

impl Host {
    fn new(pins: [bool; 9]) -> Host {
        let world = World::default();
        let params = fields(DELAY as i64, ENABLE as i64, DISABLE as i64);
        let mut core = Native::new(
            DeviceAhct125::new(&Fields::new(&params)).unwrap(),
            Quiet,
            model::OUTPUTS,
        );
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

    fn set(&mut self, at: u64, watch: usize, high: bool) {
        assert!(at >= self.now, "time moves forward");
        self.run(at);
        self.pins[watch] = high;
        self.core
            .input(Env::world_only(&self.world), Time::from_ps(at), &self.pins);
    }

    fn drives(&mut self, at: u64) -> [Drive; GATES] {
        self.run(at);
        std::array::from_fn(|gate| self.core.drive()[gate])
    }
}

#[test]
fn each_output_follows_its_input_after_the_delay() {
    let mut host = Host::new(pins());
    assert_eq!(host.drives(1_000), [Drive::Low; GATES]);
    host.set(10_000, WATCH_A[1], true);
    assert_eq!(host.drives(10_000 + DELAY - 1)[1], Drive::Low);
    assert_eq!(
        host.drives(10_000 + DELAY),
        [Drive::Low, Drive::High, Drive::Low, Drive::Low]
    );
    host.set(50_000, WATCH_A[1], false);
    assert_eq!(host.drives(50_000 + DELAY - 1)[1], Drive::High);
    assert_eq!(host.drives(50_000 + DELAY)[1], Drive::Low);
}

#[test]
fn output_enable_turns_one_output_off_and_back_on() {
    let mut start = pins();
    start[WATCH_A[2]] = true;
    let mut host = Host::new(start);
    assert_eq!(host.drives(1)[2], Drive::High);
    host.set(10_000, WATCH_OE[2], true);
    assert_eq!(host.drives(10_000 + DISABLE - 1)[2], Drive::High);
    assert_eq!(
        host.drives(10_000 + DISABLE),
        [Drive::Low, Drive::Low, Drive::Off, Drive::Low]
    );
    // The input moves while the output is off, and the output comes back at the new level.
    host.set(30_000, WATCH_A[2], false);
    assert_eq!(host.drives(40_000)[2], Drive::Off);
    host.set(50_000, WATCH_OE[2], false);
    assert_eq!(host.drives(50_000 + ENABLE - 1)[2], Drive::Off);
    assert_eq!(host.drives(50_000 + ENABLE)[2], Drive::Low);
}

#[test]
fn a_pulse_shorter_than_the_delay_never_reaches_the_output() {
    let mut host = Host::new(pins());
    host.set(10_000, WATCH_A[0], true);
    host.set(10_000 + DELAY - 100, WATCH_A[0], false);
    for at in [10_000 + DELAY, 10_000 + 2 * DELAY, 100_000] {
        assert_eq!(host.drives(at)[0], Drive::Low, "at {at} ps");
    }
    // A pulse as long as the delay passes whole, a delay later.
    host.set(200_000, WATCH_A[0], true);
    host.set(200_000 + DELAY, WATCH_A[0], false);
    assert_eq!(host.drives(200_000 + DELAY)[0], Drive::High);
    assert_eq!(host.drives(200_000 + 2 * DELAY - 1)[0], Drive::High);
    assert_eq!(host.drives(200_000 + 2 * DELAY)[0], Drive::Low);
}

#[test]
fn power_up_takes_the_pins_at_once_and_release_turns_every_output_off() {
    let mut start = pins();
    start[WATCH_A[0]] = true;
    start[WATCH_OE[3]] = true;
    let mut host = Host::new(start);
    let up = [Drive::High, Drive::Low, Drive::Low, Drive::Off];
    assert_eq!(host.drives(0), up);
    host.core.supply_released();
    assert_eq!(host.core.drive(), &[Drive::Off; GATES]);
    // An input while released does nothing, and the next power-up reads the pins at that moment.
    let mut pins = host.pins;
    pins[WATCH_SUPPLY] = false;
    pins[WATCH_A[1]] = true;
    host.core
        .input(Env::world_only(&host.world), Time::from_ps(5_000), &pins);
    assert_eq!(host.drives(100_000), [Drive::Off; GATES]);
    pins[WATCH_SUPPLY] = true;
    host.core.supply_powered(Levels::from_slice(&pins));
    assert_eq!(
        host.core.drive(),
        &[Drive::High, Drive::High, Drive::Low, Drive::Off]
    );
}

#[test]
fn a_supply_drop_through_input_releases_the_outputs_one_picosecond_later() {
    let mut host = Host::new(pins());
    host.set(10_000, WATCH_A[0], true);
    host.set(12_000, WATCH_SUPPLY, false);
    assert_eq!(
        host.core.drive()[0],
        Drive::Low,
        "input leaves the drives alone"
    );
    // The change the input started never lands, and every output goes off 1 ps later.
    assert_eq!(host.drives(12_000)[0], Drive::Low);
    assert_eq!(host.drives(12_001), [Drive::Off; GATES]);
    assert_eq!(host.drives(100_000), [Drive::Off; GATES]);
}

#[test]
fn a_delay_of_zero_or_a_missing_one_is_refused() {
    for params in [
        fields(0, ENABLE as i64, DISABLE as i64),
        fields(DELAY as i64, 0, DISABLE as i64),
        fields(DELAY as i64, ENABLE as i64, -1),
    ] {
        assert!(DeviceAhct125::new(&Fields::new(&params)).is_err());
    }
    assert!(DeviceAhct125::new(&Fields::NONE).is_err());
}
