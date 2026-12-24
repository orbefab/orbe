//! Stock Arduino sketches on the classic ESP32, from power-on through Espressif's ROM and the
//! bootloader arduino-cli built, on the ROMs of chip revisions 0 and 3.

mod classic;

use orbe_espressif::esp32::{Esp32, Tick};

use classic::run::{Frame, Input, MS, Seen, on_both_roms, run, sketch, split};
use classic::{ROMS, Rom, chip, flash};

/// What the ROM prints before it starts the bootloader, and the bootloader nothing after it.
const START: &str = "\r\n\r\nrst:0x1 (POWERON_RESET),boot:0x13 (SPI_FAST_FLASH_BOOT)\r\n\
    configsip: 0, SPIWP:0xee\r\n\
    clk_drv:0x00,q_drv:0x00,d_drv:0x00,cs0_drv:0x00,hd_drv:0x00,wp_drv:0x00\r\n\
    mode:DIO, clock div:1\r\nload:0x3fff0030,len:4876\r\nho 0 tail 12 room 4\r\n\
    load:0x40078000,len:16532\r\nload:0x40080400,len:3500\r\nentry 0x400805b4\r\n";

#[test]
fn blink_starts_from_the_rom_and_toggles_its_pin() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "blink", &[2], &[], 2_200);
        let app = "blink\r\n3.1416\r\non 5\noff 1004\non 2004\n";
        assert_eq!(seen.text(0), format!("{}{START}{app}", rom.banner));
        let edges = seen.edges(2);
        assert_eq!(
            [true, false, true][..],
            edges.iter().map(|edge| edge.1).collect::<Vec<_>>()
        );
        let gaps = edges.windows(2).map(|pair| pair[1].0.0 - pair[0].0.0);
        // `delay` counts FreeRTOS's 1 ms ticks, so the first is short of 1 s by part of one.
        assert!(
            gaps.clone()
                .all(|gap| (999 * MS..=1000 * MS + 1000).contains(&gap)),
            "{gaps:?}"
        );
    });
}

/// The CPU's integers and floats, FreeRTOS on both cores, and the crypto engines. Each sketch's
/// `qemu.txt` is what Espressif's QEMU printed, which `scripts/diff-qemu.sh` compares whole.
#[test]
fn what_qemu_models_too_comes_out_the_same() {
    for (name, ms) in [("maths", 2_000), ("cores", 1_000), ("crypto", 600)] {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/esp32-dio");
        let expected = std::fs::read_to_string(format!("{folder}/{name}/qemu.txt")).unwrap();
        let app = sketch(&ROMS[1], name, &[], &[], ms).app();
        let expected: Vec<_> = expected.lines().collect();
        assert!(app.len() >= expected.len(), "{name} stopped at {app:?}");
        assert_eq!(app[..expected.len()], expected, "{name}");
    }
}

const UART0: Frame = Frame {
    baud: 115_200,
    bits: 8,
    parity: false,
};
const UART1: Frame = Frame {
    baud: 9_600,
    bits: 7,
    parity: true,
};
const UART2: Frame = Frame {
    baud: 57_600,
    bits: 8,
    parity: false,
};
/// Each UART's TX and RX pads in the echo sketch.
const PADS: [u8; 6] = [1, 3, 27, 26, 17, 16];

/// "zero", "one" and "two" to the three UARTs, all at `at`.
fn words(at: Tick) -> Vec<Input> {
    [
        UART0.send(3, at, b"zero"),
        UART1.send(26, at, b"one"),
        UART2.send(16, at, b"two"),
    ]
    .concat()
}

#[test]
fn each_uart_echoes_at_its_own_speed_and_format() {
    on_both_roms(|rom| {
        let at = Tick(200 * MS);
        let seen = sketch(rom, "echo", &PADS, &words(at), 250);
        assert_eq!(seen.app(), ["ready", "zero"]);
        assert_eq!([seen.text(1), seen.text(2)], ["one", "two"]);
        assert_eq!(UART0.read(&seen.edges(1), at), b"zero");
        assert_eq!(UART1.read(&seen.edges(27), at), b"one");
        assert_eq!(UART2.read(&seen.edges(17), at), b"two");
    });
}

/// Five falls and five rises on GPIO4, 1 ms apart, while the sketch's second line counts.
fn falls() -> Vec<Input> {
    let level = |n: u64| (Tick((250 + n) * MS), 4, !n.is_multiple_of(2));
    (0..10).map(level).collect()
}

#[test]
fn millis_and_the_three_kinds_of_interrupt_agree() {
    on_both_roms(|rom| {
        let app = sketch(rom, "timers", &[4], &falls(), 520).app();
        let after = |line: &str, from: &str, to: &str| -> u64 {
            let (_, rest) = line.split_once(from).expect(line);
            rest.split_once(to).expect(line).0.parse().unwrap()
        };
        let shot = after(&app[0], "one shot after ", " us");
        assert!((2_500..2_520).contains(&shot), "{shot}");
        assert_eq!(app.len(), 5, "{app:?}");
        for (line, edges) in app[1..].iter().zip([0, 5, 5, 5]) {
            assert_eq!(after(line, ": ", " ms"), 100, "{line}");
            // `delay` ends on a tick of FreeRTOS, up to 1 ms early, and a tick of the 1 kHz
            // timer may fall between two lines.
            assert!(
                (99_900..=100_000).contains(&after(line, "ms, ", " us")),
                "{line}"
            );
            assert!(
                (99..=100).contains(&after(line, "us, ", " ticks")),
                "{line}"
            );
            assert_eq!(after(line, "ticks, ", " edges"), edges, "{line}");
        }
    });
}

#[test]
fn preferences_count_through_restarts_and_a_new_power_on() {
    on_both_roms(|rom| {
        let mut first = chip(rom, flash("preferences"), &[]);
        let seen = run(&mut first, &[], Tick(400 * MS));
        assert_eq!(seen.fault(), None);
        assert_eq!(seen.app(), ["boots 3, note was start 2"]);
        let restart = "0xc (SW_CPU_RESET)";
        assert_eq!(seen.causes(), ["0x1 (POWERON_RESET)", restart, restart]);

        let mut second = chip(rom, first.flash(), &[]);
        let seen = run(&mut second, &[], Tick(200 * MS));
        assert_eq!(seen.app(), ["boots 4, note was start 3"]);
        assert_eq!(seen.causes(), ["0x1 (POWERON_RESET)"]);
    });
}

#[test]
fn each_reset_prints_its_cause() {
    on_both_roms(|rom| {
        let seen = sketch(rom, "resets", &[], &[], 2_100);
        let text = seen.text(0);
        let steps: Vec<_> = text
            .lines()
            .filter(|line| line.starts_with("step "))
            .collect();
        let found = [
            "step 0: power on",
            "step 1: software",
            "step 2: panic",
            "step 3: interrupt watchdog",
            "step 4: task watchdog",
            // The RTC watchdog's reset takes the RTC's registers and not its memory.
            "step 5: other watchdog",
        ];
        assert_eq!(steps, found);
        let restart = "0xc (SW_CPU_RESET)";
        let causes = [
            "0x1 (POWERON_RESET)",
            restart,
            restart,
            restart,
            "0x7 (TG0WDT_SYS_RESET)",
            "0x10 (RTCWDT_RTC_RESET)",
        ];
        assert_eq!(seen.causes(), causes);
        assert!(text.contains("panic'ed (StoreProhibited)"));
        assert!(text.contains("panic'ed (Interrupt wdt timeout on CPU1)"));
        assert!(text.ends_with("done\r\n"));
    });
}

#[test]
fn a_part_no_model_runs_is_named() {
    let mut booted = chip(&ROMS[1], flash("refused"), &[3]);
    assert_eq!(run(&mut booted, &[], Tick(150 * MS)).app(), ["ready"]);
    for (letter, part) in [
        (b't', "the touch pads"),
        (b'd', "the DAC"),
        (b'i', "I2S0"),
        (b'c', "CAN (TWAI)"),
        (b'a', "the ADC's continuous mode, which runs through I2S0"),
        (b'w', "I2C0: a use as a slave"),
        (b's', "SPI2 (HSPI): a use as a slave"),
        (b'q', "SPI2 (HSPI): two or four data lines"),
    ] {
        let input = UART0.send(3, Tick(160 * MS), &[letter]);
        let seen = run(&mut booted.clone(), &input, Tick(200 * MS));
        let fault = seen.fault().expect(part);
        println!("{fault}");
        assert!(fault.contains(part), "{part}: {fault}");
        assert_eq!(seen.text(0), "", "{part}: nothing after the fault");
    }
}

/// The mishaps sketch once it is ready, and what follows a letter it hears then.
fn mishap(booted: &Esp32, letter: u8, ms: u64) -> Seen {
    let input = UART0.send(3, Tick(160 * MS), &[letter]);
    run(&mut booted.clone(), &input, Tick(ms * MS))
}

fn mishaps(rom: &Rom) -> Esp32 {
    let mut booted = chip(rom, flash("mishaps"), &[3]);
    let ready = run(&mut booted, &[], Tick(150 * MS));
    assert_eq!(ready.app(), ["ready 1 ffffffff"], "{}", rom.name);
    booted
}

#[test]
fn a_pin_taken_from_the_flash_ends_the_run_by_name() {
    on_both_roms(|rom| {
        let booted = mishaps(rom);
        for (letter, pad) in [(b'f', "GPIO6 "), (b'F', "GPIO9 ")] {
            let seen = mishap(&booted, letter, 200);
            let fault = seen.fault().expect(pad);
            assert!(fault.contains(pad) && fault.contains("flash"), "{fault}");
            assert_eq!(seen.text(0), "", "nothing after the fault");
        }
        let read = mishap(&booted, b'r', 200);
        assert_eq!(read.fault(), None);
        assert_eq!(read.text(0), "GPIO11 1\nr done\n");
    });
}

#[test]
fn a_stack_overflow_prints_the_tasks_name_and_restarts_the_chip() {
    on_both_roms(|rom| {
        let seen = mishap(&mishaps(rom), b's', 900);
        assert_eq!(seen.fault(), None);
        let text = seen.text(0);
        let panic = "Debug exception reason: Stack canary watchpoint triggered (deep)";
        assert!(text.contains(panic), "{text}");
        assert_eq!(seen.causes(), ["0xc (SW_CPU_RESET)"]);
        assert_eq!(seen.app(), ["ready 4 ffffffff"], "a panic's restart");
    });
}

/// IDF starts the CPUs over with the digital signature in reset, which SHA's driver leaves so.
#[test]
fn a_sketch_hashes_after_a_restart() {
    on_both_roms(|rom| {
        let mut inputs = UART0.send(3, Tick(160 * MS), b"s");
        inputs.extend(UART0.send(3, Tick(900 * MS), b"h"));
        let seen = run(&mut mishaps(rom), &inputs, Tick(950 * MS));
        assert_eq!(seen.fault(), None);
        assert_eq!(seen.causes(), ["0xc (SW_CPU_RESET)"]);
        assert_eq!(
            seen.app(),
            ["ready 4 ffffffff", "sha256 ba7816bf", "h done"]
        );
    });
}

#[test]
fn a_wake_stub_whose_memory_lost_its_power_names_what_turned_it_off() {
    on_both_roms(|rom| {
        let seen = mishap(&mishaps(rom), b'm', 400);
        let fault = seen.fault().expect("no stub to run");
        let says = "RTC slow memory: the wake stub";
        assert!(fault.contains(says), "{fault}");
        assert!(fault.contains("esp_sleep_pd_config()"), "{fault}");
        // The timer's sleep with that memory on.
        let slept = mishap(&mishaps(rom), b'z', 600);
        assert_eq!(slept.fault(), None);
        assert_eq!(slept.app(), ["ready 8 ffffffff"]);
    });
}

#[test]
fn a_boot_into_a_flash_that_still_erases_goes_as_the_rom_says() {
    // The erase takes 40 ms and the reset comes 5 ms into it. Revision 0's ROM gives up until
    // the RTC watchdog comes round to that stage again, and revision 3's reads on until the
    // flash answers.
    on_both_roms(|rom| {
        let seen = mishap(&mishaps(rom), b'e', 1_100);
        assert_eq!(seen.fault(), None, "{}", rom.name);
        let (says, resets) = if rom.name == ROMS[0].name {
            ("flash read err, 1000\r\nets_main.c 371 \r\n", 2)
        } else {
            ("invalid header: 0xffffffff\r\n", 1)
        };
        assert!(seen.text(0).contains(says), "{}", seen.text(0));
        assert_eq!(seen.causes(), vec!["0x9 (RTCWDT_SYS_RESET)"; resets]);
        assert_eq!(seen.app(), ["ready 7 ffffffff"]);
    });
}

#[test]
fn the_ulp_and_each_touch_pad_name_themselves() {
    on_both_roms(|rom| {
        let booted = mishaps(rom);
        for (letter, part) in [
            (b'u', "the ULP coprocessor"),
            (b't', "the touch pads"),
            (b'T', "the touch pads"),
        ] {
            let fault = mishap(&booted, letter, 200).fault().expect(part);
            assert!(fault.contains(part), "{part}: {fault}");
        }
    });
}

#[test]
fn a_run_is_the_same_each_time_and_however_it_is_split() {
    std::thread::scope(|scope| {
        scope.spawn(|| split("echo", &PADS, &words(Tick(200 * MS)), 230));
        scope.spawn(|| split("timers", &[4], &falls(), 300));
        scope.spawn(|| split("preferences", &[1], &[], 170));
    });
}

#[test]
fn an_empty_flash_loops_as_a_real_board_does() {
    // The ROMs say this for a flash of `0xff`, and leave the restart to the two watchdogs that
    // guard the boot. Revision 3 says it again and again until then.
    for (rom, says) in ROMS.iter().zip([
        "flash read err, 1000\r\nets_main.c 371 \r\n",
        "invalid header: 0xffffffff\r\ninvalid header: 0xffffffff\r\n",
    ]) {
        let seen = run(
            &mut chip(rom, vec![0xff; 1 << 22], &[]),
            &[],
            Tick(1_000 * MS),
        );
        assert_eq!(seen.fault(), None, "{}", rom.name);
        let causes = [
            "0x1 (POWERON_RESET)",
            "0x7 (TG0WDT_SYS_RESET)",
            "0x10 (RTCWDT_RTC_RESET)",
        ];
        assert_eq!(seen.causes(), causes);
        for cause in causes {
            let boot = format!("rst:{cause},boot:0x13 (SPI_FAST_FLASH_BOOT)\r\n{says}");
            assert!(seen.text(0).contains(&boot), "{}", seen.text(0));
        }
    }
}

#[test]
fn a_baud_rate_changes_while_bytes_go_out_and_come_in() {
    const US: u64 = MS / 1000;
    let slow = Frame {
        baud: 9_600,
        ..UART0
    };
    let fast = Frame {
        baud: 19_200,
        ..UART0
    };
    // 0.5 ms low reads as f0 at 9600 baud. With the rate doubled in its third bit, all but the
    // last two bits are low.
    let mut inputs = vec![
        (Tick(MS), 16, true),
        (Tick(150 * MS), 16, false),
        (Tick(150 * MS + 500 * US), 16, true),
    ];
    inputs.extend(fast.send(16, Tick(200 * MS), b"cd"));
    on_both_roms(|rom| {
        let seen = sketch(rom, "baud", &[1, 16, 17], &inputs, 260);
        let pad = seen.edges(1);
        let after = |line: &str| {
            let sent: String = seen.sent[0].iter().map(|&(_, byte)| byte as char).collect();
            seen.sent[0][sent.rfind(line).expect(line) - 1].0
        };
        // `Serial.begin` clears the FIFO, so a message ends with the byte on its way out.
        let app = [
            "a at 9600",
            "aat 115200",
            "listening",
            "heard 1: c0",
            "heard 2: 63 64",
        ];
        assert_eq!(seen.app(), app);
        let read = |frame: Frame, line: &str, end: &str| {
            let before = pad.iter().filter(|&&(at, _)| at <= after(end));
            let edges: Vec<_> = before.copied().collect();
            String::from_utf8(frame.read(&edges, after(line))).unwrap()
        };
        assert_eq!(read(slow, "at 9600", "aat"), "at 9600\r\n");
        assert_eq!(read(UART0, "at 115200", "listening"), "at 115200\r\n");
    });
    split("baud", &[1, 16, 17], &inputs, 230);
}
