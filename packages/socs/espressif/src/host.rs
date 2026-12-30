//! What both chips' bridges to the `orbe-mcu` contract say alike: picoseconds against the 480 MHz
//! timeline, what a pad does as the host's drives, and the faults and crashes a core, the flash
//! and ESP-IDF's panic handler come to on either chip.

use orbe_mcu::{self as mcu, Note};
use orbe_model::{Drive, Time};
use orbe_xtensa::{Cause, Missing, Raise, Raised, Unimplemented};

use crate::s3::{CoreId, Crash, CrashKind, FlashRefusal, PadDrive, Pc, ResetCause, TICK_HZ, Tick};

/// The last tick at or before `at`.
pub(crate) fn tick(at: Time) -> Tick {
    let ticks = u128::from(at.as_ps()) * u128::from(TICK_HZ) / 1_000_000_000_000;
    Tick(u64::try_from(ticks).expect("a tick count fits in u64"))
}

/// The first tick at or after `at`.
pub(crate) fn tick_at_or_after(at: Time) -> Tick {
    let ticks = (u128::from(at.as_ps()) * u128::from(TICK_HZ)).div_ceil(1_000_000_000_000);
    Tick(u64::try_from(ticks).expect("a tick count fits in u64"))
}

/// The first picosecond at or after `tick`.
pub(crate) fn time(tick: Tick) -> Time {
    let at = (u128::from(tick.0) * 1_000_000_000_000).div_ceil(u128::from(TICK_HZ));
    Time::from_ps(u64::try_from(at).expect("a tick inside the run"))
}

/// `pc` with its CPU as an index, the PRO CPU first.
pub(crate) fn pc(pc: Pc) -> mcu::Pc {
    mcu::Pc {
        pc: pc.pc,
        core: u8::from(pc.core == CoreId::App),
    }
}

/// What a pad that does `drive` drives, whether it pulls down, and whether its pull-up is the
/// strong one of the S3's USB PHY.
pub(crate) fn pad_drive(drive: PadDrive) -> (Drive, bool, bool) {
    match drive {
        PadDrive::High => (Drive::High, false, false),
        PadDrive::Low => (Drive::Low, false, false),
        PadDrive::PullUp => (Drive::PullUp, false, false),
        PadDrive::UsbPullUp => (Drive::PullUp, false, true),
        PadDrive::PullDown => (Drive::Off, true, false),
        PadDrive::PullBoth => (Drive::PullUp, true, false),
        PadDrive::Off => (Drive::Off, false, false),
    }
}

/// The outputs a chip's program drove high or low, bit `k` for output `k`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Drove {
    /// In the whole run.
    pub(crate) run: u64,
    /// Since the last reset.
    pub(crate) since_reset: u64,
    /// The tick of the boot `since_reset` counts from.
    pub(crate) boot: Tick,
}

/// How a chip's program stands as its [`Drove`] is brought up to now.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Program {
    /// The tick the chip last booted at.
    pub(crate) booted: Tick,
    /// Whether it ran between [`Drove::boot`] and `booted`, where they differ.
    pub(crate) ran: bool,
    /// Whether it runs now, past what the ROM, the bootloader and the system start-up do.
    pub(crate) runs: bool,
}

impl Drove {
    /// With what `image` drives up to now. A drive from before the program started counts too when
    /// it still holds. A reset of the CPUs keeps the pads as they were, so what they drive then is
    /// the program's from before it, and the program's after it once it runs again.
    pub(crate) fn by_now(mut self, image: &[Drive], program: Program) -> Drove {
        let driven = driven(image);
        if program.booted != self.boot {
            if program.ran {
                self.run |= driven;
            }
            self.since_reset = 0;
            self.boot = program.booted;
        }
        if program.runs {
            self.run |= driven;
            self.since_reset |= driven;
        }
        self
    }

    /// The bit of `output` in [`Drove::by_now`]'s `since_reset`, for one output.
    pub(crate) fn since_reset(&self, output: usize, image: &[Drive], program: Program) -> bool {
        let kept = self.boot == program.booted && self.since_reset >> output & 1 == 1;
        kept || program.runs && matches!(image[output], Drive::High | Drive::Low)
    }
}

/// Bit `k` is output `k` of `image`, driven high or low.
pub(crate) fn driven(image: &[Drive]) -> u64 {
    (image.iter().enumerate())
        .filter(|(_, drive)| matches!(drive, Drive::High | Drive::Low))
        .fold(0, |pins, (k, _)| pins | 1 << k)
}

/// The fault of `core` at an instruction it does not run.
pub(crate) fn unsupported(core: CoreId, unimplemented: &Unimplemented) -> mcu::Fault {
    let (op, reason) = match unimplemented.missing {
        Missing::Op(op) => (op.name(), mcu::Unsupported::Op),
        Missing::Unaligned(op) => (op.name(), mcu::Unsupported::Unaligned),
        Missing::Litbase => ("l32r", mcu::Unsupported::Litbase),
        Missing::LoopEnd(op) => (op.name(), mcu::Unsupported::LoopEnd),
    };
    mcu::Fault::UnsupportedInstruction {
        op,
        reason,
        pc: pc(Pc {
            core,
            pc: unimplemented.pc,
        }),
    }
}

/// The fault of a command the flash does not run, which the store at `at` sent.
pub(crate) fn flash_refused(refusal: FlashRefusal, at: Pc) -> mcu::Fault {
    use mcu::FlashRefusal as To;
    let (command, reason) = match refusal {
        FlashRefusal::Command(command) => (Some(command), To::Unsupported),
        FlashRefusal::StatusWrite(command) => (Some(command), To::StatusWrite),
        FlashRefusal::NoCommandPhase => (None, To::NoCommandPhase),
        FlashRefusal::StartBits => (None, To::StartBits),
        FlashRefusal::PastEnd(command) => (Some(command), To::PastEnd),
        FlashRefusal::AddressBits(command) => (Some(command), To::AddressBits),
        FlashRefusal::Spi0 => (None, To::Spi0),
        FlashRefusal::Pads => (None, To::Pads),
        FlashRefusal::Cs(command) => (Some(command), To::Cs),
        FlashRefusal::Busy(command) => (command, To::Busy),
        FlashRefusal::Length(command) => (Some(command), To::Length),
        FlashRefusal::Mode(command) => (Some(command), To::Mode),
    };
    mcu::Fault::FlashCommand {
        command,
        reason,
        pc: pc(at),
    }
}

/// Why ESP-IDF resets the chip, from `store6`, the word in `RTC_CNTL_STORE6_REG`. IDF records a hint
/// there as `hint | hint << 16 | 1 << 31` before a panic or watchdog reset, and `esp_restart`
/// leaves it 0, which is `None`. Any other word, or none, is a cause the model cannot read.
pub(crate) fn recorded_cause(store6: Option<u32>) -> Option<ResetCause> {
    let word = match store6 {
        Some(0) => return None,
        Some(word) => word,
        None => return Some(ResetCause::Unreadable),
    };
    let hint = word & 0x7fff;
    if word & 1 << 31 == 0 || (word >> 16) & 0x7fff != hint {
        return Some(ResetCause::Unreadable);
    }
    Some(match hint {
        3 => return None,
        4 => ResetCause::Panic,
        5 => ResetCause::InterruptWatchdog,
        6 => ResetCause::TaskWatchdog,
        7 => ResetCause::Watchdog,
        9 => ResetCause::Brownout,
        _ => ResetCause::Unreadable,
    })
}

/// `DEBUGCAUSE` bit 2 is a data breakpoint, and bits 8 to 11 its number. FreeRTOS guards the end
/// of the running task's stack with number 1, `XCHAL_NUM_DBREAK - 1`, as IDF v5.5.5's
/// `components/freertos/FreeRTOS-Kernel/portable/xtensa/port.c` sets it, and its panic handler
/// reads the same two fields to name the stack canary.
const DEBUGCAUSE_DBREAK: u32 = 1 << 2;
const STACK_BREAK: u32 = 1;

/// What a program crashed with whose core raised `why`, with no handler that returned from it.
fn raised_as(why: Raise) -> CrashKind {
    match why {
        Raise::Fault(cause) => CrashKind::Exception(cause),
        Raise::Debug(cause)
            if cause & DEBUGCAUSE_DBREAK != 0 && (cause >> 8) & 0xf == STACK_BREAK =>
        {
            CrashKind::StackCanary
        }
        Raise::Debug(_) => CrashKind::Debug,
    }
}

/// What the program on a core crashed with, when that core is in a panic handler, and the PC it
/// crashed at. Each sign is one no sound program leaves there:
///
/// - IDF's task watchdog handler records its reset reason in `RTC_CNTL_STORE6_REG`, whose cause is
///   `recorded`, before it calls the panic handler, with no exception.
/// - The core raised an exception that no handler has returned from.
/// - Timer group 1's watchdog, which IDF uses to find interrupts off for too long, raised its
///   interrupt. Only the panic handler takes it, from the PC `interrupted`.
pub(crate) fn crash_sign(
    recorded: Option<ResetCause>,
    raised: Option<Raised>,
    interrupted: Option<u32>,
) -> Option<(CrashKind, Option<u32>)> {
    if recorded == Some(ResetCause::TaskWatchdog) {
        return Some((CrashKind::TaskWatchdog, None));
    }
    if let Some(raised) = raised {
        return Some((raised_as(raised.why), Some(raised.pc)));
    }
    interrupted.map(|pc| (CrashKind::InterruptWatchdog, Some(pc)))
}

/// Whether IDF recorded `cause` before it reset the chip after a crash.
pub(crate) fn panicked(cause: Option<ResetCause>) -> bool {
    matches!(
        cause,
        Some(ResetCause::Panic | ResetCause::InterruptWatchdog | ResetCause::TaskWatchdog)
    )
}

/// `crash` as a note of one crash. A CPU exception has the name IDF v5.5.5's panic handler prints
/// for it, from `components/esp_system/port/arch/xtensa/panic_arch.c`.
pub(crate) fn crashed(crash: &Crash) -> Note {
    let kind = match crash.kind {
        CrashKind::Exception(cause) => mcu::Crash::Exception(match cause {
            Cause::IllegalInstruction => "IllegalInstruction",
            Cause::Syscall => "Syscall",
            Cause::InstructionFetchError => "InstructionFetchError",
            Cause::LoadStoreError => "LoadStoreError",
            Cause::Level1Interrupt => "Level1Interrupt",
            Cause::Alloca => "Alloca",
            Cause::IntegerDivideByZero => "IntegerDivideByZero",
            Cause::LoadStoreAlignment => "LoadStoreAlignment",
            Cause::InstFetchProhibited => "InstrFetchProhibited",
            Cause::LoadProhibited => "LoadProhibited",
            Cause::StoreProhibited => "StoreProhibited",
            Cause::Coprocessor0Disabled => "Cp0Dis",
            Cause::Coprocessor3Disabled => "Cp3Dis",
        }),
        CrashKind::StackCanary => mcu::Crash::StackCanary,
        CrashKind::Debug => mcu::Crash::Debug,
        CrashKind::InterruptWatchdog => mcu::Crash::InterruptWatchdog,
        CrashKind::TaskWatchdog => mcu::Crash::TaskWatchdog,
        CrashKind::Panic => mcu::Crash::Panic,
    };
    Note::Crashed {
        kind,
        core: u8::from(crash.core == CoreId::App),
        pc: crash.pc,
        times: 1,
    }
}

/// `notes` with the crashes of each kind as one note, at the first of them.
pub(crate) fn fold_crashes(notes: Vec<(Time, Note)>) -> Vec<(Time, Note)> {
    let mut out: Vec<(Time, Note)> = Vec::with_capacity(notes.len());
    for (at, note) in notes {
        if let Note::Crashed { kind, times, .. } = note {
            let first = out.iter_mut().find_map(|(_, seen)| match seen {
                Note::Crashed {
                    kind: seen, times, ..
                } if *seen == kind => Some(times),
                _ => None,
            });
            if let Some(first) = first {
                *first += times;
                continue;
            }
        }
        out.push((at, note));
    }
    out
}

/// Where `core`, the CPU `id` of its chip, stands, its stack read with `word`.
pub(crate) fn place<C: orbe_xtensa::Config>(
    id: CoreId,
    core: &orbe_xtensa::Core<C>,
    word: impl Fn(u32) -> Option<u32>,
) -> orbe_mcu::Place {
    let callers = core.callers(word).into_iter();
    orbe_mcu::Place {
        cpu: id as u8,
        doing: match core.waiting() {
            true => orbe_mcu::Doing::Sleeps,
            false => orbe_mcu::Doing::Runs,
        },
        pc: core.pc(),
        callers: callers
            .map(|returns| orbe_mcu::Caller {
                returns,
                called: None,
            })
            .collect(),
    }
}
