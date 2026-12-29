//! Small Xtensa programs for the tests of both chips, op by op.

/// A program: literal words from `base`, then the code after them.
pub(crate) struct Program {
    pub(crate) base: u32,
    pub(crate) literals: Vec<u32>,
    pub(crate) code: Vec<u8>,
}

impl Program {
    pub(crate) fn at(base: u32, literals: &[u32]) -> Program {
        Program {
            base,
            literals: literals.to_vec(),
            code: Vec::new(),
        }
    }

    pub(crate) fn entry(&self) -> u32 {
        self.base + 4 * self.literals.len() as u32
    }

    pub(crate) fn pc(&self) -> u32 {
        self.entry() + self.code.len() as u32
    }

    /// The literals and the code, from `base`.
    pub(crate) fn image(&self) -> Vec<u8> {
        let mut image: Vec<u8> = self.literals.iter().flat_map(|w| w.to_le_bytes()).collect();
        image.extend(&self.code);
        image
    }

    pub(crate) fn l32r(&mut self, t: u8, literal: usize) -> &mut Program {
        let target = self.base + 4 * literal as u32;
        let imm = (target.wrapping_sub((self.pc() + 3) & !3) as i32 >> 2) as u16;
        self.code.extend([t << 4 | 1, imm as u8, (imm >> 8) as u8]);
        self
    }

    /// `s32i` with `r` 6, `l32i` with `r` 2.
    pub(crate) fn rri8(&mut self, r: u8, t: u8, s: u8, offset: u8) -> &mut Program {
        self.code.extend([t << 4 | 2, r << 4 | s, offset / 4]);
        self
    }

    pub(crate) fn movi(&mut self, t: u8, value: u8) -> &mut Program {
        self.code.extend([t << 4 | 2, 0xa0, value]);
        self
    }

    pub(crate) fn raw(&mut self, bytes: &[u8]) -> &mut Program {
        self.code.extend(bytes);
        self
    }

    pub(crate) fn wsr(&mut self, t: u8, sr: u8) -> &mut Program {
        self.raw(&[t << 4, sr, 0x13])
    }

    pub(crate) fn s32i(&mut self, t: u8, s: u8, offset: u8) -> &mut Program {
        self.rri8(6, t, s, offset)
    }

    pub(crate) fn l32i(&mut self, t: u8, s: u8, offset: u8) -> &mut Program {
        self.rri8(2, t, s, offset)
    }

    pub(crate) fn nop(&mut self) -> &mut Program {
        self.raw(&[0xf0, 0x20, 0x00])
    }

    pub(crate) fn rsync(&mut self) -> &mut Program {
        self.raw(&[0x10, 0x20, 0x00])
    }

    pub(crate) fn rsr(&mut self, t: u8, sr: u8) -> &mut Program {
        self.raw(&[t << 4, sr, 0x03])
    }

    pub(crate) fn addi(&mut self, t: u8, s: u8, imm: i8) -> &mut Program {
        self.raw(&[t << 4 | 2, 0xc0 | s, imm as u8])
    }

    /// `and ar, as, at`.
    pub(crate) fn and(&mut self, r: u8, s: u8, t: u8) -> &mut Program {
        self.raw(&[t << 4, r << 4 | s, 0x10])
    }

    /// `or ar, as, at`.
    pub(crate) fn or(&mut self, r: u8, s: u8, t: u8) -> &mut Program {
        self.raw(&[t << 4, r << 4 | s, 0x20])
    }

    /// `add ar, as, at`.
    pub(crate) fn add(&mut self, r: u8, s: u8, t: u8) -> &mut Program {
        self.raw(&[t << 4, r << 4 | s, 0x80])
    }

    /// `xor ar, as, at`.
    pub(crate) fn xor(&mut self, r: u8, s: u8, t: u8) -> &mut Program {
        self.raw(&[t << 4, r << 4 | s, 0x30])
    }

    pub(crate) fn l8ui(&mut self, t: u8, s: u8, offset: u8) -> &mut Program {
        self.raw(&[t << 4 | 2, s, offset])
    }

    pub(crate) fn s32c1i(&mut self, t: u8, s: u8, offset: u8) -> &mut Program {
        self.rri8(14, t, s, offset)
    }

    pub(crate) fn callx0(&mut self, s: u8) -> &mut Program {
        self.raw(&[0xc0, s, 0x00])
    }

    pub(crate) fn branch(&mut self, op: u8, s: u8, to: u32) -> &mut Program {
        let imm = to.wrapping_sub(self.pc() + 4);
        self.raw(&[op, s | (imm as u8 & 0xf) << 4, (imm >> 4) as u8])
    }

    pub(crate) fn beqz(&mut self, s: u8, to: u32) -> &mut Program {
        self.branch(0x16, s, to)
    }

    pub(crate) fn bnez(&mut self, s: u8, to: u32) -> &mut Program {
        self.branch(0x56, s, to)
    }

    pub(crate) fn j(&mut self, to: u32) -> &mut Program {
        let offset = to.wrapping_sub(self.pc() + 4);
        self.raw(&[
            0x06 | (offset as u8 & 3) << 6,
            (offset >> 2) as u8,
            (offset >> 10) as u8,
        ])
    }

    pub(crate) fn jx(&mut self, s: u8) -> &mut Program {
        self.raw(&[0xa0, s, 0x00])
    }

    /// `n` passes of a two-op loop on `at`.
    pub(crate) fn delay(&mut self, t: u8, n: u8) -> &mut Program {
        self.movi(t, n);
        let top = self.pc();
        self.addi(t, t, -1).bnez(t, top)
    }
}
