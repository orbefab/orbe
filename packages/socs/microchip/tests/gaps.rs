//! What the firmware reaches that the model does not run: a refusal stops the chip there, and a
//! note names a register it keeps without running, once per run. The checks are on for a host
//! that asks, as a timeline does, and off for a bare core.

use crate::common::runs::{MAIN, RETI, SEI, image, seen, step_until};
use crate::common::{imm, in_io, ldi, lds, out, sbi, spin, sts};

use orbe_mcu::{Fault, Mcu, Note, Unsupported};
use orbe_microchip::{
    Bootloader, Bridge, Cpu, FuseBytes, Refusal, Refused, StackOverflow, Unmodeled,
};
use orbe_model::Time;

const ACSR_IO: u16 = 0x30;
const SMCR_IO: u16 = 0x33;
const MCUCR_IO: u16 = 0x35;
const SPMCSR_IO: u16 = 0x37;
const OSCCAL: u16 = 0x0066;
const ADMUX: u16 = 0x007C;
const ADCSRB: u16 = 0x007B;
const ASSR: u16 = 0x00B6;
const TWBR: u16 = 0x00B8;
const TWSR: u16 = 0x00B9;
const TWAR: u16 = 0x00BA;
const TWCR: u16 = 0x00BC;
const TWAMR: u16 = 0x00BD;
const UCSR0C: u16 = 0x00C2;

const SLEEP: u16 = 0x9588;
const BREAK: u16 = 0x9598;
/// A word that decodes to no instruction.
const UNKNOWN: u16 = 0xFFFF;

fn ori(d: u16, k: u16) -> u16 {
    imm(0x6000, d, k)
}

fn run(words: &[u16], cycles: u64) -> Cpu {
    let mut cpu = Cpu::new();
    cpu.watch_gaps();
    cpu.load_words(words);
    cpu.run_until(cycles);
    cpu
}

fn setting(peripheral: &'static str, setting: &'static str) -> Refused {
    Refused::Setting {
        peripheral,
        setting,
    }
}

/// `ldi r16, value` then a store of r16 to data address `addr`, then a spin.
fn store(addr: u16, value: u8) -> Vec<u16> {
    let mut words = vec![ldi(16, u16::from(value))];
    words.extend(sts(16, addr));
    words.push(spin());
    words
}

fn refused(words: &[u16]) -> Option<Refused> {
    run(words, 5_000).refusal().map(|refusal| refusal.what)
}

#[test]
fn a_bare_core_runs_on_past_what_it_would_refuse() {
    let mut cpu = Cpu::new();
    cpu.load_words(&[UNKNOWN, ldi(16, 0x08), out(16, ACSR_IO), ldi(17, 1), spin()]);
    cpu.run_until(100);
    assert_eq!((cpu.refusal(), cpu.reg(17)), (None, 1));
}

#[test]
fn a_word_that_decodes_to_nothing_stops_the_chip_there() {
    let cpu = run(&[0x0000, UNKNOWN, spin()], 100);
    assert_eq!(
        cpu.refusal(),
        Some(Refusal {
            what: Refused::Instruction("unknown"),
            at: 1,
            pc: 1,
        })
    );
}

#[test]
fn a_read_of_acsr_with_the_comparator_on_stops_at_the_read() {
    // §23.1: ACO is AIN0 above AIN1, voltages the model does not have.
    let cpu = run(&[0x0000, in_io(16, ACSR_IO), spin()], 5_000);
    assert_eq!(
        cpu.refusal(),
        Some(Refusal {
            what: setting("AC", "aco_read"),
            at: 1,
            pc: 1,
        })
    );
}

#[test]
fn a_polled_acsr_stops_at_its_first_read_without_waiting_for_the_bound() {
    // `in`, `sbrs`, `rjmp` back: the second load shows the first was a use.
    let cpu = run(&[in_io(16, ACSR_IO), 0xFF05, 0xCFFD, spin()], 20);
    assert_eq!(
        cpu.refusal().map(|refusal| (refusal.what, refusal.pc)),
        Some((setting("AC", "aco_read"), 0))
    );
}

#[test]
fn turning_the_comparator_off_with_a_read_modify_write_is_no_use() {
    // `ACSR |= _BV(ACD)`, as power-saving code does, then reads with it off.
    let words = [
        in_io(16, ACSR_IO),
        ori(16, 0x80),
        out(16, ACSR_IO),
        in_io(17, ACSR_IO),
        spin(),
    ];
    assert_eq!(refused(&words), None);
}

#[test]
fn a_read_modify_write_that_leaves_the_comparator_on_is_a_use() {
    let words = [in_io(16, ACSR_IO), ori(16, 0x10), out(16, ACSR_IO), spin()];
    assert_eq!(refused(&words), Some(setting("AC", "aco_read")));
}

#[test]
fn the_comparator_interrupt_capture_and_bandgap_each_stop_the_chip() {
    for (bits, name) in [(0x08, "ACIE"), (0x04, "ACIC"), (0x40, "ACBG")] {
        let words = [ldi(16, bits), out(16, ACSR_IO), spin()];
        assert_eq!(refused(&words), Some(setting("AC", name)), "{name}");
    }
    // With ACD set the comparator is off, and its bits do nothing (§23.3.2).
    let words = [ldi(16, 0x80 | 0x08), out(16, ACSR_IO), spin()];
    assert_eq!(refused(&words), None);
}

#[test]
fn an_adc_trigger_on_the_comparator_stops_the_chip_only_while_it_is_on() {
    assert_eq!(refused(&store(ADCSRB, 0x01)), Some(setting("ADC", "ADTS")));
    let mut words = vec![ldi(16, 0x80), out(16, ACSR_IO)];
    words.extend(store(ADCSRB, 0x01));
    assert_eq!(refused(&words), None);
}

#[test]
fn reserved_adc_references_and_channels_stop_the_chip() {
    assert_eq!(refused(&store(ADMUX, 0x80)), Some(setting("ADC", "REFS")));
    for mux in 0x09..=0x0D {
        assert_eq!(
            refused(&store(ADMUX, 0x40 | mux)),
            Some(setting("ADC", "MUX")),
            "MUX {mux}"
        );
    }
    for mux in [0x00, 0x05, 0x08, 0x0E, 0x0F] {
        assert_eq!(refused(&store(ADMUX, 0x40 | mux)), None, "MUX {mux}");
    }
}

#[test]
fn moving_the_vectors_to_the_boot_section_stops_the_chip() {
    let words = [
        ldi(16, 0x01),
        out(16, MCUCR_IO),
        ldi(16, 0x02),
        out(16, MCUCR_IO),
        spin(),
    ];
    assert_eq!(
        run(&words, 100).refusal(),
        Some(Refusal {
            what: setting("CPU", "IVSEL"),
            at: 3,
            pc: 3,
        })
    );
    // PUD and the BOD sleep bits are modelled.
    let words = [ldi(16, 0x10), out(16, MCUCR_IO), spin()];
    assert_eq!(refused(&words), None);
}

#[test]
fn self_programming_stops_the_chip_at_spmcsr() {
    // §27.9.1. Every SPM that acts needs SPMEN set here first.
    let words = [ldi(16, 0x01), out(16, SPMCSR_IO), spin()];
    assert_eq!(refused(&words), Some(setting("BOOT_LOAD", "SPMCSR")));
    let words = [ldi(16, 0x21), out(16, SPMCSR_IO), spin()];
    assert_eq!(refused(&words), Some(setting("BOOT_LOAD", "SPMCSR")));
    let words = [ldi(16, 0x80), out(16, SPMCSR_IO), spin()];
    assert_eq!(
        refused(&words),
        Some(Refused::Interrupt {
            peripheral: "BOOT_LOAD"
        })
    );
}

#[test]
fn timer2_on_a_tosc_crystal_or_clock_stops_the_chip() {
    assert_eq!(refused(&store(ASSR, 0x20)), Some(setting("TC2", "AS2")));
    assert_eq!(refused(&store(ASSR, 0x40)), Some(setting("TC2", "EXCLK")));
    assert_eq!(refused(&store(ASSR, 0x00)), None);
}

#[test]
fn synchronous_and_reserved_usart_modes_stop_the_chip() {
    assert_eq!(
        refused(&store(UCSR0C, 0x46)),
        Some(setting("USART0", "synchronous"))
    );
    assert_eq!(
        refused(&store(UCSR0C, 0x86)),
        Some(setting("USART0", "UMSEL"))
    );
    assert_eq!(
        refused(&store(UCSR0C, 0x16)),
        Some(setting("USART0", "UPM"))
    );
    // 8N1, 8E1, and master SPI (UMSEL 11) are modelled.
    for value in [0x06, 0x26, 0xC0] {
        assert_eq!(refused(&store(UCSR0C, value)), None, "{value:#04x}");
    }
}

#[test]
fn a_reserved_sleep_mode_stops_the_chip_at_the_sleep() {
    let words = [ldi(16, 0b1001), out(16, SMCR_IO), SLEEP, spin()];
    assert_eq!(
        run(&words, 100).refusal(),
        Some(Refusal {
            what: Refused::Sleep,
            at: 2,
            pc: 2,
        })
    );
}

/// A `TWAR` store of `address << 1` and Wire's `TWCR = TWEN | TWIE | TWEA`, in either order.
/// Wire 1.8.6's `begin(address)` stores `TWCR` first, in `twi_init`, then `TWAR`.
fn wire_begin(address: Option<u8>, twar_first: bool) -> Vec<u16> {
    let mut twar = vec![];
    if let Some(address) = address {
        twar.push(ldi(16, u16::from(address) << 1));
        twar.extend(sts(16, TWAR));
    }
    let mut twcr = vec![ldi(16, 0x45)];
    twcr.extend(sts(16, TWCR));
    let mut words = if twar_first {
        [twar, twcr].concat()
    } else {
        [twcr, twar].concat()
    };
    words.push(spin());
    words
}

#[test]
fn twi_slave_is_refused_and_a_master_is_quiet() {
    for twar_first in [false, true] {
        let cpu = run(&wire_begin(Some(0x42), twar_first), 100);
        assert_eq!(
            cpu.refusal().map(|refusal| refusal.what),
            Some(setting("TWI", "slave")),
            "twar_first {twar_first}"
        );
        let master = run(&wire_begin(None, twar_first), 100);
        assert_eq!(master.refusal(), None);
        assert!(master.noted().is_empty());
    }
    // Setting a nonzero mask in TWAMR (bits 7:1) with TWEN | TWEA also enables slave address
    // matching (§22.9.6) and is refused in either write order; bit 0 is reserved and ignored.
    for twamr_first in [false, true] {
        let mut twamr = vec![ldi(16, 0x04)];
        twamr.extend(sts(16, TWAMR));
        let mut twcr = vec![ldi(16, 0x45)];
        twcr.extend(sts(16, TWCR));
        let mut words = if twamr_first {
            [twamr, twcr].concat()
        } else {
            [twcr, twamr].concat()
        };
        words.push(spin());
        assert_eq!(
            refused(&words),
            Some(setting("TWI", "slave")),
            "twamr_first {twamr_first}"
        );
    }
    // TWAMR bit 0 alone (reserved) or TWAMR = 0 with TWEN | TWEA stays quiet.
    let mut quiet = vec![ldi(16, 0x01)];
    quiet.extend(sts(16, TWAMR));
    quiet.push(ldi(16, 0x45));
    quiet.extend(sts(16, TWCR));
    quiet.push(spin());
    assert_eq!(refused(&quiet), None);
    // Wire's reset after a timeout loads TWAR, turns the TWI off and on, and stores the byte
    // back, which stays quiet. Any other store is refused: with no load of its own, with the
    // TWI on ever since the load or off at it, or of another address.
    let load = lds(17, TWAR).to_vec();
    let twcr = |value| [vec![ldi(16, value)], sts(16, TWCR).to_vec()].concat();
    let off_on = [twcr(0x00), twcr(0x45)].concat();
    let restore = [load.clone(), off_on.clone(), sts(17, TWAR).to_vec()].concat();
    let begin = |address: u16| [vec![ldi(16, address << 1)], sts(16, TWAR).to_vec()].concat();
    let after_twcr = |rest: &[Vec<u16>]| {
        let mut words = vec![ldi(16, 0x45)];
        words.extend(sts(16, TWCR));
        words.extend(rest.concat());
        words.push(spin());
        refused(&words)
    };
    let slave = Some(setting("TWI", "slave"));
    assert_eq!(after_twcr(&[restore.clone(), restore.clone()]), None);
    assert_eq!(after_twcr(&[begin(127)]), slave);
    assert_eq!(after_twcr(&[restore, off_on.clone(), begin(127)]), slave);
    assert_eq!(after_twcr(&[load.clone(), off_on, begin(8)]), slave);
    assert_eq!(after_twcr(&[load.clone(), twcr(0x45), begin(127)]), slave);
    let off_at_load = [twcr(0x00), load, twcr(0x45)].concat();
    assert_eq!(after_twcr(&[off_at_load, begin(127)]), slave);
    // Writing TWAR or TWAMR without TWEA | TWEN stays quiet.
    assert_eq!(refused(&store(TWAR, 0x84)), None);
    assert_eq!(refused(&store(TWAMR, 0x04)), None);
}

#[test]
fn break_is_a_nop_without_dwen_and_refused_with_dwen() {
    // Default fuses leave DWEN unprogrammed (high = 0xD9): BREAK acts as a 1-cycle NOP.
    let words = [BREAK, ldi(16, 0x5A), spin()];
    let cpu = run(&words, 20);
    assert_eq!(cpu.refusal(), None);
    assert!(!cpu.is_stopped());
    assert_eq!(cpu.reg(16), 0x5A);

    // With DWEN programmed (high bit 6 = 0), BREAK stops the core and refuses.
    let mut dwen = Cpu::new();
    dwen.set_fuses(0xFF, 0x99, 0xFF);
    dwen.watch_gaps();
    dwen.load_words(&words);
    dwen.run_until(20);
    assert!(dwen.is_stopped());
    assert_eq!(
        dwen.refusal().map(|refusal| refusal.what),
        Some(Refused::Instruction("break"))
    );
}

#[test]
fn a_start_below_about_18_khz_is_noted_for_its_hold_time() {
    // TWBR 255 and TWPS 3 is 16 MHz / (16 + 2 * 255 * 64) = 489 Hz.
    let start = |twbr: u8, twps: u8| {
        let mut words = vec![ldi(16, u16::from(twbr))];
        words.extend(sts(16, TWBR));
        words.push(ldi(16, u16::from(twps)));
        words.extend(sts(16, TWSR));
        words.push(ldi(16, 0xA4));
        words.extend(sts(16, TWCR));
        words.push(spin());
        run(&words, 100)
            .noted()
            .iter()
            .map(|noted| noted.what)
            .collect::<Vec<_>>()
    };
    assert_eq!(start(255, 3), [Unmodeled::TwiHoldTime]);
    // 100 kHz, as Wire runs.
    assert_eq!(start(72, 0), []);
}

#[test]
fn the_bridge_reports_the_refusal_as_its_fault_and_notes_as_unmodeled_registers() {
    let words: Vec<u16> = [store(OSCCAL, 0x80), vec![UNKNOWN]]
        .concat()
        .into_iter()
        .filter(|&word| word != spin())
        .collect();
    let flash: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
    let fuses = FuseBytes {
        low: 0xFF,
        high: 0xDE,
        extended: 0xFD,
    };
    let mut bridge = Bridge::new(16_000_000, fuses, Bootloader::None, &flash);
    bridge.power_on();
    let limit = Time::from_ps(100_000_000_000);
    let mut stops = vec![];
    while let Some(stop) = bridge.run_until(limit) {
        stops.push(stop.at);
    }
    // The power-on start from reset, Table 9-4 with `CKSEL0` 1 and `SUT` 11: 16K CK, 14 CK and
    // 65 ms. Then OSCCAL's store is at cycle 1; the unknown word at cycle 3, word 3, byte 6.
    let start = 16_384 + 14 + 1_040_000;
    let at = Time::from_ps((start + 3) * 62_500);
    assert_eq!(stops.last(), Some(&at));
    let (fault_at, fault) = bridge.fault().unwrap();
    assert_eq!(fault_at, at);
    assert!(matches!(
        fault,
        Fault::UnsupportedInstruction {
            op: "unknown",
            reason: Unsupported::Op,
            pc,
        } if pc.pc == 6
    ));
    let notes = bridge.notes(limit);
    assert_eq!(notes.len(), 1);
    let (
        note_at,
        Note::UnmodeledRegister {
            address,
            register,
            pc,
            write,
            kept,
        },
    ) = &notes[0]
    else {
        panic!("{notes:?}");
    };
    assert_eq!(
        (*note_at, *address, register.as_str(), pc.pc, *write, *kept),
        (
            Time::from_ps((start + 1) * 62_500),
            0x66,
            "OSCCAL",
            2,
            true,
            true
        )
    );
    assert!(
        bridge
            .notes(Time::from_ps((start + 1) * 62_500 - 1))
            .is_empty()
    );
}

const SPL_IO: u16 = 0x3D;
const SPH_IO: u16 = 0x3E;

fn push(r: u16) -> u16 {
    0x920F | (r << 4)
}

/// §7.5: the stack grows down from RAMEND, and a push under `0x0100` lands in the I/O
/// registers, as a sketch that runs out of RAM does. The first such push is noted, and the run
/// goes on, as the chip does.
#[test]
fn a_push_below_sram_is_noted_once_and_the_run_goes_on() {
    let words = [
        ldi(16, 0x01),
        out(16, SPH_IO),
        ldi(16, 0x01),
        out(16, SPL_IO),
        push(16),
        push(16),
        push(16),
        push(16),
        ldi(17, 1),
        spin(),
    ];
    let cpu = run(&words, 100);
    assert_eq!(
        cpu.stack_overflow(),
        Some(StackOverflow {
            at: 8,
            pc: 6,
            sp: 0x00FF,
        })
    );
    assert_eq!((cpu.refusal(), cpu.reg(17)), (None, 1));
}

const SREG_IO: u16 = 0x3F;
const TCCR0B_IO: u16 = 0x25;
const TCNT0_IO: u16 = 0x26;
const PORTB_IO: u16 = 0x05;
const TIFR0: u16 = 0x0035;
const TIMSK0: u16 = 0x006E;
const TIMER0_OVF: usize = 0x20;
const CLI: u16 = 0x94F8;

fn pop(d: u16) -> u16 {
    0x900F | (d << 4)
}

/// `st X, r`.
fn st_x(r: u16) -> u16 {
    0x920C | (r << 4)
}

/// avr-gcc's prologue for a frame that moves the stack pointer from `0x0110` to `0x00E0`,
/// then a push into it. `SPH` goes first, and `SREG` comes back before `SPL`, so the `OUT` to
/// `SREG` runs while the stack pointer reads `0x0010`.
fn prologue() -> Vec<u16> {
    vec![
        ldi(16, 0x01),
        out(16, SPH_IO),
        ldi(16, 0x10),
        out(16, SPL_IO),
        ldi(28, 0xE0),
        ldi(29, 0x00),
        in_io(0, SREG_IO),
        CLI,
        out(29, SPH_IO),
        out(0, SREG_IO),
        out(28, SPL_IO),
        push(16),
        ldi(17, 1),
        spin(),
    ]
}

/// The word of the push in [`prologue`].
const PROLOGUE_PUSH: u16 = 11;

fn watched(load: &dyn Fn(&mut Cpu)) -> Cpu {
    let mut cpu = Cpu::new();
    cpu.watch_gaps();
    load(&mut cpu);
    cpu
}

/// A run and the same program stepped one instruction at a time note the same store, and every
/// other state the host reads matches too.
fn noted_alike(load: &dyn Fn(&mut Cpu), limit: u64, label: &str) -> Option<StackOverflow> {
    let mut run = watched(load);
    let mut stepped = watched(load);
    run.run_until(limit);
    step_until(&mut stepped, limit);
    assert_eq!(run.stack_overflow(), stepped.stack_overflow(), "{label}");
    assert_eq!(seen(&mut run), seen(&mut stepped), "{label}");
    run.stack_overflow()
}

/// The `OUT` that restores `SREG` between `SPH` and `SPL` names its register, so it is not the
/// store that is noted, in a run as in a stepped core. A run once took that `OUT` inside its
/// free run and noted the push, while a stepped core noted the `OUT` with the passing value.
#[test]
fn an_avr_gcc_prologue_notes_the_push_in_a_run_as_in_a_stepped_core() {
    let words = prologue();
    let noted = noted_alike(&|cpu| cpu.load_words(&words), 100, "prologue");
    assert_eq!(
        noted,
        Some(StackOverflow {
            at: 11,
            pc: PROLOGUE_PUSH,
            sp: 0x00E0,
        })
    );
}

/// A pending interrupt makes a run step the `OUT` to `SREG` on the bus. With `I` clear the
/// Timer0 overflow waits through the whole prologue, and the push is still the store noted.
#[test]
fn a_pending_interrupt_leaves_the_prologue_noting_the_push() {
    let mut words = vec![
        ldi(16, 0xFF),
        out(16, TCNT0_IO),
        ldi(16, 0x01),
        out(16, TCCR0B_IO),
    ];
    words.extend(sts(16, TIMSK0));
    words.extend(prologue());
    let noted = noted_alike(&|cpu| cpu.load_words(&words), 100, "pending");
    let head = 6;
    assert_eq!(
        noted.map(|n| (n.pc, n.sp)),
        Some((head + PROLOGUE_PUSH, 0x00E0))
    );
    let mut cpu = watched(&|cpu| cpu.load_words(&words));
    cpu.run_until(100);
    assert_eq!(cpu.peek(TIFR0) & 1, 1, "the overflow waits");
}

/// With `I` set, a Timer0 overflow lands at each instruction of the prologue in turn. Whether
/// it lands before the move, inside it, or after it, a run and a stepped core note the same
/// store, and none notes the stack pointer the move passes through.
#[test]
fn an_interrupt_at_each_step_of_the_prologue_notes_alike() {
    for start in 0xE0..=0xFF_u16 {
        let mut main = vec![ldi(16, start), out(16, TCNT0_IO), ldi(16, 0x01)];
        main.extend(sts(16, TIMSK0));
        main.push(out(16, TCCR0B_IO));
        main.push(SEI);
        main.extend(prologue());
        let words = image(&main, &[TIMER0_OVF], &[RETI]);
        let noted = noted_alike(
            &|cpu| cpu.load_words(&words),
            400,
            &format!("TCNT0 {start:#04x}"),
        )
        .expect("the push or the interrupt entry is noted");
        assert!(noted.sp <= 0x00E0, "TCNT0 {start:#04x}: {noted:?}");
        assert!(
            usize::from(noted.pc) >= MAIN,
            "TCNT0 {start:#04x}: {noted:?}"
        );
    }
}

/// A sketch whose stack fills RAM to `0x0100` exactly pushes its last byte there and leaves the
/// stack pointer at `0x00FF`. Its stores to the registers under it, by address or through a
/// pointer, are not pushes, so nothing is noted.
#[test]
fn a_stack_full_to_the_last_byte_of_ram_is_not_noted() {
    let words = [
        ldi(16, 0x01),
        out(16, SPH_IO),
        ldi(16, 0x00),
        out(16, SPL_IO),
        ldi(26, 0x25),
        ldi(27, 0x00),
        push(16),
        out(16, PORTB_IO),
        st_x(16),
        pop(16),
        ldi(17, 1),
        spin(),
    ];
    let cpu = run(&words, 100);
    assert_eq!((cpu.stack_overflow(), cpu.reg(17)), (None, 1));
}

/// avr-libc's start-up code for a sketch whose variables end at `end`, then `main` at word
/// [`SKETCH_MAIN`]: the stack pointer to RAMEND, the loop that clears `.bss`, and the call.
fn sketch(end: u16, main: &[u16]) -> Vec<u16> {
    let [lo, hi] = end.to_le_bytes().map(u16::from);
    let mut words = vec![
        0x940C, // jmp 2
        2,
        ldi(28, 0xFF),
        ldi(29, 0x08),
        out(29, SPH_IO),
        out(28, SPL_IO),
        ldi(18, hi),
        ldi(26, 0x00),
        ldi(27, 0x01),
        0xC001, // rjmp to the compare
        0x921D, // st X+, r1
        imm(0x3000, 26, lo),
        0x07B2, // cpc r27, r18
        0xF7E1, // brne to the store
        0x940E, // call main
        SKETCH_MAIN,
        0x940C, // jmp to itself
        16,
    ];
    assert_eq!(words.len(), usize::from(SKETCH_MAIN));
    words.extend(main);
    words
}

const SKETCH_MAIN: u16 = 18;

/// A `main` with a frame of `bytes` bytes as avr-gcc opens one, and a push under it. `main`
/// runs with the stack pointer at `0x08FD`, so the push stores at `0x08FD - bytes`.
fn framed(bytes: u16) -> Vec<u16> {
    let [lo, hi] = bytes.to_le_bytes().map(u16::from);
    vec![
        in_io(28, SPL_IO),
        in_io(29, SPH_IO),
        imm(0x5000, 28, lo),
        imm(0x4000, 29, hi),
        in_io(0, SREG_IO),
        CLI,
        out(29, SPH_IO),
        out(0, SREG_IO),
        out(28, SPL_IO),
        push(16),
        ldi(17, 1),
        spin(),
    ]
}

/// The first store the stack makes over the sketch's variables, in a run as in a stepped core.
fn overwritten(words: &[u16]) -> Option<StackOverflow> {
    let mut run = watched(&|cpu| cpu.load_words(words));
    let mut stepped = watched(&|cpu| cpu.load_words(words));
    run.run_until(20_000);
    step_until(&mut stepped, 20_000);
    assert_eq!(run.data_overwritten(), stepped.data_overwritten());
    assert_eq!(seen(&mut run), seen(&mut stepped));
    assert_eq!((run.stack_overflow(), run.reg(17)), (None, 1));
    run.data_overwritten()
}

/// The sketch's variables end at `0x0300`. A push at `0x02FF` overwrites the last one, and a
/// push at `0x0300` is as close as a stack comes without a word.
#[test]
fn a_push_over_the_sketchs_variables_is_noted_and_one_beside_them_is_not() {
    let noted = overwritten(&sketch(0x0300, &framed(0x08FD - 0x02FF))).unwrap();
    assert_eq!((noted.pc, noted.sp), (SKETCH_MAIN + 9, 0x02FF));
    assert_eq!(overwritten(&sketch(0x0300, &framed(0x08FD - 0x0300))), None);
}

/// A store through a pointer can be one to a variable, so under a frame that reaches over the
/// variables it says nothing, not even at the stack pointer. No push has overwritten one yet.
#[test]
fn a_store_to_a_variable_under_a_large_frame_is_not_noted() {
    let mut main = framed(0x08FD - 0x02F0);
    let stores = [ldi(30, 0xF0), ldi(31, 0x02), 0x8300, 0x8301]; // st Z, r16 and std Z+1, r16
    main.splice(9..10, stores);
    assert_eq!(overwritten(&sketch(0x0300, &main)), None);
}

/// A program that loads its stack pointer from memory, as an RTOS does to switch tasks, or takes
/// it as an argument may keep a stack in a variable, so its pushes there overwrite nothing.
#[test]
fn a_stack_a_program_keeps_in_a_variable_is_not_noted() {
    let mut main = vec![ldi(16, 0x80)];
    main.extend(sts(16, 0x0100));
    main.push(ldi(16, 0x02));
    main.extend(sts(16, 0x0101));
    main.extend([
        ldi(26, 0x00),
        ldi(27, 0x01),
        0x91CD, // ld r28, X+
        out(28, SPL_IO),
        0x91DD, // ld r29, X+
        out(29, SPH_IO),
        push(16),
        ldi(17, 1),
        spin(),
    ]);
    assert_eq!(overwritten(&sketch(0x0300, &main)), None);

    let argument = [
        ldi(24, 0x80),
        ldi(25, 0x02),
        0x940E, // call past the next function, which returns the stack pointer
        SKETCH_MAIN + 7,
        in_io(24, SPL_IO),
        in_io(25, SPH_IO),
        0x9508, // ret
        in_io(0, SREG_IO),
        CLI,
        out(25, SPH_IO),
        out(0, SREG_IO),
        out(24, SPL_IO),
        push(16),
        ldi(17, 1),
        spin(),
    ];
    assert_eq!(overwritten(&sketch(0x0300, &argument)), None);
}

/// avr-gcc `-O0` stores a new stack pointer through `Z`, as C code that switches tasks does.
#[test]
fn a_stack_pointer_stored_through_a_pointer_is_not_noted() {
    let main = [
        ldi(24, 0x80),
        ldi(25, 0x02),
        ldi(30, 0x5D),
        ldi(31, 0x00),
        0x8391, // std Z+1, r25
        0x8380, // st Z, r24
        push(16),
        ldi(17, 1),
        spin(),
    ];
    assert_eq!(overwritten(&sketch(0x0300, &main)), None);
}

/// The linker puts the loop that copies `.data` before the one that clears `.bss` or after it.
/// Where `.data` does not end where `.bss` begins, one of them is not avr-libc's.
#[test]
fn a_sketch_with_data_and_bss_ends_where_its_bss_does() {
    let copy = |end| {
        [
            ldi(17, 0x01),
            ldi(26, 0x00),
            ldi(27, 0x01),
            ldi(30, 0x00),
            ldi(31, 0x00),
            0xC002, // rjmp to the compare
            0x9005, // lpm r0, Z+
            0x920D, // st X+, r0
            imm(0x3000, 26, end),
            0x07B1, // cpc r27, r17
            0xF7D9, // brne to the load
        ]
    };
    let noted = |at, data_end| {
        let mut words = sketch(0x0300, &framed(0x08FD - 0x02FF));
        words[7] = ldi(26, 0x20); // `.bss` begins at `0x0120`
        words.splice(at..at, copy(data_end));
        words[26] += 11;
        words[28] += 11;
        overwritten(&words).map(|store| store.sp)
    };
    assert_eq!(
        (noted(6, 0x20), noted(14, 0x20)),
        (Some(0x02FF), Some(0x02FF))
    );
    assert_eq!((noted(6, 0x30), noted(14, 0x30)), (None, None));
}

/// A sketch's own loop in `.init3` that clears RAM up to `0x08F0` is not the one that clears
/// `.bss`, so a push under `0x08F0` overwrites nothing.
#[test]
fn a_sketchs_own_loop_that_clears_ram_is_not_taken_for_the_start_up_codes() {
    let mut words = sketch(0x0300, &framed(0x20));
    let clear = [
        ldi(26, 0x00),
        ldi(27, 0x01),
        ldi(18, 0x08),
        0x921D, // st X+, r1
        imm(0x3000, 26, 0xF0),
        0x07B2, // cpc r27, r18
        0xF7E1, // brne to the store
    ];
    words.splice(6..6, clear);
    let call = usize::from(SKETCH_MAIN) - 3 + clear.len();
    words[call] += clear.len() as u16;
    words[call + 2] += clear.len() as u16;
    assert_eq!(overwritten(&words), None);
}

/// A stack that runs over the variables and on under SRAM is one fault, told as that alone.
#[test]
fn a_stack_that_goes_on_under_sram_is_told_once() {
    let words = |bytes| {
        let mut main = framed(bytes);
        // A push over the variables, then a loop of pushes that ends under `0x0100`.
        main.truncate(10);
        main.extend([ldi(17, 0x60), push(16), 0x951A, 0xF7E9, spin()]);
        sketch(0x0300, &main)
    };
    let told = |bytes| {
        let image: Vec<u8> = (words(bytes).iter())
            .flat_map(|w| w.to_le_bytes())
            .collect();
        let fuses = FuseBytes {
            low: 0xFF,
            high: 0xDE,
            extended: 0xFD,
        };
        let mut bridge = Bridge::new(16_000_000, fuses, Bootloader::None, &image);
        bridge.power_on();
        let limit = Time::from_ps(100_000_000_000);
        while bridge.run_until(limit).is_some() {}
        bridge.notes(limit)
    };
    let over_data = told(0x08FD - 0x02F0);
    assert!(
        matches!(
            over_data[..],
            [(_, Note::DataOverwritten { sp: 0x02F0, .. })]
        ),
        "{over_data:?}"
    );
    let under_sram = told(0x08FD - 0x0130);
    assert!(
        matches!(
            under_sram[..],
            [(_, Note::StackOverflow { sp: 0x00FF, .. })]
        ),
        "{under_sram:?}"
    );
}

/// §8.3: data memory ends at RAMEND, `0x08FF`. A load or store past it reaches no memory the
/// datasheet names, so the chip stops there rather than read a quiet 0.
#[test]
fn a_load_or_store_past_ramend_stops_the_chip_there() {
    let mut load = lds(16, 0x0900).to_vec();
    load.push(spin());
    assert_eq!(
        refused(&load),
        Some(Refused::Unsimulated {
            peripheral: "data memory",
            what: "a load past RAMEND (0x08FF)",
        })
    );
    assert_eq!(
        refused(&store(0xFFFF, 1)),
        Some(Refused::Unsimulated {
            peripheral: "data memory",
            what: "a store past RAMEND (0x08FF)",
        })
    );
}

const CLKPR: u16 = 0x0061;
const WDTCSR: u16 = 0x0060;
const EECR_IO: u16 = 0x1F;

/// Table 9-17, Table 11-2 and Table 8-1 mark `CLKPS` 1001 to 1111, `WDP` 1010 to 1111 and
/// `EEPM` 11 reserved. Each stops the chip where it would take effect: a `CLKPR` or `WDTCSR`
/// write inside its change window, and the `EEPE` that starts a write. The model once ignored
/// the first, ran the second as the shortest time-out and dropped the third.
#[test]
fn a_reserved_clkps_wdp_or_eepm_stops_the_chip_where_it_takes_effect() {
    let clkps = {
        let mut words = vec![ldi(16, 0x80)];
        words.extend(sts(16, CLKPR));
        words.push(ldi(16, 0x09));
        words.extend(sts(16, CLKPR));
        words.push(spin());
        words
    };
    assert_eq!(refused(&clkps), Some(setting("CPU", "CLKPS")));

    let wdp = {
        let mut words = vec![ldi(16, 0x18)];
        words.extend(sts(16, WDTCSR));
        words.push(ldi(16, 0x22));
        words.extend(sts(16, WDTCSR));
        words.push(spin());
        words
    };
    assert_eq!(refused(&wdp), Some(setting("WDT", "WDP")));

    // EEPM 11, then EEMPE and EEPE as `EEPROM.write` sets them.
    let eepm = [
        ldi(16, 0x30),
        out(16, EECR_IO),
        sbi(EECR_IO, 2),
        sbi(EECR_IO, 1),
        spin(),
    ];
    assert_eq!(refused(&eepm), Some(setting("EEPROM", "EEPM")));

    // Outside its window a reserved code changes nothing, on the chip as in the model.
    let mut quiet = vec![ldi(16, 0x09)];
    quiet.extend(sts(16, CLKPR));
    quiet.push(spin());
    assert_eq!(refused(&quiet), None);
}
