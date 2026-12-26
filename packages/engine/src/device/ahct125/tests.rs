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
    assert!(DeviceAhct125::new(&Fields::new(&fields(0, 1, 1))).is_err());
}
