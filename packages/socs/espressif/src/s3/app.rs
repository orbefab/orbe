//! What decides whether each CPU runs: `SYSTEM_CORE_1_CONTROL_0_REG` and `_1_REG` for the APP
//! CPU, and both CPUs' stall and reset fields in `RTC_CNTL`, and the steer a store to them gives
//! the run.
//!
//! The APP CPU runs while `CLKGATE_EN` is set, `RESETING` and `RUNSTALL` are clear, and its RTC
//! stall is off. The RTC stall is on while `RTC_CNTL_SW_STALL_APPCPU_C0` is 2 and
//! `RTC_CNTL_SW_STALL_APPCPU_C1` is 0x21. A clear of `RESETING` while it was set, or a write of
//! `RTC_CNTL_SW_APPCPU_RST`, resets it. The PRO CPU runs while its own RTC stall is off, and a
//! write of `RTC_CNTL_SW_PROCPU_RST` resets it. `CONTROL_1` is a word the ROM reads as the boot address.
//! IDF v5.5.5, `components/soc/esp32s3/register/soc/system_reg.h` and `rtc_cntl_reg.h`, and
//! `components/hal/esp32s3/include/hal/cpu_utility_ll.h`.

use orbe_xtensa::Cycle;

/// `SYSTEM_CORE_1_CONTROL_0_REG` and `_1_REG`, in the SYSTEM block.
pub(crate) const CONTROL_0: u32 = 0x0;
pub(crate) const CONTROL_1: u32 = 0x4;
const RUNSTALL: u32 = 1 << 0;
const CLKGATE_EN: u32 = 1 << 1;
const RESETING: u32 = 1 << 2;
/// `RTC_CNTL_SW_CPU_STALL_REG`, in the RTC_CNTL block.
pub(crate) const SW_CPU_STALL: u32 = 0xbc;
/// `RTC_CNTL_SW_APPCPU_RST` and `RTC_CNTL_SW_PROCPU_RST`, bits of `RTC_CNTL_OPTIONS0_REG` that
/// read 0.
pub(crate) const APPCPU_RST: u32 = 1 << 4;
pub(crate) const PROCPU_RST: u32 = 1 << 5;

/// Whether a core's RTC stall is on: its `C0` field, at bit `c0` of `RTC_CNTL_OPTIONS0_REG`, is
/// 2, and its `C1` field, at bit `c1` of `RTC_CNTL_SW_CPU_STALL_REG`, is 0x21.
fn stalled(options0: u32, sw_cpu_stall: u32, c0: u32, c1: u32) -> bool {
    (options0 >> c0) & 0x3 == 2 && (sw_cpu_stall >> c1) & 0x3f == 0x21
}

/// Whether `RTC_CNTL_SW_STALL_PROCPU_C0` and `_C1` stall the PRO CPU.
pub(crate) fn pro_stalled(options0: u32, sw_cpu_stall: u32) -> bool {
    stalled(options0, sw_cpu_stall, 2, 26)
}

/// Whether `RTC_CNTL_SW_STALL_APPCPU_C0` and `_C1` stall the APP CPU.
pub(crate) fn app_stalled(options0: u32, sw_cpu_stall: u32) -> bool {
    stalled(options0, sw_cpu_stall, 0, 20)
}

/// The two SYSTEM words, at their power-on values until the boot path restores them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AppControl {
    pub(crate) control: u32,
    pub(crate) boot: u32,
}

impl Default for AppControl {
    fn default() -> AppControl {
        AppControl {
            control: RESETING,
            boot: 0,
        }
    }
}

/// What holds the APP CPU at one moment: `CONTROL_0` and whether the RTC stall is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Hold {
    control: u32,
    stalled: bool,
}

impl Hold {
    /// From `CONTROL_0`, `RTC_CNTL_OPTIONS0_REG` and `RTC_CNTL_SW_CPU_STALL_REG`.
    pub(crate) fn new(control: u32, options0: u32, sw_cpu_stall: u32) -> Hold {
        Hold {
            control,
            stalled: app_stalled(options0, sw_cpu_stall),
        }
    }

    /// Whether the APP CPU runs.
    pub(crate) fn runs(self) -> bool {
        self.clocked() && self.control & (RESETING | RUNSTALL) == 0 && !self.stalled
    }

    /// Whether its clock runs, so `CCOUNT` counts.
    fn clocked(self) -> bool {
        self.control & CLKGATE_EN != 0
    }

    /// Whether `RESETING` is set.
    pub(crate) fn resetting(self) -> bool {
        self.control & RESETING != 0
    }
}

/// What a store did to one core.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Move {
    /// Whether it runs, or its clock runs, changed. `clocked` is whether its clock ran up to the
    /// store.
    Run {
        clocked: bool,
    },
    Reset,
}

/// A store that changed what a core may do, at the start of the storing step. The storing core
/// returns before its next step, and the scheduler applies it before any core runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Steer {
    /// What the store at `at` did to each core it moved.
    Cores {
        at: Cycle,
        pro: Option<Move>,
        app: Option<Move>,
    },
    /// A store outside SRAM and RTC memory while the other core is halted or parked, or a
    /// store to the SRAM word the other core spins on or one that moves the code version.
    Wake(Cycle),
}

impl Steer {
    /// The steer of a store at `at` that moved each core so, if it moved one.
    pub(crate) fn of_moves(at: Cycle, pro: Option<Move>, app: Option<Move>) -> Option<Steer> {
        (pro.is_some() || app.is_some()).then_some(Steer::Cores { at, pro, app })
    }

    /// How strong the steer is, so a step keeps the strongest of its steers.
    pub(crate) fn rank(self) -> u8 {
        match self {
            Steer::Cores {
                pro: Some(Move::Reset),
                ..
            }
            | Steer::Cores {
                app: Some(Move::Reset),
                ..
            } => 2,
            Steer::Cores { .. } => 1,
            Steer::Wake(_) => 0,
        }
    }
}

impl Move {
    /// What a store that took the APP CPU's hold from `before` to `after` does to it, with
    /// `reset` a write of `RTC_CNTL_SW_APPCPU_RST`.
    pub(crate) fn of_app(before: Hold, after: Hold, reset: bool) -> Option<Move> {
        let released = before.control & RESETING != 0 && after.control & RESETING == 0;
        if reset || released {
            Some(Move::Reset)
        } else if before.runs() != after.runs() || before.clocked() != after.clocked() {
            Some(Move::Run {
                clocked: before.clocked(),
            })
        } else {
            None
        }
    }

    /// What a store that took the PRO CPU's RTC stall from `before` to `after` does to it, with
    /// `reset` a write of `RTC_CNTL_SW_PROCPU_RST`. Its clock always runs.
    pub(crate) fn of_pro(before: bool, after: bool, reset: bool) -> Option<Move> {
        if reset {
            Some(Move::Reset)
        } else {
            (before != after).then_some(Move::Run { clocked: true })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_app_cpu_runs_with_its_clock_on_and_nothing_holding_it() {
        let runs = |control, options0, stall| Hold::new(control, options0, stall).runs();
        assert!(runs(CLKGATE_EN, 0, 0));
        assert!(!runs(CLKGATE_EN | RUNSTALL, 0, 0));
        assert!(!runs(CLKGATE_EN | RESETING, 0, 0));
        assert!(!runs(0, 0, 0));
        assert!(!runs(CLKGATE_EN, 2, 0x21 << 20), "the RTC stall");
        assert!(runs(CLKGATE_EN, 2, 0x20 << 20));
        assert!(runs(CLKGATE_EN, 1, 0x21 << 20));
        assert!(
            runs(CLKGATE_EN, 2 << 2, 0x21 << 26),
            "the PRO CPU's stall fields"
        );
    }

    #[test]
    fn the_pro_cpu_stalls_on_its_own_fields() {
        assert!(pro_stalled(2 << 2, 0x21 << 26));
        assert!(!pro_stalled(2, 0x21 << 20), "the APP CPU's stall fields");
        assert!(!pro_stalled(2 << 2, 0x20 << 26));
        assert!(!pro_stalled(1 << 2, 0x21 << 26));
    }

    #[test]
    fn a_release_resets_and_a_gate_edge_steers_even_while_stalled() {
        let hold = |control| Hold::new(control, 0, 0);
        let steer = |before, after| Move::of_app(hold(before), hold(after), false);
        assert_eq!(steer(CLKGATE_EN | RESETING, CLKGATE_EN), Some(Move::Reset));
        assert_eq!(
            steer(RESETING, 0),
            Some(Move::Reset),
            "a release while gated"
        );
        assert_eq!(
            steer(CLKGATE_EN | RUNSTALL, CLKGATE_EN),
            Some(Move::Run { clocked: true })
        );
        assert_eq!(
            steer(RUNSTALL, CLKGATE_EN | RUNSTALL),
            Some(Move::Run { clocked: false }),
            "a gate edge under RUNSTALL"
        );
        assert_eq!(steer(RUNSTALL, RUNSTALL), None);
        assert_eq!(steer(CLKGATE_EN, CLKGATE_EN), None);
        assert_eq!(Move::of_app(hold(0), hold(0), true), Some(Move::Reset));
    }

    #[test]
    fn a_reset_is_the_strongest_steer_of_a_step() {
        let at = Cycle(7);
        let run = Some(Move::Run { clocked: true });
        assert_eq!(Steer::of_moves(at, None, None), None);
        let rank = |pro, app| Steer::of_moves(at, pro, app).expect("a move").rank();
        assert_eq!(Move::of_pro(false, true, false), run);
        assert_eq!(Move::of_pro(true, true, false), None);
        assert_eq!(Move::of_pro(true, true, true), Some(Move::Reset));
        assert!(rank(Some(Move::Reset), None) > rank(run, run));
        assert!(rank(run, None) > Steer::Wake(at).rank());
        assert_eq!(rank(run, Some(Move::Reset)), rank(Some(Move::Reset), None));
    }
}
