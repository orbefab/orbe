use orbe_xtensa::{Bus, Cause, Cycle, Exit, Width};

use super::rom::Rom;
use super::soc::{CoreBus, Step};
use super::*;

mod ahead;

/// Both CPUs start here. The PRO CPU starts the APP CPU, waits for its word at `0x3ffb_0000`,
/// writes its own `CCOUNT` at the word after, and stores to an LEDC register.
///
/// ```text
///         j      begin
///         .align 4
/// mail:   .word  0x3ffb0000
/// dport:  .word  0x3ff00000
/// i2s0:   .word  0x3ff4f000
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
///         l32r   a8, i2s0
///         s32i   a7, a8, 0            // 0x4000_043d
///         j      .
/// app:    movi   a7, 100
/// count:  addi   a7, a7, -1
///         bnez   a7, count
///         movi   a7, 5
///         s32i   a7, a5, 0
///         j      .
/// ```
const TWO_CORES: &str = "060300000000fb3f0000f03f00f0f43f20eb0320207442a0ab51faff47122361\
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
        "register 0x3ff4f000 of I2S0 is not simulated, \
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

/// A chip that hangs, with these stages of the RTC watchdog on from power-on: `3` resets the
/// system and `4` the RTC domain too.
fn guarded(stages: [u32; 4], hold: u32) -> Esp32 {
    let mut chip = chip(HANG);
    let config = (0..4).fold(1 << 31, |config, at| config | stages[at] << (28 - 3 * at));
    let holds = (0x90..=0x9c).step_by(4).map(|offset| (offset, hold));
    for (offset, value) in holds.chain([(0x8c, config)]) {
        let stored = chip.soc.rtc.write(Tick(0), offset, value);
        stored.expect("a register").expect("a setting that runs");
    }
    chip
}

#[test]
fn a_stage_of_the_rtc_watchdog_that_reset_the_system_gives_way_to_the_next() {
    use ResetCause::{RtcWatchdog, RtcWatchdogRtc, Timer0Watchdog};
    // Each stage holds 1500 cycles of the 150 kHz clock.
    let hold = TICK_HZ / 100;
    let mut once = guarded([3, 0, 0, 0], 1500);
    assert_eq!(once.run_until(Tick(3 * hold)), None);
    assert_eq!(once.resets(), [(Tick(hold), RtcWatchdog)]);

    let mut each = guarded([3; 4], 1500);
    assert_eq!(each.run_until(Tick(6 * hold)), None);
    let times: Vec<_> = each.resets().iter().map(|&(at, _)| at.0 / hold).collect();
    assert_eq!(times, [1, 2, 3, 4, 5, 6], "a hold apart");
    let mut split = guarded([3; 4], 1500);
    for limit in (0..=6 * hold).step_by(777_777) {
        assert_eq!(split.run_until(Tick(limit)), None);
    }
    split.run_until(Tick(6 * hold));
    assert_eq!(split.resets(), each.resets());

    // Timer group 0's watchdog runs out at the same tick, and the chip resets once.
    let both = Tick(312_000_000);
    for (stage, cause) in [(3, Timer0Watchdog), (4, RtcWatchdogRtc)] {
        let mut one = guarded([stage, 0, 0, 0], 97_500);
        assert_eq!(one.run_until(Tick(both.0 + hold)), None);
        assert_eq!(one.resets(), [(both, cause)]);
    }
}

#[test]
fn no_watchdog_is_due_as_the_chip_leaves_a_reset() {
    use ResetCause::*;
    for cause in [
        Software,
        Timer0Watchdog,
        Timer1Watchdog,
        RtcWatchdog,
        RtcWatchdogRtc,
    ] {
        for stage in [3, 4] {
            for hold in [0, 1, 7] {
                let mut chip = guarded([stage; 4], hold);
                let at = Cycle(1_000_000);
                chip.soc.settle(at);
                assert!(chip.soc.resets_at().unwrap().0 <= chip.soc.time(at));
                chip.soc.reset(cause, at);
                let next = chip.soc.resets_at().unwrap().0;
                assert!(next > chip.soc.time(at), "{cause:?}, {stage}, {hold}");
            }
        }
    }
}

#[test]
fn the_setup_of_the_psram_is_named() {
    let mut chip = chip(HANG);
    let mut store = |value| {
        let step = Step {
            core: CoreId::Pro,
            start: Cycle(0),
            other_sleeps: false,
            other_wakes: Cycle(u64::MAX),
            watched: None,
        };
        // `SPI_EXT3_REG` of SPI0, where the ROM stores 3 and IDF's PSRAM driver 1.
        let stored = CoreBus::new(&mut chip.soc, step).store(
            Cycle(0),
            flash::SPI0 + flash::EXT3,
            Width::Word,
            value,
        );
        stored.map_err(|_| chip.soc.fault.take().unwrap().to_string())
    };
    assert_eq!(store(3), Ok(()));
    let told = store(1).unwrap_err();
    assert!(told.starts_with("the external RAM (PSRAM)"), "{told}");
}

#[test]
fn a_store_to_flash_is_a_crash() {
    let mut chip = chip(HANG);
    let step = Step {
        core: CoreId::Pro,
        start: Cycle(0),
        other_sleeps: false,
        other_wakes: Cycle(u64::MAX),
        watched: None,
    };
    let mut store =
        |addr, value| CoreBus::new(&mut chip.soc, step).store(Cycle(0), addr, Width::Word, value);
    // `DPORT_PRO_CACHE_CTRL_REG` with the cache on, and nothing masked in `CTRL1`.
    store(0x3ff0_0040, 1 << 3).unwrap();
    store(0x3ff0_0044, 0).unwrap();
    for addr in [0x3f40_0000, 0x400d_0000] {
        let crash = Err(Exit::Fault(Cause::LoadStoreError));
        assert_eq!(store(addr, 1), crash, "{addr:#x}");
    }
}

/// A loop may skip passes over loads from SRAM, the ROM and flash, and over no register.
#[test]
fn the_words_a_skipped_pass_may_load_hold_still() {
    let mut chip = chip(HANG);
    let step = Step {
        core: CoreId::Pro,
        start: Cycle(0),
        other_sleeps: false,
        other_wakes: Cycle(u64::MAX),
        watched: None,
    };
    let bus = CoreBus::new(&mut chip.soc, step);
    let (rom, data) = (memory::ROM.start, flash::DATA.start);
    for steady in [0x3ffb_0000, 0x4008_0000, rom, data, flash::CODE.start] {
        assert!(bus.steady_word(Cycle(0), steady), "{steady:#x}");
    }
    for moves in [flash::SPI0, 0x3ff4_4000, 0x5000_0000] {
        assert!(!bus.steady_word(Cycle(0), moves), "{moves:#x}");
    }
}
