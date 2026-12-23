//! What both chips' bridges to the `orbe-mcu` contract say alike: picoseconds against the 480 MHz
//! timeline, what a pad does as the host's drives, and the faults and crashes a core, the flash
//! and ESP-IDF's panic handler come to on either chip.

use orbe_mcu::{self as mcu, Note};
use orbe_model::{Drive, Time};
use orbe_xtensa::{Cause, Missing, Raise, Unimplemented};

use crate::s3::{CoreId, Crash, CrashKind, FlashRefusal, PadDrive, Pc, TICK_HZ, Tick};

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

/// `DEBUGCAUSE` bit 2 is a data breakpoint, and bits 8 to 11 its number. FreeRTOS guards the end
/// of the running task's stack with number 1, `XCHAL_NUM_DBREAK - 1`, as IDF v5.5.5's
/// `components/freertos/FreeRTOS-Kernel/portable/xtensa/port.c` sets it, and its panic handler
/// reads the same two fields to name the stack canary.
const DEBUGCAUSE_DBREAK: u32 = 1 << 2;
const STACK_BREAK: u32 = 1;

/// What a program crashed with whose core raised `why`, with no handler that returned from it.
pub(crate) fn raised_as(why: Raise) -> CrashKind {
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
