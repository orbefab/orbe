//! What a chip draws while one core sleeps and the other changes the clock, however the run
//! splits.

use super::*;

const UART0: u32 = 0x6000_0000;
const US: u64 = TICK_HZ / 1_000_000;
const ROUNDS: usize = 6;
/// Past the last round, which ends at about 7.8 ms.
const THROUGH: u64 = 8_000 * US;

/// `n` passes of a loop of two instructions on `at`, with `n` in `literal`.
fn passes(program: &mut Program, t: u8, literal: usize) {
    program.l32r(t, literal);
    let top = program.pc();
    program.addi(t, t, -1).bnez(t, top);
}

/// The PRO CPU runs at 240 MHz. Each round it wakes the APP CPU, which runs on for a while and
/// waits again, and the PRO CPU runs on well past the time the chip takes to draw for one core.
/// Then it goes to 80 MHz, sends a byte on UART0, and goes back to 240 MHz.
fn sleeps_then_changes_clock() -> Esp32s3 {
    let mut pro = Program::new(&[
        SYSTEM,
        APP + 16,
        1 << 10, // SYSCLK_CONF: the PLL
        UART0,
        (3 << 20) | (1 << 22) | (1 << 24) | (1 << 25), // CLK_CONF: the crystal
        256,                                           // IDLE_CONF: no gap
        40_000,
        6_000,
    ]);
    pro.l32r(2, 0).l32r(4, 1).release();
    pro.l32r(5, 3)
        .l32r(3, 4)
        .s32i(3, 5, 0x78)
        .movi(3, 40)
        .s32i(3, 5, 0x14)
        .l32r(3, 5)
        .s32i(3, 5, 0x48);
    pro.movi(8, 6).movi(9, 4).s32i(8, 2, 0x10);
    pro.l32r(3, 2).s32i(3, 2, 0x60);
    passes(&mut pro, 6, 6);
    pro.movi(7, 1).movi(10, ROUNDS as u8);
    let round = pro.pc();
    pro.s32i(7, 2, 0x34);
    passes(&mut pro, 6, 6);
    pro.s32i(9, 2, 0x10).s32i(10, 5, 0);
    passes(&mut pro, 6, 7);
    pro.s32i(8, 2, 0x10);
    passes(&mut pro, 6, 7);
    pro.addi(10, 10, -1).bnez(10, round).raw(&WAITI).raw(&LOOP);

    let mut app = Program::at(APP, &[INTERRUPT_CORE1 + 4 * 80, APP_VECTORS, 15_000, 0]);
    app.l32r(2, 0)
        .movi(3, 2)
        .s32i(3, 2, 0)
        .l32r(2, 1)
        .wsr(2, VECBASE)
        .movi(3, 4)
        .wsr(3, INTENABLE)
        .movi(3, 0)
        .wsr(3, PS)
        .rsync();
    let wait = app.pc();
    app.raw(&WAITI);
    passes(&mut app, 3, 2);
    app.j(wait);

    // The level-1 vector: clears `FROM_CPU_1`, then `rfe`.
    let mut handler = Program::at(APP_VECTORS + 0x300 - 4, &[SYSTEM]);
    handler
        .l32r(4, 0)
        .movi(5, 0)
        .s32i(5, 4, 0x34)
        .rsync()
        .raw(&[0x00, 0x30, 0x00]);
    chip(&pro, &boot_rom(), &[&app, &handler])
}

/// Each halt with the load after it, each UART byte with its two ticks, each console byte with
/// its tick, and the last tick.
#[derive(Debug, PartialEq)]
struct Drawn {
    halts: Vec<(Halt, Load)>,
    uart: Vec<(u8, Tick, Tick)>,
    console: Vec<(Tick, u8)>,
    end: Tick,
}

impl Drawn {
    /// Each load after the first with the tick it starts at.
    fn loads(&self) -> Vec<(Tick, Load)> {
        let mut loads: Vec<(Tick, Load)> = Vec::new();
        for &(halt, load) in &self.halts {
            if loads.last().is_none_or(|&(_, last)| last != load) {
                loads.push((halt.at(), load));
            }
        }
        loads
    }
}

/// `chip` run through [`THROUGH`], to limits `pieces` apart in turn.
fn drawn(mut chip: Esp32s3, pieces: &[u64]) -> Drawn {
    chip.follow_load();
    let mut halts = Vec::new();
    let mut limit = 0;
    for piece in pieces.iter().cycle() {
        limit = (limit + piece).min(THROUGH);
        while let Some(halt) = chip.run_until(Tick(limit)) {
            halts.push((halt, chip.load()));
        }
        if limit == THROUGH {
            break;
        }
    }
    let end = Tick(THROUGH);
    Drawn {
        halts,
        uart: std::iter::from_fn(|| chip.take_uart(end))
            .map(|sent| (sent.byte, sent.start, sent.end))
            .collect(),
        console: std::iter::from_fn(|| chip.take_sent(end)).collect(),
        end: chip.tick(),
    }
}

/// What one run of `make`'s chip shows, which runs in 1 ms, in 200 us, in uneven and in short
/// pieces also show.
fn however_split(make: impl Fn() -> Esp32s3) -> Drawn {
    let whole = drawn(make(), &[THROUGH]);
    for pieces in [
        &[1_000 * US][..],
        &[200 * US],
        &[1_317 * US, 413 * US, 779 * US, 291 * US, 153 * US],
        &[997],
    ] {
        assert_eq!(drawn(make(), pieces), whole, "{pieces:?}");
    }
    whole
}

fn cpu(clock: Speed, running: u8) -> Load {
    Load::Cpu { clock, running }
}

/// The APP CPU sleeps while the PRO CPU runs on, and then the PRO CPU changes the clock. The chip
/// draws for one core at 240 MHz in between.
#[test]
fn a_core_that_sleeps_before_a_clock_change_draws_the_same_however_the_run_splits() {
    let whole = however_split(sleeps_then_changes_clock);
    let mut want = vec![cpu(Speed::Mhz240, 1)];
    for _ in 0..ROUNDS {
        want.extend([
            cpu(Speed::Mhz240, 2),
            cpu(Speed::Mhz240, 1),
            cpu(Speed::Mhz80, 1),
            cpu(Speed::Mhz240, 1),
        ]);
    }
    want.push(cpu(Speed::Mhz240, 0));
    let loads: Vec<Load> = whole.loads().iter().map(|&(_, load)| load).collect();
    assert_eq!(loads, want);
    assert_eq!(whole.uart.len(), ROUNDS);
}

/// A program that commits a console packet with no USB interrupt enabled, runs on past the
/// host's read of it, and goes on to `next`.
fn sends_a_packet(byte: Option<u8>, next: u32) -> Program {
    let mut pro = Program::at(BASE + 0x3000, &[USB_SERIAL_JTAG, 3_000]);
    pro.l32r(2, 0);
    if let Some(byte) = byte {
        pro.movi(3, byte).s32i(3, 2, 0);
    }
    pro.movi(3, 1).s32i(3, 2, 4);
    passes(&mut pro, 6, 1);
    pro.j(next);
    pro
}

/// The host reads the packet at its own tick, and the clock changes 100 us later. The packet, full
/// or empty, halts the run where it was read, and the chip draws for the old clock until the
/// clock changes.
#[test]
fn a_console_packet_before_a_clock_change_draws_the_same_however_the_run_splits() {
    let mut clock = Program::at(BASE, &[SYSTEM, 1 << 10]);
    clock
        .l32r(2, 0)
        .l32r(3, 1)
        .s32i(3, 2, 0x60)
        .raw(&WAITI)
        .raw(&LOOP);
    for byte in [Some(b'h'), None] {
        let pro = sends_a_packet(byte, clock.entry());
        let whole = however_split(|| chip(&pro, &boot_rom(), &[&clock]));
        let read = whole.halts[0];
        assert_eq!(read.1, cpu(Speed::Mhz40, 1), "{byte:?}: {:?}", whole.halts);
        let (changed, load) = whole.halts[1];
        assert_eq!(load, cpu(Speed::Mhz80, 1), "{byte:?}: {:?}", whole.halts);
        assert!(changed.at().0 > read.0.at().0 + 50 * US);
        let sent: Vec<u8> = whole.console.iter().map(|&(_, byte)| byte).collect();
        assert_eq!(sent, byte.into_iter().collect::<Vec<u8>>());
    }
}

/// A console packet the host has read does not keep the chip from light sleep.
#[test]
fn a_chip_sleeps_after_a_console_packet_however_the_run_splits() {
    let sleep = light_sleep_program(500, (20 << 14) | (5 << 6), 2 << 8, 0);
    let pro = sends_a_packet(Some(b'h'), sleep.entry());
    let whole = however_split(|| chip(&pro, &boot_rom(), &[&sleep]));
    let loads: Vec<Load> = whole.loads().iter().map(|&(_, load)| load).collect();
    let awake = cpu(Speed::Mhz40, 1);
    assert_eq!(loads, [awake, Load::LightSleep, awake]);
}
