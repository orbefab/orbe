//! Decoded instructions a core keeps, keyed by the PC, the length and the fetched bytes, and by
//! the bus's code version when it keeps one.
//!
//! The core fetches before it looks, and an encoding the decoder refuses is not stored. A copy
//! starts empty, so cores share nothing and a core stays `Send`. A bus with a code version lets
//! the core look before it fetches: a slot kept at the version the bus reads now holds what a
//! fetch would read, so the core runs it without fetching.
//!
//! With each decode the table keeps what the step asks of the op every time it runs: its
//! coprocessor, whether it stores or divides, and whether the step after it makes every check.
//! The core runs the op from its slot, so a decode is never copied out.

use crate::config::Config;
use crate::decode::{Insn, Op};
use crate::special::{Access, Sr, register_op};

const SLOTS: usize = 65536;

const _: () = assert!(SLOTS.is_power_of_two());

/// Whether an op that completes counts as a store for the next `memw`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Stores {
    Never,
    Always,
    /// `s32c1i`, which stored when the old word it left in its `at` equals `SCOMPARE1`.
    Compared,
}

/// The loop an op can close, by the module that skips its passes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Back {
    /// None.
    No,
    /// A spin on `CCOUNT`, which ends with a branch that compares and goes back a few bytes.
    Count,
    /// A spin on RAM, which ends with a `beqz` or `bnez` a few bytes back.
    Ram,
    /// A pass that changes nothing, which ends with a `j` back.
    Pass,
}

/// One decode and what the step asks of it.
#[derive(Clone)]
pub(super) struct Kept {
    pub(super) insn: Insn,
    /// The coprocessor whose `CPENABLE` bit the op needs.
    pub(super) coprocessor: Option<u8>,
    pub(super) stores: Stores,
    /// `quos`, `quou`, `rems` or `remu`, which the next divide's cost follows.
    pub(super) divides: bool,
    /// The op can change what the next step checks: the interrupt it takes, whether the core
    /// waits, whether `ICOUNT` counts, or when a timer next matches. So a straight run ends
    /// after it.
    pub(super) rechecks: bool,
    /// What a straight run may skip once this op has gone back.
    pub(super) back: Back,
    /// The ops before this `back` branch were found to make no spin at the slot's code
    /// version.
    pub(super) spinless: bool,
    /// The bus times each fetch of these bytes, as [`Bus::fetch_timed`](crate::Bus::fetch_timed)
    /// says. No lookup by version finds the slot, so the core fetches the op every time it runs
    /// it and keeps the decode only while the fetched bytes match.
    pub(super) timed: bool,
}

impl Kept {
    fn new<C: Config>(insn: Insn, pc: u32) -> Kept {
        let op = insn.op;
        let stores = match op {
            Op::S8I | Op::S16I | Op::S32I | Op::S32I_N | Op::S32NB | Op::S32E | Op::S32RI => {
                Stores::Always
            }
            Op::SSI | Op::SSX | Op::SSIP | Op::SSXP | Op::st_QR => Stores::Always,
            Op::S32C1I => Stores::Compared,
            _ => Stores::Never,
        };
        Kept {
            coprocessor: C::coprocessor(op),
            stores,
            divides: matches!(op, Op::QUOU | Op::QUOS | Op::REMU | Op::REMS),
            rechecks: rechecks(op),
            back: if super::spin::closes(&insn, pc) {
                Back::Count
            } else if super::ram::closes(&insn, pc) {
                Back::Ram
            } else if super::pass::closes(&insn, pc) {
                Back::Pass
            } else {
                Back::No
            },
            spinless: false,
            timed: false,
            insn,
        }
    }
}

/// Whether `op` writes what a step reads before it runs an instruction: `PS`, `INTENABLE`, the
/// pending interrupts, `ICOUNT`, `ICOUNTLEVEL`, `CCOUNT` or a `CCOMPAREn`, or whether it waits.
/// A read of any register, and a write of any other, changes none of it.
fn rechecks(op: Op) -> bool {
    match op {
        Op::RSIL
        | Op::RFE
        | Op::RFDE
        | Op::RFI
        | Op::RFWO
        | Op::RFWU
        | Op::WAITI
        | Op::WSR_INTSET
        | Op::WSR_INTCLEAR => true,
        op => register_op(op).is_some_and(|(access, sr)| {
            access != Access::Read
                && matches!(
                    sr,
                    Sr::Ps
                        | Sr::IntEnable
                        | Sr::Interrupt
                        | Sr::Icount
                        | Sr::IcountLevel
                        | Sr::Ccount
                        | Sr::Ccompare0
                        | Sr::Ccompare1
                        | Sr::Ccompare2
                )
        }),
    }
}

#[derive(Clone)]
struct Slot {
    pc: u32,
    raw: u32,
    /// One more than the code version the slot was fetched at, or 0 when the bus keeps none.
    stamp: u64,
    kept: Kept,
}

const EMPTY: Slot = Slot {
    pc: 0,
    raw: 0,
    stamp: 0,
    kept: Kept {
        insn: Insn {
            op: Op::NOP,
            len: 0,
            fields: [0; 8],
            field_count: 0,
            reach: 0,
        },
        coprocessor: None,
        stores: Stores::Never,
        divides: false,
        rechecks: true,
        back: Back::No,
        spinless: false,
        timed: false,
    },
};

/// The slots, allocated at the first fetch. Two tables always compare equal, since a table
/// changes no result.
///
/// [`Core::take_decodes`](super::Core::take_decodes) hands a core's table out, so a copy of
/// another core can be given it back.
#[derive(Default)]
pub struct Decodes(Option<Box<[Slot]>>);

/// The slots, held apart from the core while it runs one of them.
pub(super) struct Taken(Box<[Slot]>);

impl Taken {
    #[inline]
    pub(super) fn kept(&self, slot: usize) -> &Kept {
        &self.0[slot].kept
    }

    /// The slot that keeps `pc` at code version `version`, as [`Decodes::kept`] finds it.
    #[inline]
    pub(super) fn find(&self, pc: u32, version: u64) -> Option<usize> {
        find(&self.0, pc, version)
    }

    /// Records that the ops before the `back` branch in `slot` make no spin at the slot's code
    /// version.
    pub(super) fn set_spinless(&mut self, slot: usize) {
        self.0[slot].kept.spinless = true;
    }
}

impl Clone for Decodes {
    fn clone(&self) -> Self {
        Decodes(None)
    }
}

impl PartialEq for Decodes {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Decodes {}

fn index(pc: u32) -> usize {
    ((pc ^ (pc >> 12)) as usize) & (SLOTS - 1)
}

/// The stamp of a slot fetched at `version`. A version of `u64::MAX` stamps 0, which no lookup
/// by version matches, so that slot is only ever found by its bytes.
fn stamp(version: Option<u64>) -> u64 {
    version.map_or(0, |version| version.wrapping_add(1))
}

/// The slot of `slots` that keeps `pc` at code version `version`. A timed slot is never found
/// this way, so neither a step nor a straight run runs it without a fetch.
#[inline]
fn find(slots: &[Slot], pc: u32, version: u64) -> Option<usize> {
    let at = index(pc);
    let slot = &slots[at];
    let stamp = version.wrapping_add(1);
    (slot.pc == pc
        && slot.stamp == stamp
        && stamp != 0
        && slot.kept.insn.len != 0
        && !slot.kept.timed)
        .then_some(at)
}

impl Decodes {
    /// The slot that keeps `pc` at code version `version`, with no fetch.
    #[inline]
    pub(super) fn kept(&self, pc: u32, version: u64) -> Option<usize> {
        find(self.0.as_ref()?, pc, version)
    }

    /// The slot of the `len` bytes `raw` at `pc`, holding `decode`'s op when it did not hold
    /// these bytes, kept with `version` and marked `timed` as the fetch was. `decode` returning
    /// `None` stores nothing. A slot never filled has length 0, which no instruction has.
    pub(super) fn get_or<C: Config>(
        &mut self,
        pc: u32,
        len: u8,
        raw: u32,
        version: Option<u64>,
        timed: bool,
        decode: impl FnOnce() -> Option<Insn>,
    ) -> Option<usize> {
        let slots = self
            .0
            .get_or_insert_with(|| vec![EMPTY; SLOTS].into_boxed_slice());
        let at = index(pc);
        let slot = &mut slots[at];
        if slot.pc == pc && slot.raw == raw && slot.kept.insn.len == len {
            let stamp = stamp(version);
            if slot.stamp != stamp {
                // The ops around a branch may have changed with the version.
                slot.kept.spinless = false;
                slot.stamp = stamp;
            }
            slot.kept.timed = timed;
            return Some(at);
        }
        let insn = decode()?;
        let mut kept = Kept::new::<C>(insn, pc);
        kept.timed = timed;
        *slot = Slot {
            pc,
            raw,
            stamp: stamp(version),
            kept,
        };
        Some(at)
    }

    /// The slots, which a fetch has allocated, until [`Decodes::put`] gives them back.
    #[inline]
    pub(super) fn take(&mut self) -> Taken {
        Taken(self.0.take().expect("a fetch allocated the table"))
    }

    #[inline]
    pub(super) fn put(&mut self, taken: Taken) {
        self.0 = Some(taken.0);
    }
}
