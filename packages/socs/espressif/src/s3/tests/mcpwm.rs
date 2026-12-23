//! Whole-chip tests for the motor-control PWM (`MCPWM0`, `0x6001_e000`): a generator's output
//! on a pad through the GPIO matrix, the same edges however the run splits, and the stores that
//! end the run.

use super::super::soc::{MCPWM0, MCPWM1};
use super::*;

/// `SYSTEM_PERIP_CLK_EN0_REG` at reset with `SYSTEM_PWM0_CLK_EN` and `SYSTEM_PWM1_CLK_EN` set.
const CLOCKS_ON: u32 = 0xf9c1_e06f | 1 << 17 | 1 << 20;

/// Routes PWM0A, matrix output 160, to GPIO21 from store 1, turns both units' clocks on, and
/// starts unit 0's timer 0 from the 40 MHz crystal at no prescale, a period of 100 crystal
/// cycles, with generator A high at TEZ and low at time stamp A, 30. A waits for TEZ and the
/// timer starts at store 12, at cycle 38, so the pad rises at 38 + 100k and falls 30 later.
pub(super) fn servo_on() -> Vec<(u32, u32)> {
    vec![
        (IO_MUX + 4 + 4 * 21, 1 << 12 | 3 << 10 | 1 << 9),
        (GPIO + 0x554 + 4 * 21, 160),
        (GPIO + 0x24, GPIO21),
        (SYSTEM + 0x18, CLOCKS_ON),
        (MCPWM0 + 0x10c, 0x57),
        (MCPWM0 + 0x10c, 0x55),
        (MCPWM0, 0),
        (MCPWM0 + 0x04, 99 << 8),
        (MCPWM0 + 0x38, 0),
        (MCPWM0 + 0x3c, 0x33),
        (MCPWM0 + 0x40, 30),
        (MCPWM0 + 0x50, 2 | 1 << 4),
        (MCPWM0 + 0x08, 2 | 1 << 3),
    ]
}

/// The ticks at which GPIO21's drive changes, with its new drive, through `through` cycles,
/// taking limits `step` cycles apart.
fn changes(program: &Program, through: u64, step: u64) -> Vec<(u64, PadDrive)> {
    let mut chip = program.chip();
    let mut last = chip.drive(21);
    let mut seen = Vec::new();
    for (halt, drive) in halts(&mut chip, through, step) {
        if drive != last {
            seen.push((halt.at().0 / XTAL, drive));
            last = drive;
        }
    }
    seen
}

#[test]
fn a_generator_sends_its_pulse_on_its_pad_every_period() {
    let program = stores(&servo_on());
    let seen = changes(&program, 400, 1000);
    let expected = [
        (5, PadDrive::Low),
        (38, PadDrive::High),
        (68, PadDrive::Low),
        (138, PadDrive::High),
        (168, PadDrive::Low),
        (238, PadDrive::High),
        (268, PadDrive::Low),
        (338, PadDrive::High),
        (368, PadDrive::Low),
    ];
    assert_eq!(seen, expected);
}

#[test]
fn the_pad_moves_at_the_same_ticks_however_the_run_splits() {
    let program = stores(&servo_on());
    let whole = changes(&program, 400, 1000);
    for step in [1, 7, 30, 99] {
        assert_eq!(changes(&program, 400, step), whole, "step {step}");
    }
}

/// A time stamp written while the timer counts waits for the next TEZ or TEP, as its update
/// method says, so the period it lands in keeps its pulse whole.
#[test]
fn a_new_time_stamp_takes_effect_at_the_end_of_the_period() {
    let mut pairs = servo_on();
    pairs.push((MCPWM0 + 0x40, 60));
    let program = stores(&pairs);
    let seen = changes(&program, 300, 1000);
    let expected = [
        (5, PadDrive::Low),
        (38, PadDrive::High),
        (68, PadDrive::Low),
        (138, PadDrive::High),
        (198, PadDrive::Low),
        (238, PadDrive::High),
        (298, PadDrive::Low),
    ];
    assert_eq!(seen, expected);
}

#[test]
fn a_store_the_model_does_not_run_ends_the_run_at_the_store() {
    let last = |program: &Program| {
        halts(&mut program.chip(), 1000, 1000)
            .pop()
            .map(|(halt, _)| halt)
    };
    let refused_after = |extra: &[(u32, u32)], why: Refused| {
        let pairs = [servo_on(), extra.to_vec()].concat();
        let program = stores(&pairs);
        let k = pairs.len() as u32 - 1;
        assert_eq!(
            last(&program),
            Some(Halt::Fault(
                c(u64::from(3 * k + 2)),
                Fault::Refused(why, store_pc(&program, k))
            )),
            "{extra:x?}"
        );
    };
    let refused = |extra: (u32, u32), why: Refused| refused_after(&[extra], why);
    let unit0 = |setting| Refused::Register("MCPWM0", setting);
    refused(
        (SYSTEM + 0x18, 0xf9c1_e06f),
        unit0("clock_off_while_running"),
    );
    refused((SYSTEM + 0x20, 1 << 17), unit0("reset_while_running"));
    let pll = [(SYSTEM + 0x10, 0x6), (SYSTEM + 0x60, 1 << 10)];
    refused_after(&pll, unit0("clock_change_while_running"));
    refused((MCPWM0 + 0x110, 1), Refused::Interrupt("MCPWM0"));
    refused((MCPWM0 + 0xe8, 1), unit0("capture"));
    refused((MCPWM0 + 0xe4, 1), unit0("fault"));
    refused((MCPWM0 + 0x0c, 1), unit0("sync"));
    refused((MCPWM0 + 0x08, 2 | 2 << 3), unit0("count_mode"));
    refused(
        (MCPWM0 + 0x04, 199 << 8),
        unit0("period_change_while_running"),
    );
    refused((MCPWM0, 1), unit0("clock_prescale_while_running"));
    refused((MCPWM0 + 0x58, 0), unit0("dead_time"));
    refused((MCPWM0 + 0x64, 1), unit0("carrier"));
    refused((MCPWM0 + 0x68, 1), unit0("fault_handler"));
    refused((MCPWM0 + 0x50, 3), unit0("toggle_action"));
    refused((MCPWM1 + 0x0c, 2), Refused::Register("MCPWM1", "sync"));
    refused((MCPWM1 + 0x110, 1 << 3), Refused::Interrupt("MCPWM1"));
}

/// A unit whose clock bit is clear ends the run at its first access, and a unit with no
/// counting timer may be reset and gated.
#[test]
fn a_gated_unit_ends_the_run_and_an_idle_one_resets() {
    let program = stores(&[(MCPWM0 + 0x04, 99 << 8)]);
    assert_eq!(
        program.chip().run_until(c(1000)),
        Some(Halt::Fault(
            c(2),
            Fault::Refused(
                Refused::Register("MCPWM0", "clock_off"),
                store_pc(&program, 0)
            )
        ))
    );
    let program = stores(&[
        (SYSTEM + 0x18, CLOCKS_ON),
        (MCPWM0 + 0x04, 99 << 8),
        (SYSTEM + 0x20, 1 << 17),
        (SYSTEM + 0x20, 0),
        (SYSTEM + 0x18, 0xf9c1_e06f),
    ]);
    assert_eq!(program.chip().run_until(c(1000)), None);
}
