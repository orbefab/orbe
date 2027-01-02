use crate::world::World;
use orbe_model::{
    Cs, Device, Drawn, Drive, Fields, Lanes, Miso, Panel, Spi, SpiPhase, TearingLine, Time, View,
};

use super::Port;
use super::model::st77916::St77916;
use super::model::{
    CASET, COLMOD, Chip, DISPOFF, DISPON, MADCTL, MV, MX, MY, OUTPUTS, QspiPanel, RAMWR, RAMWRC,
    RASET, SLPIN, SLPOUT, SWRESET, TEOFF, TEON, TESLWR, WATCH_RST, Window, place,
};
use crate::active::native::{Env, Hosted, Native};
use crate::active::{duty, spi};
use crate::diagnostic::{Feature, ProtocolRule};
use crate::link::{Answers, LinkRow, Record, RecordKind, SpiNets};
use crate::netlist::NetId;

mod co5300;

const OPCODE_PIXELS: u32 = 0x32;
const ROW_BYTES: usize = 360 * 2;

/// The levels of RST, CS and BLK: out of reset with CS high, out of reset with CS low, in reset,
/// and out of reset with the backlight dark.
const RUNNING: &[bool] = &[true, true, true];
const SELECTED: &[bool] = &[true, false, true];
const IN_RESET: &[bool] = &[false, true, true];
const DARK: &[bool] = &[true, true, false];

/// The panel behind its SPI engine and its PWM pin, with every data lane on one net, and the
/// bytes of each pixel write it closed so far.
struct Harness<C: Chip> {
    native: Native<QspiPanel<C>, Port>,
    closed: Vec<u64>,
}

type Core = Harness<St77916>;

fn panel<C: Chip>(native: &Native<QspiPanel<C>, Port>) -> Panel {
    let View::Screen { panel, .. } = native.view() else {
        panic!("a panel shows a screen");
    };
    panel
}

impl<C: Chip> Harness<C> {
    fn new() -> Harness<C> {
        Harness::with_glass(&[])
    }

    /// The panel with the settings `list` for its glass.
    fn with_glass(list: &[&[u8]]) -> Harness<C> {
        let (width, height) = (C::TABLE.width, C::TABLE.height);
        let whole = Window {
            x0: 0,
            y0: 0,
            x1: width - 1,
            y1: height - 1,
        };
        Harness::with_window(list, whole)
    }

    /// And on a glass that shows `window` of its frame memory.
    fn with_window(list: &[&[u8]], window: Window) -> Harness<C> {
        let list: Vec<Vec<u8>> = list.iter().map(|entry| entry.to_vec()).collect();
        let bus = spi::Bus {
            data: lanes(),
            reset: Some(WATCH_RST),
            miso: true,
            clocked: None,
        };
        Harness {
            native: Native::new(
                QspiPanel::new(&Fields::NONE)
                    .unwrap()
                    .with_glass(&list)
                    .with_window(window),
                (spi::Engine::new(bus), duty::Pin),
                OUTPUTS,
            ),
            closed: Vec::new(),
        }
    }

    fn input(&mut self, at: Time, levels: &[bool]) {
        self.native
            .input(Env::world_only(&World::default()), at, levels);
    }

    fn take(&mut self, at: Time, records: &[LinkRow]) {
        self.native.take(
            Env::world_only(&World::default()),
            at,
            records,
            &mut Answers::default(),
        );
        let closed = &mut self.closed;
        self.native
            .drain_rows(&mut |_, drawn: Drawn| closed.push(drawn.bytes));
    }

    /// TE's edges up to `limit`: each time and the level from it on.
    fn tearing(&mut self, limit: u64) -> Vec<(u64, Drive)> {
        std::iter::from_fn(|| {
            let stop = (self.native)
                .run_until(Env::world_only(&World::default()), Time::from_ps(limit))?;
            Some((stop.at.as_ps(), self.native.drive()[0]))
        })
        .collect()
    }

    fn unmodeled(&self) -> Vec<(Feature, Time)> {
        self.native.unmodeled()
    }

    fn panel(&self) -> Panel {
        panel(&self.native)
    }

    fn image(&self) -> Vec<u8> {
        let View::Screen { frame, .. } = self.native.view() else {
            panic!("a panel shows a screen");
        };
        frame.to_vec()
    }

    /// Each start with wrong settings, as its time, its number and how many were wrong, and
    /// whether the screen shows a picture with one now.
    fn glass(&self) -> (Vec<(u64, u32, usize)>, bool) {
        let check = self.native.glass_check().expect("it has a list");
        let starts = check.starts.iter();
        (
            starts.map(|s| (s.at.as_ps(), s.start, s.wrong)).collect(),
            check.wrong_now,
        )
    }

    /// `commands` sent one after another at `at`.
    fn send(&mut self, at: u64, commands: &[&[u8]]) {
        let rows: Vec<LinkRow> = (commands.iter())
            .map(|entry| write(0x02, entry[0], &entry[1..]))
            .collect();
        self.take(Time::from_ps(at), &rows);
    }

    fn broke_rules(&self) -> impl Iterator<Item = (ProtocolRule, Time)> {
        self.native.broke().into_iter()
    }
}

fn lanes() -> [NetId; 4] {
    [NetId::GROUND; 4]
}

fn spi(phases: &[(u8, u32)], data: &[u8], data_lanes: Lanes, cs: Cs) -> LinkRow {
    LinkRow {
        sender: 0,
        record: Record {
            seq: 0,
            start: Time::ZERO,
            end: Time::ZERO,
            peripheral: "SPI2",
            pin: "CS",
            kind: RecordKind::Spi {
                spi: Spi {
                    phases: phases
                        .iter()
                        .map(|&(bits, value)| SpiPhase {
                            bits,
                            lanes: Lanes::One,
                            value,
                        })
                        .collect(),
                    lanes: data_lanes,
                    data: data.into(),
                    clock_hz: 1,
                    cs,
                    miso: Miso::None,
                },
                nets: SpiNets {
                    cs: Some(NetId::GROUND),
                    sclk: Some(NetId::GROUND),
                    data: lanes().map(Some),
                },
                pins: crate::link::SpiPinNames::default(),
                bang: None,
            },
        },
    }
}

fn write(opcode: u32, command: u8, data: &[u8]) -> LinkRow {
    let lanes = if opcode == OPCODE_PIXELS {
        Lanes::Four
    } else {
        Lanes::One
    };
    spi(
        &[(8, opcode), (24, u32::from(command) << 8)],
        data,
        lanes,
        Cs::Released,
    )
}

fn pixel(image: &[u8], x: usize, y: usize) -> &[u8] {
    &image[y * ROW_BYTES + x * 2..][..2]
}

fn ready() -> Core {
    let mut core = Core::new();
    core.input(Time::ZERO, RUNNING);
    core.take(Time::ZERO, &[write(0x02, COLMOD, &[0x55])]);
    core
}

/// A write over rows 0 to 20 lands in pages 0, 1 and 2 of 8 rows each. A copy over its twin
/// copies those three and no other.
#[test]
fn a_copy_after_a_write_over_three_bands_copies_three_bands() {
    let mut core = ready();
    let committed = core.native.clone();
    assert_eq!(committed.device().pages_to_copy(core.native.device()), 0);
    core.take(
        Time::from_ps(1),
        &[
            write(0x02, RASET, &[0, 0, 0, 20]),
            write(0x02, CASET, &[0, 0, 0, 0]),
            write(0x32, RAMWR, &[0xab; 42]),
        ],
    );
    assert_eq!(committed.device().pages_to_copy(core.native.device()), 3);
    let mut copy = committed.clone();
    copy.copy_from(&core.native);
    assert_eq!(copy.device().pages_to_copy(core.native.device()), 0);
    assert_eq!(panel(&copy), core.panel());
    let View::Screen { frame, .. } = copy.view() else {
        unreachable!()
    };
    assert_eq!(frame, core.image());
    assert_eq!(pixel(frame, 0, 20), [0xab, 0xab]);
}

fn generation<C: Chip>(native: &Native<QspiPanel<C>, Port>) -> Option<u64> {
    let View::Screen { generation, .. } = native.view() else {
        panic!("a panel shows a screen");
    };
    generation
}

fn duty(duty: u32) -> LinkRow {
    pwm(Some(orbe_model::Duty {
        duty,
        resolution: 12,
        hz: 5000,
    }))
}

fn pwm(duty: Option<orbe_model::Duty>) -> LinkRow {
    LinkRow {
        sender: 0,
        record: Record {
            seq: 0,
            start: Time::ZERO,
            end: Time::ZERO,
            peripheral: "LEDC",
            pin: "GPIO21",
            kind: RecordKind::Duty {
                duty,
                net: NetId::GROUND,
            },
        },
    }
}

/// The frame memory's generation moves with a pixel write and with nothing else: not with a
/// register command, a backlight duty or a reset, which keep the frame memory. A copy takes
/// its source's generation, so a reader that saw a count saw that frame memory.
#[test]
fn the_generation_moves_with_a_pixel_write_alone() {
    let mut core = ready();
    let start = generation(&core.native).expect("an st77916 counts its writes");
    core.take(
        Time::from_ps(1),
        &[
            write(0x02, RASET, &[0, 0, 0, 0]),
            write(0x02, CASET, &[0, 0, 0, 0]),
            write(0x02, MADCTL, &[0]),
            write(0x02, DISPON, &[]),
            duty(1228),
        ],
    );
    assert_eq!(core.panel().backlight.map(|d| d.duty), Some(1228));
    assert_eq!(generation(&core.native), Some(start));
    let committed = core.native.clone();
    core.take(Time::from_ps(2), &[write(0x32, RAMWR, &[0x12, 0x34])]);
    let drawn = generation(&core.native).unwrap();
    assert!(drawn > start, "{drawn} after {start}");
    core.input(Time::from_ps(3), IN_RESET);
    core.input(Time::from_ps(4), RUNNING);
    assert_eq!(generation(&core.native), Some(drawn));
    let mut copy = committed.clone();
    copy.copy_from(&core.native);
    assert_eq!(generation(&copy), Some(drawn));
    core.native.copy_from(&committed);
    assert_eq!(generation(&core.native), Some(start));
}

#[test]
fn a_command_word_sent_as_bytes_opens_the_command_the_next_bytes_continue() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[
            spi(&[], &[0x02, 0x00, MADCTL, 0x00], Lanes::One, Cs::Held),
            spi(&[], &[MX], Lanes::One, Cs::Released),
            spi(&[(8, 0x32)], &[0x00, RAMWR, 0x00], Lanes::One, Cs::Held),
            spi(&[], &[0x11, 0x22], Lanes::Four, Cs::Released),
        ],
    );
    assert_eq!(core.panel().settings.get("madctl").unwrap(), u32::from(MX));
    assert_eq!(pixel(&core.image(), 359, 0), &[0x11, 0x22]);
    assert_eq!(core.closed.len(), 1);
    assert_eq!(core.broke_rules().count(), 0);
    let mut split = ready();
    split.take(
        Time::from_ps(1),
        &[spi(
            &[],
            &[0x02, 0x00, COLMOD, 0x00, 0x66],
            Lanes::One,
            Cs::Released,
        )],
    );
    assert_eq!(split.panel().settings.get("colmod").unwrap(), 0x66);
    assert_eq!(split.broke_rules().count(), 0);
}

#[test]
fn a_command_word_a_release_cuts_short_or_phases_past_it_break_command() {
    let mut core = ready();
    core.take(
        Time::from_ps(5),
        &[spi(&[], &[0x02, 0x00], Lanes::One, Cs::Released)],
    );
    core.take(Time::from_ps(6), &[write(0x02, DISPON, &[])]);
    assert!(core.panel().on, "a release ends the cut word");
    assert_eq!(
        core.broke_rules().collect::<Vec<_>>(),
        [(ProtocolRule::Command, Time::from_ps(5))]
    );
    let mut past = ready();
    past.take(
        Time::from_ps(7),
        &[spi(
            &[(8, 0x02), (32, 0x0200_2900)],
            &[],
            Lanes::One,
            Cs::Released,
        )],
    );
    assert!(!past.panel().on);
    assert_eq!(
        past.broke_rules().collect::<Vec<_>>(),
        [(ProtocolRule::Command, Time::from_ps(7))]
    );
    let mut held = ready();
    held.take(
        Time::from_ps(8),
        &[
            spi(
                &[(8, 0x02), (24, u32::from(COLMOD) << 8)],
                &[],
                Lanes::One,
                Cs::Held,
            ),
            spi(
                &[(8, 0x02), (24, u32::from(DISPON) << 8)],
                &[],
                Lanes::One,
                Cs::Held,
            ),
            spi(&[], &[0x66], Lanes::One, Cs::Released),
        ],
    );
    assert!(!held.panel().on, "phases inside a command are dropped");
    assert_eq!(held.panel().settings.get("colmod").unwrap(), 0x66);
    assert_eq!(
        held.broke_rules().collect::<Vec<_>>(),
        [(ProtocolRule::Command, Time::from_ps(8))]
    );
}

#[test]
fn a_command_word_on_more_than_one_lane_breaks_command() {
    let quad_bytes = spi(&[], &[0x02, 0x00, DISPON, 0x00], Lanes::Four, Cs::Released);
    let mut quad_phase = spi(
        &[(8, 0x02), (24, u32::from(DISPON) << 8)],
        &[],
        Lanes::One,
        Cs::Released,
    );
    if let RecordKind::Spi { spi, .. } = &mut quad_phase.record.kind {
        spi.phases[1].lanes = Lanes::Four;
    }
    for (k, row) in [quad_bytes, quad_phase].into_iter().enumerate() {
        let mut core = ready();
        core.take(Time::from_ps(9), &[row]);
        assert!(!core.panel().on, "case {k}");
        assert_eq!(
            core.broke_rules().collect::<Vec<_>>(),
            [(ProtocolRule::Command, Time::from_ps(9))],
            "case {k}"
        );
    }
    let mut one = ready();
    one.take(
        Time::from_ps(9),
        &[spi(
            &[],
            &[0x02, 0x00, DISPON, 0x00],
            Lanes::One,
            Cs::Released,
        )],
    );
    assert!(one.panel().on);
}

#[test]
fn madctl_mirrors_then_exchanges() {
    assert_eq!(place::<St77916>(0, (3, 7)), (3, 7));
    assert_eq!(place::<St77916>(MX, (3, 7)), (356, 7));
    assert_eq!(place::<St77916>(MY, (3, 7)), (3, 352));
    assert_eq!(place::<St77916>(MV, (3, 7)), (7, 3));
    assert_eq!(place::<St77916>(MX | MV, (3, 7)), (7, 356));
}

/// `opcode` and `command` with `data` on `data_lanes`, the command's 24 bits on four lanes for
/// 0x38 alone.
fn with_lanes(opcode: u32, command: u8, data: &[u8], data_lanes: Lanes) -> LinkRow {
    let mut row = spi(
        &[(8, opcode), (24, u32::from(command) << 8)],
        data,
        data_lanes,
        Cs::Released,
    );
    if opcode == 0x38
        && let RecordKind::Spi { spi, .. } = &mut row.record.kind
    {
        spi.phases[1].lanes = Lanes::Four;
    }
    row
}

/// The opcode picks the lanes for a pixel write and for a register write alike (pp. 69 and 71).
#[test]
fn each_write_opcode_carries_pixels_and_registers_on_its_own_lanes() {
    for (opcode, lanes) in [
        (0x02, Lanes::One),
        (0xa2, Lanes::Two),
        (0x32, Lanes::Four),
        (0x38, Lanes::Four),
    ] {
        let mut core = ready();
        core.take(
            Time::from_ps(4),
            &[
                with_lanes(opcode, CASET, &[0, 5, 0, 6], lanes),
                with_lanes(opcode, RAMWR, &[9, 8], lanes),
                with_lanes(opcode, RAMWRC, &[7, 6], lanes),
            ],
        );
        assert_eq!(core.closed, [2, 2], "opcode {opcode:#x}");
        assert_eq!(pixel(&core.image(), 5, 0), &[9, 8], "opcode {opcode:#x}");
        assert_eq!(pixel(&core.image(), 6, 0), &[7, 6], "opcode {opcode:#x}");
        assert_eq!(core.broke_rules().count(), 0, "opcode {opcode:#x}");
    }
}

#[test]
fn an_opcode_the_sheet_does_not_have_breaks_command_and_a_read_is_not_modeled() {
    let mut core = ready();
    core.take(Time::from_ps(4), &[write(0x03, DISPON, &[])]);
    assert!(!core.panel().on);
    assert_eq!(
        core.broke_rules().collect::<Vec<_>>(),
        [(ProtocolRule::Command, Time::from_ps(4))]
    );
    let mut read = ready();
    read.take(Time::from_ps(4), &[write(0x0b, 0x04, &[])]);
    assert_eq!(read.broke_rules().count(), 0);
    assert_eq!(read.unmodeled(), [(Feature::Read, Time::from_ps(4))]);
}

/// Arduino_GFX drives CS as a plain pin. It sends RAMWR on its own as a register write, then
/// the pixels under 0x32 and RAMWRC, the rest of them in transfers with no command word.
#[test]
fn shapes_sent_the_arduino_gfx_way_each_land_in_their_own_window() {
    let mut core = ready();
    let mut at = 1;
    for (corner, colour) in [(10u8, 0x11u8), (200, 0x22)] {
        let window = [0, corner, 0, corner + 1];
        let selections: [&[LinkRow]; 4] = [
            &[write(0x02, CASET, &window)],
            &[write(0x02, RASET, &window)],
            &[write(0x02, RAMWR, &[])],
            &[
                write(0x32, RAMWRC, &[colour; 4]),
                spi(&[], &[colour; 2], Lanes::Four, Cs::Released),
                spi(&[], &[colour; 2], Lanes::Four, Cs::Released),
            ],
        ];
        for records in selections {
            core.input(Time::from_ps(at), SELECTED);
            core.take(Time::from_ps(at + 1), records);
            core.input(Time::from_ps(at + 2), RUNNING);
            at += 3;
        }
    }
    core.take(Time::from_ps(at), &[]);
    let image = core.image();
    for (corner, colour) in [(10, 0x11), (200, 0x22)] {
        for (x, y) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
            assert_eq!(
                pixel(&image, corner + x, corner + y),
                &[colour; 2],
                "the shape at {corner}, pixel {x}, {y}"
            );
        }
    }
    assert_eq!(image.iter().filter(|&&byte| byte != 0).count(), 16);
    assert_eq!(core.closed, [8, 8], "one row a shape");
    assert_eq!(core.broke_rules().count(), 0);
}

/// p. 175: RAMWR takes the next pixel back to the window's corner when it is accepted.
#[test]
fn a_ramwr_with_no_bytes_moves_the_next_pixel_to_the_corner() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[
            write(0x32, RAMWR, &[1, 1, 2, 2]),
            write(0x02, RAMWR, &[]),
            write(0x32, RAMWRC, &[3, 3]),
        ],
    );
    assert_eq!(pixel(&core.image(), 0, 0), &[3, 3]);
    assert_eq!(pixel(&core.image(), 1, 0), &[2, 2]);
    assert_eq!(core.closed, [4, 2]);
}

/// p. 58: the parameters that came are stored, and the others keep their value. Arduino_GFX's
/// start-up sends a CASET and a RASET with none.
#[test]
fn a_window_with_too_few_bytes_keeps_the_rest_and_breaks_nothing() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[
            write(0x02, CASET, &[0, 200, 0, 219]),
            write(0x02, RASET, &[0, 60, 0, 79]),
            write(0x02, CASET, &[]),
            write(0x02, RASET, &[]),
            write(0x02, MADCTL, &[]),
            write(0x02, COLMOD, &[]),
            write(0x02, CASET, &[0, 210]),
            write(0x32, RAMWR, &[7; 22]),
        ],
    );
    assert_eq!(core.broke_rules().count(), 0);
    let image = core.image();
    assert_eq!(pixel(&image, 210, 60), &[7, 7]);
    assert_eq!(pixel(&image, 219, 60), &[7, 7]);
    assert_eq!(pixel(&image, 210, 61), &[7, 7], "the end stays at 219");
    assert_eq!(image.iter().filter(|&&byte| byte != 0).count(), 22);
}

#[test]
fn a_window_start_past_the_end_it_keeps_breaks_command() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[
            write(0x02, CASET, &[0, 20, 0, 29]),
            write(0x02, CASET, &[0, 30]),
            write(0x32, RAMWR, &[7, 7]),
        ],
    );
    assert_eq!(
        core.broke_rules().collect::<Vec<_>>(),
        [(ProtocolRule::Command, Time::from_ps(1))]
    );
    assert_eq!(pixel(&core.image(), 20, 0), &[7, 7]);
}

/// pp. 184 and 190: SWRESET changes neither MADCTL nor COLMOD, and a reset on RST does both.
#[test]
fn a_picture_after_swreset_needs_no_new_pixel_format() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[
            write(0x02, MADCTL, &[MX]),
            write(0x02, 0x01, &[]),
            write(0x32, RAMWR, &[1, 2]),
        ],
    );
    assert_eq!(core.unmodeled(), []);
    assert_eq!(pixel(&core.image(), 359, 0), &[1, 2], "still mirrored");
    core.input(Time::from_ps(2), IN_RESET);
    core.input(Time::from_ps(3), RUNNING);
    assert_eq!(core.panel().settings.get("madctl").unwrap(), 0);
    assert_eq!(core.panel().settings.get("colmod").unwrap(), 0x66);
}

/// The frame memory has 390 rows (p. 174), and columns under MV (p. 172). The glass shows 360.
#[test]
fn rows_past_the_glass_are_taken_and_not_shown() {
    for (madctl, long, short) in [(0, RASET, CASET), (MV, CASET, RASET)] {
        let case = format!("madctl {madctl:#x}");
        let mut core = ready();
        core.take(
            Time::from_ps(1),
            &[
                write(0x02, MADCTL, &[madctl]),
                write(0x02, long, &[0x01, 0x68, 0x01, 0x68]),
                write(0x02, short, &[0, 0, 0, 0]),
                write(0x32, RAMWR, &[5, 5]),
                write(0x02, long, &[0x01, 0x67, 0x01, 0x85]),
                write(0x32, RAMWR, &[6; 62]),
            ],
        );
        assert_eq!(core.broke_rules().count(), 0, "{case}");
        let image = core.image();
        assert_eq!(pixel(&image, 0, 359), &[6, 6], "{case}");
        let drawn = image.iter().filter(|&&byte| byte != 0).count();
        assert_eq!(drawn, 2, "{case}: 30 pixels past the glass, and one on it");
        core.take(
            Time::from_ps(2),
            &[
                write(0x02, long, &[0, 0, 0x01, 0x86]),
                write(0x02, short, &[0, 0, 0x01, 0x68]),
            ],
        );
        assert_eq!(
            core.broke_rules().collect::<Vec<_>>(),
            [(ProtocolRule::Command, Time::from_ps(2))],
            "{case}: past the memory"
        );
    }
}

const RISE_PS: u64 = TearingLine::PERIOD_PS - TearingLine::HIGH_PS;

/// Section 9.5.2: high for at least 1 ms and low for at least 13 ms, at 60 refreshes a second.
#[test]
fn te_pulses_sixty_times_a_second_from_teon_to_teoff() {
    let mut core = ready();
    core.take(Time::from_ps(1), &[write(0x02, SLPOUT, &[])]);
    assert_eq!(core.tearing(1_000_000_000_000), [], "off after a reset");
    let on = 1_000_000_000_000;
    core.take(Time::from_ps(on), &[write(0x02, TEON, &[0])]);
    let edges = core.tearing(on + 1_000_000_000_000);
    let rises: Vec<u64> = edges
        .iter()
        .filter(|&&(_, level)| level == Drive::High)
        .map(|&(at, _)| at)
        .collect();
    assert!((59..=60).contains(&rises.len()), "{} pulses", rises.len());
    for pulse in edges.windows(3).filter(|edges| edges[0].1 == Drive::High) {
        assert!(pulse[1].0 - pulse[0].0 >= 1_000_000_000, "{pulse:?}");
        assert!(pulse[2].0 - pulse[1].0 >= 13_000_000_000, "{pulse:?}");
    }
    let off = on + 1_000_000_000_001;
    core.take(Time::from_ps(off), &[write(0x02, TEOFF, &[])]);
    let after = core.tearing(off + 1_000_000_000_000);
    assert!(after.len() <= 1, "{after:?}");
    assert_eq!(core.broke_rules().count(), 0);
    assert_eq!(core.unmodeled(), []);
    assert_eq!(core.panel().registers, 0, "it runs both commands");
}

#[test]
fn te_is_low_in_sleep_and_a_reset_turns_it_off() {
    let mut core = ready();
    let mut at = 1;
    core.take(Time::from_ps(at), &[write(0x02, TEON, &[])]);
    assert_eq!(core.tearing(at + 3 * RISE_PS), [], "asleep after a reset");
    let resets: [fn(&mut Core, u64); 3] = [
        |core, at| core.take(Time::from_ps(at), &[write(0x02, SLPIN, &[])]),
        |core, at| core.take(Time::from_ps(at), &[write(0x02, 0x01, &[])]),
        |core, at| {
            core.input(Time::from_ps(at), IN_RESET);
            core.input(Time::from_ps(at), RUNNING);
        },
    ];
    for (k, reset) in resets.into_iter().enumerate() {
        at += 4 * RISE_PS;
        core.take(Time::from_ps(at), &[write(0x02, SLPOUT, &[])]);
        assert_eq!(
            core.tearing(at + RISE_PS),
            [(at + RISE_PS, Drive::High)],
            "case {k}: TEON holds through sleep"
        );
        at += RISE_PS + 1;
        reset(&mut core, at);
        assert_eq!(
            core.tearing(at + 3 * RISE_PS),
            [(at + 1, Drive::Low)],
            "case {k}"
        );
        if k > 0 {
            core.take(Time::from_ps(at + 3 * RISE_PS), &[write(0x02, SLPOUT, &[])]);
            assert_eq!(core.tearing(at + 6 * RISE_PS), [], "case {k}: off");
            at += 6 * RISE_PS;
            core.take(
                Time::from_ps(at),
                &[write(0x02, SLPIN, &[]), write(0x02, TEON, &[])],
            );
        }
    }
}

/// TESLWR at line 0 is TEON's own once a refresh (p. 197).
#[test]
fn a_te_mode_at_a_line_warns_and_pulses_once_a_refresh() {
    for (command, params, warns) in [
        (TEON, &[1][..], true),
        (TEON, &[0], false),
        (TEON, &[], false),
        (TESLWR, &[0, 100], true),
        (TESLWR, &[1, 0], true),
        (TESLWR, &[0, 0], false),
    ] {
        let case = format!("{command:#x} {params:?}");
        let mut core = ready();
        core.take(
            Time::from_ps(1),
            &[write(0x02, SLPOUT, &[]), write(0x02, command, params)],
        );
        let told = core.unmodeled();
        let want = [(Feature::TearingLines, Time::from_ps(1))];
        assert_eq!(told, if warns { &want[..] } else { &[] }, "{case}");
        assert_eq!(core.broke_rules().count(), 0, "{case}");
        assert_eq!(
            core.tearing(1 + RISE_PS),
            [(1 + RISE_PS, Drive::High)],
            "{case}"
        );
    }
}

#[test]
fn data_lanes_that_do_not_match_the_opcode_run_nothing() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[spi(
            &[(8, 0x02), (24, u32::from(COLMOD) << 8)],
            &[0x66],
            Lanes::Four,
            Cs::Released,
        )],
    );
    assert_eq!(core.panel().settings.get("colmod").unwrap(), 0x55);
    let mut pixels = ready();
    pixels.take(Time::from_ps(2), &[write(0x32, RAMWR, &[9, 9])]);
    pixels.take(
        Time::from_ps(3),
        &[spi(
            &[(8, 0x32), (24, u32::from(RAMWR) << 8)],
            &[1, 2],
            Lanes::One,
            Cs::Released,
        )],
    );
    pixels.take(Time::from_ps(4), &[write(0x32, RAMWRC, &[3, 4])]);
    assert_eq!(pixels.closed.len(), 2);
    let image = pixels.image();
    assert_eq!(pixel(&image, 0, 0), &[9, 9]);
    assert_eq!(
        pixel(&image, 1, 0),
        &[3, 4],
        "the dropped RAMWR left the cursor"
    );
    assert_eq!(
        pixels.broke_rules().collect::<Vec<_>>(),
        [(ProtocolRule::Command, Time::from_ps(3))]
    );
}

#[test]
fn a_nonzero_middle_byte_of_the_command_word_is_ignored() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[
            spi(
                &[(8, 0x02), (24, 0x00ab_2a00)],
                &[0, 5, 0, 6],
                Lanes::One,
                Cs::Released,
            ),
            write(0x32, RAMWR, &[3, 4]),
        ],
    );
    assert_eq!(pixel(&core.image(), 5, 0), &[3, 4]);
    assert_eq!(pixel(&core.image(), 0, 0), &[0, 0]);
    assert_eq!(core.panel().registers, 0);
    assert_eq!(core.broke_rules().count(), 0);
}

#[test]
fn a_pixel_split_on_an_odd_byte_joins_across_two_records() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[spi(
            &[(8, 0x32), (24, u32::from(RAMWR) << 8)],
            &[0x11, 0x22, 0x33],
            Lanes::Four,
            Cs::Held,
        )],
    );
    assert!(core.closed.is_empty());
    core.take(
        Time::from_ps(2),
        &[spi(&[], &[0x44, 0x55, 0x66], Lanes::Four, Cs::Released)],
    );
    let image = core.image();
    assert_eq!(pixel(&image, 0, 0), &[0x11, 0x22]);
    assert_eq!(pixel(&image, 1, 0), &[0x33, 0x44]);
    assert_eq!(pixel(&image, 2, 0), &[0x55, 0x66]);
    assert_eq!(core.closed[0], 6);
}

#[test]
fn a_register_the_model_stores_counts_once_however_often_it_is_written() {
    let mut core = ready();
    let before = core.panel();
    for _ in 0..300 {
        core.take(Time::from_ps(1), &[write(0x02, 0xf0, &[1, 2, 3])]);
    }
    assert_eq!(core.panel().registers, 1);
    assert_eq!(
        core.panel().settings.get("madctl").unwrap(),
        before.settings.get("madctl").unwrap()
    );
    assert_eq!(
        core.panel().settings.get("colmod").unwrap(),
        before.settings.get("colmod").unwrap()
    );
    assert_eq!(
        (core.panel().on, core.panel().asleep, core.panel().inverted),
        (before.on, before.asleep, before.inverted)
    );
    let committed = core.native.clone();
    core.take(Time::from_ps(2), &[write(0x02, 0xf0, &[9])]);
    assert_eq!(core.panel().registers, 1);
    core.take(Time::from_ps(3), &[write(0x02, 0xf1, &[4, 5])]);
    assert_eq!(core.panel().registers, 2);
    assert_eq!(panel(&committed).registers, 1, "a copy keeps its own count");
    core.take(Time::from_ps(4), &[write(0x02, 0x01, &[])]);
    assert_eq!(core.panel().registers, 0, "SWRESET clears what it stored");
}

#[test]
fn a_dispon_with_no_bytes_labelled_four_lanes_runs() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[spi(
            &[(8, 0x02), (24, u32::from(DISPON) << 8)],
            &[],
            Lanes::Four,
            Cs::Released,
        )],
    );
    assert!(core.panel().on);
    assert_eq!(core.broke_rules().count(), 0);
    let mut four = ready();
    four.take(
        Time::from_ps(2),
        &[spi(
            &[(8, 0x32), (24, u32::from(DISPON) << 8)],
            &[],
            Lanes::One,
            Cs::Released,
        )],
    );
    assert!(four.panel().on, "a four-lane opcode takes any command");
    assert_eq!(four.broke_rules().count(), 0);
}

#[test]
fn a_continuation_on_the_wrong_lanes_drops_its_bytes() {
    let mut core = ready();
    core.take(
        Time::from_ps(1),
        &[spi(
            &[(8, 0x32), (24, u32::from(RAMWR) << 8)],
            &[0x11, 0x22],
            Lanes::Four,
            Cs::Held,
        )],
    );
    core.take(
        Time::from_ps(2),
        &[spi(&[], &[0x33, 0x44], Lanes::One, Cs::Held)],
    );
    core.take(
        Time::from_ps(3),
        &[spi(&[], &[0x55, 0x66], Lanes::Four, Cs::Released)],
    );
    let image = core.image();
    assert_eq!(pixel(&image, 0, 0), &[0x11, 0x22]);
    assert_eq!(pixel(&image, 1, 0), &[0x55, 0x66]);
    assert_eq!(pixel(&image, 2, 0), &[0, 0]);
    assert_eq!(core.closed.len(), 1);
    assert_eq!(core.closed[0], 4);
    assert_eq!(
        core.broke_rules().collect::<Vec<_>>(),
        [(ProtocolRule::Command, Time::from_ps(2))]
    );
}

/// Two settings on the command 2 page, one of them of two bytes, one on the gamma page and one on
/// the GIP page, with the last value of a register sent twice.
const GLASS: &[&[u8]] = &[
    &[0xf0, 0x01],
    &[0xf1, 0x01],
    &[0xb0, 0x11],
    &[0xb0, 0x56],
    &[0xc0, 0x01, 0x02],
    &[0xf1, 0x10],
    &[0xf0, 0x02],
    &[0xe0, 0xf0, 0x0a, 0x10],
    &[0xf0, 0x10],
    &[0xf3, 0x10],
    &[0xe0, 0x0a],
    &[0xf3, 0x01],
    &[0xf0, 0x00],
];
/// What shows a picture: awake, on, and a pixel.
const PICTURE: &[&[u8]] = &[&[COLMOD, 0x55], &[SLPOUT], &[DISPON], &[RAMWR, 0x12, 0x34]];

fn started(list: &[&[u8]]) -> Core {
    let mut core = Core::with_glass(GLASS);
    core.input(Time::ZERO, RUNNING);
    core.send(1, list);
    core.send(2, PICTURE);
    core
}

#[test]
fn a_start_with_its_glasss_settings_is_clean_in_any_order() {
    assert_eq!(started(GLASS).glass(), (vec![], false));
    // GIP first, then gamma, then command 2 in two visits, with one register the list lacks.
    let other: &[&[u8]] = &[
        &[0xf3, 0x10],
        &[0xf0, 0x10],
        &[0xe0, 0x0a],
        &[0xf0, 0x02],
        &[0xe0, 0xf0, 0x0a, 0x10],
        &[0xf1, 0x01],
        &[0xf0, 0x01],
        &[0xc0, 0x01, 0x02],
        &[0xb7, 0x99],
        &[0xb0, 0x56],
        &[0xf0, 0x00],
    ];
    assert_eq!(started(other).glass(), (vec![], false));
}

#[test]
fn a_start_with_settings_missing_or_different_is_told_once_with_how_many() {
    let mut none = started(&[]);
    assert_eq!(none.glass(), (vec![(2, 1, 4)], true));
    none.send(3, &[&[RAMWR, 0x12, 0x34], &[DISPOFF]]);
    assert_eq!(none.glass(), (vec![(2, 1, 4)], false), "it shows nothing");
    none.send(4, &[&[DISPON]]);
    assert_eq!(none.glass(), (vec![(2, 1, 4)], true));
    none.send(5, GLASS);
    assert_eq!(none.glass(), (vec![(2, 1, 4)], false), "they are right now");
    // One byte of a register's two is another.
    let mut other = GLASS.to_vec();
    other[4] = &[0xc0, 0x01, 0x03];
    assert_eq!(started(&other).glass(), (vec![(2, 1, 1)], true));
}

/// A setting lands on the page that is open. The same number on another page, or with the page
/// locked, is another register or none (ST77916 V1.0, pp. 141 to 145).
#[test]
fn a_setting_lands_only_on_an_open_page() {
    let mut locked = GLASS.to_vec();
    locked[1] = &[0xf1, 0x10];
    assert_eq!(started(&locked).glass().0, [(2, 1, 2)]);
    let mut closed = GLASS.to_vec();
    closed[6] = &[0xf0, 0x00];
    assert_eq!(started(&closed).glass().0, [(2, 1, 1)]);
}

#[test]
fn each_start_of_the_screen_is_checked_again() {
    let mut core = started(GLASS);
    core.input(Time::from_ps(10), IN_RESET);
    assert!(!core.glass().1, "a screen in reset shows nothing");
    core.input(Time::from_ps(11), RUNNING);
    core.send(12, PICTURE);
    assert_eq!(core.glass(), (vec![(12, 2, 4)], true));
    core.send(20, &[&[SWRESET]]);
    core.send(21, PICTURE);
    assert_eq!(core.glass().0, [(12, 2, 4), (21, 3, 4)]);
    core.send(30, &[&[SWRESET]]);
    core.send(31, GLASS);
    core.send(32, PICTURE);
    assert_eq!(core.glass(), (vec![(12, 2, 4), (21, 3, 4)], false));
    let mut copy = Core::with_glass(GLASS);
    copy.native.copy_from(&core.native);
    assert_eq!(copy.glass(), core.glass());
    for at in 40..50 {
        core.send(at, &[&[SWRESET]]);
        core.send(at, PICTURE);
    }
    assert_eq!(core.glass().0.len(), 4, "a loop of resets ends the list");
}

/// The picture may come before the display turns on or after it.
#[test]
fn the_first_picture_is_when_the_display_is_on_and_awake_with_pixels() {
    let mut core = Core::with_glass(GLASS);
    core.input(Time::ZERO, RUNNING);
    core.send(1, &[&[COLMOD, 0x55], &[RAMWR, 0x12, 0x34]]);
    core.send(2, &[&[DISPON]]);
    assert_eq!(core.glass(), (vec![], false), "it still sleeps");
    core.send(3, &[&[SLPOUT]]);
    assert_eq!(core.glass(), (vec![(3, 1, 4)], true));
}

/// A picture nobody sees, with the light off, is not judged, and turning the light on judges what
/// the registers hold then.
#[test]
fn a_picture_in_the_dark_counts_once_the_light_shows_it() {
    let dark = |list: &[&[u8]]| {
        let mut core = Core::with_glass(GLASS);
        core.input(Time::ZERO, DARK);
        core.send(1, PICTURE);
        assert_eq!(core.glass(), (vec![], false));
        core.send(2, list);
        core
    };
    let mut right = dark(GLASS);
    right.input(Time::from_ps(3), RUNNING);
    assert_eq!(right.glass(), (vec![], false));
    let mut none = dark(&[]);
    none.input(Time::from_ps(3), RUNNING);
    assert_eq!(none.glass(), (vec![(3, 1, 4)], true));
    none.input(Time::from_ps(4), DARK);
    assert!(!none.glass().1, "nobody sees it");
}

/// A backlight on PWM is lit at any duty above 0, whatever level its pin has at the moment.
#[test]
fn a_dimmed_backlight_shows_the_picture_and_a_duty_of_0_does_not() {
    let mut core = Core::with_glass(GLASS);
    core.input(Time::ZERO, RUNNING);
    core.take(Time::from_ps(1), &[duty(0)]);
    core.send(2, PICTURE);
    assert_eq!(core.glass(), (vec![], false));
    core.input(Time::from_ps(3), DARK);
    core.take(Time::from_ps(4), &[duty(1)]);
    assert_eq!(core.glass(), (vec![(4, 1, 4)], true));
    // Off its PWM, the pin's level is the light again.
    core.take(Time::from_ps(5), &[pwm(None)]);
    assert!(!core.glass().1);
}

/// A setting changed after a right picture is judged at the next one, and the mark comes with the
/// warning. A list sent again passes through wrong settings and is no fault.
#[test]
fn a_setting_changed_later_is_judged_at_the_next_picture() {
    let mut core = started(GLASS);
    let spoil: &[&[u8]] = &[&[0xf0, 0x02], &[0xe0, 0xf1, 0x0a, 0x10], &[0xf0, 0x00]];
    core.send(3, spoil);
    assert_eq!(core.glass(), (vec![], false));
    core.send(4, GLASS);
    core.send(5, PICTURE);
    assert_eq!(core.glass(), (vec![], false));
    core.send(6, spoil);
    core.send(7, &[&[RAMWR, 0x12, 0x34]]);
    assert_eq!(core.glass(), (vec![(7, 1, 1)], true));
    core.send(8, &[&[RAMWR, 0x12, 0x34]]);
    assert_eq!(core.glass(), (vec![(7, 1, 1)], true), "once a start");
    core.send(9, GLASS);
    core.send(10, spoil);
    assert!(!core.glass().1, "right once, so the next picture judges");
    core.send(11, &[&[RAMWR, 0x12, 0x34]]);
    assert_eq!(core.glass(), (vec![(7, 1, 1)], true));
}

#[test]
fn a_panel_with_no_list_is_checked_for_nothing() {
    let mut core = ready();
    core.send(1, PICTURE);
    assert_eq!(core.native.glass_check(), None);
}
