//! A spin that calls a pure counter, subtracts a saved start, and branches back while the
//! difference is under a limit. The passes that still branch, and that end before the run's
//! bound, advance the cycle count and leave what the last of them leaves.

use super::Core;
use super::decode::Op;
use crate::bus::Bus;

/// One taken pass of the spin. `sample` is the cycle of the counter read, counted from the call.
#[derive(Debug, Clone, Copy)]
pub(super) struct Spin {
    pass: u64,
    sample: u64,
    counter: u16,
    /// First of four steady bytes, low byte first. The word is the overflow count.
    overflow: u16,
    /// Low byte of the saved start. Four registers, low byte first.
    start: u8,
    /// Low byte of the four-register `ms != 0` guard before the call, when the branch back lands
    /// on that guard instead of on the call. Four registers, low byte first.
    guard: Option<u8>,
    limit: u32,
    shifts: u32,
    flag: u16,
    flag_bit: u8,
    /// Register the body adds as zero. It has to read as zero.
    zero: u8,
    /// Low byte of the value the body returns. The body also writes the two registers above it.
    ret: u8,
    /// Register the body saves `SREG` in.
    saved: u8,
    /// Register the counter byte is read into.
    count: u8,
    /// Register that counts the shifts down to zero.
    shift_reg: u8,
}

impl Core {
    /// At the [`Op::SpinCall`] of the program's spin `index`, skips the passes that still
    /// branch and end before `bound`.
    #[cold]
    #[inline(never)]
    pub(super) fn skip_spin<B: Bus>(&mut self, bus: &B, bound: u64, index: u16) {
        if self.cycles >= bound {
            return;
        }
        let Some(&spin) = self.spins.get(usize::from(index)) else {
            return;
        };
        if self.reg(spin.zero) != 0 {
            return;
        }
        if let Some(guard) = spin.guard
            && self.word_at(guard) == 0
        {
            return;
        }
        // A skipped call stores its return address. Skip only when the stack already holds it,
        // which it does once a pass has run since the last interrupt. Then the skip leaves every
        // byte of data space alone.
        let back = self.pc.wrapping_add(2);
        if !bus.store_idle(self, self.sp, back as u8)
            || !bus.store_idle(self, self.sp.wrapping_sub(1), (back >> 8) as u8)
        {
            return;
        }
        let Some(overflow) = self.overflow_word(bus, spin.overflow) else {
            return;
        };
        if !bus.steady(spin.flag) || bus.peek(self, spin.flag) & (1 << spin.flag_bit) != 0 {
            return;
        }
        let room = (bound - 1 - self.cycles) / spin.pass;
        if room == 0 {
            return;
        }
        let start = self.word_at(spin.start);
        let Some(k) = self.spin_skips(bus, &spin, room, start, overflow) else {
            return;
        };
        if k == 0 {
            return;
        }
        // Every register a pass writes is rewritten by the next pass. Only the flags carry over,
        // into the next pass's saved status. So the last two passes give the state exactly.
        let first = k.saturating_sub(2);
        let mut counts = [0u8; 2];
        for (slot, n) in counts.iter_mut().zip(first..k) {
            let Some(count) = bus.projected_at(spin.counter, self.sample_cycle(&spin, n)) else {
                return;
            };
            *slot = count;
        }
        let (call, cycles) = (self.pc, self.cycles);
        for &count in &counts[..(k - first) as usize] {
            self.run_spin_pass(&spin, call, count, overflow);
        }
        self.pc = call;
        self.cycles = cycles.wrapping_add(k.wrapping_mul(spin.pass));
    }

    /// Leaves what one taken pass from `call` leaves, with `count` the counter byte it reads.
    /// The body's register writes are set here. The caller's subtract, compare, branch back, and
    /// any `ms != 0` guard run as ops, and they write every flag the body does not restore from
    /// the saved status.
    fn run_spin_pass(&mut self, spin: &Spin, call: u16, count: u8, overflow: u32) {
        let micros = (overflow << 8)
            .wrapping_add(u32::from(count))
            .wrapping_shl(spin.shifts);
        self.set_reg(spin.saved, self.sreg);
        self.set_reg(spin.count, count);
        self.set_reg(spin.shift_reg, 0);
        for byte in 0..4u8 {
            self.set_reg(spin.ret + byte, (micros >> (8 * u32::from(byte))) as u8);
        }
        self.set_reg(spin.ret + 4, (overflow >> 8) as u8);
        self.set_reg(spin.ret + 5, (overflow >> 16) as u8);
        self.pc = self.next_word(call, 2);
        let tail = if spin.guard.is_some() { 14 } else { 9 };
        for _ in 0..tail {
            let op = self.op(self.pc);
            self.execute_free(self.pc, op);
        }
        debug_assert_eq!(self.pc, call, "a skipped pass branches back to the call");
    }

    fn sample_cycle(&self, spin: &Spin, n: u64) -> u64 {
        self.cycles
            .wrapping_add(spin.sample)
            .wrapping_add(n.wrapping_mul(spin.pass))
    }

    /// `Some(k)` passes still compare below the limit and end before the bound. `None` when a
    /// counter read on one of those passes is not pure, so none of them are skipped.
    ///
    /// The bisection needs the passes that branch to come first. Between two events the counter
    /// moves one way, and the callee only matches when a whole counter range shifted and added to
    /// the limit stays under 2^32. So once the first pass is below the limit, the difference moves
    /// one way from there without wrapping, and it crosses the limit at most once.
    fn spin_skips<B: Bus>(
        &self,
        bus: &B,
        spin: &Spin,
        room: u64,
        start: u32,
        overflow: u32,
    ) -> Option<u64> {
        if !self.spin_below(bus, spin, 0, start, overflow)? {
            return Some(0);
        }
        let mut lo = 1u64;
        let mut hi = room;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            if self.spin_below(bus, spin, mid, start, overflow)? {
                lo = mid + 1;
            } else {
                hi = mid;
            }
        }
        Some(lo)
    }

    /// The compare at pass `n` still branches. `None` when the counter read is not pure.
    fn spin_below<B: Bus>(
        &self,
        bus: &B,
        spin: &Spin,
        n: u64,
        start: u32,
        overflow: u32,
    ) -> Option<bool> {
        let count = bus.projected_at(spin.counter, self.sample_cycle(spin, n))?;
        let micros = (overflow << 8)
            .wrapping_add(u32::from(count))
            .wrapping_shl(spin.shifts);
        Some(micros.wrapping_sub(start) < spin.limit)
    }

    fn overflow_word<B: Bus>(&self, bus: &B, addr: u16) -> Option<u32> {
        let mut word = 0u32;
        for byte in 0..4u16 {
            let at = addr.wrapping_add(byte);
            if !bus.steady(at) {
                return None;
            }
            word |= u32::from(bus.peek(self, at)) << (8 * u32::from(byte));
        }
        Some(word)
    }

    fn word_at(&self, lo: u8) -> u32 {
        (0..4u8).fold(0u32, |word, byte| {
            word | (u32::from(self.reg(lo + byte)) << (8 * u32::from(byte)))
        })
    }

    fn next_word(&self, pc: u16, words: u16) -> u16 {
        pc.wrapping_add(words) & self.pc_mask
    }
}

/// The decoded table, read while the image loads.
struct Code<'a> {
    ops: &'a [Op],
    pc_mask: u16,
}

/// Replaces each `CALL` that a spin repeats with an [`Op::SpinCall`]. Returns the spins, in the
/// order their calls index them.
pub(super) fn mark(ops: &mut [Op], pc_mask: u16) -> Vec<Spin> {
    let mut spins = Vec::new();
    for at in 0..ops.len() {
        let Op::Call(to) = ops[at] else {
            continue;
        };
        let code = Code { ops, pc_mask };
        if let Some(spin) = code.spin(at as u16, to)
            && let Ok(index) = u16::try_from(spins.len())
        {
            ops[at] = Op::SpinCall { to, spin: index };
            spins.push(spin);
        }
    }
    spins
}

/// What the caller side of a spin tells the callee matcher.
struct Caller {
    start: u8,
    guard: Option<u8>,
    zero: u8,
    ret: u8,
    limit: u32,
}

impl Code<'_> {
    fn op(&self, pc: u16) -> Op {
        self.ops.get(usize::from(pc)).copied().unwrap_or(Op::Nop)
    }

    fn next_word(&self, pc: u16, words: u16) -> u16 {
        pc.wrapping_add(words) & self.pc_mask
    }

    /// The three words after `pc` hold `byte(1)` to `byte(3)`, the carry ops of a four-byte
    /// subtract or add.
    fn carries(&self, pc: u16, byte: impl Fn(u8) -> Op) -> bool {
        (1..4u8).all(|i| self.op(self.next_word(pc, u16::from(i))) == byte(i))
    }

    /// The spin that the `CALL` at `call` to `dest` repeats. The caller subtracts the start from
    /// the return, compares it with the limit, and branches back while it is below: either straight
    /// to `call`, or to the five-word `ms != 0` guard (`cp`, three `cpc`, `breq`) that avr-gcc
    /// emits right before `call` in an out-of-line `delay(unsigned long)`.
    fn spin(&self, call: u16, dest: u16) -> Option<Spin> {
        let mut pc = self.next_word(call, 2);
        let Op::Sub(d0, s0) = self.op(pc) else {
            return None;
        };
        if d0 > 28 || s0 > 28 || !self.carries(pc, |i| Op::Sbc(d0 + i, s0 + i)) {
            return None;
        }
        pc = self.next_word(pc, 4);
        let Op::Cpi(d, lo) = self.op(pc) else {
            return None;
        };
        if d != d0 {
            return None;
        }
        pc = self.next_word(pc, 1);
        let Op::Sbci(d, hi) = self.op(pc) else {
            return None;
        };
        if d != d0 + 1 {
            return None;
        }
        pc = self.next_word(pc, 1);
        let Op::Cpc(d, zero) = self.op(pc) else {
            return None;
        };
        if d != d0 + 2 {
            return None;
        }
        pc = self.next_word(pc, 1);
        let Op::Cpc(d, zero2) = self.op(pc) else {
            return None;
        };
        if d != d0 + 3 || zero2 != zero {
            return None;
        }
        pc = self.next_word(pc, 1);
        let Op::Brbs { s: 0, to } = self.op(pc) else {
            return None;
        };
        let guard = if to == call {
            None
        } else if self.next_word(to, 5) == call {
            Some(self.guard(to, zero)?)
        } else {
            return None;
        };
        let caller = Caller {
            start: s0,
            guard,
            zero,
            ret: d0,
            limit: u32::from(lo) | (u32::from(hi) << 8),
        };
        self.callee(dest, caller)
    }

    /// The five-word `ms != 0` guard before `call`: `cp m0, zero`, three `cpc m0+i, zero`, and
    /// `breq`. Returns `m0`.
    fn guard(&self, head: u16, zero: u8) -> Option<u8> {
        let Op::Cp(m0, z0) = self.op(head) else {
            return None;
        };
        if m0 > 28 || z0 != zero || !self.carries(head, |i| Op::Cpc(m0 + i, zero)) {
            return None;
        }
        let Op::Brbs { s: 1, .. } = self.op(self.next_word(head, 4)) else {
            return None;
        };
        Some(m0)
    }

    /// The call target. `caller.ret` is the low byte of the value it returns. The clear-flag path
    /// is `IN`, `CLI`, four loads, the counter `IN`, a skip that falls into a jump, then the
    /// multiply. A set flag takes another path, and the caller skips nothing then.
    fn callee(&self, dest: u16, caller: Caller) -> Option<Spin> {
        let (d0, zero) = (caller.ret, caller.zero);
        let mut pc = dest & self.pc_mask;
        // The call is 4. The eight subtracts, the taken branch back, and any guard are added after
        // the body.
        let mut cycles = 4u64;
        let Op::In {
            d: saved,
            addr: sreg,
        } = self.op(pc)
        else {
            return None;
        };
        pc = self.next_word(pc, 1);
        cycles += 1;
        if self.op(pc) != Op::Bclr(7) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        let Op::Lds {
            d: v0,
            addr: overflow,
        } = self.op(pc)
        else {
            return None;
        };
        if v0 > 28 || overflow.checked_add(3).is_none() {
            return None;
        }
        pc = self.next_word(pc, 2);
        cycles += 2;
        for i in 1..4u8 {
            let Op::Lds { d, addr } = self.op(pc) else {
                return None;
            };
            if d != v0 + i || addr != overflow + u16::from(i) {
                return None;
            }
            pc = self.next_word(pc, 2);
            cycles += 2;
        }
        let sample = cycles;
        let Op::In {
            d: count,
            addr: counter,
        } = self.op(pc)
        else {
            return None;
        };
        pc = self.next_word(pc, 1);
        cycles += 1;
        let Op::Sbis { addr: flag, b, .. } = self.op(pc) else {
            return None;
        };
        pc = self.next_word(pc, 1);
        cycles += 1;
        let Op::Rjmp(epilogue) = self.op(pc) else {
            return None;
        };
        pc = epilogue & self.pc_mask;
        cycles += 2;
        if self.op(pc)
            != (Op::Out {
                r: saved,
                addr: sreg,
            })
        {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        if self.op(pc) != Op::Mov(v0 + 3, v0 + 2) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        if self.op(pc) != Op::Mov(v0 + 2, v0 + 1) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        if self.op(pc) != Op::Mov(v0 + 1, v0) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        if self.op(pc) != Op::Eor(v0, v0) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        // The low half of the return is the shifted overflow. Its high half is `v0:v0+1`.
        if v0 != d0 + 2 || self.op(pc) != Op::Movw(d0, v0) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        if self.op(pc) != Op::Movw(v0, v0 + 2) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        if self.op(pc) != Op::Add(d0, count) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        for i in 1..4u8 {
            if self.op(pc) != Op::Adc(d0 + i, zero) {
                return None;
            }
            pc = self.next_word(pc, 1);
            cycles += 1;
        }
        let Op::Ldi(shift_reg, shifts) = self.op(pc) else {
            return None;
        };
        if !(1..32).contains(&shifts) {
            return None;
        }
        pc = self.next_word(pc, 1);
        cycles += 1;
        let loop_at = pc;
        if self.op(pc) != Op::Add(d0, d0) || !self.carries(pc, |i| Op::Adc(d0 + i, d0 + i)) {
            return None;
        }
        pc = self.next_word(pc, 4);
        if self.op(pc) != Op::Dec(shift_reg) {
            return None;
        }
        pc = self.next_word(pc, 1);
        let Op::Brbc { s: 1, to } = self.op(pc) else {
            return None;
        };
        if to != loop_at {
            return None;
        }
        pc = self.next_word(pc, 1);
        if self.op(pc) != Op::Ret {
            return None;
        }
        // A taken pass is four adds, the decrement and a taken branch (7). The last branch
        // falls through (6), and `RET` is 4. The compare after the return is 8, plus the taken
        // branch back (2), plus the five-cycle guard (`cp`, three `cpc`, not-taken `breq`) when
        // the branch lands on it.
        cycles +=
            u64::from(shifts - 1) * 7 + 6 + 4 + 10 + if caller.guard.is_some() { 5 } else { 0 };
        // Every counter byte, shifted, plus the limit fits in 32 bits, so the difference moves
        // one way between two events. See `spin_skips`.
        if (255u64 << shifts) + u64::from(caller.limit) >= 1 << 32 {
            return None;
        }
        if cycles <= sample || !distinct(&caller, saved, count, shift_reg) {
            return None;
        }
        Some(Spin {
            pass: cycles,
            sample,
            counter,
            overflow,
            start: caller.start,
            guard: caller.guard,
            limit: caller.limit,
            shifts: u32::from(shifts),
            flag,
            flag_bit: b,
            zero,
            ret: d0,
            saved,
            count,
            shift_reg,
        })
    }
}

/// The registers the body writes are `saved`, `count`, `shift_reg` and the six from `ret` up.
/// They have to be distinct, so each ends a pass holding the value a skip sets, and none of them
/// may be the start, the guard, or the zero register, which a pass only reads.
fn distinct(caller: &Caller, saved: u8, count: u8, shift_reg: u8) -> bool {
    let bit = |reg: u8| 1u32 << reg;
    let span = |lo: u8, n: u8| (lo..lo + n).fold(0u32, |mask, reg| mask | bit(reg));
    let written = [bit(saved), bit(count), bit(shift_reg), span(caller.ret, 6)];
    let all = written.iter().fold(0u32, |mask, w| mask | w);
    let read = span(caller.start, 4) | bit(caller.zero) | caller.guard.map_or(0, |m0| span(m0, 4));
    all.count_ones() == 9 && all & read == 0
}

#[cfg(test)]
mod tests {
    use super::super::decode;
    use super::*;

    const PC_MASK: u16 = 0x3FFF;
    const SREG_ADDR: u16 = 0x005F;
    const SPL_ADDR: u16 = 0x005D;
    const SPH_ADDR: u16 = 0x005E;
    const COUNTER_IO: u16 = 0x26;
    const COUNTER_ADDR: u16 = 0x0020 + COUNTER_IO;
    const OVERFLOW_ADDR: u16 = 0x0162;

    /// Synthetic bus with a linear projected counter (`(cycle / 64) as u8`) and flat data space.
    struct SpinBus {
        ram: [u8; 0x0900],
    }

    impl SpinBus {
        fn new() -> Self {
            Self { ram: [0; 0x0900] }
        }

        fn counter_at(cycle: u64) -> u8 {
            ((cycle / 64) & 0xFF) as u8
        }

        fn read(&self, core: &Core, addr: u16) -> u8 {
            match addr {
                0x0000..=0x001F => core.reg(addr as u8),
                SPL_ADDR => core.sp() as u8,
                SPH_ADDR => (core.sp() >> 8) as u8,
                SREG_ADDR => core.sreg(),
                COUNTER_ADDR => Self::counter_at(core.cycles()),
                _ => self.ram.get(usize::from(addr)).copied().unwrap_or(0),
            }
        }
    }

    impl Bus for SpinBus {
        fn load(&mut self, core: &Core, addr: u16) -> u8 {
            self.read(core, addr)
        }

        fn store(&mut self, core: &mut Core, addr: u16, value: u8, _cycles: u64) {
            match addr {
                0x0000..=0x001F => core.set_reg(addr as u8, value),
                SPL_ADDR => core.set_sp_lo(value),
                SPH_ADDR => core.set_sp_hi(value),
                SREG_ADDR => core.set_sreg(value),
                _ => {
                    if let Some(slot) = self.ram.get_mut(usize::from(addr)) {
                        *slot = value;
                    }
                }
            }
        }

        fn peek(&self, core: &Core, addr: u16) -> u8 {
            self.read(core, addr)
        }

        fn steady(&self, addr: u16) -> bool {
            addr != COUNTER_ADDR
        }

        fn projected_at(&self, addr: u16, cycle: u64) -> Option<u8> {
            (addr == COUNTER_ADDR).then(|| Self::counter_at(cycle))
        }

        fn store_idle(&self, core: &Core, addr: u16, value: u8) -> bool {
            self.read(core, addr) == value
        }

        fn write_bit(&mut self, _core: &mut Core, _addr: u16, _bit: u8, _set: bool) {}
        fn sleep(&mut self) -> bool {
            false
        }
        fn watchdog_reset_timer(&mut self) {}
        fn take_stall(&mut self) -> u8 {
            0
        }
    }

    /// Encodes Arduino AVR core 1.8.6 / avr-gcc 7.3.0 `micros()` at word `0x0000`, followed by
    /// `delay()`'s inner loop at `loop_at`, either with or without the five-word `ms != 0` guard.
    fn delay_image(guarded: bool) -> (Vec<u16>, u16) {
        // Exact words emitted by avr-gcc 7.3.0-atmel3.6.1-arduino7 for `micros()` at 0x0000.
        let mut words: Vec<u16> = vec![
            0xB73F, // 0x00: in r19, 0x3f
            0x94F8, // 0x01: cli
            0x9180,
            OVERFLOW_ADDR, // 0x02: lds r24, overflow+0
            0x9190,
            OVERFLOW_ADDR + 1, // 0x04: lds r25, overflow+1
            0x91A0,
            OVERFLOW_ADDR + 2, // 0x06: lds r26, overflow+2
            0x91B0,
            OVERFLOW_ADDR + 3, // 0x08: lds r27, overflow+3
            0xB526,            // 0x0a: in r18, 0x26
            0x9BA8,            // 0x0b: sbis 0x15, 0
            0xC005,            // 0x0c: rjmp +5 (to 0x12)
            0x3F2F,            // 0x0d: cpi r18, 0xff
            0xF019,            // 0x0e: breq +3 (to 0x12)
            0x9601,            // 0x0f: adiw r24, 1
            0x1DA1,            // 0x10: adc r26, r1
            0x1DB1,            // 0x11: adc r27, r1
            0xBF3F,            // 0x12: out 0x3f, r19
            0x2FBA,            // 0x13: mov r27, r26
            0x2FA9,            // 0x14: mov r26, r25
            0x2F98,            // 0x15: mov r25, r24
            0x2788,            // 0x16: eor r24, r24
            0x01BC,            // 0x17: movw r22, r24
            0x01CD,            // 0x18: movw r24, r26
            0x0F62,            // 0x19: add r22, r18
            0x1D71,            // 0x1a: adc r23, r1
            0x1D81,            // 0x1b: adc r24, r1
            0x1D91,            // 0x1c: adc r25, r1
            0xE042,            // 0x1d: ldi r20, 2
            0x0F66,            // 0x1e: add r22, r22
            0x1F77,            // 0x1f: adc r23, r23
            0x1F88,            // 0x20: adc r24, r24
            0x1F99,            // 0x21: adc r25, r25
            0x954A,            // 0x22: dec r20
            0xF7D1,            // 0x23: brne -6 (to 0x1e)
            0x9508,            // 0x24: ret
        ];
        if guarded {
            // 0x25..0x29: `ms != 0` guard (`cp r12, r1; cpc r13..15, r1; breq +15`)
            words.extend_from_slice(&[
                0x14C1, // 0x25: cp r12, r1
                0x04D1, // 0x26: cpc r13, r1
                0x04E1, // 0x27: cpc r14, r1
                0x04F1, // 0x28: cpc r15, r1
                0xF079, // 0x29: breq +15 (past the spin)
            ]);
        }
        let call = words.len() as u16;
        // `brcs` jumps back 11 words (to `call`) or 16 words (to `call - 5`).
        let brcs = if guarded { 0xF380 } else { 0xF3A8 };
        words.extend_from_slice(&[
            0x940E, 0x0000, // call 0x0000
            0x1968, // sub r22, r8
            0x0979, // sbc r23, r9
            0x098A, // sbc r24, r10
            0x099B, // sbc r25, r11
            0x3E68, // cpi r22, 0xe8
            0x4073, // sbci r23, 0x03
            0x0581, // cpc r24, r1
            0x0591, // cpc r25, r1
            brcs,   // brcs call or call-5
            0x0000, // nop (exit target)
        ]);
        (words, call)
    }

    fn spin_for(words: &[u16]) -> Vec<Spin> {
        let mut ops = decode::table(words, PC_MASK);
        mark(&mut ops, PC_MASK)
    }

    #[test]
    fn recognizes_guarded_shape_with_exact_five_extra_cycles() {
        let (unguarded, _) = delay_image(false);
        let (guarded, _) = delay_image(true);
        let [plain] = spin_for(&unguarded).try_into().unwrap();
        let [out_of_line] = spin_for(&guarded).try_into().unwrap();
        assert_eq!(plain.guard, None);
        assert_eq!(out_of_line.guard, Some(12));
        assert_eq!(out_of_line.sample, plain.sample);
        assert_eq!(out_of_line.pass, plain.pass + 5);
    }

    #[test]
    fn rejects_near_miss_guards() {
        let (base, call) = delay_image(true);
        let head = usize::from(call) - 5;
        let brcs = usize::from(call) + 10;

        // Wrong branch offset (lands 4 words before call, inside the guard).
        let mut bad_offset = base.clone();
        bad_offset[brcs] = 0xF388; // brcs .-30 (head + 1)
        assert!(spin_for(&bad_offset).is_empty());

        // Non-cp first instruction (`sub r12, r1` instead of `cp r12, r1`).
        let mut bad_cp = base.clone();
        bad_cp[head] = 0x18C1;
        assert!(spin_for(&bad_cp).is_empty());

        // Wrong zero register in `cp r12, r2`.
        let mut bad_zero = base.clone();
        bad_zero[head] = 0x14C2;
        assert!(spin_for(&bad_zero).is_empty());

        // Non-consecutive register in second `cpc r14, r1` instead of `cpc r13, r1`.
        let mut bad_reg = base.clone();
        bad_reg[head + 1] = 0x04E1;
        assert!(spin_for(&bad_reg).is_empty());

        // `brne` instead of `breq`.
        let mut bad_branch = base.clone();
        bad_branch[head + 4] = 0xF479;
        assert!(spin_for(&bad_branch).is_empty());

        // Guard registers overlapping written `r22..r25` (`cp r22, r1; cpc r23..25, r1`).
        let mut overlapping = base.clone();
        overlapping[head] = 0x1561;
        overlapping[head + 1] = 0x0571;
        overlapping[head + 2] = 0x0581;
        overlapping[head + 3] = 0x0591;
        assert!(spin_for(&overlapping).is_empty());
    }

    #[test]
    fn guarded_skip_matches_stepping_and_respects_zero_guard() {
        let (words, call) = delay_image(true);
        let [spin] = spin_for(&words).try_into().unwrap();
        let back = call + 2;

        // `ms == 0` must not skip even when PC sits at `call`.
        let mut zero_ms = Core::new(0x08FF, PC_MASK);
        zero_ms.load_words(&words);
        zero_ms.pc = call;
        zero_ms.set_sreg(0x80);
        let mut bus = SpinBus::new();
        bus.ram[0x08FF] = back as u8;
        bus.ram[0x08FE] = (back >> 8) as u8;
        zero_ms.skip_spin_at(&bus, 10_000);
        assert_eq!(zero_ms.cycles(), 0, "ms == 0 must skip nothing");

        // Compare `skip_spin_at` against stepping for 1, 2, and 20 skipped passes.
        for passes in [1u64, 2, 20] {
            let bound = passes * spin.pass + 1;
            let mut skipped = Core::new(0x08FF, PC_MASK);
            skipped.load_words(&words);
            skipped.pc = call;
            skipped.set_sreg(0xC5); // I, T, N, C set
            skipped.set_reg(12, 5); // ms = 5 != 0
            let mut bus_skip = SpinBus::new();
            bus_skip.ram[0x08FF] = back as u8;
            bus_skip.ram[0x08FE] = (back >> 8) as u8;

            let mut stepped = skipped.clone();
            let mut bus_step = SpinBus::new();
            bus_step.ram[0x08FF] = back as u8;
            bus_step.ram[0x08FE] = (back >> 8) as u8;

            skipped.skip_spin_at(&bus_skip, bound);
            assert_eq!(
                skipped.cycles(),
                passes * spin.pass,
                "skipped {passes} passes"
            );

            while stepped.cycles() < skipped.cycles() {
                stepped.step(&mut bus_step);
            }
            assert_eq!(skipped.cycles(), stepped.cycles(), "passes={passes} cycles");
            assert_eq!(skipped.pc(), stepped.pc(), "passes={passes} pc");
            assert_eq!(skipped.sreg(), stepped.sreg(), "passes={passes} sreg");
            assert_eq!(skipped.r, stepped.r, "passes={passes} regs");
        }
    }
}
