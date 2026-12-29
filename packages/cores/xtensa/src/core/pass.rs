//! A pass of a loop that changes nothing, such as FreeRTOS's idle task or an Arduino sketch
//! with an empty `loop()`: calls that return, loads of flags no one has set, and a jump back.
//!
//! At the head of a loop, after its jump back, the core notes its registers and runs the next
//! pass op by op. It gives up at an op that could do more than change registers: a store, a
//! read of `CCOUNT`, or a load of anything but a word that holds. When the pass comes back to
//! the head with every register as it was, only the cycle has moved. The next pass then reads
//! the same words and takes the same cycles, and so does each one after it until the straight
//! run's bound, before which no line, timer or store can change anything. So the core skips
//! them, and runs the last part pass op by op.
//!
//! The ops of the pass run for real, so a look that gives up has cost no time in the run and
//! has nothing to undo. A loop whose looks fail is looked at less and less often, down to once
//! in 1024 passes, and the straight run asks nothing of its other ops.

use super::decodes::{Kept, Taken};
use super::{Core, Trap};
use crate::bus::{Bus, Cycle};
use crate::config::Config;
use crate::decode::{Insn, Op};

/// The most ops a look runs.
const MOST_OPS: usize = 256;
/// The fewest cycles before a straight run's bound at which a look is worth its cost.
const ROOM: u64 = 256;
/// The most looks that fail in a row, each of which doubles the passes until the next.
const MOST_MISSES: u8 = 10;

/// Whether `insn` at `pc` is a jump back a pass can end with.
pub(super) fn closes(insn: &Insn, pc: u32) -> bool {
    insn.op == Op::J && insn.fields[0] <= pc
}

/// When to look for a pass that changes nothing.
#[derive(Clone, Debug, Default)]
pub(super) struct Looks {
    /// The jumps back to let go by before the next look.
    rest: u16,
    /// The looks that failed since one found a pass.
    misses: u8,
}

/// Two cores that differ only in when they look next compare equal, since a look changes no
/// result.
impl PartialEq for Looks {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for Looks {}

impl Looks {
    /// Whether to look at the loop whose jump just went back.
    #[inline]
    pub(super) fn due(&mut self) -> bool {
        let due = self.rest == 0;
        self.rest = self.rest.saturating_sub(1);
        due
    }

    fn missed(&mut self) {
        self.misses = (self.misses + 1).min(MOST_MISSES);
        self.rest = 1 << self.misses;
    }
}

impl<C: Config> Core<C> {
    /// Whether `kept`'s op does the same in every pass that finds the registers as they are: it
    /// changes registers alone, from registers and from words that hold.
    fn repeats<B: Bus>(&self, bus: &B, kept: &Kept) -> bool {
        let f = &kept.insn.fields;
        match kept.insn.op {
            Op::L32R => bus.steady_word(self.cycle, f[1]),
            Op::L8UI | Op::L16UI | Op::L16SI | Op::L32I | Op::L32I_N => {
                // An unaligned load reads the next word too.
                let addr = self.a(f[1]).wrapping_add(f[2]);
                bus.steady_word(self.cycle, addr & !3)
                    && bus.steady_word(self.cycle, addr.wrapping_add(3) & !3)
            }
            Op::ADD
            | Op::ADD_N
            | Op::ADDX2
            | Op::ADDX4
            | Op::ADDX8
            | Op::SUB
            | Op::SUBX2
            | Op::SUBX4
            | Op::SUBX8
            | Op::ADDI
            | Op::ADDI_N
            | Op::ADDMI
            | Op::AND
            | Op::OR
            | Op::XOR
            | Op::NEG
            | Op::MOVI
            | Op::MOVI_N
            | Op::MOV_N
            | Op::MOVEQZ
            | Op::MOVNEZ
            | Op::MINU
            | Op::MAXU
            | Op::NSAU
            | Op::EXTUI
            | Op::SLLI
            | Op::SRLI
            | Op::SRAI
            | Op::SLL
            | Op::SRL
            | Op::SRA
            | Op::SRC
            | Op::SSR
            | Op::SSL
            | Op::SSA8L
            | Op::SSAI
            | Op::MULL
            | Op::MEMW
            | Op::NOP
            | Op::NOP_N
            | Op::BEQZ
            | Op::BEQZ_N
            | Op::BNEZ
            | Op::BNEZ_N
            | Op::BGEZ
            | Op::BLTZ
            | Op::BEQ
            | Op::BNE
            | Op::BGE
            | Op::BLT
            | Op::BGEU
            | Op::BLTU
            | Op::BANY
            | Op::BNONE
            | Op::BBCI
            | Op::BBSI
            | Op::BEQI
            | Op::BNEI
            | Op::BGEI
            | Op::BLTI
            | Op::BGEUI
            | Op::BLTUI
            | Op::J
            | Op::JX
            | Op::CALL0
            | Op::CALLX0
            | Op::RET
            | Op::RET_N
            | Op::CALL4
            | Op::CALL8
            | Op::CALL12
            | Op::CALLX4
            | Op::CALLX8
            | Op::CALLX12
            | Op::ENTRY
            | Op::RETW
            | Op::RETW_N => true,
            _ => false,
        }
    }

    /// At the head of a loop whose jump just went back, inside a straight run that ends at
    /// `bound`, runs one pass and skips each later one that starts all its ops before `bound`,
    /// as the module says. It leaves the core at the head, or, from a pass that changes
    /// something, before the op that does. Out of line and cold, as
    /// [`skip_spin`](Self::skip_spin) is.
    #[cold]
    #[inline(never)]
    pub(super) fn skip_passes<B: Bus>(
        &mut self,
        bus: &mut B,
        table: &Taken,
        bound: Cycle,
    ) -> Result<(), Trap> {
        if bound.0.saturating_sub(self.cycle.0) < ROOM {
            return Ok(());
        }
        let Some(version) = bus.code_version() else {
            return Ok(());
        };
        let (head, start, pace) = (self.pc, self.cycle, self.pace);
        let (ar, sr) = (self.ar, self.sr);
        for _ in 0..MOST_OPS {
            if self.cycle >= bound {
                return Ok(());
            }
            let Some(slot) = table.find(self.pc, version) else {
                break;
            };
            let kept = table.kept(slot);
            if !self.repeats(bus, kept) {
                break;
            }
            let last = self.cycle;
            bus.begin_step(last);
            let before = (last, self.refetch);
            if self.refetch && (self.pc & 3) + u32::from(kept.insn.len) > 4 {
                self.cycle.0 += 1;
            }
            self.refetch = false;
            if let Err(trap) = self.run(bus, kept) {
                self.looks.missed();
                self.hold::<B>(&trap, before);
                return Err(trap);
            }
            if self.pc != head || !self.refetch {
                continue;
            }
            if self.pace == pace && self.ar == ar && self.sr == sr {
                // The last op of each skipped pass starts before `bound`.
                let pass = self.cycle.0 - start.0;
                let skipped = (bound.0 - 1 - last.0) / pass * pass;
                if skipped > 0 {
                    bus.begin_step(Cycle(last.0 + skipped));
                    self.cycle.0 += skipped;
                }
                self.looks = Looks::default();
                return Ok(());
            }
            break;
        }
        self.looks.missed();
        Ok(())
    }
}
