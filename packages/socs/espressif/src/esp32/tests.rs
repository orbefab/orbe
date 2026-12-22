use orbe_xtensa::Width;

use super::rom::Rom;
use super::*;

/// Both CPUs start here. The PRO CPU starts the APP CPU, waits for its word at `0x3ffb_0000`,
/// writes its own `CCOUNT` at the word after, and stores to an LEDC register.
///
/// ```text
///         j      begin
///         .align 4
/// mail:   .word  0x3ffb0000
/// dport:  .word  0x3ff00000
/// ledc:   .word  0x3ff59000
/// begin:  rsr.prid a2
///         extui  a2, a2, 0, 8
///         movi   a4, 0xab
///         l32r   a5, mail
///         beq    a2, a4, app
///         l32r   a6, dport
///         movi   a7, 1
///         s32i   a7, a6, 0x30
///         movi   a7, 0
///         s32i   a7, a6, 0x2c
/// wait:   l32i   a7, a5, 0
///         beqz   a7, wait
///         rsr.ccount a7
///         s32i   a7, a5, 4
///         l32r   a8, ledc
///         s32i   a7, a8, 0            // 0x4000_043d
///         j      .
/// app:    movi   a7, 100
/// count:  addi   a7, a7, -1
///         bnez   a7, count
///         movi   a7, 5
///         s32i   a7, a5, 0
///         j      .
/// ```
const TWO_CORES: &str = "060300000000fb3f0000f03f0090f53f20eb0320207442a0ab51faff47122361\
    faff72a00172660c72a00072660b7225001697ff70ea0372650181f4ff726800\
    06ffff72a06472c7ff5697ff72a00572650006ffff";

fn bytes(hex: &str) -> Vec<u8> {
    let digit = |at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap();
    (0..hex.len()).step_by(2).map(digit).collect()
}

fn chip(code: &str) -> Esp32 {
    let flash = Flash::new(vec![0xff; 1 << 22].into()).unwrap();
    Esp32::from_soc(Soc::new(
        Rom::with_reset_code(&bytes(code)),
        flash,
        Revision::V3,
        &[],
    ))
}

fn word(chip: &Esp32, addr: u32) -> u32 {
    let place = memory::place(addr).unwrap();
    chip.soc.memory.read(place, Width::Word)
}

#[test]
fn the_pro_cpu_starts_the_app_cpu_and_an_unkept_register_ends_the_run() {
    let mut whole = chip(TWO_CORES);
    let halt = whole.run_until(Tick(TICK_HZ));
    let Some(Halt::Fault(at, fault)) = halt else {
        panic!("{halt:?}");
    };
    assert_eq!((fault.core, fault.pc), (CoreId::Pro, 0x4000_043d));
    assert_eq!(
        fault.to_string(),
        "register 0x3ff59000 of the LED PWM (LEDC) is not simulated, \
         at PC 0x4000043d on the PRO CPU"
    );
    assert_eq!(word(&whole, 0x3ffb_0000), 5);
    assert_eq!(whole.cores.core(CoreId::App).pc(), 0x4000_0452);
    assert_eq!(
        whole.run_until(Tick(2 * TICK_HZ)),
        None,
        "it runs no further"
    );

    for step in [1, 7, 12, 13, 100, 999] {
        let mut split = chip(TWO_CORES);
        let mut limit = 0;
        let halt = loop {
            if let Some(halt) = split.run_until(Tick(limit)) {
                break halt;
            }
            limit += step;
        };
        assert_eq!(halt, Halt::Fault(at, fault), "steps of {step} ticks");
        assert_eq!(word(&split, 0x3ffb_0004), word(&whole, 0x3ffb_0004));
    }
}

/// `j .`, so nothing feeds the watchdogs that guard the boot.
const HANG: &str = "06ffff";

#[test]
fn a_boot_that_hangs_resets_the_same_however_the_run_splits() {
    let mut whole = chip(HANG);
    assert_eq!(whole.run_until(Tick(2 * TICK_HZ)), None);
    // Timer group 0's stage 0 holds 26,000,000 crystal cycles. Its reset leaves the RTC watchdog
    // counting, whose stage 0 holds 128,000 cycles of the 150 kHz clock. A reset waits for the
    // end of the 12 tick CPU cycle it falls in.
    use ResetCause::{RtcWatchdogRtc, Timer0Watchdog};
    let resets = [
        (Tick(312_000_000), Timer0Watchdog),
        (Tick(409_600_008), RtcWatchdogRtc),
        (Tick(721_600_008), Timer0Watchdog),
        (Tick(819_200_016), RtcWatchdogRtc),
    ];
    assert_eq!(whole.resets(), resets);
    let recorded = whole.soc.dport.recorded;
    assert_eq!(recorded, [0x4000_0400; 2], "where each CPU was");
    let mut split = chip(HANG);
    for limit in (0..=2 * TICK_HZ).step_by(7_777_777) {
        assert_eq!(split.run_until(Tick(limit)), None);
    }
    split.run_until(Tick(2 * TICK_HZ));
    assert_eq!(split.resets(), whole.resets());
}
