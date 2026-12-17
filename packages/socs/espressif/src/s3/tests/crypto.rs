//! Whole-chip tests for the ESP32-S3 SHA, AES, RSA and GDMA IN/interrupt peripherals:
//! block and DMA hashing, Typical and DMA-AES with descriptor writeback, RSA memory-clean timing
//! and `QUERY_IDLE` vs `CLEAR_INTERRUPT`, `WAITI` wakeups on SHA/AES/RSA/GDMA interrupts, and
//! refused settings (gating, clock change, power-down while running, reserved modes).

use super::*;

const AES: u32 = 0x6003_a000;
const RSA: u32 = 0x6003_c000;
const INT_MATRIX: u32 = 0x600c_2000;
const RSA_PD_CTRL: u32 = SYSTEM + 0x40;

/// Enables clocks and releases resets for AES, SHA, RSA and GDMA, and powers up RSA memory.
fn enable_crypto_gates(chip: &mut Esp32s3) {
    // PERIP_CLK_EN1 (SYSTEM+0x1c): bit 1 AES, bit 2 SHA, bit 3 RSA, bit 6 GDMA
    chip.soc
        .restore(SYSTEM + 0x1c, (1 << 1) | (1 << 2) | (1 << 3) | (1 << 6));
    // PERIP_RST_EN1 (SYSTEM+0x24): release all
    chip.soc.restore(SYSTEM + 0x24, 0);
    // SYSTEM_RSA_PD_CTRL_REG (SYSTEM+0x40): clear MEM_PD
    chip.soc.restore(RSA_PD_CTRL, 0);
}

/// Builds a program that maps `src` to CPU interrupt 1, runs `setup` stores, enables CPU
/// interrupt 1, clears `PS`, and enters `WAITI`. When the interrupt fires, the core jumps to the
/// unmapped reset vector `0x4000_0300`.
fn waiti_on_source(src: u32, setup: &[(u32, u32)]) -> Program {
    let mut lits = vec![INT_MATRIX + 4 * src];
    for &(addr, val) in setup {
        lits.push(addr);
        lits.push(val);
    }
    let mut program = Program::new(&lits);
    program.l32r(2, 0).movi(3, 1).rri8(6, 3, 2, 0);
    for i in 0..setup.len() {
        program
            .l32r(2, 1 + 2 * i)
            .l32r(3, 2 + 2 * i)
            .rri8(6, 3, 2, 0);
    }
    program
        .movi(7, 2)
        .wsr(7, INTENABLE)
        .movi(7, 0)
        .wsr(7, PS)
        .raw(&WAITI)
        .raw(&LOOP);
    program
}

#[test]
fn rsa_modexp_clean_wait_and_irq_wake_waiti_and_idle_stays_set_after_clear() {
    // 7^13 mod 3233 = 2861 in 1-word RSA MODEXP with RSA IRQ (source 76).
    let m: u32 = 3233;
    let m_dash: u32 = {
        let mut inv = 1u32;
        for _ in 0..5 {
            inv = inv.wrapping_mul(2u32.wrapping_sub(m.wrapping_mul(inv)));
        }
        inv.wrapping_neg()
    };
    let r_mod_m = ((1u64 << 32) % u64::from(m)) as u32;
    let r_inv = ((u64::from(r_mod_m) * u64::from(r_mod_m)) % u64::from(m)) as u32;

    let setup = [
        (RSA, m),
        (RSA + 0x200, r_inv),
        (RSA + 0x400, 13),
        (RSA + 0x600, 7),
        (RSA + 0x800, m_dash),
        (RSA + 0x804, 0),
        (RSA + 0x820, 0),
        (RSA + 0x824, 1),
        (RSA + 0x828, 3),
        (RSA + 0x82c, 1),
        (RSA + 0x80c, 1),
    ];

    // Starting RSA before memory clean completes (104 APB cycles) is refused as `not_clean`.
    let mut chip = waiti_on_source(76, &setup).chip();
    enable_crypto_gates(&mut chip);
    assert!(matches!(
        chip.run_until(c(100)),
        Some(Halt::Fault(
            _,
            Fault::Refused(Refused::Register("RSA", "not_clean"), _)
        ))
    ));

    // Poll `RSA_QUERY_CLEAN_REG` until bit 0 sets (at cycle 104), then start MODEXP and WAITI.
    let mut lits = vec![RSA + 0x808, INT_MATRIX + 4 * 76];
    for &(addr, val) in &setup {
        lits.push(addr);
        lits.push(val);
    }
    let mut program = Program::new(&lits);
    program.l32r(2, 0);
    let poll = program.pc();
    program.rri8(2, 3, 2, 0);
    // `bbci a3, 0, poll` (op0=7, r=6, s=3, t=0)
    let imm = poll.wrapping_sub(program.pc() + 4) as u8;
    program.raw(&[0x07, 0x60 | 3, imm]);
    program.l32r(2, 1).movi(3, 1).rri8(6, 3, 2, 0);
    for i in 0..setup.len() {
        program
            .l32r(2, 2 + 2 * i)
            .l32r(3, 3 + 2 * i)
            .rri8(6, 3, 2, 0);
    }
    program
        .movi(7, 2)
        .wsr(7, INTENABLE)
        .movi(7, 0)
        .wsr(7, PS)
        .raw(&WAITI)
        .raw(&LOOP);

    let mut chip = program.chip();
    enable_crypto_gates(&mut chip);

    let halt = chip.run_until(c(300));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::UnmappedFetch(Pc {
                    core: CoreId::Pro,
                    pc: 0x4000_0300
                })
            ))
        ),
        "{halt:?}"
    );

    // Result in Z_MEM[0] is 2861, and QUERY_IDLE (0x818) stays 1 even after CLEAR_INTERRUPT (0x81c).
    let mut bus = chip.soc.bus();
    assert_eq!(bus.load(Cycle(300), RSA + 0x200, Width::Word), Ok(2861));
    assert_eq!(bus.load(Cycle(300), RSA + 0x818, Width::Word), Ok(1));
    bus.store(Cycle(300), RSA + 0x81c, Width::Word, 1).unwrap();
    assert_eq!(bus.load(Cycle(300), RSA + 0x818, Width::Word), Ok(1));
    assert_eq!(chip.unmodeled().count(), 0);
}

#[test]
fn gating_and_power_down_while_aes_or_rsa_runs_are_refused() {
    for (addr, block) in [(AES + 0x4c, "AES"), (RSA + 0x818, "RSA")] {
        let mut program = Program::new(&[addr]);
        program.l32r(2, 0).rri8(2, 3, 2, 0).raw(&LOOP);
        let mut chip = program.chip();
        assert_eq!(
            chip.run_until(c(50)),
            Some(Halt::Fault(
                c(1),
                Fault::Refused(
                    Refused::Register(block, "clock_off"),
                    pro(program.entry() + 3)
                )
            )),
            "{block}"
        );
    }

    // Wait for RSA clean, start MULT, then power down RSA memory while it runs -> refused.
    let mut program = Program::new(&[RSA + 0x808, RSA + 0x804, 1, RSA + 0x814, RSA_PD_CTRL]);
    program.l32r(2, 0);
    let poll = program.pc();
    program.rri8(2, 3, 2, 0);
    let imm = poll.wrapping_sub(program.pc() + 4) as u8;
    program.raw(&[0x07, 0x60 | 3, imm]);
    program
        .l32r(2, 1)
        .l32r(3, 2)
        .rri8(6, 3, 2, 0) // LENGTH = 1
        .l32r(2, 3)
        .rri8(6, 3, 2, 0) // MULT_START = 1
        .l32r(2, 4)
        .rri8(6, 3, 2, 0) // RSA_PD_CTRL = 1 while running
        .raw(&LOOP);
    let mut chip = program.chip();
    enable_crypto_gates(&mut chip);
    let halt = chip.run_until(c(250));
    assert!(
        matches!(
            halt,
            Some(Halt::Fault(
                _,
                Fault::Refused(Refused::Register("RSA", "power_down_while_running"), _)
            ))
        ),
        "{halt:?}"
    );
}

/// A program that makes each store in `stores` in turn and then loops.
fn stores_then_loop(stores: &[(u32, u32)]) -> Program {
    let literals: Vec<u32> = stores.iter().flat_map(|&(addr, val)| [addr, val]).collect();
    let mut program = Program::new(&literals);
    for i in 0..stores.len() {
        program.l32r(2, 2 * i).l32r(3, 2 * i + 1).rri8(6, 3, 2, 0);
    }
    program.raw(&LOOP);
    program
}

/// A DMA hash or cipher of `BLOCK_NUM` 0xffff_ffff blocks asks for far more bytes than one
/// descriptor list in SRAM can carry. The chip refuses the length and the host allocates nothing
/// for it, where it once reserved the whole length up front and aborted the process.
#[test]
fn a_dma_length_past_any_descriptor_list_is_refused_without_allocating_it() {
    const DESCRIPTOR: u32 = 0x3fce_0000;
    const BUFFER: u32 = 0x3fce_0100;
    const OUT_CH0: u32 = GDMA + 0x60;
    const IN_CH0: u32 = GDMA;
    let owner_eof_64 = (1 << 31) | (1 << 30) | (64 << 12) | 64;
    let descriptor = [
        (DESCRIPTOR, owner_eof_64),
        (DESCRIPTOR + 4, BUFFER),
        (DESCRIPTOR + 8, 0),
    ];
    let sha = 0x6003_b000;
    for (block, peripheral, setup) in [
        (
            "SHA",
            7,
            vec![
                (sha, 2),               // MODE SHA-256
                (sha + 0x0c, u32::MAX), // BLOCK_NUM
                (sha + 0x1c, 1),        // DMA_START
            ],
        ),
        (
            "AES",
            6,
            vec![
                (AES + 0x40, 0),        // MODE AES-128 encrypt
                (AES + 0x90, 1),        // DMA_ENABLE
                (AES + 0x94, 0),        // BLOCK_MODE ECB
                (AES + 0x98, u32::MAX), // BLOCK_NUM
                (AES + 0x48, 1),        // TRIGGER
            ],
        ),
    ] {
        let mut list = descriptor.to_vec();
        list.extend([
            (OUT_CH0 + 0x48, peripheral),
            (OUT_CH0 + 0x20, (DESCRIPTOR & 0xf_ffff) | (1 << 21)),
        ]);
        if block == "AES" {
            // AES writes its result back through an IN list, which it walks first.
            list.extend([
                (IN_CH0 + 0x48, peripheral),
                (IN_CH0 + 0x20, (DESCRIPTOR & 0xf_ffff) | (1 << 22)),
            ]);
        }
        list.extend(setup);
        let mut chip = stores_then_loop(&list).chip();
        enable_crypto_gates(&mut chip);
        let halt = chip.run_until(c(400));
        assert!(
            matches!(
                halt,
                Some(Halt::Fault(
                    _,
                    Fault::Refused(Refused::Register(name, "dma_length"), _)
                )) if name == block
            ),
            "{block}: {halt:?}"
        );
    }
}
