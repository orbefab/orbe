//! Stock Arduino sketches on the classic ESP32, from power-on through Espressif's ROM and the
//! bootloader arduino-cli built, on the ROMs of chip revisions 0 and 3.

mod classic;

use orbe_espressif::esp32::Tick;

use classic::run::{Frame, Input, MS, Seen, run, run_split};
use classic::{ROMS, Rom, chip, flash};

/// Runs `test` on each ROM, both at once.
fn on_both_roms(test: impl Fn(&Rom) + Sync) {
    std::thread::scope(|scope| {
        for rom in &ROMS {
            let test = &test;
            scope.spawn(move || test(rom));
        }
    });
}

/// The sketch `name` from power-on through `ms`, with nets on `nets`. It uses nothing the model
/// refuses.
fn sketch(rom: &Rom, name: &str, nets: &[u8], inputs: &[Input], ms: u64) -> Seen {
    let seen = run(&mut chip(rom, flash(name), nets), inputs, Tick(ms * MS));
    assert_eq!(seen.fault(), None, "{}: {}", rom.name, seen.text(0));
    seen
}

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
            // The RTC watchdog's reset takes the RTC memory's step with it.
            "step 0: other watchdog",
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
        (b'z', "the sleep settings (RTC_CNTL)"),
        (b'l', "a light sleep"),
        (b'a', "the ADC"),
        (b'p', "the LED PWM (LEDC)"),
        (b'n', "the RMT"),
        (b'w', "I2C0"),
        (b's', "SPI3 (VSPI)"),
    ] {
        let input = UART0.send(3, Tick(160 * MS), &[letter]);
        let seen = run(&mut booted.clone(), &input, Tick(200 * MS));
        let fault = seen.fault().expect(part);
        println!("{fault}");
        assert!(fault.contains(part), "{part}: {fault}");
        assert_eq!(seen.text(0), "", "{part}: nothing after the fault");
    }
}

/// Steps of up to 4 ms at random, as a scheduler that lands anywhere would take them.
fn random_steps(seed: u64) -> impl FnMut() -> u64 {
    let mut state = seed;
    move || {
        // Steele and Vigna's SplitMix64.
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mixed = (state ^ state >> 30).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let mixed = (mixed ^ mixed >> 27).wrapping_mul(0x94d0_49bb_1331_11eb);
        1 + (mixed ^ mixed >> 31) % (4 * MS)
    }
}

#[test]
fn a_run_is_the_same_each_time_and_however_it_is_split() {
    let all = |name: &str, nets: &[u8], inputs: &[Input], ms| {
        let end = Tick(ms * MS);
        let start = chip(&ROMS[1], flash(name), nets);
        let whole = run(&mut start.clone(), inputs, end);
        assert_eq!(whole.fault(), None);
        assert!(
            whole == run(&mut start.clone(), inputs, end),
            "{name} again"
        );
        for seed in 1..=3 {
            let split = run_split(&mut start.clone(), inputs, end, random_steps(seed));
            assert_eq!(split.halts, whole.halts, "{name}, seed {seed}");
            assert!(split == whole, "{name}, seed {seed}");
        }
    };
    std::thread::scope(|scope| {
        scope.spawn(|| all("echo", &PADS, &words(Tick(200 * MS)), 230));
        scope.spawn(|| all("timers", &[4], &falls(), 300));
        scope.spawn(|| all("preferences", &[1], &[], 170));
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
