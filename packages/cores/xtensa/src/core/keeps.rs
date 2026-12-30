//! Which bits of a loaded word the instructions after it use.
//!
//! A chip with 32 pins in one register loads all of them to read one, then shifts or masks the
//! word. This looks ahead at the instructions after the load on the current window's registers.

use super::Core;
use crate::bus::{Bus, Width};
use crate::config::Config;
use crate::decode::{Decoded, Op};
use crate::special::Sr;

/// How many instructions it looks ahead. `gpio_get_level` masks within a dozen.
const LOOK_AHEAD: usize = 32;

fn shift_mask(x: u32, s: i8) -> u32 {
    match s {
        ..=-32 | 32.. => 0,
        0.. => x << s,
        _ => x >> -s,
    }
}

/// Bits of the loaded word a register holds: bit `i` comes from word bit `i + shift` when
/// `0 <= i + shift < 32` and `(mask >> (i + shift)) & 1 != 0`.
#[derive(Clone, Copy)]
struct Track {
    mask: u32,
    shift: i8,
}

impl Track {
    fn shifted(self, shift: i8) -> Option<Self> {
        let mask = self.mask & shift_mask(u32::MAX, shift);
        (mask != 0).then_some(Self { mask, shift })
    }

    fn masked(self, reg: u32) -> Option<Self> {
        let mask = self.mask & shift_mask(reg, self.shift);
        (mask != 0).then_some(Self { mask, ..self })
    }
}

impl<C: Config> Core<C> {
    #[inline(always)]
    pub(super) fn note_load<B: Bus>(
        &self,
        bus: &mut B,
        addr: u32,
        width: Width,
        sign_ext: bool,
        dst: u32,
        next_pc: u32,
    ) {
        if bus.tracks_load(addr) {
            let kept = if sign_ext || (width == Width::Word && !addr.is_multiple_of(4)) {
                u32::MAX
            } else {
                self.keeps(bus, addr, width, dst, next_pc)
            };
            bus.note_kept(self.cycle, addr, kept);
        }
    }

    /// Which bits of the aligned word containing `addr` (already loaded into `dst`) the
    /// instructions from `pc` onward use. Returns `u32::MAX` when any bit may escape.
    #[cold]
    #[inline(never)]
    pub(super) fn keeps<B: Bus>(
        &self,
        bus: &B,
        addr: u32,
        width: Width,
        dst: u32,
        mut pc: u32,
    ) -> u32 {
        let shift = ((addr & 3) * 8) as i8;
        let mask = match width {
            Width::Byte => 0xffu32 << shift,
            Width::Half => 0xffffu32 << shift,
            Width::Word => u32::MAX,
        };
        let mut val: [Option<u32>; 16] = std::array::from_fn(|r| Some(self.a(r as u32)));
        let mut taint = [None; 16];
        taint[dst as usize] = Some(Track { mask, shift });
        let mut sar = Some(self.sr[Sr::Sar as usize]);
        let mut spill: Option<(u32, Option<u32>, Track)> = None;
        let mut used = 0u32;

        for _ in 0..LOOK_AHEAD {
            if used == u32::MAX || (taint.iter().all(Option::is_none) && spill.is_none()) {
                break;
            }
            let Some(w0) = bus.peek_word(pc & !3) else {
                break;
            };
            let w1 = if pc & 3 != 0 {
                bus.peek_word((pc + 4) & !3).unwrap_or(0)
            } else {
                0
            };
            let bytes = (u64::from(w0) | (u64::from(w1) << 32)).to_le_bytes();
            let Some(Decoded::Insn(insn)) = C::decode(&bytes[(pc & 3) as usize..], pc) else {
                break;
            };
            let f = &insn.fields;
            let (d, s, t) = (f[0] as usize, f[1] as usize, f[2] as usize);
            let mut next = pc.wrapping_add(u32::from(insn.len));
            match insn.op {
                Op::MEMW | Op::NOP | Op::NOP_N => {}
                Op::J => next = f[0],
                Op::MOVI | Op::MOVI_N => (val[d], taint[d]) = (Some(f[1]), None),
                Op::MOV_N => (val[d], taint[d]) = (val[s], taint[s]),
                Op::OR if f[1] == f[2] => (val[d], taint[d]) = (val[s], taint[s]),
                Op::L32R => (val[d], taint[d]) = (bus.peek_word(f[1]), None),
                Op::AND => {
                    let out_t = match (taint[s], taint[t]) {
                        (None, None) => None,
                        (Some(tr), None) if let Some(m) = val[t] => tr.masked(m),
                        (None, Some(tr)) if let Some(m) = val[s] => tr.masked(m),
                        _ => return u32::MAX,
                    };
                    (val[d], taint[d]) = (val[s].zip(val[t]).map(|(a, b)| a & b), out_t);
                }
                Op::EXTUI => {
                    let m = (1u32 << f[3]) - 1;
                    let out_t = taint[s]
                        .and_then(|tr| tr.shifted(tr.shift.saturating_add(f[2] as i8)))
                        .and_then(|tr| tr.masked(m));
                    (val[d], taint[d]) = (val[s].map(|v| (v >> f[2]) & m), out_t);
                }
                Op::SLLI | Op::SRLI | Op::SRAI | Op::SLL | Op::SRL | Op::SRA => {
                    let sa = match insn.op {
                        Op::SLL => sar.map(|v| 32u32.saturating_sub(v)),
                        Op::SRL | Op::SRA => sar,
                        _ => Some(f[2]),
                    };
                    let Some(sa) = sa else {
                        if taint[s].is_some() {
                            return u32::MAX;
                        }
                        (val[d], taint[d]) = (None, None);
                        pc = next;
                        continue;
                    };
                    let left = matches!(insn.op, Op::SLLI | Op::SLL);
                    let arith = matches!(insn.op, Op::SRAI | Op::SRA);
                    taint[d] = taint[s].and_then(|tr| {
                        let sign = tr.shift <= 0 && (tr.mask >> (31 + tr.shift)) & 1 != 0;
                        if arith && sa > 0 && sign {
                            used |= tr.mask;
                            None
                        } else if sa >= 32 {
                            None
                        } else {
                            let s = if left {
                                tr.shift.saturating_sub(sa as i8)
                            } else {
                                tr.shift.saturating_add(sa as i8)
                            };
                            tr.shifted(s)
                        }
                    });
                    val[d] = val[s].map(|v| match insn.op {
                        Op::SLLI => v.checked_shl(sa).unwrap_or(0),
                        Op::SLL => ((u64::from(v) << 32) >> sar.unwrap_or(0)) as u32,
                        Op::SRLI | Op::SRL => (u64::from(v) >> sa) as u32,
                        _ => (i64::from(v as i32) >> sa) as u32,
                    });
                }
                Op::SSR | Op::SSL => {
                    if let Some(tr) = taint[d] {
                        used |= tr.mask;
                    }
                    sar = val[d].map(|v| {
                        if insn.op == Op::SSR {
                            v & 31
                        } else {
                            32 - (v & 31)
                        }
                    });
                }
                Op::SSAI => sar = Some(f[0]),
                Op::S32I | Op::S32I_N => {
                    if taint[d].is_none() && spill.is_none() {
                        pc = next;
                        continue;
                    }
                    let Some(base) = val[s].filter(|_| taint[s].is_none()) else {
                        return u32::MAX;
                    };
                    let at = base.wrapping_add(f[2]);
                    match (taint[d], spill) {
                        (Some(_), Some((a, _, _))) if a != at => return u32::MAX,
                        (Some(tr), _) => spill = Some((at, val[d], tr)),
                        (None, Some((a, _, _))) if a == at => spill = None,
                        _ => {}
                    }
                }
                Op::L32I | Op::L32I_N => {
                    if let Some(tr) = taint[s] {
                        used |= tr.mask;
                    }
                    let at = val[s]
                        .filter(|_| taint[s].is_none())
                        .map(|b| b.wrapping_add(f[2]));
                    (val[d], taint[d]) = match (at, spill) {
                        (Some(at), Some((a, v, tr))) if a == at => (v, Some(tr)),
                        (Some(at), _) if at.is_multiple_of(4) => (bus.peek_word(at), None),
                        _ => (None, None),
                    };
                }
                Op::BBCI | Op::BBSI => {
                    let Some(v) = val[d] else { break };
                    if let Some(m) = taint[d].and_then(|tr| tr.masked(1u32 << f[1])) {
                        used |= m.mask;
                    }
                    if ((v >> f[1]) & 1 != 0) == (insn.op == Op::BBSI) {
                        next = f[2];
                    }
                }
                Op::RETW | Op::RETW_N => {
                    let inc = self.a(0) >> 30;
                    if inc == 0 {
                        break;
                    }
                    let keep_end = if inc == 3 { 4 } else { 6 };
                    for tr in taint[2..keep_end].iter().flatten() {
                        used |= tr.mask;
                    }
                    if let Some((a, _, tr)) = spill {
                        let caller = self.sr[Sr::WindowBase as usize].wrapping_sub(inc) & 15;
                        let popped = (self.sr[Sr::WindowStart as usize] >> caller) & 1 != 0
                            && (self.a(1)..self.ar[((caller * 4 + 1) & 63) as usize]).contains(&a);
                        if !popped {
                            used |= tr.mask;
                        }
                    }
                    return if used != 0 { used } else { u32::MAX };
                }
                _ => break,
            }
            pc = next;
        }

        for tr in taint.into_iter().flatten() {
            used |= tr.mask;
        }
        if let Some((_, _, tr)) = spill {
            used |= tr.mask;
        }
        if used != 0 { used } else { u32::MAX }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bus::{Cycle, Exit, Reset};
    use crate::config::Esp32s3;

    struct Mem {
        base: u32,
        bytes: Vec<u8>,
        tracked: u32,
        kept: Vec<u32>,
    }

    impl Bus for Mem {
        fn fetch(&mut self, _: Cycle, addr: u32) -> Result<u32, Exit> {
            self.peek_word(addr).ok_or(Exit::Stop)
        }
        fn load(&mut self, _: Cycle, addr: u32, _: Width) -> Result<u32, Exit> {
            if addr == self.tracked {
                return Ok(0);
            }
            self.peek_word(addr).ok_or(Exit::Stop)
        }
        fn store(&mut self, _: Cycle, _: u32, _: Width, _: u32) -> Result<(), Exit> {
            Ok(())
        }
        fn interrupts(&mut self, _: Cycle) -> u32 {
            0
        }
        fn next_event(&mut self, _: Cycle) -> Option<Cycle> {
            None
        }
        fn tracks_load(&self, addr: u32) -> bool {
            addr == self.tracked
        }
        fn note_kept(&mut self, _: Cycle, _: u32, kept: u32) {
            self.kept.push(kept);
        }
        fn peek_word(&self, addr: u32) -> Option<u32> {
            let off = addr.checked_sub(self.base)? as usize;
            let mut b = [0u8; 4];
            for (i, slot) in b.iter_mut().enumerate() {
                *slot = *self.bytes.get(off + i)?;
            }
            Some(u32::from_le_bytes(b))
        }
    }

    fn run_keeps(code: &[u8], pin: u32) -> u32 {
        let mut bytes = code.to_vec();
        bytes.resize((bytes.len() + 7) & !3, 0);
        let mut bus = Mem {
            base: 0x4000_0000,
            bytes,
            tracked: 0x6000_403c,
            kept: Vec::new(),
        };
        let mut core: Core<Esp32s3> = Core::new(Reset {
            pc: 0x4000_0000,
            vecbase: 0x4000_0000,
            prid: 0,
        });
        // Windowed callee frame (`call8` from wb=0 to wb=2): a0 holds callinc=2, a1=sp, caller sp=sp+32.
        core.sr[Sr::WindowBase as usize] = 2;
        core.sr[Sr::WindowStart as usize] = 0b101;
        core.ar[1] = 0x3fc0_0120;
        core.set_a(0, (2 << 30) | 0x0000_1000);
        core.set_a(1, 0x3fc0_0100);
        core.set_a(2, pin);
        core.set_a(8, 0x6000_4000);
        let _ = core.run_until(&mut bus, Cycle(1));
        assert_eq!(bus.kept.len(), 1);
        bus.kept[0]
    }

    #[test]
    fn gpio_get_level_low_bank_keeps_only_the_requested_pin() {
        // l32i.n a8, a8, 60; ssr a2; srl a2, a8; extui a2, a2, 0, 1; memw; retw.n
        let code: &[u8] = &[
            0x88, 0xf8, // l32i.n a8, a8, 60
            0x00, 0x02, 0x40, // ssr a2
            0x80, 0x20, 0x91, // srl a2, a8
            0x20, 0x20, 0x04, // extui a2, a2, 0, 1
            0xc0, 0x20, 0x00, // memw
            0x1d, 0xf0, // retw.n
        ];
        assert_eq!(run_keeps(code, 4), 1 << 4);
        assert_eq!(run_keeps(code, 25), 1 << 25);
    }

    #[test]
    fn gpio_get_level_high_bank_spilled_to_stack_keeps_only_the_requested_pin() {
        // l32i a9, a8, 60; s32i.n a9, a1, 12; l32i.n a8, a1, 12; extui a8, a8, 0, 8;
        // ssr a2; sra a2, a8; extui a2, a2, 0, 1; retw.n
        let code: &[u8] = &[
            0x92, 0x28, 0x0f, // l32i a9, a8, 60
            0x99, 0x31, // s32i.n a9, a1, 12
            0x88, 0x31, // l32i.n a8, a1, 12
            0x80, 0x80, 0x74, // extui a8, a8, 0, 8
            0x00, 0x02, 0x40, // ssr a2
            0x80, 0x20, 0xb1, // sra a2, a8
            0x20, 0x20, 0x04, // extui a2, a2, 0, 1
            0x1d, 0xf0, // retw.n
        ];
        assert_eq!(run_keeps(code, 0), 1 << 0);
        assert_eq!(run_keeps(code, 5), 1 << 5);
    }

    #[test]
    fn whole_register_return_keeps_every_bit() {
        // l32i.n a2, a8, 60; retw.n
        let code: &[u8] = &[
            0x28, 0xf8, // l32i.n a2, a8, 60
            0x1d, 0xf0, // retw.n
        ];
        assert_eq!(run_keeps(code, 4), u32::MAX);
    }
}
