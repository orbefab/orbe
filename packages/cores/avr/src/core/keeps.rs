//! Which bits of a byte an instruction loads the program goes on to use.
//!
//! A chip that has eight pins in one register loads all of them to read one, and masks the byte
//! in the instructions after. This looks ahead at those on a copy of the core.

use super::Core;
use super::decode::Op;
use super::execute::{C, H, I, N, Ptr, S, T, Update, V, Z};
use crate::bus::Bus;

/// How many instructions it looks ahead. `digitalRead` masks in the next one, and a library that
/// loads two ports before it masks either in the next dozen.
const LOOK_AHEAD: usize = 64;

/// Every bit, the answer where the look ahead does not settle it.
const ALL: u8 = 0xFF;

/// The data addresses of the stack pointer and `SREG`, I/O addresses `0x3D` to `0x3F` in the
/// instruction set.
const SPL: u16 = 0x005D;
const SPH: u16 = 0x005E;
const SREG: u16 = 0x005F;

impl Core {
    /// The bits of `byte`, which the instruction at the program counter loads from `addr`, that
    /// the ones after it test or mask out of it. None when that instruction does not load `addr`.
    /// Every bit when an instruction uses the byte whole or stores it, when the byte lasts past
    /// the look ahead, when its mask is not known, and when nothing uses it. A byte a function
    /// leaves in a register at its return is followed into the caller, until that writes over it.
    /// `memory` gives a byte of RAM, and `None` for an address whose byte can move with time.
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
        // The registers that hold the byte, or its complement, and the flags `COM` set from it.
        let (mut held, mut held_flags) = (bit(d), 0);
        // The registers and flags that depend on a byte the look ahead does not know.
        let (mut unknown, mut unknown_flags) = (0, 0);
        let mut kept = None;
        let mut ahead = Ahead {
            memory,
            written: Vec::new(),
            blind: false,
            flags_held: false,
            lost: false,
        };
        for _ in 0..LOOK_AHEAD {
            if held == 0 && held_flags == 0 {
                break;
            }
            let pc = core.pc;
            let op = core.op(pc);
            let Some(uses) = op.uses() else { break };
            let has = |d: u8| held & bit(d) != 0;
            let blind = uses.reads & unknown != 0 || uses.tests & unknown_flags != 0;
            // An op that goes on at, loads from or stores at a place its operands give.
            let steers = matches!(
                op,
                Op::Brbs { .. }
                    | Op::Brbc { .. }
                    | Op::Countdown(_)
                    | Op::IdleLoop(_)
                    | Op::Cpse { .. }
                    | Op::Sbrc { .. }
                    | Op::Sbrs { .. }
                    | Op::Ijmp
                    | Op::Icall
                    | Op::Ld { .. }
                    | Op::Ldd { .. }
                    | Op::St { .. }
                    | Op::Std { .. }
            );
            if uses.tests & held_flags != 0 || blind && steers {
                return ALL;
            }
            held_flags &= !uses.sets;
            // What the op keeps of the byte, and the register it copies the byte to.
            let (keeps, copy) = match op {
                // The mask is the register that does not hold the byte.
                Op::And(d, r) if has(d) != has(r) && !blind => {
                    (Some(core.at(if has(d) { r } else { d })), 0)
                }
                Op::Andi(d, k) if has(d) => (Some(k), 0),
                Op::Bst { d: r, b } | Op::Sbrc { r, b, .. } | Op::Sbrs { r, b, .. } if has(r) => {
                    (Some(1 << b), 0)
                }
                Op::Com(d) if has(d) => {
                    held_flags = S | N | Z;
                    (None, bit(d))
                }
                Op::Mov(d, r) if has(r) => (None, bit(d)),
                _ if uses.reads & held != 0 => return ALL,
                _ => (None, 0),
            };
            if let Some(bits) = keeps {
                kept = Some(kept.unwrap_or(0) | bits);
            }
            (ahead.blind, ahead.flags_held) = (blind, held_flags != 0);
            core.execute_op(&mut ahead, pc, op);
            // A return to an address it does not know.
            if ahead.lost || ahead.blind && matches!(op, Op::Ret) {
                return ALL;
            }
            held = held & !uses.writes | copy;
            unknown &= !uses.writes;
            unknown_flags &= !uses.sets;
            if ahead.blind {
                unknown |= uses.writes;
                unknown_flags |= uses.sets;
            }
        }
        if held == 0 && held_flags == 0 {
            kept.unwrap_or(ALL)
        } else {
            ALL
        }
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

/// The data space the look ahead runs on: RAM with what the ops ahead wrote over it.
struct Ahead<M> {
    memory: M,
    /// Each byte of RAM an op wrote, oldest first, `None` where it is not known.
    written: Vec<(u16, Option<u8>)>,
    /// The op takes a byte that is not known.
    blind: bool,
    /// A flag depends on the byte the look ahead follows.
    flags_held: bool,
    /// The op did something the look ahead does not follow.
    lost: bool,
}

impl<M: Fn(u16) -> Option<u8>> Bus for Ahead<M> {
    fn load(&mut self, core: &Core, addr: u16) -> u8 {
        let byte = match addr {
            SPL => Some(core.sp as u8),
            SPH => Some((core.sp >> 8) as u8),
            _ => (self.memory)(addr).and_then(|byte| {
                let written = self.written.iter().rev().find(|(at, _)| *at == addr);
                written.map_or(Some(byte), |&(_, byte)| byte)
            }),
        };
        // The register file has addresses too.
        self.lost |= addr < 0x20 || addr == SREG && self.flags_held;
        self.blind |= byte.is_none();
        byte.unwrap_or(0)
    }

    fn store(&mut self, core: &mut Core, addr: u16, value: u8, _: u64) {
        match addr {
            0..=0x1F => self.lost = true,
            SPL | SPH if self.blind => self.lost = true,
            SPL => core.set_sp_lo(value),
            SPH => core.set_sp_hi(value),
            SREG => core.sreg = value,
            _ if (self.memory)(addr).is_some() => {
                self.written.push((addr, (!self.blind).then_some(value)));
            }
            _ => {}
        }
    }

    fn store_indirect(&mut self, core: &mut Core, addr: u16, value: u8, cycles: u64, _: bool) {
        self.lost |= addr <= SREG;
        self.store(core, addr, value, cycles);
    }

    fn peek(&self, _: &Core, _: u16) -> u8 {
        0
    }

    fn steady(&self, _: u16) -> bool {
        false
    }

    fn store_idle(&self, _: &Core, _: u16, _: u8) -> bool {
        false
    }

    fn write_bit(&mut self, _: &mut Core, _: u16, _: u8, _: bool) {}

    fn sleep(&mut self) -> bool {
        false
    }

    fn watchdog_reset_timer(&mut self) {}

    fn take_stall(&mut self) -> u8 {
        0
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

/// The registers an op reads and writes, one bit each, and the `SREG` bits it tests and sets. A
/// load that moves its pointer does not list that write.
struct Uses {
    reads: u32,
    writes: u32,
    tests: u8,
    sets: u8,
}

impl Op {
    /// `None` for an op the look ahead does not follow: a return from an interrupt, a skip on an
    /// I/O bit and the ones that act on the whole core.
    fn uses(self) -> Option<Uses> {
        const LOGIC: u8 = S | V | N | Z;
        const SHIFT: u8 = LOGIC | C;
        const ARITH: u8 = SHIFT | H;
        let one = |d: u8| 1u32 << (d & 31);
        let two = |d: u8, r: u8| one(d) | one(r);
        let pair = |lo: u8| 3u32 << (lo & 31);
        let (reads, writes, tests, sets) = match self {
            Op::Nop
            | Op::Rjmp(_)
            | Op::Jmp(_)
            | Op::Rcall(_)
            | Op::Call(_)
            | Op::SpinCall { .. }
            | Op::Ret
            | Op::Sbi { .. }
            | Op::Cbi { .. } => (0, 0, 0, 0),
            Op::Brbs { s, .. } | Op::Brbc { s, .. } => (0, 0, 1 << s, 0),
            Op::Countdown(_) => (0, 0, Z, 0),
            Op::IdleLoop(idle) => (0, 0, 1 << idle.s, 0),
            Op::Bset(s) | Op::Bclr(s) => (0, 0, 0, 1 << s),
            Op::Sei => (0, 0, 0, I),
            Op::Ijmp | Op::Icall => (Ptr::Z.bits(), 0, 0, 0),
            Op::Out { r, addr } | Op::Sts { r, addr } => {
                (one(r), 0, 0, if addr == SREG { ALL } else { 0 })
            }
            Op::Push(r) => (one(r), 0, 0, 0),
            Op::St { r, ptr, .. } | Op::Std { r, ptr, .. } => (one(r) | ptr.bits(), 0, 0, 0),
            Op::Ldi(d, _) | Op::In { d, .. } | Op::Lds { d, .. } | Op::Pop(d) => (0, one(d), 0, 0),
            Op::Ld { d, ptr, .. } | Op::Ldd { d, ptr, .. } => (ptr.bits(), one(d), 0, 0),
            Op::Lpm { d, .. } => (Ptr::Z.bits(), one(d), 0, 0),
            Op::Mov(d, r) => (one(r), one(d), 0, 0),
            Op::Movw(d, r) => (pair(r), pair(d), 0, 0),
            // Both give 0 whatever the register holds.
            Op::Eor(d, r) if d == r => (0, one(d), 0, LOGIC),
            Op::Sub(d, r) if d == r => (0, one(d), 0, ARITH),
            Op::And(d, r) | Op::Or(d, r) | Op::Eor(d, r) => (two(d, r), one(d), 0, LOGIC),
            Op::Add(d, r) | Op::Sub(d, r) => (two(d, r), one(d), 0, ARITH),
            Op::Adc(d, r) => (two(d, r), one(d), C, ARITH),
            Op::Sbc(d, r) => (two(d, r), one(d), C | Z, ARITH),
            Op::Cp(d, r) => (two(d, r), 0, 0, ARITH),
            Op::Cpc(d, r) => (two(d, r), 0, C | Z, ARITH),
            Op::Cpse { d, r, .. } => (two(d, r), 0, 0, 0),
            Op::Mul(d, r)
            | Op::Muls(d, r)
            | Op::Mulsu(d, r)
            | Op::Fmul(d, r)
            | Op::Fmuls(d, r)
            | Op::Fmulsu(d, r) => (two(d, r), pair(0), 0, Z | C),
            Op::Adiw(lo, _) | Op::Sbiw(lo, _) => (pair(lo), pair(lo), 0, SHIFT),
            Op::Andi(d, _) | Op::Ori(d, _) | Op::Inc(d) | Op::Dec(d) => (one(d), one(d), 0, LOGIC),
            Op::Subi(d, _) | Op::Neg(d) => (one(d), one(d), 0, ARITH),
            Op::Sbci(d, _) => (one(d), one(d), C | Z, ARITH),
            Op::Cpi(d, _) => (one(d), 0, 0, ARITH),
            Op::Com(d) | Op::Asr(d) | Op::Lsr(d) => (one(d), one(d), 0, SHIFT),
            Op::Ror(d) => (one(d), one(d), C, SHIFT),
            Op::Swap(d) => (one(d), one(d), 0, 0),
            Op::Bst { d, .. } => (one(d), 0, 0, T),
            Op::Bld { d, .. } => (one(d), one(d), T, 0),
            Op::Sbrc { r, .. } | Op::Sbrs { r, .. } => (one(r), 0, 0, 0),
            _ => return None,
        };
        Some(Uses {
            reads,
            writes,
            tests,
            sets,
        })
    }
}
