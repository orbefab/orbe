//! The RSA accelerator: `X^Y mod M`, one Montgomery step of `X * Y mod M`, and `X * Y`, on
//! operands of 512 to 4096 bits in steps of 512.
//!
//! The memories and the sums are the S3's ([`rsa`]). The registers are this chip's own. A start
//! goes by a mode, which holds the operands' length in blocks of 512 bits less 1, and 8 more for a
//! plain product, whose length is the result's. A modular product is two Montgomery steps that
//! code starts one after the other, and IDF uses no other operation than these two, both of
//! `RSA_MULT_START_REG`. `RSA_INTERRUPT_REG` reads 1 once a calculation is done, which is also the
//! interrupt, and a store of 1 clears it.
//!
//! The block runs while its clock is on, its reset is clear and `DPORT_RSA_PD` is clear. It then
//! first writes 0 to its memories, and `RSA_CLEAN_REG` reads 1 once that is done. No source says
//! how long a calculation takes on this chip, so each takes the S3's estimate. What code leaves in
//! `X` and `Z` after an exponentiation is not modelled, since the manual says it is lost.
//!
//! IDF v5.5.5, `components/soc/esp32/include/soc/hwcrypto_reg.h` and
//! `components/hal/esp32/include/hal/mpi_ll.h`, and ESP32 TRM v5.9, chapter 15.

use super::blocks::Refused;
use crate::s3::Tick;
use crate::s3::rsa::{self, Op};

pub(crate) const BASE: u32 = 0x3ff0_2000;
/// `ETS_RSA_INTR_SOURCE`, IDF v5.5.5, `components/soc/esp32/include/soc/interrupts.h`.
pub(crate) const SOURCE: u32 = 51;

const M_DASH: u32 = 0x800;
const MODEXP_MODE: u32 = 0x804;
const MODEXP_START: u32 = 0x808;
const MULT_MODE: u32 = 0x80c;
const MULT_START: u32 = 0x810;
const INTERRUPT: u32 = 0x814;
const CLEAN: u32 = 0x818;

pub(crate) const PART: &str = "the RSA accelerator";

/// The words in a block of 512 bits, the step of an operand's length.
const STEP: usize = 16;

#[derive(Clone, Debug)]
pub(crate) struct Rsa {
    block: rsa::Rsa,
    exp_mode: u32,
    mult_mode: u32,
}

impl Default for Rsa {
    fn default() -> Rsa {
        Rsa {
            block: rsa::Rsa::new(),
            exp_mode: 0,
            mult_mode: 0,
        }
    }
}

/// Whether `offset` lies in a memory, where a store starts nothing.
pub(crate) fn in_memory(offset: u32) -> bool {
    offset < M_DASH
}

impl Rsa {
    /// Follows the block's clock, reset and power at `now`, with the ticks of one APB cycle.
    pub(crate) fn power(&mut self, now: Tick, apb_ticks: u64, runs: bool) {
        self.block.settle(now);
        self.block.sync_power(now, apb_ticks, runs);
    }

    /// Whether its interrupt stands at `now`.
    pub(crate) fn line(&mut self, now: Tick) -> bool {
        self.block.settle(now);
        self.block.done()
    }

    /// When the calculation that runs is done.
    pub(crate) fn next_event(&self) -> Option<Tick> {
        self.block.next_event()
    }

    pub(crate) fn read(&mut self, now: Tick, offset: u32) -> Option<u32> {
        self.block.settle(now);
        Some(match offset {
            M_DASH => *self.block.m_dash(),
            MODEXP_MODE => self.exp_mode,
            MULT_MODE => self.mult_mode,
            MODEXP_START | MULT_START => 0,
            INTERRUPT => self.block.done().into(),
            CLEAN => self.block.clean().into(),
            _ => return self.block.memory(offset),
        })
    }

    pub(crate) fn write(
        &mut self,
        now: Tick,
        apb_ticks: u64,
        offset: u32,
        value: u32,
    ) -> Option<Result<(), Refused>> {
        self.block.settle(now);
        let op = match offset {
            MODEXP_START if value & 1 != 0 => {
                let n = STEP * (self.exp_mode as usize + 1);
                (self.exp_mode < 8).then_some(Op::ModExp {
                    n,
                    top_bit: 32 * n - 1,
                    constant_time: true,
                })
            }
            MULT_START if value & 1 != 0 => match self.mult_mode as usize {
                mode @ 0..=7 => Some(Op::Montgomery {
                    n: STEP * (mode + 1),
                }),
                mode @ (9 | 11 | 13 | 15) => Some(Op::Mult {
                    n: STEP * (mode - 7) / 2,
                }),
                _ => None,
            },
            _ => {
                match offset {
                    M_DASH => *self.block.m_dash() = value,
                    MODEXP_MODE => self.exp_mode = value & 0x7,
                    MULT_MODE => self.mult_mode = value & 0xf,
                    INTERRUPT if value & 1 != 0 => self.block.clear(),
                    MODEXP_START | MULT_START | INTERRUPT | CLEAN => {}
                    _ => *self.block.memory_mut(offset)? = value,
                }
                return Some(Ok(()));
            }
        };
        let started = self.block.begin(now, apb_ticks, op);
        Some(started.map_err(|what| Refused::Setting(PART, what)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use orbe_crypto::rsa::{m_dash, r_squared_mod};

    const APB: u64 = 6;

    fn store(rsa: &mut Rsa, now: Tick, offset: u32, words: &[u32]) {
        for (offset, &word) in (offset..).step_by(4).zip(words) {
            assert_eq!(rsa.write(now, APB, offset, word), Some(Ok(())));
        }
    }

    /// Starts what `offset` starts and gives the first words of the result, once it is done.
    fn result(rsa: &mut Rsa, now: &mut Tick, offset: u32) -> [u32; 3] {
        store(rsa, *now, INTERRUPT, &[1]);
        store(rsa, *now, offset, &[1]);
        assert_eq!(rsa.read(*now, INTERRUPT), Some(0));
        *now = rsa.next_event().unwrap();
        assert!(rsa.line(*now));
        assert_eq!(rsa.read(*now, INTERRUPT), Some(1));
        [0x200, 0x204, 0x240].map(|word| rsa.read(*now, word).unwrap())
    }

    /// The three sums as IDF and the manual run them, on 512 bits.
    #[test]
    fn it_multiplies_and_raises_as_code_asks() {
        let mut rsa = Rsa::default();
        let mut now = Tick(0);
        rsa.power(now, APB, true);
        assert_eq!(rsa.read(now, CLEAN), Some(0));
        assert!(matches!(
            rsa.write(now, APB, MULT_START, 1),
            Some(Err(Refused::Setting(PART, "not_clean")))
        ));
        now = Tick(10_000);
        assert_eq!(rsa.read(now, CLEAN), Some(1));

        // 512 by 512 bits: mode 1024 / 512 - 1 + 8, and Y in the high half of Z.
        store(&mut rsa, now, 0x600, &[7]);
        store(&mut rsa, now, 0x240, &[11, 1]);
        store(&mut rsa, now, MULT_MODE, &[9]);
        assert_eq!(result(&mut rsa, &mut now, MULT_START), [77, 7, 0]);

        let mut m = [u32::MAX; STEP];
        m[0] = 0xffff_fff1;
        store(&mut rsa, now, 0x000, &m);
        store(&mut rsa, now, M_DASH, &[m_dash(m[0])]);
        store(&mut rsa, now, MULT_MODE, &[0]);
        store(&mut rsa, now, 0x200, &r_squared_mod(&m));
        store(&mut rsa, now, 0x600, &[6]);
        result(&mut rsa, &mut now, MULT_START);
        store(&mut rsa, now, 0x600, &[9]);
        assert_eq!(result(&mut rsa, &mut now, MULT_START)[..2], [54, 0]);

        store(&mut rsa, now, 0x200, &r_squared_mod(&m));
        store(&mut rsa, now, 0x600, &[3]);
        store(&mut rsa, now, 0x400, &[5]);
        store(&mut rsa, now, MODEXP_MODE, &[0]);
        assert_eq!(result(&mut rsa, &mut now, MODEXP_START)[..2], [243, 0]);

        store(&mut rsa, now, MULT_MODE, &[8]);
        assert!(matches!(
            rsa.write(now, APB, MULT_START, 1),
            Some(Err(Refused::Setting(PART, "length")))
        ));
        rsa.power(now, APB, false);
        rsa.power(now, APB, true);
        assert_eq!(rsa.read(now, 0x600), Some(0), "a reset clears the memories");
        assert_eq!(rsa.read(now, 0x81c), None);
    }
}
