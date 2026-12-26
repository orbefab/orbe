//! One core that stalls the other through RTC_CNTL, the panic handler's first step, and what a
//! chip booted from flash does after: the crash it keeps, and the boot after both CPUs reset.

use super::*;
use crate::s3::{Crash, CrashKind};

const OPTIONS0: u8 = 0;
const SW_CPU_STALL: u8 = 0xbc;
const STORE6: u8 = 0xc8;
/// `RTC_CNTL_SW_STALL_PROCPU_C0` and `RTC_CNTL_SW_STALL_APPCPU_C0` at 2, and their `C1` at 0x21.
const PRO_C0: u8 = 2 << 2;
const APP_C0: u8 = 2;
const PRO_C1: u32 = 0x21 << 26;
const APP_C1: u32 = 0x21 << 20;
/// IDF v5.5.5's `RST_REASON_BIT` words for `ESP_RST_PANIC` and `ESP_RST_TASK_WDT`.
const PANIC: u32 = 1 << 31 | 4 << 16 | 4;
const TASK_WDT: u32 = 1 << 31 | 6 << 16 | 6;
/// `PS` with the user vectors and window checks on, and no level masked.
const USER: u32 = 1 << 18 | 1 << 5;
const ILL: [u8; 3] = [0, 0, 0];

/// SRAM a flash image of the tests loads, and an SRAM word no boot writes.
const CODE: u32 = 0x4038_0000;
const VECTORS: u32 = CODE + 0x1000;
const APP_CODE: u32 = CODE + 0x2000;
const COUNT: u32 = 0x3fcb_0000;

/// A chip booted from a flash image of `programs`, at the first one's entry, with GPIO4 and
/// GPIO21 netted.
fn booted(programs: &[&Program]) -> Esp32s3 {
    let rom = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../packages/scene/rom/esp32s3_rev0_rom.elf"
    ))
    .expect("the pinned ROM ELF");
    let mut flash = vec![0xff; 0x1000];
    let segments: Vec<Segment> = programs
        .iter()
        .map(|program| {
            let image = program.image();
            let offset = flash.len() as u32;
            flash.extend(&image);
            Segment {
                addr: program.base,
                offset,
                len: image.len() as u32,
            }
        })
        .collect();
    let boot = Boot {
        rom: &rom,
        flash: flash.into(),
        entry: programs[0].entry(),
        segments: &segments,
    };
    Esp32s3::boot(&[4, 21], boot)
}

/// The PRO CPU of a booted chip starts the APP CPU at `entry` and runs on.
fn starts(entry: u32) -> Program {
    let mut pro = Program::at(CODE, &[SYSTEM, entry]);
    pro.l32r(2, 0)
        .l32r(4, 1)
        .s32i(4, 2, 4)
        .movi(3, 6)
        .s32i(3, 2, 0)
        .movi(3, 2)
        .s32i(3, 2, 0)
        .raw(&LOOP);
    pro
}

/// Takes exceptions at the user vector of the `VECBASE` in literal `vectors`, with the `PS` in
/// literal `ps`.
fn takes_exceptions(program: &mut Program, vectors: usize, ps: usize) {
    program
        .l32r(2, vectors)
        .wsr(2, VECBASE)
        .l32r(2, ps)
        .wsr(2, PS)
        .rsync();
}

/// At `at`, what the APP CPU does in IDF's panic handler and `esp_restart_noos`: stall the PRO
/// CPU, record `reason`, then reset the PRO CPU, let it go and reset itself.
fn panics(at: u32, reason: u32) -> Program {
    let mut handler = Program::at(at - 12, &[RTC_CNTL, PRO_C1, reason]);
    handler
        .l32r(2, 0)
        .movi(3, PRO_C0)
        .s32i(3, 2, OPTIONS0)
        .l32r(4, 1)
        .s32i(4, 2, SW_CPU_STALL)
        .l32r(4, 2)
        .s32i(4, 2, STORE6)
        .movi(3, PRO_C0 | 1 << 5)
        .s32i(3, 2, OPTIONS0)
        .movi(3, 0)
        .s32i(3, 2, OPTIONS0)
        .s32i(3, 2, SW_CPU_STALL)
        .movi(3, 1 << 4)
        .s32i(3, 2, OPTIONS0)
        .raw(&LOOP);
    handler
}

/// What a run of `chip` through `through` shows, with its crashes, which runs split otherwise
/// show too. The run ends with no fault.
fn crashes(make: impl Fn() -> Esp32s3, through: u64) -> (Vec<Crash>, [PadDrive; 2]) {
    let run = |step: u64| {
        let mut chip = make();
        let mut limit = 0;
        while limit < through {
            limit = (limit + step).min(through);
            while let Some(halt) = chip.run_until(c(limit)) {
                assert!(!matches!(halt, Halt::Fault(..)), "{halt:?}");
            }
        }
        let drives = [chip.drive(4), chip.drive(21)];
        (chip.crashes().to_vec(), drives)
    };
    let whole = run(through);
    for step in [997, 4_001] {
        assert_eq!(run(step), whole, "steps of {step} cycles");
    }
    whole
}

/// The APP CPU stalls the PRO CPU, which toggles GPIO4, raises its interrupt line, and lets it go
/// after two delays of 40 passes, at least 320 cycles. The PRO CPU runs no step meanwhile, takes the interrupt once it
/// runs again, and its cycle count went on.
#[test]
fn a_stalled_pro_cpu_runs_nothing_and_takes_its_interrupt_after() {
    let literals = [
        SYSTEM,
        APP + 8,
        PRO_VECTORS,
        INTERRUPT_CORE0 + 4 * 79,
        GPIO,
        GPIO4,
    ];
    let mut pro = Program::new(&literals);
    pro.l32r(2, 2)
        .wsr(2, VECBASE)
        .l32r(2, 3)
        .movi(3, 1)
        .s32i(3, 2, 0)
        .movi(3, 2)
        .wsr(3, INTENABLE)
        .movi(3, 0)
        .wsr(3, PS)
        .rsync()
        .l32r(5, 4)
        .l32r(6, 5)
        .s32i(6, 5, 0x24)
        .l32r(2, 0)
        .l32r(4, 1)
        .release();
    let top = pro.pc();
    pro.s32i(6, 5, 0x08).s32i(6, 5, 0x0c).j(top);
    let mut app_code = Program::at(APP - 4, &[RTC_CNTL, PRO_C1, SYSTEM]);
    app_code
        .l32r(2, 0)
        .l32r(3, 1)
        .l32r(7, 2)
        .delay(5, 40)
        .movi(4, PRO_C0)
        .s32i(3, 2, SW_CPU_STALL)
        .s32i(4, 2, OPTIONS0)
        .delay(5, 40)
        .movi(4, 1)
        .s32i(4, 7, 0x30)
        .delay(5, 40)
        .movi(4, 0)
        .s32i(4, 2, OPTIONS0)
        .raw(&LOOP);
    let handler = pads_high(PRO_VECTORS + 0x300, GPIO21);
    let rom = boot_rom();
    let make = || chip(&pro, &rom, &[&app_code, &handler]);
    let seen = however_split(make, 1_000);
    let toggled = pad(&seen, 0);
    let interrupted = pad(&seen, 1);
    let last = toggled.last().expect("GPIO4 toggles").0;
    assert!(toggled.len() > 20, "{} changes", toggled.len());
    let gaps = toggled.windows(2).map(|pair| pair[1].0.0 - pair[0].0.0);
    assert!(
        gaps.max() <= Some(10 * XTAL),
        "GPIO4 toggled up to the stall"
    );
    let held = interrupted[0].0.0 - last.0;
    assert!(
        (c(320).0..c(400).0).contains(&held),
        "GPIO21 changed {held} ticks after the last toggle"
    );
    let mut chip = make();
    while chip.run_until(c(1_000)).is_some() {}
    let core = chip.cores.core(CoreId::Pro);
    assert_eq!(u64::from(core.special(Sr::Ccount)), core.cycle().0);
    assert_eq!(chip.crashes(), [], "a stall by a sound program is no crash");
}

/// With the PRO CPU stalled and the APP CPU after it, no core is left to let either go. Only a
/// watchdog ends that, and with none on the run ends at the stall.
#[test]
fn a_chip_with_both_cpus_stalled_waits_for_its_watchdog() {
    let mut pro = Program::new(&[SYSTEM, APP + 12]);
    pro.l32r(2, 0).l32r(4, 1).release().raw(&LOOP);
    let mut app_code = Program::at(APP, &[RTC_CNTL, PRO_C1, PRO_C1 | APP_C1]);
    app_code
        .l32r(2, 0)
        .l32r(3, 1)
        .movi(4, PRO_C0)
        .s32i(3, 2, SW_CPU_STALL)
        .s32i(4, 2, OPTIONS0)
        .l32r(3, 2)
        .movi(4, PRO_C0 | APP_C0)
        .s32i(3, 2, SW_CPU_STALL)
        .s32i(4, 2, OPTIONS0)
        .raw(&LOOP);
    let end = |mut chip: Esp32s3| {
        std::iter::from_fn(|| chip.run_until(c(100_000_000)))
            .find_map(|halt| match halt {
                Halt::Fault(_, fault) => Some(fault),
                _ => None,
            })
            .expect("the run ends")
    };
    let quiet = chip(&pro, &boot_rom(), &[&app_code]);
    let refused = Refused::Register("RTC_CNTL", "pro_cpu_stall");
    assert!(matches!(end(quiet), Fault::Refused(why, _) if why == refused));
    let mut watched = chip(&pro, &boot_rom(), &[&app_code]);
    watched.soc.watchdogs = Watchdogs::new(XTAL);
    assert_eq!(end(watched), TIMG0_FLASHBOOT);
}

/// The PRO CPU of a booted chip resets itself with no APP CPU running, and the chip boots again:
/// the program starts over, SRAM it wrote and a pad it raised stay, and there is no crash. A chip
/// with a program loaded into its SRAM has no boot to run, so its run ends.
#[test]
fn a_reset_of_the_pro_cpu_boots_a_flash_chip_again() {
    let mut pro = Program::at(CODE, &[COUNT, GPIO, GPIO4, GPIO21, RTC_CNTL]);
    pro.l32r(2, 0).l32i(3, 2, 0).l32r(5, 1);
    let again = pro.pc() + 3 + 5 * 3 + 3 + 3 + 3;
    pro.bnez(3, again)
        .movi(3, 1)
        .s32i(3, 2, 0)
        .l32r(6, 2)
        .s32i(6, 5, 0x24)
        .s32i(6, 5, 0x08)
        .l32r(2, 4)
        .movi(3, 1 << 5)
        .s32i(3, 2, OPTIONS0);
    assert_eq!(pro.pc(), again);
    pro.l32r(6, 3).s32i(6, 5, 0x24).s32i(6, 5, 0x08).raw(&LOOP);
    let (found, drives) = crashes(|| booted(&[&pro]), 50_000);
    assert_eq!(found, []);
    assert_eq!(drives[1], PadDrive::High, "the program started over");
    let loaded = [(CODE, pro.image())];
    let segments = loaded.iter().map(|(at, bytes)| (*at, bytes.as_slice()));
    let mut elf = Esp32s3::new(&[4, 21], pro.entry(), segments, None);
    let end = std::iter::from_fn(|| elf.run_until(c(50_000))).last();
    let unreadable = ResetCause::Unreadable;
    assert!(matches!(end, Some(Halt::Fault(_, Fault::FaultRestart(why, _))) if why == unreadable));
    assert_eq!(elf.drive(21), PadDrive::Off);
}

/// The APP CPU faults on every boot, and its handler does what IDF's panic handler does. Each
/// boot has one crash, with the exception, the core and the PC of the instruction.
#[test]
fn each_boot_that_panics_is_one_crash() {
    let mut app_code = Program::at(APP_CODE, &[VECTORS, USER]);
    takes_exceptions(&mut app_code, 0, 1);
    let ill = app_code.pc();
    app_code.raw(&ILL);
    let pro = starts(app_code.entry());
    let handler = panics(VECTORS + 0x340, PANIC);
    let (found, _) = crashes(|| booted(&[&pro, &app_code, &handler]), 200_000);
    assert!(found.len() > 2, "{found:?}");
    for crash in &found {
        assert_eq!(crash.core, CoreId::App);
        assert_eq!(crash.pc, Some(ill));
        assert_eq!(crash.kind, CrashKind::Exception(Cause::IllegalInstruction));
    }
    assert!(found.is_sorted_by(|a, b| a.at < b.at));
}

/// The APP CPU of a booted chip jumps to `target`, with `handler` at its user vector.
fn jumps(target: u32, handler: &Program) -> Esp32s3 {
    let mut app_code = Program::at(APP_CODE, &[VECTORS, USER, target]);
    takes_exceptions(&mut app_code, 0, 1);
    // jx a2
    app_code.l32r(2, 2).raw(&[0xa0, 0x02, 0x00]);
    let pro = starts(app_code.entry());
    booted(&[&pro, &app_code, handler])
}

/// A jump to data, as through an overwritten function pointer, is a crash with the address as its
/// PC. The data RAM and the flash data window refuse the fetch, and `EXCVADDR` holds the word it
/// asked for. Where nothing is, the fetch reads an illegal instruction, which sets no `EXCVADDR`.
/// A run split otherwise shows the same.
#[test]
fn a_jump_to_data_or_to_nothing_is_a_crash() {
    let (refused, ill) = (Cause::InstructionFetchError, Cause::IllegalInstruction);
    let handler = panics(VECTORS + 0x340, PANIC);
    for (target, cause) in [
        (0x3fc8_8000, refused),
        (0x3fc9_6ad8, refused),
        (0x3fcf_ffff, refused),
        (0x3c00_0000, refused),
        (0x3c03_8bd7, refused),
        (0x3dff_fffc, refused),
        (0x2000_0000, ill),
        (0x2978_2528, ill),
        (0x3bff_fffc, ill),
        (0x4400_0000, ill),
        (0x4fff_4fff, ill),
        (0x6010_0000, ill),
        (0x6c61_5674, ill),
        (0x6d75_645f, ill),
        (0x7fff_fffc, ill),
    ] {
        let mut chip = jumps(target, &handler);
        let crash = (0..20_000).find_map(|cycle| {
            while let Some(halt) = chip.run_until(c(cycle)) {
                assert!(!matches!(halt, Halt::Fault(..)), "{halt:?}");
            }
            chip.crashes().first().copied()
        });
        let crash = crash.expect("a crash");
        assert_eq!((crash.core, crash.pc), (CoreId::App, Some(target)));
        assert_eq!(crash.kind, CrashKind::Exception(cause), "at {target:#x}");
        let core = chip.cores.core(CoreId::App);
        assert_eq!(core.special(Sr::ExcCause), cause as u32);
        let word = if cause == refused { target & !3 } else { 0 };
        assert_eq!(core.special(Sr::ExcVaddr), word, "at {target:#x}");
    }
    crashes(|| jumps(0x3fc9_6ad8, &handler), 50_000);
}

/// Where no board shows what a fetch does, it ends the run: a gap between the data windows, the
/// ROM's data window, two gaps on the instruction bus, an instruction window page the MMU maps
/// to nothing, RTC slow memory, a peripheral, and the gap below RTC fast memory.
#[test]
fn a_jump_to_an_address_no_board_showed_ends_the_run() {
    let handler = panics(VECTORS + 0x340, PANIC);
    for target in [
        0x3e00_0000,
        0x3ff0_0000,
        0x4006_0000,
        0x4141_4140,
        0x43ff_0000,
        0x5000_0000,
        0x5000_2000,
        0x6000_4000,
        0x600f_dffc,
    ] {
        let mut chip = jumps(target, &handler);
        let fault = std::iter::from_fn(|| chip.run_until(c(20_000))).find_map(|halt| match halt {
            Halt::Fault(_, fault) => Some(fault),
            _ => None,
        });
        assert_eq!(fault, Some(Fault::UnmappedFetch(app(target))));
        assert_eq!(chip.crashes(), []);
    }
}

/// RTC fast memory holds code as well as data, so a jump there runs it.
#[test]
fn a_jump_to_rtc_fast_memory_runs_its_code() {
    let code = pads_high(0x600f_e100, GPIO21);
    let mut chip = jumps(code.entry(), &code);
    while let Some(halt) = chip.run_until(c(20_000)) {
        assert!(!matches!(halt, Halt::Fault(..)), "{halt:?}");
    }
    assert_eq!(chip.drive(21), PadDrive::High);
    assert_eq!(chip.crashes(), []);
}

/// The task watchdog's handler records its reason and then panics with no exception, so its crash
/// has no PC.
#[test]
fn a_task_watchdog_that_panics_is_a_crash_of_its_own() {
    let mut app_code = Program::at(APP_CODE, &[RTC_CNTL, TASK_WDT]);
    app_code.l32r(2, 0).l32r(3, 1).s32i(3, 2, STORE6).j(VECTORS);
    let pro = starts(app_code.entry());
    let handler = panics(VECTORS, TASK_WDT);
    let (found, _) = crashes(|| booted(&[&pro, &app_code, &handler]), 100_000);
    let crash = found.first().expect("a crash");
    assert_eq!((crash.kind, crash.pc), (CrashKind::TaskWatchdog, None));
}

/// A program for one core stalls no other, so its crash shows when it resets the chip: FreeRTOS's
/// breakpoint at the end of a stack is a stack canary, and the other one a plain debug exception.
#[test]
fn a_panic_that_stalls_no_core_is_a_crash_at_the_reset() {
    for (address, control, kind) in [
        (145, 161, CrashKind::StackCanary),
        (144, 160, CrashKind::Debug),
    ] {
        let mut pro = Program::at(CODE, &[VECTORS, USER, COUNT, 0x8000_003f]);
        takes_exceptions(&mut pro, 0, 1);
        pro.l32r(2, 2).wsr(2, address).l32r(3, 3).wsr(3, control);
        let store = pro.pc();
        pro.s32i(3, 2, 0).raw(&LOOP);
        let mut handler = Program::at(VECTORS + 0x280 - 8, &[RTC_CNTL, PANIC]);
        handler
            .l32r(2, 0)
            .l32r(3, 1)
            .s32i(3, 2, STORE6)
            .movi(3, 1 << 5)
            .s32i(3, 2, OPTIONS0)
            .raw(&LOOP);
        let (found, _) = crashes(|| booted(&[&pro, &handler]), 20_000);
        let crash = found.first().expect("a crash");
        assert_eq!((crash.core, crash.kind), (CoreId::Pro, kind));
        assert_eq!(crash.pc, Some(store));
    }
}

/// A reset with no reason recorded, as `esp_restart` makes, is no crash. The second boot raises
/// GPIO21.
#[test]
fn a_restart_from_the_app_cpu_is_no_crash() {
    let restart = panics(APP_CODE, 0);
    let second = pads_high(APP_CODE + 0x100, GPIO21);
    let literals = [SYSTEM, restart.entry(), COUNT, second.entry()];
    let mut pro = Program::at(CODE, &literals);
    pro.l32r(5, 2).l32i(3, 5, 0).l32r(2, 0).l32r(4, 1);
    let first = pro.pc() + 3 + 3;
    pro.beqz(3, first).l32r(4, 3);
    assert_eq!(pro.pc(), first);
    pro.movi(3, 1)
        .s32i(3, 5, 0)
        .s32i(4, 2, 4)
        .movi(3, 6)
        .s32i(3, 2, 0)
        .movi(3, 2)
        .s32i(3, 2, 0)
        .raw(&LOOP);
    let (found, drives) = crashes(|| booted(&[&pro, &restart, &second]), 100_000);
    assert_eq!(found, []);
    assert_eq!(drives[1], PadDrive::High, "the second boot ran");
}

/// The chip booted with an APP CPU that makes `writes`, then restarts the chip, and the fault
/// that ends its run.
fn fault_after(writes: &[(u32, u32)]) -> Option<Fault> {
    let literals: Vec<u32> = writes.iter().flat_map(|&(at, word)| [at, word]).collect();
    let mut app_code = Program::at(APP_CODE, &literals);
    for k in 0..writes.len() {
        app_code.l32r(2, 2 * k).l32r(3, 2 * k + 1).s32i(3, 2, 0);
    }
    app_code.j(VECTORS);
    let pro = starts(app_code.entry());
    let mut chip = booted(&[&pro, &app_code, &panics(VECTORS, 0)]);
    std::iter::from_fn(|| chip.run_until(c(100_000))).find_map(|halt| match halt {
        Halt::Fault(_, fault) => Some(fault),
        _ => None,
    })
}

/// ESP-IDF sets the CPU to the crystal on its way to a restart, which halves the APB clock an LEDC
/// timer counts, and resets MCPWM while its timers count. Each store ends a run that does not
/// restart. Behind the stall of the PRO CPU they run on into the next boot.
#[test]
fn a_restart_under_running_pwm_runs_on() {
    let stall = [(RTC_CNTL, u32::from(PRO_C0)), (RTC_CNTL + 0xbc, PRO_C1)];
    let crystal = (SYSTEM + 0x60, 0);
    let reset = (SYSTEM + 0x20, 1 << 17);
    for (on, store, block, setting) in [
        (ledc_on(1), crystal, "LEDC", "clock_change_while_running"),
        (mcpwm::servo_on(), reset, "MCPWM0", "reset_while_running"),
    ] {
        let why = Refused::Register(block, setting);
        let alone = [on.as_slice(), &[store]].concat();
        assert!(matches!(fault_after(&alone), Some(Fault::Refused(end, _)) if end == why));
        let restart = [on.as_slice(), &stall, &[store]].concat();
        assert_eq!(fault_after(&restart), None, "{block}");
    }
}

/// An APP CPU that resets the PRO CPU and runs on would run beside a boot ROM the model does not
/// run, so the run ends 1,000 cycles later.
#[test]
fn a_reset_pro_cpu_beside_a_running_app_cpu_ends_the_run() {
    let mut app_code = Program::at(APP_CODE, &[RTC_CNTL]);
    app_code
        .l32r(2, 0)
        .movi(3, 1 << 5)
        .s32i(3, 2, OPTIONS0)
        .raw(&LOOP);
    let pro = starts(app_code.entry());
    let mut chip = booted(&[&pro, &app_code]);
    let fault = std::iter::from_fn(|| chip.run_until(c(100_000)))
        .find(|halt| matches!(halt, Halt::Fault(..)))
        .expect("the run ends");
    let refused = Refused::Register("RTC_CNTL", "pro_cpu_reset");
    assert!(matches!(fault, Halt::Fault(_, Fault::Refused(why, _)) if why == refused));
}
