//! Where a program's own data ends, read from the start-up code that avr-libc links into it.
//!
//! The start-up code copies `.data` out of flash and clears `.bss`, each up to an address it
//! compares its pointer with. The greater of the two is where the variables end, and the heap and
//! the stack have the rest of RAM. A program that keeps a stack inside its variables, as an RTOS
//! with static tasks does, sets the stack pointer to a value that did not come out of it. This
//! finds no end for one, since a stack there overwrites nothing.

use super::decode::Op;
use super::execute::{Ptr, Update};

/// The data addresses of the stack pointer, I/O addresses `0x3D` and `0x3E` in the instruction
/// set.
const SPL: u16 = 0x005D;
const SPH: u16 = 0x005E;

/// How many words the start-up code may take, from the reset vector's target to its call of
/// `main`. avr-libc's takes about 50, and a sketch can add its own in `.init3`.
const STARTUP_WORDS: usize = 128;

/// How near a store to `SPH` makes a word that reads as a store to `SPL` one that moves the
/// stack pointer, and not a word of a table in flash.
const NEAR: usize = 8;

/// The address past the last variable of the program `ops`, or `None` when its start-up code is
/// not avr-libc's or it sets its stack pointer to a value that did not come out of it.
pub(super) fn data_end(ops: &[Op]) -> Option<u16> {
    let (Op::Jmp(entry) | Op::Rjmp(entry)) = *ops.first()? else {
        return None;
    };
    let entry = usize::from(entry);
    let startup = ops.get(entry..)?;
    let startup = &startup[..startup.len().min(STARTUP_WORDS)];
    // `call main` and `jmp _exit` end it.
    let main = startup.windows(3).position(|ops| {
        matches!(
            ops,
            [Op::Call(_), _, Op::Jmp(_) | Op::Rjmp(_)]
                | [Op::Rcall(_), Op::Jmp(_) | Op::Rjmp(_), _]
        )
    })?;
    let startup = &startup[..main];
    let (at, stack) = (startup.windows(4).enumerate()).find_map(|(at, ops)| match *ops {
        [
            Op::Ldi(28, lo),
            Op::Ldi(29, hi),
            Op::Out { r: 29, addr: SPH },
            Op::Out { r: 28, addr: SPL },
        ] => Some((entry + at + 3, u16::from_le_bytes([lo, hi]))),
        _ => None,
    })?;
    let end = (startup.windows(4).enumerate())
        .filter_map(|(at, ops)| {
            let [
                Op::St {
                    ptr: Ptr::X,
                    update: Update::Post,
                    ..
                },
                Op::Cpi(26, lo),
                Op::Cpc(27, high),
                Op::Brbc { s: 1, .. },
            ] = *ops
            else {
                return None;
            };
            let hi = startup[..at].iter().rev().find_map(|op| match *op {
                Op::Ldi(r, hi) if r == high => Some(hi),
                _ => None,
            })?;
            Some(u16::from_le_bytes([lo, hi]))
        })
        .max()?;
    let known = |i: usize| match ops[i] {
        Op::Out { r, addr: SPL } if i != at => !near_sph(ops, i) || from_stack(&ops[..i], r),
        Op::Sts { addr: SPL, .. } => false,
        _ => true,
    };
    (stack >= end && (0..ops.len()).all(known)).then_some(end)
}

fn near_sph(ops: &[Op], i: usize) -> bool {
    ops[i.saturating_sub(NEAR)..ops.len().min(i + NEAR)]
        .iter()
        .any(|op| matches!(op, Op::Out { addr: SPH, .. }))
}

/// Whether the last value `before` left in `lo`, for a store to `SPL`, came out of `SPL`, as it
/// does where avr-gcc opens or closes a frame. A register a call may change holds a function's
/// argument from its start, so the search for one ends there. `Y` is popped where another way out
/// of the function ends.
fn from_stack(before: &[Op], lo: u8) -> bool {
    let kept = matches!(lo, 2..=17 | 28);
    // The second word of a call reads as an op too.
    let ops = (0..before.len()).filter(|&i| i == 0 || before[i - 1].words() == 1);
    let source = ops.rev().map(|i| before[i]).find(|op| match *op {
        Op::In { d, .. }
        | Op::Ld { d, .. }
        | Op::Ldd { d, .. }
        | Op::Lds { d, .. }
        | Op::Ldi(d, _)
        | Op::Mov(d, _)
        | Op::Movw(d, _) => d == lo,
        Op::Pop(d) => d == lo && lo != 28,
        Op::Call(_) | Op::Rcall(_) | Op::Icall | Op::SpinCall { .. } => !kept,
        Op::Jmp(_) | Op::Rjmp(_) | Op::Ijmp | Op::Ret | Op::Reti => !kept,
        _ => false,
    });
    matches!(source, Some(Op::In { addr: SPL, .. }))
}
