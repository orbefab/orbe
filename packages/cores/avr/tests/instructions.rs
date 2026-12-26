//! What each kind of AVR instruction does, on a flat data space. `alu_flags.rs` in
//! `packages/socs/microchip/tests` checks every arithmetic instruction over every operand pair,
//! and `cycles.rs` there which way each branch and skip goes.
//! Opcodes are the bit patterns in DS40002198C. Flag results follow that manual.

use orbe_avr::{Bus, Core};

const SPL: u16 = 0x005D;
const SPH: u16 = 0x005E;
const SREG: u16 = 0x005F;
/// The last data-space byte, where the stack starts.
const RAMEND: u16 = 0x08FF;

/// How many random programs the look ahead is checked on.
const PROGRAMS: u32 = 20_000;

/// Instruction words.
mod words {
    pub const fn rr(base: u16, d: u16, r: u16) -> u16 {
        base | ((r & 0x10) << 5) | ((d & 0x1F) << 4) | (r & 0x0F)
    }

    pub const fn imm(base: u16, d: u16, k: u16) -> u16 {
        base | ((k & 0xF0) << 4) | (((d - 16) & 0x0F) << 4) | (k & 0x0F)
    }

    pub const fn in_io(reg: u16, io: u16) -> u16 {
        0xB000 | ((reg & 0x1F) << 4) | ((io & 0x30) << 5) | (io & 0x0F)
    }

    pub const fn out(reg: u16, io: u16) -> u16 {
        0xB800 | ((reg & 0x1F) << 4) | ((io & 0x30) << 5) | (io & 0x0F)
    }

    pub const fn ldd(base_bit3: u16, store: bool, reg: u16, q: u16) -> u16 {
        let mut word =
            0x8000 | ((q & 0x20) << 8) | ((q & 0x18) << 7) | ((reg & 0x1F) << 4) | (q & 0x7);
        word |= base_bit3;
        if store {
            word |= 0x0200;
        }
        word
    }
}

use words::{imm, in_io, ldd, out as out_reg, rr};

/// Data space as plain bytes up to `RAMEND`, with the register file, `SREG` and the stack pointer
/// on the core. A load above `RAMEND` reads 0, and a store there is dropped.
struct Flat {
    ram: Vec<u8>,
}

impl Flat {
    fn byte(&self, core: &Core, addr: u16) -> u8 {
        match addr {
            0x0000..=0x001F => core.reg(addr as u8),
            SREG => core.sreg(),
            SPL => core.sp() as u8,
            SPH => (core.sp() >> 8) as u8,
            _ => self.ram.get(usize::from(addr)).copied().unwrap_or(0),
        }
    }
}

impl Bus for Flat {
    fn load(&mut self, core: &Core, addr: u16) -> u8 {
        self.byte(core, addr)
    }

    fn store(&mut self, core: &mut Core, addr: u16, value: u8, _cycles: u64) {
        match addr {
            0x0000..=0x001F => core.set_reg(addr as u8, value),
            SREG => core.set_sreg(value),
            SPL => core.set_sp_lo(value),
            SPH => core.set_sp_hi(value),
            _ => {
                if let Some(byte) = self.ram.get_mut(usize::from(addr)) {
                    *byte = value;
                }
            }
        }
    }

    fn peek(&self, core: &Core, addr: u16) -> u8 {
        self.byte(core, addr)
    }

    fn steady(&self, _addr: u16) -> bool {
        true
    }

    fn store_idle(&self, _core: &Core, _addr: u16, _value: u8) -> bool {
        false
    }

    fn write_bit(&mut self, core: &mut Core, addr: u16, bit: u8, set: bool) {
        let mask = 1 << (bit & 7);
        let current = self.byte(core, addr);
        let value = if set { current | mask } else { current & !mask };
        self.store(core, addr, value, 2);
    }

    fn sleep(&mut self) -> bool {
        false
    }

    fn watchdog_reset_timer(&mut self) {}

    fn take_stall(&mut self) -> u8 {
        0
    }
}

/// A core on a [`Flat`] data space, with the calls the tests make.
struct Cpu {
    core: Core,
    bus: Flat,
}

impl Cpu {
    fn new() -> Cpu {
        Cpu {
            core: Core::new(RAMEND, 0x3FFF),
            bus: Flat {
                ram: vec![0; usize::from(RAMEND) + 1],
            },
        }
    }

    fn load_words(&mut self, words: &[u16]) {
        self.core.load_words(words);
    }

    fn step(&mut self) {
        if !self.core.is_stopped() {
            self.core.step(&mut self.bus);
        }
    }

    fn insns(&mut self, n: u32) {
        for _ in 0..n {
            self.step();
        }
    }

    fn reg(&self, index: u8) -> u8 {
        self.core.reg(index)
    }

    fn set_reg(&mut self, index: u8, value: u8) {
        self.core.set_reg(index, value);
    }

    fn sreg(&self) -> u8 {
        self.core.sreg()
    }

    fn set_sreg(&mut self, value: u8) {
        self.core.set_sreg(value);
    }

    fn pc(&self) -> u16 {
        self.core.pc()
    }

    fn poke(&mut self, addr: u16, value: u8) {
        self.bus.store(&mut self.core, addr, value, 1);
    }

    fn peek(&self, addr: u16) -> u8 {
        self.bus.byte(&self.core, addr)
    }
}

fn exec(words: &[u16], prep: impl FnOnce(&mut Cpu)) -> Cpu {
    let mut cpu = Cpu::new();
    cpu.load_words(words);
    prep(&mut cpu);
    cpu.step();
    cpu
}

fn expect(cpu: &Cpu, pc: u16, sreg: u8, regs: &[(u8, u8)]) {
    assert_eq!(cpu.pc(), pc, "pc");
    assert_eq!(
        cpu.sreg(),
        sreg,
        "sreg got {:08b} want {:08b}",
        cpu.sreg(),
        sreg
    );
    for &(index, value) in regs {
        assert_eq!(cpu.reg(index), value, "r{index}");
    }
}

fn f(h: u8, s: u8, v: u8, n: u8, z: u8, c: u8) -> u8 {
    (h << 5) | (s << 4) | (v << 3) | (n << 2) | (z << 1) | c
}

fn set_x(cpu: &mut Cpu, addr: u16) {
    cpu.set_reg(26, addr as u8);
    cpu.set_reg(27, (addr >> 8) as u8);
}

fn set_y(cpu: &mut Cpu, addr: u16) {
    cpu.set_reg(28, addr as u8);
    cpu.set_reg(29, (addr >> 8) as u8);
}

fn set_z(cpu: &mut Cpu, addr: u16) {
    cpu.set_reg(30, addr as u8);
    cpu.set_reg(31, (addr >> 8) as u8);
}

#[test]
fn and() {
    let cpu = exec(&[rr(0x2000, 16, 17)], |cpu| {
        cpu.set_reg(16, 0xF0);
        cpu.set_reg(17, 0x0F);
        cpu.set_sreg(0x01);
    });
    expect(&cpu, 1, f(0, 0, 0, 0, 1, 1), &[(16, 0x00)]);
    // TST is AND Rd, Rd.
    let cpu = exec(&[rr(0x2000, 16, 16)], |cpu| cpu.set_reg(16, 0x80));
    expect(&cpu, 1, f(0, 1, 0, 1, 0, 0), &[(16, 0x80)]);
}

#[test]
fn andi() {
    let cpu = exec(&[imm(0x7000, 16, 0x0F)], |cpu| {
        cpu.set_reg(16, 0xF0);
        cpu.set_sreg(0x01);
    });
    expect(&cpu, 1, f(0, 0, 0, 0, 1, 1), &[(16, 0x00)]);
    // CBR is ANDI Rd, ~mask. The immediate encoder keeps the low eight bits of !0x0F.
    let cpu = exec(&[imm(0x7000, 16, 0xF0)], |cpu| cpu.set_reg(16, 0xFF));
    expect(&cpu, 1, f(0, 1, 0, 1, 0, 0), &[(16, 0xF0)]);
}

#[test]
fn or() {
    let cpu = exec(&[rr(0x2800, 16, 17)], |cpu| {
        cpu.set_reg(16, 0xF0);
        cpu.set_reg(17, 0xF0);
    });
    expect(&cpu, 1, f(0, 1, 0, 1, 0, 0), &[(16, 0xF0)]);
}

#[test]
fn ori() {
    let cpu = exec(&[imm(0x6000, 16, 0xF0)], |cpu| {
        cpu.set_reg(16, 0xF0);
    });
    expect(&cpu, 1, f(0, 1, 0, 1, 0, 0), &[(16, 0xF0)]);
    // SBR is ORI.
    let cpu = exec(&[imm(0x6000, 16, 0x0F)], |cpu| cpu.set_reg(16, 0xF0));
    expect(&cpu, 1, f(0, 1, 0, 1, 0, 0), &[(16, 0xFF)]);
}

#[test]
fn eor() {
    let cpu = exec(&[rr(0x2400, 1, 2)], |cpu| {
        cpu.set_reg(1, 0xFF);
        cpu.set_reg(2, 0x0F);
    });
    expect(&cpu, 1, f(0, 1, 0, 1, 0, 0), &[(1, 0xF0)]);
    // CLR is EOR Rd, Rd. H and C in the incoming SREG stay set.
    let cpu = exec(&[rr(0x2400, 16, 16)], |cpu| {
        cpu.set_reg(16, 0xFF);
        cpu.set_sreg(0x21);
    });
    expect(&cpu, 1, 0x23, &[(16, 0x00)]);
}

#[test]
fn mul() {
    let cpu = exec(&[rr(0x9C00, 2, 3)], |cpu| {
        cpu.set_reg(2, 0x10);
        cpu.set_reg(3, 0x10);
    });
    expect(&cpu, 1, 0, &[(0, 0x00), (1, 0x01), (2, 0x10)]);
}

#[test]
fn muls() {
    let cpu = exec(&[0x0201], |cpu| {
        cpu.set_reg(16, 0xFF);
        cpu.set_reg(17, 0xFF);
    });
    expect(&cpu, 1, 0, &[(0, 0x01), (1, 0x00)]);
}

#[test]
fn mulsu() {
    let cpu = exec(&[0x0301], |cpu| {
        cpu.set_reg(16, 0xFF);
        cpu.set_reg(17, 0x02);
    });
    expect(&cpu, 1, f(0, 0, 0, 0, 0, 1), &[(0, 0xFE), (1, 0xFF)]);
}

#[test]
fn fmul() {
    let cpu = exec(&[0x0308], |cpu| {
        cpu.set_reg(16, 0xC0);
        cpu.set_reg(17, 0xC0);
    });
    expect(&cpu, 1, f(0, 0, 0, 0, 0, 1), &[(0, 0x00), (1, 0x20)]);
}

#[test]
fn fmuls() {
    let cpu = exec(&[0x0381], |cpu| {
        cpu.set_reg(16, 0xFF);
        cpu.set_reg(17, 0xFF);
    });
    expect(&cpu, 1, 0, &[(0, 0x02), (1, 0x00)]);
}

#[test]
fn fmulsu() {
    let cpu = exec(&[0x0389], |cpu| {
        cpu.set_reg(16, 0xFF);
        cpu.set_reg(17, 0x02);
    });
    expect(&cpu, 1, f(0, 0, 0, 0, 0, 1), &[(0, 0xFC), (1, 0xFF)]);
}

#[test]
fn rjmp() {
    let cpu = exec(&[0xC001], |_| {});
    expect(&cpu, 2, 0, &[]);
}

#[test]
fn ijmp() {
    let cpu = exec(&[0x9409], |cpu| set_z(cpu, 4));
    expect(&cpu, 4, 0, &[]);
}

#[test]
fn jmp() {
    let cpu = exec(&[0x940C, 0x0004], |_| {});
    expect(&cpu, 4, 0, &[]);
}

#[test]
fn rcall() {
    let mut cpu = exec(&[0xD001, 0x0000, 0x9508], |_| {});
    expect(&cpu, 2, 0, &[]);
    cpu.step();
    expect(&cpu, 1, 0, &[]);
}

#[test]
fn icall() {
    let mut cpu = exec(&[0x9509, 0x0000, 0x9508], |cpu| set_z(cpu, 2));
    expect(&cpu, 2, 0, &[]);
    cpu.step();
    expect(&cpu, 1, 0, &[]);
}

#[test]
fn call() {
    let mut cpu = exec(&[0x940E, 0x0003, 0x0000, 0x9508], |_| {});
    expect(&cpu, 3, 0, &[]);
    cpu.step();
    expect(&cpu, 2, 0, &[]);
}

#[test]
fn reti() {
    let mut cpu = Cpu::new();
    cpu.load_words(&[0xD000, 0x9518]);
    cpu.step();
    cpu.step();
    expect(&cpu, 1, 0x80, &[]);
}

#[test]
fn swap() {
    let word = 0x9402 | (1 << 4);
    let cpu = exec(&[word], |cpu| cpu.set_reg(1, 0xAB));
    expect(&cpu, 1, 0, &[(1, 0xBA)]);
}

#[test]
fn flag_bit_aliases_match_bset_and_bclr() {
    // SEC..CLH are BSET and BCLR. `s` is the SREG bit (DS40002198).
    for s in 0..8u16 {
        let set = 0x9408 | (s << 4);
        let cpu = exec(&[set], |_| {});
        expect(&cpu, 1, 1u8 << s, &[]);
        let clear = 0x9488 | (s << 4);
        let cpu = exec(&[clear], |cpu| cpu.set_sreg(1u8 << s));
        expect(&cpu, 1, 0, &[]);
    }
}

#[test]
fn bst() {
    let word = 0xFA00 | (1 << 4);
    let cpu = exec(&[word], |cpu| cpu.set_reg(1, 0x01));
    expect(&cpu, 1, 0x40, &[]);
}

#[test]
fn bld() {
    let word = 0xF800 | (1 << 4);
    let cpu = exec(&[word], |cpu| cpu.set_sreg(0x40));
    expect(&cpu, 1, 0x40, &[(1, 0x01)]);
}

#[test]
fn mov() {
    let cpu = exec(&[rr(0x2C00, 1, 2)], |cpu| {
        cpu.set_reg(2, 0x55);
        cpu.set_sreg(0xFF);
    });
    expect(&cpu, 1, 0xFF, &[(1, 0x55)]);
}

#[test]
fn movw() {
    let cpu = exec(&[0x0101], |cpu| {
        cpu.set_reg(2, 0x11);
        cpu.set_reg(3, 0x22);
    });
    expect(&cpu, 1, 0, &[(0, 0x11), (1, 0x22)]);
}

#[test]
fn ld_x() {
    let word = 0x900C | (1 << 4);
    let cpu = exec(&[word], |cpu| {
        set_x(cpu, 0x0100);
        cpu.poke(0x0100, 0x5A);
    });
    expect(&cpu, 1, 0, &[(1, 0x5A), (26, 0x00)]);
}

#[test]
fn ld_x_plus() {
    let word = 0x900D | (1 << 4);
    let cpu = exec(&[word], |cpu| {
        set_x(cpu, 0x0100);
        cpu.poke(0x0100, 0x5A);
    });
    expect(&cpu, 1, 0, &[(1, 0x5A), (26, 0x01)]);
}

#[test]
fn ld_minus_x() {
    let word = 0x900E | (1 << 4);
    let cpu = exec(&[word], |cpu| {
        set_x(cpu, 0x0101);
        cpu.poke(0x0100, 0x5A);
    });
    expect(&cpu, 1, 0, &[(1, 0x5A), (26, 0x00)]);
}

#[test]
fn ldd_y_displacement_uses_the_middle_q_bits() {
    // q = 28 is bit 13 clear, bits 11:10 = 11, bits 2:0 = 100.
    let word = ldd(0x0008, false, 24, 28);
    assert_eq!(word, 0x8D8C);
    let cpu = exec(&[word], |cpu| {
        set_y(cpu, 0x0100);
        cpu.poke(0x011C, 0x5A);
    });
    expect(&cpu, 1, 0, &[(24, 0x5A), (28, 0x00)]);
}

#[test]
fn ldd_z() {
    let word = ldd(0x0000, false, 1, 3);
    let cpu = exec(&[word], |cpu| {
        set_z(cpu, 0x0100);
        cpu.poke(0x0103, 0x5A);
    });
    expect(&cpu, 1, 0, &[(1, 0x5A)]);
}

#[test]
fn lds() {
    let cpu = exec(&[0x9010, 0x0100], |cpu| cpu.poke(0x0100, 0x5A));
    expect(&cpu, 2, 0, &[(1, 0x5A)]);
}

#[test]
fn st_x() {
    let word = 0x920C | (1 << 4);
    let cpu = exec(&[word], |cpu| {
        set_x(cpu, 0x0100);
        cpu.set_reg(1, 0x5A);
    });
    expect(&cpu, 1, 0, &[(1, 0x5A)]);
    assert_eq!(cpu.peek(0x0100), 0x5A);
}

#[test]
fn st_x_plus() {
    let word = 0x920D | (1 << 4);
    let cpu = exec(&[word], |cpu| {
        set_x(cpu, 0x0100);
        cpu.set_reg(1, 0x5A);
    });
    expect(&cpu, 1, 0, &[(26, 0x01)]);
    assert_eq!(cpu.peek(0x0100), 0x5A);
}

#[test]
fn st_minus_x() {
    let word = 0x920E | (1 << 4);
    let cpu = exec(&[word], |cpu| {
        set_x(cpu, 0x0101);
        cpu.set_reg(1, 0x5A);
    });
    expect(&cpu, 1, 0, &[(26, 0x00)]);
    assert_eq!(cpu.peek(0x0100), 0x5A);
}

#[test]
fn std_y() {
    let word = ldd(0x0008, true, 1, 3);
    let cpu = exec(&[word], |cpu| {
        set_y(cpu, 0x0100);
        cpu.set_reg(1, 0x5A);
    });
    expect(&cpu, 1, 0, &[(28, 0x00)]);
    assert_eq!(cpu.peek(0x0103), 0x5A);
}

#[test]
fn lpm() {
    let cpu = exec(&[0x95C8, 0xABCD], |cpu| set_z(cpu, 2));
    expect(&cpu, 1, 0, &[(0, 0xCD), (30, 0x02)]);
}

#[test]
fn lpm_z() {
    let word = 0x9004 | (4 << 4);
    let cpu = exec(&[word, 0xABCD], |cpu| set_z(cpu, 3));
    expect(&cpu, 1, 0, &[(4, 0xAB), (30, 0x03)]);
}

#[test]
fn lpm_z_plus() {
    let word = 0x9005 | (4 << 4);
    let cpu = exec(&[word, 0xABCD], |cpu| set_z(cpu, 2));
    expect(&cpu, 1, 0, &[(4, 0xCD), (30, 0x03)]);
}

#[test]
fn in_and_out_reach_sreg() {
    // I/O 0x3F is SREG. OUT then IN reads the byte back.
    let mut cpu = Cpu::new();
    cpu.set_reg(16, 0x85);
    cpu.load_words(&[out_reg(16, 0x3F), in_io(17, 0x3F)]);
    cpu.insns(2);
    assert_eq!(cpu.sreg(), 0x85);
    assert_eq!(cpu.reg(17), 0x85);
    assert_eq!(cpu.peek(SREG), 0x85);
}

#[test]
fn out_of_one_stack_byte_keeps_the_other() {
    // I/O 0x3D is SPL and 0x3E is SPH. Reset SP is 0x08FF.
    let mut cpu = Cpu::new();
    cpu.set_reg(16, 0x10);
    cpu.load_words(&[out_reg(16, 0x3D)]);
    cpu.step();
    assert_eq!(cpu.peek(SPL), 0x10);
    assert_eq!(cpu.peek(SPH), 0x08, "OUT SPL keeps SPH");

    let mut cpu = Cpu::new();
    cpu.set_reg(16, 0x01);
    cpu.load_words(&[out_reg(16, 0x3E)]);
    cpu.step();
    assert_eq!(cpu.peek(SPL), 0xFF, "OUT SPH keeps SPL");
    assert_eq!(cpu.peek(SPH), 0x01);
}

#[test]
fn stack_pointer_wraps_through_zero_and_ffff() {
    // SP is a 16-bit register (DS40002061B §7.5). Address 0 is r0. A store
    // above RAMEND is dropped and a load from there reads 0.
    let push = 0x920F | (1 << 4);
    let pop = 0x900F | (2 << 4);

    let mut cpu = Cpu::new();
    cpu.set_reg(1, 0x5A);
    cpu.poke(SPL, 0x00);
    cpu.poke(SPH, 0x00);
    cpu.load_words(&[push]);
    cpu.step();
    assert_eq!(cpu.reg(0), 0x5A, "the byte is stored at address 0");
    assert_eq!(cpu.peek(SPL), 0xFF);
    assert_eq!(cpu.peek(SPH), 0xFF);

    cpu.load_words(&[pop]);
    cpu.step();
    assert_eq!(cpu.reg(2), 0x5A, "pop wraps back onto that byte");
    assert_eq!(cpu.peek(SPL), 0x00);
    assert_eq!(cpu.peek(SPH), 0x00);

    cpu.set_reg(1, 0xA5);
    cpu.poke(SPL, 0xFF);
    cpu.poke(SPH, 0xFF);
    cpu.load_words(&[push]);
    cpu.step();
    assert_eq!(cpu.peek(0xFFFF), 0, "0xFFFF is above RAMEND");
    assert_eq!(cpu.peek(SPL), 0xFE);
    assert_eq!(cpu.peek(SPH), 0xFF);

    cpu.load_words(&[pop]);
    cpu.step();
    assert_eq!(cpu.reg(2), 0);
    assert_eq!(cpu.peek(SPL), 0xFF);
    assert_eq!(cpu.peek(SPH), 0xFF);
}

#[test]
fn call_leaves_pch_at_sp_plus_one_and_pcl_at_sp_plus_two() {
    // DS40002198 §6.32 and §6.87: post-decrement, SP ← SP − 2. Those sections
    // do not say which byte is stored first. The model stores PCL first, so
    // [SP+1] is PCH and [SP+2] is PCL.
    // RCALL +0 at word 0 returns to word 1. RAMEND is 0x08FF, so SP ends at 0x08FD.
    let cpu = exec(&[0xD000], |_| {});
    expect(&cpu, 1, 0, &[]);
    assert_eq!(cpu.peek(0x005D), 0xFD);
    assert_eq!(cpu.peek(0x005E), 0x08);
    assert_eq!(cpu.peek(0x08FE), 0x00, "PCH at SP+1");
    assert_eq!(cpu.peek(0x08FF), 0x01, "PCL at SP+2");
}

/// A load of an I/O byte and 3 to 14 random instructions after it, with no jump back. In half of
/// the programs they are a function the first instruction calls, whose caller goes on after the
/// return. `seed` is a xorshift's state, so a failing program replays.
fn random_program(seed: &mut u64) -> Vec<u16> {
    let mut below = |n: u64| {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        ((*seed >> 11) % n) as u16
    };
    let regs = [18, 24, 25, 30, 31];
    let mut words = vec![in_io(24, 0x09)];
    let called = below(2) == 0;
    for _ in 0..3 + below(12) {
        let (d, r) = (regs[below(5) as usize], regs[below(5) as usize]);
        let (k, b) = (below(256), below(8));
        // Half are the ones a mask is made of.
        match below(22) {
            0..=2 => words.push(imm(0x7000, d, k)),
            3 | 4 => words.push(rr(0x2000, d, r)),
            5 => words.push(rr(0x2C00, d, r)),
            6 => words.push(0x9400 | d << 4),
            7 => words.push([0xFA00, 0xF800, 0xFC00, 0xFE00][below(4) as usize] | d << 4 | b),
            8 => words.push(imm(0xE000, d, k)),
            // `IN` from the port again, an I/O byte that is not known, and `SREG`.
            9 => words.push(in_io(d, [0x09, 0x1E, 0x3F][below(3) as usize])),
            // `LDS` from the register file, I/O and RAM.
            10 => words.extend([0x9000 | d << 4, [r, 0x6D, 0x0100 + b][below(3) as usize]]),
            11 => words.push(ldd([0, 8][below(2) as usize], false, d, b)),
            // `BRBS` and `BRBC` over one word.
            12 => words.push([0xF008, 0xF408][below(2) as usize] | b),
            13 => {
                // CPC, SBC, ADD, CPSE, CP, SUB, ADC, EOR, OR and MUL.
                let base = [
                    0x0400, 0x0800, 0x0C00, 0x1000, 0x1400, 0x1800, 0x1C00, 0x2400, 0x2800, 0x9C00,
                ];
                words.push(rr(base[below(10) as usize], d, r));
            }
            // CPI, SBCI, SUBI and ORI.
            14 => words.push(imm(0x3000 + 0x1000 * below(4), d, k)),
            // NEG, SWAP, INC, ASR, LSR, ROR and DEC.
            15 => words.push(0x9400 | d << 4 | [1, 2, 3, 5, 6, 7, 10][below(7) as usize]),
            // MOVW, ADIW and SBIW.
            16 => words.push([0x01CF, 0x01FC, 0x9601, 0x9731][below(4) as usize]),
            // `STS` to the register file, I/O and RAM, and `STD`.
            17 => words.extend([0x9200 | d << 4, [r, 0x6D, 0x0100 + b][below(3) as usize]]),
            18 => words.push(ldd([0, 8][below(2) as usize], true, d, b)),
            // `PUSH` and a `POP` of it, or of the return address.
            19 => words.push(0x920F | d << 4),
            20 => words.push(0x900F | d << 4),
            // `BSET` and `BCLR`.
            _ => words.push(0x9408 | below(2) << 7 | b << 4),
        }
    }
    // Most code goes on to reuse its registers.
    let mut after = Vec::new();
    if below(4) != 0 {
        after.extend(regs.map(|d| imm(0xE000, d, 7)));
    }
    if called {
        // `RCALL` past the caller's code, and its `RJMP` past the function's `RET`.
        after.push(0xC000 | (words.len() as u16 + 1));
        after.insert(0, 0xD000 | after.len() as u16);
        words.push(0x9508);
        after.extend(words);
        return after;
    }
    words.extend(after);
    words
}

/// A bit [`Core::keeps`] leaves out changes nothing the program goes on to do. Each program runs
/// again with that bit of the loaded byte turned over, and ends with the same registers and RAM.
#[test]
fn a_bit_the_program_does_not_keep_changes_nothing() {
    const PIN: u16 = 0x29;
    let mut seed = 0x1234_5678_9ABC;
    let mut narrowed = 0;
    for _ in 0..PROGRAMS {
        let program = random_program(&mut seed);
        let mut cpu = Cpu::new();
        cpu.load_words(&program);
        for (n, reg) in (0..32).enumerate() {
            cpu.set_reg(reg, (seed >> n) as u8);
        }
        for addr in [PIN, 0x3E, 0x6D].into_iter().chain(0x0100..0x0108) {
            cpu.poke(addr, (seed >> (addr % 41)) as u8);
        }
        if program[0] >> 12 == 0xD {
            cpu.step();
        }
        let byte = cpu.peek(PIN);
        let ends = |byte: u8| {
            let mut cpu = Cpu {
                core: cpu.core.clone(),
                bus: Flat {
                    ram: cpu.bus.ram.clone(),
                },
            };
            let later = cpu.peek(PIN);
            cpu.poke(PIN, byte);
            cpu.step();
            cpu.poke(PIN, later);
            // A `RET` to an address a program popped or wrote can run in a circle.
            for _ in 0..500 {
                if usize::from(cpu.pc()) < program.len() {
                    cpu.step();
                }
            }
            let regs = (0..32).map(|reg| cpu.reg(reg)).collect::<Vec<_>>();
            (regs, cpu.bus.ram)
        };
        let kept = cpu
            .core
            .keeps(PIN, byte, |addr| (addr >= 0x0100).then(|| cpu.peek(addr)));
        narrowed += u32::from(kept != 0xFF);
        for bit in (0..8).filter(|bit| kept & 1 << bit == 0) {
            assert_eq!(
                ends(byte),
                ends(byte ^ 1 << bit),
                "bit {bit}, kept {kept:#04x} of {byte:#04x}: {program:04x?}"
            );
        }
    }
    assert!(narrowed > PROGRAMS / 10, "{narrowed} programs keep a part");
}

/// A function that masks a copy of the byte in `r25` leaves the byte itself in `r24`. Its caller
/// throws that away, or stores it.
#[test]
fn a_byte_a_function_leaves_behind_is_kept_only_when_its_caller_reads_it() {
    const PIN: u16 = 0x29;
    let sts = |r: u16| [0x9200 | r << 4, 0x0100];
    for (caller, kept) in [([imm(0xE000, 24, 0), 0], 0x04), (sts(24), 0xFF)] {
        let mut program = vec![0xD003, caller[0], caller[1], 0xCFFF];
        program.extend([in_io(24, 0x09), rr(0x2C00, 25, 24), imm(0x7000, 25, 0x04)]);
        program.extend(sts(25));
        program.push(0x9508);
        let mut cpu = Cpu::new();
        cpu.load_words(&program);
        cpu.step();
        assert_eq!(cpu.pc(), 4, "the function");
        let ram = |addr| (addr >= 0x0100).then(|| cpu.peek(addr));
        assert_eq!(cpu.core.keeps(PIN, 0x14, ram), kept, "{program:04x?}");
    }
}
