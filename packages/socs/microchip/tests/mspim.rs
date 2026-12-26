//! USART in SPI mode on the ATmega328P, from DS40002061B chapter 21.
//!
//! The baud generator is the free-running one from chapter 20. Table 21-1
//! makes one bit `2 × (UBRR + 1)` cycles, so XCK toggles every `UBRR + 1`.
//! A bit boundary is the next even baud tick at or after the `UDR` store
//! retires. `LDI` is 1 cycle and `STS` is 2, so the store's retire cycle is
//! known before the run.

use crate::common;
use common::Instructions;
use common::{UCSR0B, UDR0, ldi, lds, spin, sts};

use orbe_microchip::{Channel, Cpu, Level, SupplyChannel};

const UCSR0A: u16 = 0x00C0;
const UCSR0C: u16 = 0x00C2;
const UBRR0L: u16 = 0x00C4;
const UBRR0H: u16 = 0x00C5;
const DDRD: u16 = 0x002A;
const PORTD: u16 = 0x002B;

const TXEN: u8 = 1 << 3;
const RXEN: u8 = 1 << 4;
const UDRIE: u8 = 1 << 5;
const TXCIE: u8 = 1 << 6;
const RXCIE: u8 = 1 << 7;
const UDRE: u8 = 1 << 5;
const TXC: u8 = 1 << 6;
const RXC: u8 = 1 << 7;
const FE: u8 = 1 << 4;
const DOR: u8 = 1 << 3;
const UPE: u8 = 1 << 2;

const UMSEL: u8 = 0xC0;
const UDORD: u8 = 1 << 2;
const UCPHA: u8 = 1 << 1;
const UCPOL: u8 = 1 << 0;

/// PD1 is TXD/MOSI. PD4 is XCK. PD0 is RXD/MISO.
const PD1: u32 = 17;
const PD4: u32 = 20;

type LevelAt = (Level, u64);

fn pin_edges(cpu: &mut Cpu) -> (Vec<LevelAt>, Vec<LevelAt>) {
    let mut xck = Vec::new();
    let mut mosi = Vec::new();
    while let Some(report) = cpu.take_pin() {
        if report.pin == PD4 {
            xck.push((report.level, report.cycle));
        } else if report.pin == PD1 {
            mosi.push((report.level, report.cycle));
        }
    }
    (xck, mosi)
}

fn drain(cpu: &mut Cpu) {
    while cpu.take_pin().is_some() {}
}

/// `UCSRC` then `TXEN`/`RXEN`. Returns the cycle the next instruction starts.
fn arm(cpu: &mut Cpu, ubrr: u16, ucsrc: u8, ddr: u8) {
    cpu.poke(UBRR0L, ubrr as u8);
    cpu.poke(UBRR0H, (ubrr >> 8) as u8);
    cpu.poke(DDRD, ddr);
    cpu.poke(PORTD, 0);
    let mut words = vec![ldi(16, u16::from(ucsrc))];
    words.extend(sts(16, UCSR0C));
    words.push(ldi(16, u16::from(TXEN | RXEN)));
    words.extend(sts(16, UCSR0B));
    cpu.load_words(&words);
    cpu.insns(4);
    drain(cpu);
}

fn transfer(byte: u8) -> Vec<u16> {
    let mut words = vec![ldi(16, u16::from(byte))];
    words.extend(sts(16, UDR0));
    words.push(spin());
    words
}

/// Table 21-1 and the even baud tick. XCK idles at `UCPOL` from the `UCSRC`
/// store on, so its first edge is the leading one. TXD idles high after `TXEN` (§20.6.1, kept
/// for MSPIM by §21.2).
fn expect_frame(retire: u64, ubrr: u16, cpol: bool, cpha: bool, lsb: bool, byte: u8) -> Frame {
    let half = u64::from(ubrr) + 1;
    let mut tick = retire.div_ceil(half).max(1);
    if tick % 2 != 0 {
        tick += 1;
    }
    let boundary = tick * half;
    let idle = if cpol { Level::High } else { Level::Low };
    let mut xck_now = idle;
    let mut mosi_now = Level::High;
    let mut xck = Vec::new();
    let mut mosi = Vec::new();
    let note = |list: &mut Vec<LevelAt>, now: &mut Level, level: Level, at: u64| {
        if level != *now {
            list.push((level, at));
            *now = level;
        }
    };
    let bit = |index: u8| {
        let shift = if lsb { index } else { 7 - index };
        if (byte >> shift) & 1 == 1 {
            Level::High
        } else {
            Level::Low
        }
    };
    if !cpha {
        note(&mut mosi, &mut mosi_now, bit(0), boundary);
    }
    for index in 0u8..8 {
        let leading = boundary + (2 * u64::from(index) + 1) * half;
        let trailing = boundary + (2 * u64::from(index) + 2) * half;
        if cpha {
            note(&mut mosi, &mut mosi_now, bit(index), leading);
        }
        let lead = if cpol { Level::Low } else { Level::High };
        note(&mut xck, &mut xck_now, lead, leading);
        note(&mut xck, &mut xck_now, idle, trailing);
        if !cpha && index < 7 {
            note(&mut mosi, &mut mosi_now, bit(index + 1), trailing);
        }
    }
    Frame {
        xck,
        mosi,
        end: boundary + 16 * half,
    }
}

struct Frame {
    xck: Vec<LevelAt>,
    mosi: Vec<LevelAt>,
    end: u64,
}

fn run_frame(ubrr: u16, ucsrc: u8, byte: u8) -> (Cpu, u64) {
    let mut cpu = Cpu::new();
    arm(&mut cpu, ubrr, ucsrc, (1 << 1) | (1 << 4));
    let retire = cpu.cycles() + 3;
    cpu.load_words(&transfer(byte));
    let end = expect_frame(
        retire,
        ubrr,
        ucsrc & UCPOL != 0,
        ucsrc & UCPHA != 0,
        ucsrc & UDORD != 0,
        byte,
    )
    .end;
    cpu.run_until(end);
    (cpu, retire)
}

#[test]
fn table_21_1_bit_time_is_two_baud_ticks() {
    // UBRR 0 is fosc/2. UBRR 1 is fosc/4. UBRR 7 is fosc/16. The first XCK
    // edge is the leading edge after the even tick, not the `UDR` write.
    for ubrr in [0u16, 1, 7] {
        let (mut cpu, retire) = run_frame(ubrr, UMSEL, 0xA5);
        let want = expect_frame(retire, ubrr, false, false, false, 0xA5);
        let (xck, mosi) = pin_edges(&mut cpu);
        assert_eq!(xck, want.xck, "UBRR {ubrr} retire {retire}");
        assert_eq!(mosi, want.mosi, "UBRR {ubrr} retire {retire}");
        assert_eq!(cpu.take(Channel::Usart0), Some((0xA5, want.end)));
    }
}

#[test]
fn table_21_2_modes_and_both_data_orders() {
    // 0xA5 is 0b10100101. Mode bits are UCPOL (Table 21-2's column) and UCPHA.
    let cases = [
        (0u8, false, false),
        (UCPHA, false, true),
        (UCPOL, true, false),
        (UCPOL | UCPHA, true, true),
    ];
    for (bits, cpol, cpha) in cases {
        for (order, lsb) in [(0u8, false), (UDORD, true)] {
            let ucsrc = UMSEL | bits | order;
            let (mut cpu, retire) = run_frame(1, ucsrc, 0xA5);
            let want = expect_frame(retire, 1, cpol, cpha, lsb, 0xA5);
            let (xck, mosi) = pin_edges(&mut cpu);
            assert_eq!(xck, want.xck, "mode {bits:#x} order {order:#x}");
            assert_eq!(mosi, want.mosi, "mode {bits:#x} order {order:#x}");
        }
    }
}

#[test]
fn buffered_tx_keeps_udre_and_txc_and_has_no_gap() {
    // §21.5. Two `UDR` writes: the idle shifter takes the first immediately
    // (`UDRE` stays set) and the second waits (`UDRE` clears). The second
    // byte starts on the first byte's last trailing edge. `TXC` sets only
    // when the shifter goes idle (§21.6.1, same flag as the UART).
    let mut cpu = Cpu::new();
    arm(&mut cpu, 0, UMSEL, (1 << 1) | (1 << 4));
    let base = cpu.cycles();
    let mut words = vec![ldi(16, 0x11)];
    words.extend(sts(16, UDR0));
    words.push(ldi(17, 0x22));
    words.extend(sts(17, UDR0));
    words.push(spin());
    cpu.load_words(&words);
    let first = base + 3;
    let second = first + 3;
    cpu.run_until(second);
    assert_eq!(cpu.peek(UCSR0A) & UDRE, 0);
    assert_eq!(cpu.peek(UCSR0A) & TXC, 0);
    let end1 = expect_frame(first, 0, false, false, false, 0x11).end;
    cpu.run_until(end1);
    assert_eq!(cpu.peek(UCSR0A) & UDRE, UDRE);
    assert_eq!(cpu.peek(UCSR0A) & TXC, 0);
    let end2 = end1 + 16;
    cpu.run_until(end2);
    assert_eq!(cpu.peek(UCSR0A) & TXC, TXC);
    assert_eq!(cpu.take(Channel::Usart0), Some((0x11, end1)));
    assert_eq!(cpu.take(Channel::Usart0), Some((0x22, end2)));
}

#[test]
fn miso_comes_from_the_usart_channel_and_error_bits_read_zero() {
    // §21.2. Parity, framing, and the data-recovery logic are disabled, so
    // `FE`/`DOR`/`UPE` read as zero. `Channel::Usart0` is the MISO queue while `UMSEL` is 11.
    let mut supplied = Cpu::new();
    arm(&mut supplied, 0, UMSEL, (1 << 1) | (1 << 4));
    supplied.supply(SupplyChannel::Usart0, &[0x3C]);
    let retire = supplied.cycles() + 3;
    supplied.load_words(&transfer(0xA5));
    let end = expect_frame(retire, 0, false, false, false, 0xA5).end;
    supplied.run_until(end);
    assert_eq!(supplied.peek(UCSR0A) & RXC, RXC);
    supplied.load_words(&lds(17, UDR0));
    supplied.insns(1);
    assert_eq!(supplied.reg(17), 0x3C);
    assert_eq!(supplied.peek(UCSR0A) & (FE | DOR | UPE), 0);
    assert_eq!(supplied.peek(UCSR0A) & RXC, 0);
}

/// §21.2: MISO is the `RXD` pad, sampled on each sampling edge. With no bytes queued, the
/// shifter reads what the circuit drives on the pad, so a target that holds it low reads 0x00
/// and one that drives `0xA5` bit by bit reads 0xA5. The master once drove `RXD` high itself
/// and read 0xFF whatever was on the pin.
#[test]
fn miso_reads_the_rxd_pad_when_no_bytes_are_queued() {
    const PD0: u32 = 16;
    let mut held = Cpu::new();
    arm(&mut held, 0, UMSEL, (1 << 1) | (1 << 4));
    held.drive_pin(PD0, Level::Low);
    let retire = held.cycles() + 3;
    held.load_words(&transfer(0xFF));
    let end = expect_frame(retire, 0, false, false, false, 0xFF).end;
    held.run_until(end);
    held.load_words(&lds(17, UDR0));
    held.insns(1);
    assert_eq!(held.reg(17), 0x00);

    // A target that shifts out 0xA5 MSB first, setting each bit on XCK's falling edge in mode
    // 0, as an SPI target does.
    let mut driven = Cpu::new();
    arm(&mut driven, 7, UMSEL, (1 << 1) | (1 << 4));
    let reply = 0xA5u8;
    driven.drive_pin(PD0, Level::High);
    let retire = driven.cycles() + 3;
    driven.load_words(&transfer(0x00));
    let end = expect_frame(retire, 7, false, false, false, 0x00).end;
    let mut bit = 0;
    let level = |bit: u8| {
        if (reply >> (7 - bit)) & 1 == 1 {
            Level::High
        } else {
            Level::Low
        }
    };
    driven.drive_pin(PD0, level(0));
    while driven.cycles() < end {
        driven.insns(1);
        while let Some(report) = driven.take_pin() {
            if report.pin == PD4 && report.level == Level::Low && bit < 7 && report.cycle > retire {
                bit += 1;
                driven.drive_pin(PD0, level(bit));
            }
        }
    }
    driven.run_until(end);
    driven.load_words(&lds(17, UDR0));
    driven.insns(1);
    assert_eq!(driven.reg(17), reply);
}

#[test]
fn xck_is_silent_until_ddr_is_an_output() {
    // §21.3. DDR_XCK must be one. TXD is still forced by TXEN (§21.2).
    let mut cpu = Cpu::new();
    arm(&mut cpu, 0, UMSEL, 1 << 1);
    let retire = cpu.cycles() + 3;
    cpu.load_words(&transfer(0xA5));
    let end = expect_frame(retire, 0, false, false, false, 0xA5).end;
    cpu.run_until(end);
    assert_eq!(pin_edges(&mut cpu).0, Vec::<LevelAt>::new());
}

#[test]
fn rxc_txc_and_udre_use_the_usart_vectors() {
    // Table 12-6. USART_RX is vector 19 (word 0x24), UDRE is 20 (0x26),
    // TX is 21 (0x28). Entry clears TXC, the same as asynchronous mode.
    let mut rx = Cpu::new();
    arm(&mut rx, 0, UMSEL, (1 << 1) | (1 << 4));
    rx.poke(UCSR0B, TXEN | RXEN | RXCIE);
    rx.set_sreg(0x80);
    let retire = rx.cycles() + 3;
    let mut words = transfer(0xA5);
    words.resize(0x24, 0x0000);
    words.push(spin());
    rx.load_words(&words);
    let end = expect_frame(retire, 0, false, false, false, 0xA5).end;
    rx.run_until(end + 16);
    assert_eq!(rx.pc(), 0x0024);

    let mut tx = Cpu::new();
    arm(&mut tx, 0, UMSEL, (1 << 1) | (1 << 4));
    tx.poke(UCSR0B, TXEN | RXEN | TXCIE);
    tx.set_sreg(0x80);
    let retire = tx.cycles() + 3;
    let mut words = transfer(0xA5);
    words.resize(0x28, 0x0000);
    words.push(spin());
    tx.load_words(&words);
    let end = expect_frame(retire, 0, false, false, false, 0xA5).end;
    tx.run_until(end + 16);
    assert_eq!(tx.pc(), 0x0028);
    assert_eq!(tx.peek(UCSR0A) & TXC, 0);

    let mut udre = Cpu::new();
    arm(&mut udre, 0, UMSEL, (1 << 1) | (1 << 4));
    let base = udre.cycles();
    let mut words = vec![ldi(16, 0x11)];
    words.extend(sts(16, UDR0));
    words.push(ldi(17, 0x22));
    words.extend(sts(17, UDR0));
    words.push(spin());
    words.resize(0x26, 0x0000);
    words.push(spin());
    udre.load_words(&words);
    let first = base + 3;
    udre.run_until(first + 3);
    udre.poke(UCSR0B, TXEN | RXEN | UDRIE);
    udre.set_sreg(0x80);
    let end1 = expect_frame(first, 0, false, false, false, 0x11).end;
    udre.run_until(end1 + 16);
    assert_eq!(udre.pc(), 0x0026);
}

/// Stores 0xA5 to `UDR0`, then `value` to `reg` inside the byte. Returns the chip, the cycle the
/// `UDR0` store retires, and the one the second store does.
fn store_mid_byte(ubrr: u16, reg: u16, value: u8) -> (Cpu, u64, u64) {
    let mut cpu = Cpu::new();
    arm(&mut cpu, ubrr, UMSEL, (1 << 1) | (1 << 4));
    let retire = cpu.cycles() + 3;
    let mut words = transfer(0xA5);
    words.pop();
    words.extend([0; 100]);
    words.push(ldi(16, u16::from(value)));
    words.extend(sts(16, reg));
    words.push(spin());
    cpu.load_words(&words);
    (cpu, retire, retire + 103)
}

/// §20.11.5, which §21.8.5 keeps for this mode. A `UBRR0L` store reloads the baud counter at once,
/// so the byte's next clock edge comes a full new period after it, and the byte goes on. A
/// `UBRR0H` store takes effect from the next edge.
#[test]
fn a_baud_store_inside_a_byte_moves_its_clock_and_does_not_stop_it() {
    for (reg, value, half) in [(UBRR0L, 20, 21), (UBRR0L, 6, 7), (UBRR0H, 1, 277)] {
        let (mut cpu, retire, store) = store_mid_byte(20, reg, value);
        cpu.run_until(20_000);
        let (xck, _) = pin_edges(&mut cpu);
        let mut want = expect_frame(retire, 20, false, false, false, 0xA5).xck;
        let next = want.iter().position(|&(_, at)| at > store).unwrap();
        assert!(next > 0 && next < 16);
        let first = if reg == UBRR0L {
            store + half
        } else {
            want[next].1
        };
        for (k, edge) in want[next..].iter_mut().enumerate() {
            edge.1 = first + half * k as u64;
        }
        assert_eq!(xck, want, "{reg:#x} = {value}");
        assert_eq!(cpu.peek(UCSR0A) & (TXC | RXC), TXC | RXC);
        assert_eq!(cpu.take(Channel::Usart0), Some((0xA5, want[15].1)));
    }
}

/// §21.8.3. `TXEN` written to zero takes effect once the byte under way has gone out. `TXD` then
/// goes back to its port, low here, and `XCK` stays at its idle level (Table 14-10, `UMSEL`).
#[test]
fn txen_cleared_inside_a_byte_releases_txd_after_it() {
    let (mut cpu, retire, _) = store_mid_byte(20, UCSR0B, 0);
    cpu.run_until(20_000);
    let mut want = expect_frame(retire, 20, false, false, false, 0xA5);
    want.mosi.push((Level::Low, want.end));
    let (xck, mosi) = pin_edges(&mut cpu);
    assert_eq!((xck, mosi), (want.xck, want.mosi));
    assert_eq!(cpu.take(Channel::Usart0), Some((0xA5, want.end)));
}

/// Table 14-10: `UMSEL` hands `PD4` to `XCK`, whatever `TXEN` holds. With `UCPOL` 1 it idles high
/// (Table 21-2) from the `UCSR0C` store on, in either order of the two stores.
#[test]
fn xck_idles_at_ucpol_in_either_store_order() {
    let ucsrc = (UCSR0C, UMSEL | UCPOL);
    let ucsrb = (UCSR0B, TXEN);
    for (stores, at) in [([ucsrc, ucsrb], 3), ([ucsrb, ucsrc], 6)] {
        let mut cpu = Cpu::new();
        cpu.poke(DDRD, 1 << 4);
        let mut words = vec![];
        for (reg, value) in stores {
            words.push(ldi(16, u16::from(value)));
            words.extend(sts(16, reg));
        }
        words.push(spin());
        cpu.load_words(&words);
        cpu.run_until(100);
        assert_eq!(pin_edges(&mut cpu).0.last(), Some(&(Level::High, at)));
    }
}
