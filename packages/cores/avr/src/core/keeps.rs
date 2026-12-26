//! Which bits of a byte an instruction loads the program goes on to use.
//!
//! A chip that has eight pins in one register loads all of them to read one, and masks the byte
//! in the instructions after. This looks ahead at those on a copy of the core.

use super::Core;
use super::decode::Op;
use super::execute::{Ptr, Update};

/// How many instructions it looks ahead. `digitalRead` masks in the next one, and a library that
/// loads two ports before it masks either in the next dozen.
const LOOK_AHEAD: usize = 64;

/// Every bit, the answer where the look ahead does not settle it.
const ALL: u8 = 0xFF;

impl Core {
    /// The bits of `byte`, which the instruction at the program counter loads from `addr`, that
    /// the ones after it test or mask out of it. None when that instruction does not load `addr`.
    /// Every bit when an instruction uses the byte whole or stores it, when the byte lasts past
    /// the look ahead, and when nothing uses it. `memory` gives a byte of RAM, and `None` for an
    /// address whose byte can move with time.
    pub fn keeps(&self, addr: u16, byte: u8, memory: impl Fn(u16) -> Option<u8>) -> u8 {
        let mut core = self.clone();
        let (d, update) = match self.op(self.pc) {
            Op::Sbic { addr: at, b, .. } | Op::Sbis { addr: at, b, .. } if at == addr => {
                return 1 << b;
            }
            Op::In { d, addr: at } | Op::Lds { d, addr: at } if at == addr => (d, None),
            // A pointer that counts down has already moved to the address it loads.
            Op::Ld { d, ptr, update } if core.ptr_val(ptr) == addr => {
                (d, (update == Update::Post).then_some(ptr))
            }
            Op::Ldd { d, ptr, q } if core.ptr_val(ptr).wrapping_add(q.into()) == addr => (d, None),
            _ => return 0,
        };
        core.take(d, byte, update);
        let bit = |d: u8| 1u32 << (d & 31);
        // The registers that hold the byte, or its complement.
        let mut held = bit(d);
        let mut kept = None;
        // A byte the look ahead does not know went into a register, so it cannot follow a branch.
        let mut blind = false;
        for _ in 0..LOOK_AHEAD {
            let pc = core.pc;
            let op = core.op(pc);
            let branches = matches!(
                op,
                Op::Brbs { .. }
                    | Op::Brbc { .. }
                    | Op::Countdown(_)
                    | Op::IdleLoop(_)
                    | Op::Cpse { .. }
                    | Op::Sbrc { .. }
                    | Op::Sbrs { .. }
            );
            if blind && branches {
                return ALL;
            }
            let has = |d: u8| held & bit(d) != 0;
            // What the op keeps of the byte, and the register it writes something else to.
            let (keeps, writes) = match op {
                Op::And(d, r) if d != r && has(d) != has(r) => {
                    (Some(core.at(if has(d) { r } else { d })), bit(d))
                }
                Op::Andi(d, k) if has(d) => (Some(k), bit(d)),
                Op::Bst { d: r, b } | Op::Sbrc { r, b, .. } | Op::Sbrs { r, b, .. } if has(r) => {
                    (Some(1 << b), 0)
                }
                Op::Com(_) => (None, 0),
                Op::Mov(d, r) if has(r) => {
                    held |= bit(d);
                    (None, 0)
                }
                Op::Eor(d, r) | Op::Sub(d, r) if d == r => (None, bit(d)),
                Op::Mov(d, _) | Op::Ldi(d, _) => (None, bit(d)),
                Op::In { d, .. } | Op::Lds { d, .. } => (None, bit(d)),
                Op::Ld { d, ptr, .. } | Op::Ldd { d, ptr, .. } if held & ptr.bits() == 0 => {
                    (None, bit(d))
                }
                Op::Lpm { d, .. } if held & Ptr::Z.bits() == 0 => (None, bit(d)),
                Op::Sei => (None, 0),
                _ if op.is_free() && op.registers() & held == 0 => (None, 0),
                _ => return ALL,
            };
            if let Some(bits) = keeps {
                kept = Some(kept.unwrap_or(0) | bits);
            }
            held &= !writes;
            if held == 0 {
                return kept.unwrap_or(ALL);
            }
            let from = match op {
                Op::In { d, addr } | Op::Lds { d, addr } => Some((d, addr, None)),
                Op::Ldd { d, ptr, q } => Some((d, core.ptr_val(ptr).wrapping_add(q.into()), None)),
                Op::Ld { d, ptr, update } => {
                    let addr = core.ptr_addr(ptr, update);
                    Some((d, addr, (update == Update::Post).then_some(ptr)))
                }
                _ => None,
            };
            match (from, op) {
                (Some((d, addr, post)), _) => {
                    let byte = match addr {
                        0..=0x1F => Some(core.at(addr as u8)),
                        _ => memory(addr),
                    };
                    blind |= byte.is_none();
                    core.take(d, byte.unwrap_or(0), post);
                }
                (None, Op::Sei) => core.finish(pc.wrapping_add(1), 1),
                (None, _) => core.execute_free(pc, op),
            }
        }
        ALL
    }

    /// Ends the load at the program counter with `byte` in `d`, and moves `post` one on.
    fn take(&mut self, d: u8, byte: u8, post: Option<Ptr>) {
        let words = self.op(self.pc).words();
        self.put(d, byte);
        if let Some(ptr) = post {
            self.set_ptr(ptr, self.ptr_val(ptr).wrapping_add(1));
        }
        self.finish(self.pc.wrapping_add(words.into()), 0);
    }
}

impl Ptr {
    /// Its two registers, one bit each.
    fn bits(self) -> u32 {
        match self {
            Ptr::X => 3 << 26,
            Ptr::Y => 3 << 28,
            Ptr::Z => 3 << 30,
        }
    }
}

impl Op {
    /// The registers a free op names, one bit each, whether it reads or writes them.
    fn registers(self) -> u32 {
        let one = |d: u8| 1u32 << (d & 31);
        match self {
            Op::Nop
            | Op::Rjmp(_)
            | Op::Jmp(_)
            | Op::Brbs { .. }
            | Op::Brbc { .. }
            | Op::Countdown(_)
            | Op::IdleLoop(_)
            | Op::Bset(_)
            | Op::Bclr(_) => 0,
            Op::Add(d, r)
            | Op::Adc(d, r)
            | Op::Sub(d, r)
            | Op::Sbc(d, r)
            | Op::And(d, r)
            | Op::Or(d, r)
            | Op::Eor(d, r)
            | Op::Cp(d, r)
            | Op::Cpc(d, r)
            | Op::Cpse { d, r, .. } => one(d) | one(r),
            Op::Movw(d, r) => one(d) | one(d + 1) | one(r) | one(r + 1),
            Op::Mul(d, r)
            | Op::Muls(d, r)
            | Op::Mulsu(d, r)
            | Op::Fmul(d, r)
            | Op::Fmuls(d, r)
            | Op::Fmulsu(d, r) => one(d) | one(r) | 0b11,
            Op::Adiw(lo, _) | Op::Sbiw(lo, _) => one(lo) | one(lo + 1),
            Op::Subi(d, _)
            | Op::Sbci(d, _)
            | Op::Andi(d, _)
            | Op::Ori(d, _)
            | Op::Cpi(d, _)
            | Op::Bst { d, .. }
            | Op::Bld { d, .. }
            | Op::Sbrc { r: d, .. }
            | Op::Sbrs { r: d, .. }
            | Op::Com(d)
            | Op::Neg(d)
            | Op::Swap(d)
            | Op::Inc(d)
            | Op::Dec(d)
            | Op::Asr(d)
            | Op::Lsr(d)
            | Op::Ror(d) => one(d),
            _ => u32::MAX,
        }
    }
}
