//! A program image drives PORTB bit 5. The instruction loop does not stop.

use crate::common;
use common::Instructions;
use common::{imm, in_io, ldi, out, sbi};

use orbe_microchip::{Cpu, Level, PinDrive};

#[test]
fn write_one_to_pinb_toggles_the_driven_pin() {
    // Both bit 0 and bit 5 are outputs. SBI must toggle only the bit it names.
    let program = [
        imm(0xE000, 16, 0x21),
        out(16, 0x04),
        out(16, 0x05),
        imm(0xE000, 16, 0x20),
        out(16, 0x03),
        imm(0xE000, 16, 0x00),
        out(16, 0x03),
        sbi(0x03, 5),
    ];
    let mut cpu = Cpu::new();
    cpu.load_words(&program);
    cpu.insns(8);
    assert_eq!(cpu.pc(), 8);
    assert_eq!(cpu.peek(0x0025), 0x21);
    assert_eq!(cpu.peek(0x0023), 0x21);
    let edges: Vec<_> = std::iter::from_fn(|| cpu.take_pin())
        .map(|report| (report.pin, report.level))
        .collect();
    // DDR 0x21 drives PB0 and PB5 low, PORT 0x21 drives both high, then only bit 5 toggles.
    assert_eq!(
        edges,
        vec![
            (0, Level::Low),
            (5, Level::Low),
            (0, Level::High),
            (5, Level::High),
            (5, Level::Low),
            (5, Level::High),
        ]
    );
}

#[test]
fn pinb_toggle_on_an_input_enables_the_pullup() {
    // Writing 1 to PINB toggles PORTB. DDR is clear, so bit 0 becomes a pull-up
    // (DS40002061B Table 14-1) and the pin reports high. The PINx synchronizer
    // (§14.2.4) has not caught up by the end of the one-cycle OUT.
    let program = [imm(0xE000, 16, 0x01), out(16, 0x03)];
    let mut cpu = Cpu::new();
    cpu.load_words(&program);
    cpu.insns(2);
    assert_eq!(cpu.peek(0x0025), 0x01);
    assert_eq!(
        cpu.peek(0x0023),
        0x00,
        "the OUT's own cycle still reads the old pin"
    );
    let report = cpu.take_pin().expect("pull-up");
    assert_eq!((report.pin, report.level), (0, Level::High));
}

#[test]
fn poke_does_not_report() {
    let mut cpu = Cpu::new();
    cpu.poke(0x24, 0x20);
    cpu.poke(0x25, 0x20);
    // A poke of PINB is not the toggle a store does.
    cpu.poke(0x23, 0x20);
    assert_eq!(cpu.peek(0x0025), 0x20, "PINB poke leaves PORTB");
    assert_eq!(cpu.take_pin(), None);
}

/// The host already holds PB0 low, so turning the pin into an output low
/// does not change the pad.
#[test]
fn an_output_at_the_host_level_reports_its_drive_at_the_same_level() {
    let mut cpu = Cpu::new();
    cpu.drive_pin(0, Level::Low);
    let _ = cpu.take_pin();
    cpu.load_words(&[imm(0xE000, 16, 0x01), out(16, 0x04)]);
    cpu.insns(2);
    let report = cpu.take_pin().expect("the drive changed");
    assert_eq!(
        (report.level, report.drive, report.cycle),
        (Level::Low, PinDrive::Low, 2)
    );
    assert_eq!(cpu.take_pin(), None);
}

/// Table 14-1. PB0 alternates a repeated store with a store that changes the
/// pin, as an output and as an input with its pull-up. `LDI` and `OUT` are
/// one cycle (DS40002198B, AVRe). The pin follows on the edge that ends the
/// `OUT` (DS40002061B Figure 14-4). A store of the value already held is not
/// an edge. A poke leaves that edge for the next store of the same bytes.
#[test]
fn an_unchanged_store_is_not_an_edge() {
    // Cycle 0 starts the first instruction. Each word below is one cycle.
    //  2 out PORTB=1, DDR=0  pull-up
    //  5 out PORTB=0         released
    //  8 out DDRB=1, PORT=0  output low
    // 11 out PORTB=1         output high
    // 14 out DDRB=0, PORT=1  pull-up, level stays high
    // 17 out PORTB=0         released
    // The out on the following cycle repeats the register and is not an edge.
    let program = [
        ldi(16, 0x01),
        out(16, 0x05),
        out(16, 0x05),
        ldi(16, 0x00),
        out(16, 0x05),
        out(16, 0x05),
        ldi(16, 0x01),
        out(16, 0x04),
        out(16, 0x04),
        ldi(16, 0x01),
        out(16, 0x05),
        out(16, 0x05),
        ldi(16, 0x00),
        out(16, 0x04),
        out(16, 0x04),
        ldi(16, 0x00),
        out(16, 0x05),
        out(16, 0x05),
    ];
    let mut cpu = Cpu::new();
    cpu.load_words(&program);
    cpu.insns(program.len() as u32);
    assert!(!cpu.is_stopped());
    assert_eq!(cpu.cycles(), program.len() as u64);
    let reports: Vec<_> = std::iter::from_fn(|| cpu.take_pin())
        .map(|report| (report.pin, report.level, report.drive, report.cycle))
        .collect();
    assert_eq!(
        reports,
        vec![
            (0, Level::High, PinDrive::PullUp, 2),
            (0, Level::Released, PinDrive::Off, 5),
            (0, Level::Low, PinDrive::Low, 8),
            (0, Level::High, PinDrive::High, 11),
            (0, Level::High, PinDrive::PullUp, 14),
            (0, Level::Released, PinDrive::Off, 17),
        ]
    );

    // §14.2.4. DDR then PORT drive PB0 high. The OUT of PORT retires at cycle
    // 3, and the IN in the next cycle still reads 0. The repeated OUT is not
    // a second edge. The IN after that repeat reads the driven pin. A low
    // output would not show: a floating pin also reads 0.
    let delayed = [
        ldi(16, 0x01),
        out(16, 0x04),
        out(16, 0x05),
        in_io(17, 0x03),
        out(16, 0x05),
        in_io(18, 0x03),
    ];
    let mut cpu = Cpu::new();
    cpu.load_words(&delayed);
    cpu.insns(delayed.len() as u32);
    assert_eq!(
        cpu.reg(17) & 1,
        0,
        "the cycle after the OUT still reads the old pin"
    );
    assert_eq!(
        cpu.reg(18) & 1,
        1,
        "visible once the repeated store has retired"
    );
    let edges: Vec<_> = std::iter::from_fn(|| cpu.take_pin())
        .map(|report| (report.pin, report.level, report.drive, report.cycle))
        .collect();
    assert_eq!(
        edges,
        vec![
            (0, Level::Low, PinDrive::Low, 2),
            (0, Level::High, PinDrive::High, 3),
        ]
    );

    // A poke of PORTB=1 plants the pull-up and does not report it. The OUT of
    // that same value is the store that does.
    let mut poked = Cpu::new();
    poked.poke(common::PORTB, 0x01);
    assert_eq!(poked.take_pin(), None);
    poked.load_words(&[ldi(16, 0x01), out(16, 0x05)]);
    poked.insns(2);
    let report = poked.take_pin().expect("poked pull-up");
    assert_eq!(
        (report.pin, report.level, report.drive, report.cycle),
        (0, Level::High, PinDrive::PullUp, 2)
    );
    assert_eq!(poked.take_pin(), None);

    // A poke of DDRB=1 plants an output low. PORTB is still 0, so the OUT
    // writes the byte already held and still publishes the drive.
    let mut poked = Cpu::new();
    poked.poke(common::DDRB, 0x01);
    assert_eq!(poked.take_pin(), None);
    poked.load_words(&[ldi(16, 0x00), out(16, 0x05)]);
    poked.insns(2);
    let report = poked.take_pin().expect("poked output");
    assert_eq!(
        (report.pin, report.level, report.drive, report.cycle),
        (0, Level::Low, PinDrive::Low, 2)
    );
    assert_eq!(poked.take_pin(), None);
}
