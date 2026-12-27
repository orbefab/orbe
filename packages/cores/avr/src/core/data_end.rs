//! Where a program's own data ends, read from the start-up code that avr-libc links into it.
//!
//! The start-up code copies `.data` out of flash and clears `.bss`, each up to an address it
//! compares its pointer with. The greater of the two is where the variables end, and the heap and
//! the stack have the rest of RAM. A program that keeps a stack inside its variables, as an RTOS
//! with static tasks does, moves the stack pointer in a way no compiled function does. This finds
//! no end for one, since a stack there overwrites nothing.

use super::decode::Op;
use super::execute::{Ptr, Update};

/// The data addresses of the stack pointer and `SREG`, I/O addresses `0x3D` to `0x3F` in the
/// instruction set.
const SPL: u16 = 0x005D;
const SPH: u16 = 0x005E;
const SREG: u16 = 0x005F;

/// How many words the start-up code may take, from the reset vector's target to its call of
/// `main`. avr-libc's takes about 50, and a sketch can add its own in `.init3`.
const STARTUP_WORDS: usize = 128;

/// How near a store to `SPH` makes a word that reads as a store to `SPL` one that moves the
/// stack pointer, and not a word of a table in flash.
const NEAR: usize = 8;

/// The address past the last variable of the program `ops`, or `None` when its start-up code is
/// not avr-libc's or it moves its stack pointer as no compiled function does.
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
        Op::Out { r, addr: SPL } if i != at => !near_sph(ops, i) || compiled(&ops[..i], r),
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

/// Whether the store of `lo` to `SPL` that follows `before` is one avr-gcc writes, to open or
/// close a frame or a local array of a run-time size. Those put `SREG` back between `SPH` and
/// `SPL`, but in an interrupt handler, whose frame is always on `Y`. A saved task's stack pointer
/// comes from memory or a constant, which no frame's does.
fn compiled(before: &[Op], lo: u8) -> bool {
    let hi = lo.wrapping_add(1);
    let guarded = matches!(
        before,
        [.., Op::In { d: 0, addr: SREG }, Op::Bclr(7), Op::Out { r, addr: SPH }, Op::Out { r: 0, addr: SREG }]
            if *r == hi
    );
    let in_handler = lo == 28
        && matches!(
            before,
            [.., Op::Out { r: 29, addr: SPH }] | [.., Op::Out { r: 29, addr: SPH }, Op::Sei]
        );
    let set = |op: &Op| match *op {
        Op::Ld { d, .. } | Op::Ldd { d, .. } | Op::Lds { d, .. } | Op::Pop(d) | Op::Ldi(d, _) => {
            d == lo || d == hi
        }
        _ => false,
    };
    (guarded || in_handler) && !before[before.len().saturating_sub(NEAR)..].iter().any(set)
}
