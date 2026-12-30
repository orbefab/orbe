//! Things that halt the run, brought onto one tick. Each source is armed at the tick that puts its
//! event on the wanted one, beside cores that store to pads, sample, tune the radio or end the run.

use orbe_mcu::Mcu;
use orbe_model::{Drive, Readings, Time};

use super::*;
use crate::s3::sleep::{self, SLOW_HZ};
use crate::s3::soc::{MCPWM0, MCPWM1, RMT};

const UART0: u32 = 0x6000_0000;
const LEDC: u32 = 0x6001_9000;
const I2C0: u32 = 0x6001_3000;
const SENS: u32 = RTC_CNTL + 0x800;
const ANALOG: u32 = 0x6000_e000;
const FREQ: u32 = ANALOG + 0xc4;
const DESCRIPTOR: u32 = 0x3fcb_3a58;
const BUFFER: u32 = 0x3fcb_3a88;
const NETS: [u8; 9] = [4, 5, 6, 7, 9, 10, 13, 14, 21];
const SCL: u8 = 10;
const SDA: u8 = 9;

/// What the peripherals can halt the run for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Ledc,
    Mcpwm,
    Rmt,
    SpiEnd,
    I2c,
    UartEdge,
    UartEnd,
    UsbPacket,
    Frame,
}

const SOURCES: [Source; 9] = [
    Source::Ledc,
    Source::Mcpwm,
    Source::Rmt,
    Source::SpiEnd,
    Source::I2c,
    Source::UartEdge,
    Source::UartEnd,
    Source::UsbPacket,
    Source::Frame,
];

/// What a core does.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Idle,
    /// Sets and clears a pad of its own, a store a cycle.
    Pads,
    /// The same in steps that land a cycle after they start.
    LatePads,
    /// Starts an ADC conversion.
    Sample,
    /// Tunes the radio, which changes what the chip draws.
    Tune,
    /// The same in a straddling store that lands a cycle after its step starts.
    LateTune,
    /// Resets the digital core, which a chip booted from RAM holds there.
    Reset,
    /// The same on a chip booted from flash, which goes down for it.
    GoDown,
    /// Stores to a block with its clock off, which ends the run.
    Refused,
    /// Falls into a light sleep of [`ASLEEP`].
    LightSleep,
    /// The same in a straddling store that lands a cycle after its step starts.
    LateLightSleep,
    /// The same into a deep one, after which the chip starts over.
    DeepSleep,
}

/// Routes `pad` to matrix output `signal`.
fn out(pad: u32, signal: u32) -> [(u32, u32); 2] {
    [
        (IO_MUX + 4 + 4 * pad, 1 << 12 | 3 << 10 | 1 << 9),
        (GPIO + 0x554 + 4 * pad, signal),
    ]
}

impl Source {
    /// The stores that set it up and the one that starts it.
    fn stores(self) -> (Vec<(u32, u32)>, (u32, u32)) {
        match self {
            Source::Ledc => (
                [
                    &out(21, u32::from(ledc::SIGNAL))[..],
                    &[
                        (LEDC + 0xd0, 3),
                        (LEDC + 0x08, 1 << 4),
                        (LEDC + 0x0c, 1 << 31 | 1 << 30 | 1 << 20 | 1 << 10),
                        (LEDC, 1 << 2 | 1 << 4),
                    ],
                ]
                .concat(),
                (LEDC + 0xa0, 1 | 768 << 4 | 1 << 25),
            ),
            Source::Mcpwm => (
                [
                    &out(5, 160)[..],
                    &[
                        (MCPWM0 + 0x10c, 0x55),
                        (MCPWM0, 0),
                        (MCPWM0 + 0x04, 19 << 8),
                        (MCPWM0 + 0x38, 0),
                        (MCPWM0 + 0x3c, 0x33),
                        (MCPWM0 + 0x40, 10),
                        (MCPWM0 + 0x50, 2 | 1 << 4),
                    ],
                ]
                .concat(),
                (MCPWM0 + 0x08, 2 | 1 << 3),
            ),
            Source::Rmt => (
                [
                    &out(7, 81)[..],
                    &[
                        (RMT + 0xc0, 1 | 1 << 24 | 1 << 26),
                        (RMT + 0x800, 80 | 1 << 15 | 80 << 16),
                        (RMT + 0x804, 0),
                    ],
                ]
                .concat(),
                (RMT + 0x20, 1 | 1 << 4 | 1 << 6 | 1 << 8 | 1 << 16),
            ),
            Source::SpiEnd => (
                vec![(SPI2 + 0xe8, 3), (SPI2 + 0x0c, 15 << 12), (SPI2, 1 << 23)],
                (SPI2, 1 << 24),
            ),
            Source::I2c => (
                [(SCL, 89), (SDA, 90)]
                    .into_iter()
                    .flat_map(|(pad, signal)| {
                        let pad = u32::from(pad);
                        [
                            (IO_MUX + 4 + 4 * pad, 1 << 12 | 1 << 9 | 1 << 8),
                            (GPIO + 0x74 + 4 * pad, 1 << 2),
                            (GPIO + 0x554 + 4 * pad, signal),
                            (GPIO + 0x154 + 4 * signal, 1 << 7 | pad),
                        ]
                    })
                    .chain([
                        (I2C0, 49),
                        (I2C0 + 0x30, 11),
                        (I2C0 + 0x34, 24),
                        (I2C0 + 0x38, 23 << 9 | 27),
                        (I2C0 + 0x40, 49),
                        (I2C0 + 0x44, 49),
                        (I2C0 + 0x48, 49),
                        (I2C0 + 0x4c, 49),
                        (I2C0 + 0x0c, 10 | 1 << 5),
                        (I2C0 + 0x54, 1 << 21),
                        (I2C0 + 0x04, 0x13 | 1 << 11),
                        (I2C0 + 0x1c, 0xa5),
                        (I2C0 + 0x58, 6 << 11),
                        (I2C0 + 0x5c, 1 | 1 << 8 | 1 << 11),
                        (I2C0 + 0x60, 2 << 11),
                    ])
                    .collect(),
                (I2C0 + 0x04, 0x13 | 1 << 11 | 1 << 5),
            ),
            Source::UartEdge | Source::UartEnd => (
                [
                    &out(4, 12)[..],
                    &[
                        (UART0 + 0x78, 1 << 20 | 1 << 22 | 1 << 24 | 1 << 25),
                        (UART0 + 0x14, 20),
                        (UART0 + 0x48, 256),
                    ],
                ]
                .concat(),
                (UART0, 0x55),
            ),
            Source::UsbPacket => (vec![(USB_SERIAL_JTAG, 0x41)], (USB_SERIAL_JTAG + 4, 1)),
            Source::Frame => (
                vec![(FREQ, 1 << 8 | 24), (0x6003_42f8, 24)],
                (0x6003_3d08, 0xc000_0000 | DESCRIPTOR & 0xf_ffff),
            ),
        }
    }

    /// Whether `halt` is one it makes.
    fn makes(self, halt: Halt) -> bool {
        match self {
            Source::Ledc | Source::Mcpwm | Source::I2c | Source::UartEdge => {
                matches!(halt, Halt::Moved(_))
            }
            Source::Rmt | Source::SpiEnd | Source::Frame => {
                matches!(halt, Halt::Change { record: true, .. })
            }
            Source::UartEnd | Source::UsbPacket => matches!(halt, Halt::Change { .. }),
        }
    }
}

impl Act {
    /// Adds it to `program`, whose literals from `from` on are [`Act::literals`], after `lead`
    /// cycles, then waits for ever.
    fn put(self, program: &mut Program, from: usize, lead: usize) {
        program.l32r(2, from).l32r(3, from + 1).l32r(8, from + 2);
        let wait = program.pc();
        program.addi(8, 8, -1).bnez(8, wait);
        for _ in 0..lead {
            program.nop();
        }
        for _ in 0..30 {
            match self {
                Act::Pads => program.s32i(3, 2, 0x08).s32i(3, 2, 0x0c),
                Act::LatePads => (program.straddling_s32i(3, 2, 0x08)).straddling_s32i(3, 2, 0x0c),
                _ => break,
            };
        }
        if matches!(self, Act::LateTune | Act::LateLightSleep) {
            program.straddling_s32i(3, 2, 0);
        } else if !matches!(self, Act::Idle | Act::Pads | Act::LatePads) {
            program.s32i(3, 2, 0);
        }
        let end = program.pc();
        program.nop().j(end);
    }

    /// Where it stores, and what. `pad` is the core's own.
    fn literals(self, pad: u32) -> [u32; 2] {
        match self {
            Act::Idle | Act::Pads | Act::LatePads => [GPIO, 1 << pad],
            Act::Sample => [SENS + 0x0c, 1 << 31 | 1 << 24 | 1 << 18 | 1 << 17],
            Act::Tune | Act::LateTune => [FREQ, 1 << 8 | 24],
            Act::Reset | Act::GoDown => [RTC_CNTL, 1 << 31],
            Act::Refused => [MCPWM1, 0],
            Act::LightSleep | Act::LateLightSleep | Act::DeepSleep => {
                [RTC_CNTL + sleep::STATE0, 1 << 31]
            }
        }
    }
}

/// One run: the CPU's clock, what the PRO CPU does and what the APP CPU does if it runs, each with
/// the passes and the cycles it waits first, and each source with the tick it starts at.
#[derive(Clone, Debug)]
struct Case {
    mhz: u32,
    pro: (Act, u32, usize),
    app: Option<(Act, u32, usize)>,
    sources: Vec<(Source, Tick)>,
}

/// A halt, and the drive of each pad with a net after it.
type Told = (Halt, [PadDrive; NETS.len()]);

/// The order of two halts: their ticks, then a change before a move, a fault and a power-down.
fn order(halt: Halt) -> (Tick, u8) {
    let kind = match halt {
        Halt::Change { .. } => 0,
        Halt::Moved(_) => 1,
        Halt::Fault(..) => 2,
        Halt::Down(_) => 3,
    };
    (halt.at(), kind)
}

impl Case {
    fn chip(&self) -> Esp32s3 {
        let [pro, app] = [Some(self.pro), self.app].map(|act| act.unwrap_or((Act::Idle, 1, 0)));
        let [boot, go] = [SYSTEM, APP + 12];
        let [at, value] = pro.0.literals(13);
        let mut first = Program::new(&[boot, go, at, value, pro.1]);
        if self.app.is_some() {
            first.l32r(2, 0).l32r(4, 1).release();
        }
        pro.0.put(&mut first, 2, pro.2);
        let [at, value] = app.0.literals(14);
        let mut second = Program::at(APP, &[at, value, app.1]);
        app.0.put(&mut second, 0, app.2);
        let images = [&first, &second].map(|program| (program.base, program.image()));
        let segments = images.iter().map(|(at, bytes)| (*at, bytes.as_slice()));
        let mut chip = Esp32s3::new(&NETS, first.entry(), segments, None);
        let rom = boot_rom();
        let mut bytes = vec![0u8; (rom::ROM.end - rom::ROM.start) as usize];
        let at = (rom.base - rom::ROM.start) as usize;
        let image = rom.image();
        bytes[at..at + image.len()].copy_from_slice(&image);
        let rom = rom::Image {
            rom: bytes.into(),
            data: Vec::new(),
        };
        chip.soc.attach_rom(rom.rom.clone());
        if pro.0 == Act::DeepSleep {
            // It wakes from a deep sleep into the same programs, which it loads from flash.
            let mut flash = Vec::new();
            let mut stored = Vec::new();
            for (addr, bytes) in &images {
                let offset = flash.len() as u32;
                let len = bytes.len() as u32;
                stored.push(boot::Segment {
                    addr: *addr,
                    offset,
                    len,
                });
                flash.extend(bytes);
            }
            chip.soc.attach_flash(Flash::new(flash.into()));
            chip.cold_boot = Arc::new(ColdBoot::Flash {
                netted: NETS.into(),
                rom,
                entry: first.entry(),
                segments: stored.into(),
            });
        }
        chip.soc.watchdogs.write_timg(Tick(0), 0, 0x48, 0).unwrap();
        chip.soc.watchdogs.write_rtc(Tick(0), 0x98, 0).unwrap();
        chip.soc.boots_again = [pro.0, app.0]
            .iter()
            .any(|act| [Act::GoDown, Act::DeepSleep].contains(act));
        chip.soc.restore(RTC_CNTL + 0x34, 0x0040_0000);
        // No reason for a reset, as `esp_restart` leaves it.
        chip.soc.restore(RTC_CNTL + 0xc8, 0);
        // The timer ends a sleep, 3 slow cycles from the run's start at the soonest.
        let deep = u32::from(pro.0 == Act::DeepSleep) << 31;
        for (offset, value) in [
            (sleep::TIMER1, 0),
            (sleep::TIMER4, 0),
            (sleep::TIMER5, 2 << 8),
            (sleep::WAKEUP_STATE, crate::sleep::TIMER << 15),
            (sleep::SLP_TIMER0, 3),
            (sleep::SLP_TIMER1, 1 << 16),
            (sleep::DIG_PWC, deep),
        ] {
            chip.soc.restore(RTC_CNTL + offset, value);
        }
        chip.use_radio();
        chip.follow_load();
        let mut descriptor = Vec::new();
        for word in [1 << 31 | 1 << 30 | 24 << 12 | 24, BUFFER, 0u32] {
            descriptor.extend(word.to_le_bytes());
        }
        chip.soc.poke(DESCRIPTOR, &descriptor);
        let mut frame = [0u8; 24];
        frame[..4].copy_from_slice(&[0x40, 0, 0, 0]);
        frame[4..10].fill(0xff);
        chip.soc.poke(BUFFER, &frame);
        chip.input(Tick(0), [(SCL, true), (SDA, true)]);
        let regi2c = |reg: u32, byte: u32| (ANALOG + 4, 0x69 | reg << 8 | byte << 16 | 1 << 24);
        let select = [(80, 4), (160, 5), (240, 6)].into_iter();
        let (_, select) = select
            .into_iter()
            .find(|&(mhz, _)| mhz == self.mhz)
            .unwrap();
        let setup = [
            (SYSTEM + 0x10, select),
            (SYSTEM + 0x60, 1 << 10),
            (
                SYSTEM + 0x18,
                0xf9c1_e06f | 1 << 7 | 1 << 9 | 1 << 11 | 1 << 17,
            ),
            (SYSTEM + 0x20, 1 << 9),
            (SYSTEM + 0x20, 0),
            (RTC_CNTL + 0x34, 0xf840_0000),
            (
                GPIO + 0x24,
                1 << 13 | 1 << 14 | 1 << 21 | 1 << 4 | 1 << 5 | 1 << 7,
            ),
            (SENS + 0x104, 1 << 30),
            (SENS + 0x3c, 3 << 29),
            (SENS, 0x2004_0001),
            (SENS + 0x0c, 1 << 31 | 1 << 24 | 1 << 18),
            regi2c(2, 4 << 4),
            regi2c(1, 2010 >> 8),
            regi2c(0, 2010 & 0xff),
        ];
        let sources = self
            .sources
            .iter()
            .flat_map(|(source, _)| source.stores().0);
        for (at, value) in setup.into_iter().chain(sources) {
            let stored = chip.soc.bus().store(Cycle(0), at, Width::Word, value);
            assert_eq!(stored, Ok(()), "{at:#x} {self:?}");
        }
        chip
    }

    /// The chip with every source started, run through `from`, and the halts by then.
    fn run_to(&self, from: Tick) -> (Esp32s3, Vec<Told>) {
        let mut chip = self.chip();
        let mut told = Vec::new();
        let mut starts = self.sources.clone();
        starts.sort_by_key(|&(_, at)| at);
        for (source, at) in starts {
            run(&mut chip, Tick(at.0 - 1), &mut told);
            let (address, value) = source.stores().1;
            chip.soc.stamp_from(at);
            let stored = (chip.soc.bus()).store(Cycle(0), address, Width::Word, value);
            assert_eq!(stored, Ok(()), "{source:?}");
        }
        run(&mut chip, from, &mut told);
        (chip, told)
    }

    /// Each halt from a few cycles before `at` to a few after it. Runs a tick and 7 ticks apart
    /// give the same, and no halt comes out of order or twice.
    fn told_around(&self, at: Tick) -> Vec<Halt> {
        let (from, end) = (Tick(at.0 - 30), Tick(at.0 + 42));
        let (chip, _) = self.run_to(from);
        let split = |step: u64| {
            let (mut chip, mut told) = (chip.clone(), Vec::new());
            for limit in (from.0..end.0).step_by(step as usize).skip(1) {
                run(&mut chip, Tick(limit), &mut told);
            }
            run(&mut chip, end, &mut told);
            told
        };
        let whole = split(end.0);
        for step in [1, 7] {
            assert_eq!(split(step), whole, "{step} ticks apart: {self:?}");
        }
        // Each halt is a stop of the engine's, at a time of its own.
        let mut bridge = Bridge::new(chip.clone(), NETS.to_vec(), []);
        let mut last = time(from);
        while let Some(stop) = bridge.run_until(time(end)) {
            assert!(
                stop.at > last,
                "a stop at {stop:?} after {last:?} of {self:?}"
            );
            last = stop.at;
            if stop.sample {
                bridge.sample(stop.at, &[0.0; NETS.len()], &Readings::default());
            }
        }
        let halts: Vec<Halt> = whole.into_iter().map(|(halt, _)| halt).collect();
        assert!(
            halts.windows(2).all(|two| order(two[0]) < order(two[1])),
            "{halts:?} of {self:?}"
        );
        halts
    }
}

/// Runs `chip` through `limit` with the parts on its pads: pull-ups on the I2C bus, 1.65 V on a pad
/// it samples.
fn run(chip: &mut Esp32s3, limit: Tick, told: &mut Vec<Told>) {
    while let Some(halt) = chip.run_until(limit) {
        if let Halt::Change { sample: true, .. } = halt {
            chip.sample(|_| 1.65);
        }
        told.push((halt, NETS.map(|pad| chip.drive(pad))));
        if !chip.ended {
            let high = |pad: u8| (pad, chip.drive(pad) != PadDrive::Low);
            chip.input(halt.at(), [high(SCL), high(SDA)]);
        }
    }
}

/// The picosecond `tick` starts in.
fn time(tick: Tick) -> Time {
    Time::from_ps(tick.0 * 6_250 / 3)
}

/// The ticks a CPU cycle takes at `mhz`.
fn cycle(mhz: u32) -> u64 {
    480 / u64::from(mhz)
}

/// How long before the wanted tick a source starts at least. The cores' own stores begin later.
const AHEAD: u64 = 400;

/// How long after its start `source` halts the run, the first time after [`AHEAD`], or, for
/// [`Source::UartEnd`], the last time.
fn takes(source: Source, mhz: u32) -> u64 {
    let idle = (Act::Idle, 1, 0);
    let start = Tick(1_200);
    let case = Case {
        mhz,
        pro: idle,
        app: None,
        sources: vec![(source, start)],
    };
    let through = match source {
        Source::Frame => 210_000,
        Source::UsbPacket => 31_000,
        _ => 5_000,
    };
    let (_, told) = case.run_to(Tick(start.0 + through));
    let halts = told.iter().map(|&(halt, _)| halt);
    let mut made = halts.filter(|&halt| halt.at().0 >= start.0 + AHEAD && source.makes(halt));
    let first = made.next().expect("the source halts the run");
    let last = made.next_back().filter(|_| source == Source::UartEnd);
    last.unwrap_or(first).at().0 - start.0
}

/// `act` on `core` with the passes and cycles it waits first for its store to halt the run at `at`.
/// Of a pad's stores that is one in the middle.
fn aimed(act: Act, core: CoreId, two: bool, mhz: u32, at: Tick) -> (Act, u32, usize) {
    let idle = (Act::Idle, 1, 0);
    if act == Act::Idle {
        return idle;
    }
    let told = |act| {
        let [pro, app] = match core {
            CoreId::Pro => [act, idle],
            CoreId::App => [idle, act],
        };
        let case = Case {
            mhz,
            pro,
            app: two.then_some(app),
            sources: Vec::new(),
        };
        case.run_to(Tick(at.0 * 2)).1
    };
    let quiet: Vec<Halt> = told(idle).iter().map(|&(halt, _)| halt).collect();
    let lands = |passes: u32, lead: usize| {
        let mut told = told((act, passes, lead));
        told.retain(|(halt, _)| !quiet.contains(halt));
        let own = match core {
            CoreId::Pro => 13,
            CoreId::App => 14,
        };
        let own = NETS.iter().position(|&pad| pad == own).expect("a net");
        let mut was = PadDrive::Low;
        let mut moved = told
            .iter()
            .filter(|(_, drives)| std::mem::replace(&mut was, drives[own]) != drives[own]);
        let halt = match act {
            Act::Pads | Act::LatePads => moved.nth(10),
            _ => told.first(),
        };
        halt.expect("the store halts the run").0.at().0
    };
    // The two counts are near the wanted tick, where the core has settled into its loop.
    let near = (at.0 / cycle(mhz) / 5) as u32;
    let [first, second] = [near, near + 1].map(|passes| lands(passes, 0));
    let passes = near + ((at.0 - first) / (second - first)) as u32;
    let lead = (0..8).find(|&lead| lands(passes, lead) == at.0);
    let lead = lead.unwrap_or_else(|| panic!("{act:?} on {core:?} at {mhz} MHz reaches {at:?}"));
    (act, passes, lead)
}

/// Ticks on a CPU cycle at each clock, by which each of [`SOURCES`] can have halted the run.
const BASES: [Tick; 3] = [Tick(2_400), Tick(36_000), Tick(216_000)];

/// The bases that `mhz` is tried at. The far ones take long to run to, so one clock does.
fn bases(mhz: u32) -> impl Iterator<Item = (usize, Tick)> {
    BASES
        .into_iter()
        .take(if mhz == 80 { 3 } else { 1 })
        .enumerate()
}

/// Which of [`BASES`] `sources` can all halt the run at.
fn base(sources: &[Source]) -> usize {
    let one = |source: &Source| match source {
        Source::Frame => 2,
        Source::UsbPacket => 1,
        _ => 0,
    };
    sources.iter().map(one).max().unwrap_or(0)
}

/// Every two peripherals halt the run on one tick, at each tick of a CPU cycle, beside no store,
/// and beside one core or both storing to a pad on every cycle, or a cycle late. That tick has one
/// change and one move at most, both peripherals are in them, and it's the same however the run
/// splits.
#[test]
fn every_two_peripherals_halt_the_run_once_on_one_tick() {
    use Act::{Idle, LatePads, Pads};
    let beside = [
        (Idle, None),
        (Pads, None),
        (LatePads, None),
        (Pads, Some(Pads)),
        (LatePads, Some(Pads)),
        (LatePads, Some(LatePads)),
    ];
    for mhz in [80, 160, 240] {
        let takes = SOURCES.map(|source| takes(source, mhz));
        for (pro, app) in beside {
            let two = app.is_some();
            for (far, at) in bases(mhz) {
                let pro = aimed(pro, CoreId::Pro, two, mhz, at);
                let app = app.map(|app| aimed(app, CoreId::App, two, mhz, at));
                for (k, &one) in SOURCES.iter().enumerate() {
                    for (n, &other) in SOURCES.iter().enumerate().skip(k + 1) {
                        // One UART sends one byte at a time.
                        let uart = [Source::UartEdge, Source::UartEnd];
                        if [one, other] == uart || far != base(&[one, other]) {
                            continue;
                        }
                        for late in 0..cycle(mhz) {
                            let at = Tick(at.0 + late);
                            let sources = [(one, k), (other, n)];
                            let sources =
                                sources.map(|(source, k)| (source, Tick(at.0 - takes[k])));
                            let sources = sources.to_vec();
                            let case = Case {
                                mhz,
                                pro,
                                app,
                                sources,
                            };
                            let halts = case.told_around(at);
                            for source in [one, other] {
                                let made = |&&halt: &&Halt| halt.at() == at && source.makes(halt);
                                assert_eq!(
                                    halts.iter().filter(made).count(),
                                    1,
                                    "{source:?} in {halts:?} of {case:?}"
                                );
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A core samples, tunes the radio, resets the chip or ends the run on the tick another core or a
/// peripheral halts the run at, or up to a CPU cycle beside it. Each tick has one halt of each kind,
/// the same however the run splits.
#[test]
fn a_store_that_halts_the_run_shares_its_tick_with_any_other() {
    use Act::{GoDown, Idle, LatePads, Pads, Refused, Reset, Sample, Tune};
    let acts = [Sample, Tune, Reset, GoDown, Refused];
    for mhz in [80, 160, 240] {
        let at = BASES[0];
        let all = [Sample, Tune, Reset, GoDown, Refused, Pads, LatePads];
        let [pro, app] =
            [CoreId::Pro, CoreId::App].map(|core| all.map(|act| aimed(act, core, true, mhz, at)));
        for (k, pro) in pro.into_iter().enumerate() {
            for (n, app) in app.into_iter().enumerate() {
                if k >= acts.len() && n >= acts.len() {
                    continue;
                }
                for late in 0..3 {
                    let case = Case {
                        mhz,
                        pro: (pro.0, pro.1, pro.2 + late),
                        app: Some((app.0, app.1, app.2 + 1)),
                        sources: Vec::new(),
                    };
                    case.told_around(at);
                }
            }
        }
        let transfer = takes(Source::SpiEnd, mhz);
        let takes = SOURCES.map(|source| takes(source, mhz));
        for (far, at) in bases(mhz) {
            for other in [None, Some(Idle), Some(Pads), Some(LatePads)] {
                let app = other.map(|other| aimed(other, CoreId::App, true, mhz, at));
                for act in acts {
                    let pro = aimed(act, CoreId::Pro, other.is_some(), mhz, at);
                    for (source, takes) in SOURCES.into_iter().zip(takes) {
                        if far != base(&[source]) {
                            continue;
                        }
                        for late in 0..=cycle(mhz) {
                            let at = Tick(at.0 + late);
                            let mut case = Case {
                                mhz,
                                pro,
                                app,
                                sources: vec![(source, Tick(at.0 - takes))],
                            };
                            case.told_around(at);
                            // A transfer's end closes the tick before the store's step runs.
                            if late == 0 && source != Source::SpiEnd {
                                let ends = Tick(at.0 - transfer);
                                case.sources.push((Source::SpiEnd, ends));
                                case.told_around(at);
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Ticks by which a sleep has ended and its cores have run again.
const ASLEEP: u64 = 8 * TICK_HZ / SLOW_HZ;

/// A bridge's stops through one time after another, each with the pads' drives and the load after it.
struct Seen {
    bridge: Bridge,
    stops: Vec<(Time, Vec<Drive>, u8)>,
    served: Time,
}

impl Seen {
    fn run(&mut self, limit: Time) {
        while let Some(stop) = self.bridge.run_until(limit) {
            assert!(stop.at > self.served, "{stop:?} after {:?}", self.served);
            self.served = stop.at;
            if stop.sample {
                let volts = [1.65; NETS.len()];
                self.bridge.sample(stop.at, &volts, &Readings::default());
            }
            let drives = self.bridge.drive().to_vec();
            self.stops.push((stop.at, drives, self.bridge.load()));
        }
        self.served = limit;
    }
}

impl Case {
    /// Runs through a sleep that starts about `at`, in one call to the middle of it and one to past
    /// its end, and in calls cut at random ticks, some of them again from a copy. The stops and the
    /// chip are the same at the end of both calls.
    fn sleeps_however_split(&self, at: Tick, seed: u64) {
        self.sleeps_however_split_with(at, seed, |_| {});
    }

    fn sleeps_however_split_with(&self, at: Tick, seed: u64, tweak: impl FnOnce(&mut Esp32s3)) {
        let mut chip = self.chip();
        tweak(&mut chip);
        let mut told = Vec::new();
        let mut starts = self.sources.clone();
        starts.sort_by_key(|&(_, at)| at);
        for (source, at) in starts {
            run(&mut chip, Tick(at.0 - 1), &mut told);
            let (address, value) = source.stores().1;
            chip.soc.stamp_from(at);
            let stored = (chip.soc.bus()).store(Cycle(0), address, Width::Word, value);
            assert_eq!(stored, Ok(()), "{source:?}");
        }
        run(&mut chip, Tick(at.0 - 30), &mut told);
        let mut whole = Seen {
            bridge: Bridge::new(chip, NETS.to_vec(), []),
            stops: Vec::new(),
            served: time(Tick(at.0 - 30)),
        };
        let mut random = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut below = |most: u64| {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            (random >> 11) % most
        };
        let mut tick = at.0 - 30;
        for end in [at.0 + ASLEEP / 4, at.0 + ASLEEP] {
            let copy = |seen: &Seen| Seen {
                bridge: seen.bridge.clone(),
                stops: seen.stops.clone(),
                served: seen.served,
            };
            let mut cut = copy(&whole);
            whole.run(time(Tick(end)));
            let mut kept = (tick, copy(&cut));
            let mut backs = 2;
            while tick < end {
                let near = if tick < at.0 + 30 { 9 } else { ASLEEP / 8 };
                tick = (tick + 1 + below(near)).min(end);
                cut.run(time(Tick(tick)));
                match below(6) {
                    0 => kept = (tick, copy(&cut)),
                    1 if backs > 0 => {
                        backs -= 1;
                        (tick, cut) = (kept.0, copy(&kept.1));
                    }
                    _ => {}
                }
            }
            assert_eq!(cut.stops, whole.stops, "by {end}, seed {seed}: {self:?}");
            assert!(
                cut.bridge.same_run(&whole.bridge),
                "another chip at {end}, seed {seed}: {self:?}"
            );
        }
    }
}

/// The PRO CPU's store puts the chip into a light or a deep sleep beside a store of the other core and
/// a halt of a peripheral, each on that tick or up to a CPU cycle beside it.
#[test]
fn a_sleep_that_starts_on_a_shared_tick_is_the_same_however_the_run_splits() {
    use Act::{DeepSleep, LatePads, LightSleep, Pads, Sample, Tune};
    let mut seed = 0;
    for mhz in [80, 160, 240] {
        let takes = SOURCES.map(|source| takes(source, mhz));
        for (far, at) in bases(mhz) {
            // The far bases take long to run to.
            let others = [None, Some(Tune), Some(Pads), Some(LatePads), Some(Sample)];
            for other in others.into_iter().take(if far == 0 { 5 } else { 2 }) {
                // A store that tunes the radio lands where one that starts a sleep does.
                let (_, passes, lead) = aimed(Tune, CoreId::Pro, other.is_some(), mhz, at);
                let app = other.map(|other| aimed(other, CoreId::App, true, mhz, at));
                for act in [LightSleep, DeepSleep] {
                    let sources = SOURCES.into_iter().zip(takes).map(Some);
                    for source in sources.chain([None]) {
                        let on = source.map(|(source, _)| source);
                        // A light sleep starts beside nothing that runs on past the halt.
                        let runs_on = matches!(
                            on,
                            Some(Source::Ledc | Source::Mcpwm | Source::I2c | Source::UartEdge)
                        );
                        if far != base(on.as_slice()) || act == LightSleep && runs_on {
                            continue;
                        }
                        for late in 0..=cycle(mhz) {
                            // Nor beside a transfer that has not ended.
                            let first = if act == LightSleep { cycle(mhz) } else { 0 };
                            let starts =
                                |(source, takes)| (source, Tick(at.0 + late - first - takes));
                            let case = Case {
                                mhz,
                                pro: (act, passes, lead),
                                app: app.map(|(act, passes, lead)| {
                                    (act, passes, lead + late as usize % 3)
                                }),
                                sources: source.map(starts).into_iter().collect(),
                            };
                            seed += 1;
                            case.sleeps_however_split(at, seed);
                        }
                    }
                }
            }
        }
    }
}

/// A word-straddling `s32i` to `RTC_CNTL_STATE0_REG` (`SLEEP_EN`) on PRO while APP stands on the
/// previous cycle stamps the sleep entry past `self.now()`. An RMT pulse whose falling edge ends on
/// that exact tick must be told before the sleep, not emitted after wake at a tick that is already
/// past.
#[test]
fn a_straddling_light_sleep_store_settles_an_rmt_edge_on_its_tick_before_sleeping() {
    use Act::{Idle, LateLightSleep, LateTune};
    let mhz = 80;
    let at = BASES[0];
    let (_, passes, lead) = aimed(LateTune, CoreId::Pro, true, mhz, at);
    // One-half HIGH pulse (`duration0 = 80, duration1 = 0`), so the falling edge is at the pulse's
    // end (`80 * 6 = 480` ticks after `RMT_TX_START`, at 80 MHz / 1-tick divider = 80 MHz RMT).
    // Sweep across the CPU cycle so we hit `rmt_end == store_tick` (> `self.now() = start_tick`).
    for whole_pulses in [0, u64::MAX] {
        for offset in 0..=cycle(mhz) {
            let case = Case {
                mhz,
                pro: (LateLightSleep, passes, lead),
                app: Some((Idle, 1, 0)),
                sources: vec![(Source::Rmt, Tick(at.0 + offset - 480))],
            };
            case.sleeps_however_split_with(at, whole_pulses ^ offset ^ 0x5a, |chip| {
                chip.soc.gpio.whole.pulses = whole_pulses;
                let stored = chip
                    .soc
                    .bus()
                    .store(Cycle(0), RMT + 0x800, Width::Word, 80 | 1 << 15);
                assert_eq!(stored, Ok(()));
            });
        }
    }
}

/// Peripheral events due on the exact tick of a deep sleep or a digital core reset must be told
/// before `Halt::Down`, never silently dropped by the power-down.
#[test]
fn events_on_the_tick_of_a_deep_sleep_or_reset_are_not_lost() {
    use Act::{DeepSleep, GoDown, Idle, Tune};
    let mhz = 80;
    let at = BASES[0];
    for act in [DeepSleep, GoDown] {
        for two in [false, true] {
            let (_, passes, lead) = aimed(Tune, CoreId::Pro, two, mhz, at);
            let app = two.then_some((Idle, 1, 0));
            let bare = Case {
                mhz,
                pro: (act, passes, lead),
                app,
                sources: Vec::new(),
            };
            let bare_halts = bare.told_around(at);
            let down_at = bare_halts
                .iter()
                .find_map(|halt| match *halt {
                    Halt::Down(t) => Some(t),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("expected Halt::Down in {bare_halts:?}"));
            for source in [
                Source::Ledc,
                Source::Mcpwm,
                Source::Rmt,
                Source::I2c,
                Source::UartEdge,
                Source::UartEnd,
            ] {
                let len = takes(source, mhz);
                let case = Case {
                    mhz,
                    pro: (act, passes, lead),
                    app,
                    sources: vec![(source, Tick(down_at.0 - len))],
                };
                let halts = case.told_around(down_at);
                let down = halts
                    .iter()
                    .position(|halt| matches!(halt, Halt::Down(t) if *t == down_at))
                    .unwrap_or_else(|| {
                        panic!("expected Halt::Down({down_at:?}) in {halts:?} of {case:?}")
                    });
                let made = halts[..down]
                    .iter()
                    .any(|&halt| halt.at() == down_at && source.makes(halt));
                assert!(
                    made,
                    "lost {source:?} event at {down_at:?} before {act:?} in {halts:?} of {case:?}"
                );
            }
        }
    }
}
