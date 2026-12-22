use orbe_model::{Cs, Device, Drawn, Fields, Lanes, Miso, Panel, Spi, SpiPhase, Stop, Time, View};

use super::Port;
use super::model::{
    BGR, CASET, COLMOD, DISPON, Gc9a01, INVON, Ili9341, LCMCTRL, MADCTL, MH, ML, MV, MX, MY, NOP,
    OUTPUTS, RAMWR, RAMWRC, RASET, SLPIN, SLPOUT, SWRESET, Sheet, St7789v, Tft, VSCRDEF, VSCRSADD,
};
use crate::active::native::{Env, Hosted, Native};
use crate::active::{duty, spi};
use crate::diagnostic::{Feature, ProtocolRule};
use crate::link::{Answers, LinkRow, Record, RecordKind, SpiNets};
use crate::netlist::NetId;
use crate::world::World;

const W: usize = 240;
const ROW_BYTES: usize = W * 2;
const MS: u64 = 1_000_000_000;

/// `DIN`'s net.
const DIN: NetId = NetId::GROUND;

/// A pixel write the panel reported, with its time.
#[derive(Clone, Debug, PartialEq)]
struct Row {
    at: Time,
    window: [u16; 4],
    bytes: u64,
}

/// The controller behind its SPI engine and its PWM pin, its watch levels, and the rows it
/// reported so far.
struct Host<C: Sheet> {
    native: Native<Tft<C>, Port>,
    /// `DC`, `RST`, the supply, `CS` and `SCLK`.
    levels: [bool; 5],
    rows: Vec<Row>,
}

/// An ST7789V host. The other rows use [`Host`] directly.
type Core = Host<St7789v>;

impl<C: Sheet> Host<C> {
    fn new(miso: bool) -> Host<C> {
        let bus = spi::Bus {
            data: [DIN; 4],
            reset: Some(super::model::WATCH_RST),
            miso,
        };
        Host {
            native: Native::new(
                Tft::<C>::new(&Fields::NONE).unwrap(),
                (spi::Engine::new(bus), duty::Pin),
                OUTPUTS,
            ),
            levels: [false, true, false, true, false],
            rows: Vec::new(),
        }
    }

    fn set(&mut self, at: Time, dc: bool, rst: bool, vcc: bool) {
        let [_, _, _, cs, sclk] = self.levels;
        self.levels = [dc, rst, vcc, cs, sclk];
        let levels = self.levels;
        self.native
            .input(Env::world_only(&World::default()), at, &levels);
    }

    fn dc(&mut self, at: Time, dc: bool) {
        if self.levels[0] != dc {
            let [_, rst, vcc, _, _] = self.levels;
            self.set(at, dc, rst, vcc);
        }
    }

    /// `CS` at `cs` and `SCLK` at `sclk` as pin levels, with no record.
    fn pins(&mut self, at: Time, cs: bool, sclk: bool) {
        self.levels[3] = cs;
        self.levels[4] = sclk;
        let levels = self.levels;
        self.native
            .input(Env::world_only(&World::default()), at, &levels);
    }

    /// `count` clocks on `SCLK` as pin edges with `CS` at `cs`, the `k`th rising at `at + k` µs.
    fn clocks(&mut self, at: Time, cs: bool, count: u64) {
        for k in 0..count {
            let rise = Time::from_ps(at.as_ps() + k * 1_000_000);
            self.pins(rise, cs, true);
            self.pins(Time::from_ps(rise.as_ps() + 500_000), cs, false);
        }
    }

    fn take(&mut self, at: Time, record: LinkRow) {
        self.native.take(
            Env::world_only(&World::default()),
            at,
            &[record],
            &mut Answers::default(),
        );
        let rows = &mut self.rows;
        self.native.drain_rows(&mut |at, drawn: Drawn| {
            rows.push(Row {
                at,
                window: [drawn.x0, drawn.y0, drawn.x1, drawn.y1],
                bytes: drawn.bytes,
            });
        });
    }

    /// `bytes` with `DC` low, then `params` with `DC` high, each its own transaction that
    /// releases `CS`.
    fn command(&mut self, at: Time, command: u8, params: &[u8]) {
        self.dc(at, false);
        self.take(at, record(&[command], Cs::Released));
        if !params.is_empty() {
            self.dc(at, true);
            self.take(at, record(params, Cs::Released));
        }
    }

    fn data(&mut self, at: Time, bytes: &[u8], cs: Cs) {
        self.dc(at, true);
        self.take(at, record(bytes, cs));
    }

    fn run_until(&mut self, limit: Time) -> Option<Stop> {
        self.native
            .run_until(Env::world_only(&World::default()), limit)
    }

    fn panel(&self) -> Panel {
        let View::Screen { panel, .. } = self.native.view() else {
            panic!("a panel shows a screen");
        };
        panel
    }

    fn frame(&self) -> Vec<u8> {
        let View::Screen { frame, .. } = self.native.view() else {
            panic!("a panel shows a screen");
        };
        frame.to_vec()
    }

    fn broke(&self) -> Vec<ProtocolRule> {
        self.native
            .broke()
            .into_iter()
            .map(|(rule, _)| rule)
            .collect()
    }

    fn unmodeled(&self) -> Vec<(Feature, Time)> {
        self.native.unmodeled()
    }

    fn broke_at(&self, rule: ProtocolRule) -> Option<Time> {
        self.native
            .broke()
            .into_iter()
            .find_map(|(broke, at)| (broke == rule).then_some(at))
    }
}

fn ms(count: u64) -> Time {
    Time::from_ps(count * MS)
}

fn record(bytes: &[u8], cs: Cs) -> LinkRow {
    shaped(Vec::new(), Lanes::One, bytes, cs, Miso::None, Some(DIN))
}

fn shaped(
    phases: Vec<SpiPhase>,
    lanes: Lanes,
    bytes: &[u8],
    cs: Cs,
    miso: Miso,
    d1: Option<NetId>,
) -> LinkRow {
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
                    phases,
                    lanes,
                    data: bytes.into(),
                    clock_hz: 1,
                    cs,
                    miso,
                },
                nets: SpiNets {
                    cs: Some(DIN),
                    sclk: Some(DIN),
                    data: [Some(DIN), d1, Some(DIN), Some(DIN)],
                },
                pins: crate::link::SpiPinNames::default(),
                bang: None,
            },
        },
    }
}

fn window(command: u8, start: u16, end: u16) -> (u8, [u8; 4]) {
    let [s0, s1] = start.to_be_bytes();
    let [e0, e1] = end.to_be_bytes();
    (command, [s0, s1, e0, e1])
}

fn pixel(frame: &[u8], x: usize, y: usize) -> [u8; 2] {
    frame[y * ROW_BYTES + x * 2..][..2].try_into().unwrap()
}

/// Powered at 0 with `RST` high, then the stock wait: `SLPOUT` at 120 ms, COLMOD 16 bits and
/// `DISPON` at 130 ms, and the glass awake from 125 ms.
fn ready() -> Core {
    let mut core = Core::new(false);
    core.set(Time::ZERO, false, true, true);
    core.command(ms(120), SLPOUT, &[]);
    core.command(ms(130), COLMOD, &[0x55]);
    core.command(ms(130), DISPON, &[]);
    assert_eq!(core.run_until(ms(130)).map(|stop| stop.at), Some(ms(125)));
    assert_eq!(core.run_until(ms(130)), None);
    core
}

/// Pixels `pixels` into columns `x0` to `x1` and rows `y0` to `y1` at `at`.
fn fill<C: Sheet>(core: &mut Host<C>, at: Time, area: [u16; 4], pixels: &[u8]) {
    let (caset, columns) = window(CASET, area[0], area[2]);
    let (raset, rows) = window(RASET, area[1], area[3]);
    core.command(at, caset, &columns);
    core.command(at, raset, &rows);
    core.command(at, RAMWR, &[]);
    core.data(at, pixels, Cs::Released);
}

#[test]
fn a_stock_start_draws_its_window_and_breaks_no_rule() {
    let mut core = ready();
    fill(
        &mut core,
        ms(140),
        [10, 20, 11, 20],
        &[0xf8, 0x00, 0x07, 0xe0],
    );
    let frame = core.frame();
    assert_eq!(pixel(&frame, 10, 20), [0xf8, 0x00]);
    assert_eq!(pixel(&frame, 11, 20), [0x07, 0xe0]);
    assert_eq!(
        core.rows,
        [Row {
            at: ms(140),
            window: [10, 20, 11, 20],
            bytes: 4
        }]
    );
    let panel = core.panel();
    assert!(panel.on && !panel.asleep && !panel.reset);
    assert_eq!(core.broke(), []);
}

/// MV exchanges the column and the row, and then MX and MY mirror the frame memory's column
/// and row, as the sheet's Figure 33 lays out each of the eight settings.
#[test]
fn madctl_exchanges_and_then_mirrors_in_the_frame_memory() {
    let cases = [
        (0, (0, 0)),
        (MY, (0, 319)),
        (MX, (239, 0)),
        (MX | MY, (239, 319)),
        (MV, (0, 0)),
        (MV | MY, (0, 319)),
        (MV | MX, (239, 0)),
        (MV | MX | MY, (239, 319)),
    ];
    for (madctl, (x, y)) in cases {
        let mut core = ready();
        core.command(ms(140), MADCTL, &[madctl]);
        fill(&mut core, ms(140), [0, 0, 1, 0], &[0x12, 0x34, 0x56, 0x78]);
        let frame = core.frame();
        assert_eq!(pixel(&frame, x, y), [0x12, 0x34], "madctl {madctl:#04x}");
        // The second pixel of the row goes one column on, which MV makes the next row.
        let (x2, y2) = match (madctl & MV != 0, madctl & MX != 0, madctl & MY != 0) {
            (false, mx, _) => (if mx { x - 1 } else { x + 1 }, y),
            (true, _, my) => (x, if my { y - 1 } else { y + 1 }),
        };
        assert_eq!(pixel(&frame, x2, y2), [0x56, 0x78], "madctl {madctl:#04x}");
    }
}

/// Adafruit's stock start sets the column end to 240 and the row end to 320, one past the frame
/// memory, which the sheet keeps. Only a pixel that lands past it is dropped, and breaks
/// `command`.
#[test]
fn a_window_end_past_the_frame_memory_is_kept_and_only_a_pixel_past_it_is_dropped() {
    let mut core = ready();
    let (caset, columns) = window(CASET, 0, 240);
    let (raset, rows) = window(RASET, 0, 320);
    core.command(ms(140), caset, &columns);
    core.command(ms(140), raset, &rows);
    assert_eq!(core.broke(), []);
    fill(&mut core, ms(141), [238, 5, 240, 5], &[1, 1, 2, 2, 3, 3]);
    let frame = core.frame();
    assert_eq!(pixel(&frame, 238, 5), [1, 1]);
    assert_eq!(pixel(&frame, 239, 5), [2, 2]);
    assert_eq!(
        pixel(&frame, 0, 6),
        [0, 0],
        "a pixel past the edge does not wrap"
    );
    assert_eq!(core.broke_at(ProtocolRule::Command), Some(ms(141)));
}

#[test]
fn a_window_whose_start_passes_its_end_breaks_command_and_keeps_the_last() {
    let mut core = ready();
    core.command(ms(140), CASET, &[0, 9, 0, 5]);
    assert_eq!(core.broke_at(ProtocolRule::Command), Some(ms(140)));
    core.command(ms(141), RAMWR, &[]);
    core.data(ms(141), &[7, 7], Cs::Released);
    assert_eq!(pixel(&core.frame(), 0, 0), [7, 7]);
}

/// A command the next command cuts short keeps the parameters it took and the rest at their old
/// values, as the sheet's transfer break says (8.5).
#[test]
fn a_command_cut_short_keeps_the_bytes_it_took_and_breaks_command() {
    let mut core = ready();
    core.command(ms(140), CASET, &[0, 5, 0, 9]);
    core.command(ms(141), CASET, &[0, 7]);
    core.command(ms(141), RAMWR, &[]);
    assert_eq!(core.broke_at(ProtocolRule::Command), Some(ms(141)));
    core.data(ms(142), &[1, 1, 2, 2, 3, 3, 4, 4], Cs::Released);
    let frame = core.frame();
    assert_eq!(pixel(&frame, 7, 0), [1, 1]);
    assert_eq!(pixel(&frame, 9, 0), [3, 3]);
    assert_eq!(pixel(&frame, 7, 1), [4, 4], "the window is columns 7 to 9");
}

/// A release of `CS` pauses a command: its parameters and its pixels go on in the next
/// transaction, a pixel split across the two joins, and each release reports a row.
#[test]
fn a_release_of_cs_pauses_parameters_and_pixels() {
    let mut core = ready();
    core.dc(ms(140), false);
    core.take(ms(140), record(&[CASET], Cs::Released));
    core.data(ms(140), &[0, 3], Cs::Released);
    core.data(ms(140), &[0, 4], Cs::Released);
    core.command(ms(140), RAMWR, &[]);
    core.data(ms(141), &[0xaa, 0xbb, 0xcc], Cs::Released);
    core.data(ms(142), &[0xdd], Cs::Held);
    core.data(ms(143), &[], Cs::Released);
    core.command(ms(144), NOP, &[]);
    let frame = core.frame();
    assert_eq!(pixel(&frame, 3, 0), [0xaa, 0xbb]);
    assert_eq!(pixel(&frame, 4, 0), [0xcc, 0xdd]);
    let rows: Vec<(Time, u64)> = core.rows.iter().map(|row| (row.at, row.bytes)).collect();
    assert_eq!(rows, [(ms(141), 3), (ms(143), 1)]);
    assert_eq!(core.rows[0].window, [3, 0, 4, 319]);
    assert_eq!(core.broke(), []);
}

/// Pixels held with `CS` low and closed by the next command report their row there.
#[test]
fn the_next_command_closes_a_held_pixel_write_with_its_row() {
    let mut core = ready();
    fill(&mut core, ms(140), [0, 0, 0, 0], &[]);
    core.data(ms(141), &[5, 5], Cs::Held);
    assert_eq!(core.rows, []);
    core.dc(ms(142), false);
    core.take(ms(142), record(&[NOP], Cs::Released));
    assert_eq!(
        core.rows,
        [Row {
            at: ms(142),
            window: [0, 0, 0, 0],
            bytes: 2
        }]
    );
}

#[test]
fn ramwrc_continues_from_where_ramwr_stopped() {
    let mut core = ready();
    fill(&mut core, ms(140), [0, 0, 2, 0], &[1, 1]);
    core.command(ms(141), RAMWRC, &[]);
    core.data(ms(141), &[2, 2, 3, 3], Cs::Released);
    let frame = core.frame();
    assert_eq!(
        [0, 1, 2].map(|x| pixel(&frame, x, 0)),
        [[1, 1], [2, 2], [3, 3]]
    );
}

#[test]
fn a_command_inside_the_5_ms_after_a_reset_breaks_timing_and_still_runs() {
    let mut core = Core::new(false);
    core.set(Time::ZERO, false, true, true);
    core.set(ms(1), false, false, true);
    core.set(ms(2), false, true, true);
    core.command(ms(6), MADCTL, &[MX]);
    assert_eq!(core.broke_at(ProtocolRule::Timing), Some(ms(6)));
    assert_eq!(core.panel().settings.get("madctl"), Some(u32::from(MX)));
}

/// `SLPOUT` 10 ms after the reset ends is early. It runs, and the glass keeps its sleep
/// picture until 120 ms after the reset, past `SLPOUT`'s own 5 ms.
#[test]
fn an_early_slpout_keeps_the_glass_asleep_until_120_ms_after_the_reset() {
    let mut core = Core::new(false);
    core.set(Time::ZERO, false, false, true);
    core.set(ms(1), false, true, true);
    core.command(ms(11), SLPOUT, &[]);
    core.command(ms(20), COLMOD, &[0x55]);
    core.command(ms(20), DISPON, &[]);
    assert_eq!(core.broke_at(ProtocolRule::Timing), Some(ms(11)));
    assert_eq!(core.run_until(ms(100)), None);
    assert!(core.panel().asleep);
    fill(&mut core, ms(100), [0, 0, 0, 0], &[9, 9]);
    assert_eq!(
        pixel(&core.frame(), 0, 0),
        [9, 9],
        "the frame memory still takes pixels"
    );
    assert_eq!(core.run_until(ms(200)).map(|stop| stop.at), Some(ms(121)));
    assert!(!core.panel().asleep);
}

#[test]
fn slpin_within_120_ms_of_slpout_breaks_timing_and_sleeps_the_glass() {
    let mut core = ready();
    assert_eq!(core.broke(), []);
    core.command(ms(200), SLPIN, &[]);
    assert_eq!(core.broke_at(ProtocolRule::Timing), Some(ms(200)));
    assert!(core.panel().asleep);
    core.command(ms(203), NOP, &[]);
    assert_eq!(core.native.broke().len(), 1, "one rule, at its first time");
}

#[test]
fn swreset_in_sleep_holds_slpout_for_120_ms_and_keeps_madctl_and_colmod() {
    let mut core = ready();
    core.command(ms(300), MADCTL, &[MV]);
    core.command(ms(300), SWRESET, &[]);
    let panel = core.panel();
    assert!(panel.asleep && !panel.on);
    assert_eq!(panel.settings.get("madctl"), Some(u32::from(MV)));
    assert_eq!(panel.settings.get("colmod"), Some(0x55));
    // That SWRESET came out of sleep, so SLPOUT need not wait 120 ms from it.
    core.command(ms(312), SLPOUT, &[]);
    assert_eq!(core.broke(), []);
    // One in sleep holds SLPOUT for 120 ms.
    core.command(ms(440), SLPIN, &[]);
    core.command(ms(450), SWRESET, &[]);
    core.command(ms(460), SLPOUT, &[]);
    assert_eq!(core.broke_at(ProtocolRule::Timing), Some(ms(460)));
    // The window is the whole frame memory as MV lays it out, 320 columns by 240 rows.
    core.command(ms(500), RAMWR, &[]);
    let mut pixels = vec![0; 320 * 2];
    pixels.extend([6, 6]);
    core.data(ms(500), &pixels, Cs::Released);
    assert_eq!(pixel(&core.frame(), 1, 0), [6, 6]);
}

/// `SWRESET` cannot come during the sleep out sequence, the 120 ms after `SLPOUT`. One that does
/// breaks `timing` and still resets. One after that sequence breaks nothing.
#[test]
fn swreset_during_the_sleep_out_sequence_breaks_timing_and_still_resets() {
    let mut core = ready();
    core.command(ms(200), MADCTL, &[MX]);
    core.command(ms(200), SWRESET, &[]);
    assert_eq!(core.broke_at(ProtocolRule::Timing), Some(ms(200)));
    let panel = core.panel();
    assert!(panel.asleep && !panel.on);
    assert_eq!(panel.settings.get("madctl"), Some(u32::from(MX)));

    let mut core = ready();
    core.command(ms(240), SWRESET, &[]);
    assert_eq!(core.broke(), []);
}

/// The supply under the controller's floor loses the frame memory and resets the registers.
/// Records then take nothing, and the next rise starts the waits again.
#[test]
fn a_power_loss_under_a_lit_glass_darkens_it_and_loses_the_frame_memory() {
    let mut core = ready();
    fill(&mut core, ms(140), [0, 0, 0, 0], &[0xff, 0xff]);
    assert!(core.panel().on);
    core.set(ms(150), true, true, false);
    let panel = core.panel();
    assert!(!panel.on && panel.asleep);
    assert!(core.frame().iter().all(|&byte| byte == 0));
    core.command(ms(160), DISPON, &[]);
    assert!(!core.panel().on, "an unpowered controller takes nothing");
    core.set(ms(170), false, true, true);
    let panel = core.panel();
    assert!(!panel.on && panel.asleep && !panel.inverted);
    assert_eq!(panel.settings.get("colmod"), Some(0x06));
    core.command(ms(171), DISPON, &[]);
    assert_eq!(core.broke_at(ProtocolRule::Timing), Some(ms(171)));
}

#[test]
fn rst_low_resets_the_registers_and_keeps_the_frame_memory() {
    let mut core = ready();
    fill(&mut core, ms(140), [0, 0, 0, 0], &[0x12, 0x34]);
    core.command(ms(141), INVON, &[]);
    core.set(ms(150), false, false, true);
    let panel = core.panel();
    assert!(panel.reset && panel.asleep && !panel.on && !panel.inverted);
    assert_eq!(pixel(&core.frame(), 0, 0), [0x12, 0x34]);
}

#[test]
fn a_read_command_is_not_modeled_and_its_bytes_are_skipped() {
    let mut core = ready();
    core.command(ms(140), 0x04, &[MADCTL, 0x60]);
    assert_eq!(core.unmodeled(), [(Feature::Read, ms(140))]);
    assert_eq!(core.broke(), []);
    assert_eq!(core.panel().settings.get("madctl"), Some(0));
}

#[test]
fn a_scroll_that_moves_the_picture_is_not_modeled() {
    let mut core = ready();
    core.command(ms(140), VSCRDEF, &[0, 0, 1, 0x40, 0, 0]);
    core.command(ms(140), VSCRSADD, &[0, 0]);
    assert_eq!(
        core.unmodeled(),
        [],
        "a start at the top fixed area scrolls nothing"
    );
    core.command(ms(141), VSCRSADD, &[0, 10]);
    assert_eq!(core.unmodeled(), [(Feature::Scroll, ms(141))]);
    assert_eq!(core.panel().registers, 2);
}

#[test]
fn pixels_at_the_reset_pixel_format_are_dropped() {
    let mut core = Core::new(false);
    core.set(Time::ZERO, false, true, true);
    fill(&mut core, ms(10), [0, 0, 0, 0], &[1, 2]);
    assert_eq!(core.unmodeled(), [(Feature::PixelFormat, ms(10))]);
    assert_eq!(pixel(&core.frame(), 0, 0), [0, 0]);
    assert_eq!(core.rows, []);
}

/// ML and MH change the order the glass refreshes in, which the model does not run. Each is
/// stored, moves no pixel, and says so.
#[test]
fn a_madctl_refresh_order_bit_is_stored_moves_no_pixel_and_is_not_modeled() {
    for bit in [ML, MH] {
        let mut core = ready();
        core.command(ms(140), MADCTL, &[bit]);
        assert_eq!(
            core.unmodeled(),
            [(Feature::PanelMode, ms(140))],
            "{bit:#04x}"
        );
        assert_eq!(core.panel().settings.get("madctl"), Some(u32::from(bit)));
        fill(&mut core, ms(141), [0, 0, 0, 0], &[0xf8, 0x00]);
        let panel = crate::display::panel(core.native.shows(), core.native.view());
        let pixels = super::glass(&panel, &core.frame());
        assert_eq!(pixels[..4], [255, 0, 0, 255], "{bit:#04x}");
    }
}

/// LCMCTRL's `XMV` flips MV while it differs from its reset value, so a MADCTL of 0 exchanges.
/// `XBGR` stays in the settings for the glass. `XGS` flips the gate scan, which the
/// model does not run.
#[test]
fn lcmctrl_flips_madctl_and_an_xgs_is_not_modeled() {
    let mut core = ready();
    core.command(ms(140), LCMCTRL, &[0x2c ^ 0x02 ^ 0x20]);
    fill(&mut core, ms(140), [0, 0, 1, 0], &[1, 1, 2, 2]);
    let frame = core.frame();
    assert_eq!(pixel(&frame, 0, 1), [2, 2]);
    assert_eq!(core.panel().settings.get("lcmctrl"), Some(0x0e));
    assert_eq!(core.broke(), []);
    core.command(ms(141), LCMCTRL, &[0x2d]);
    assert_eq!(core.unmodeled(), [(Feature::PanelMode, ms(141))]);
    assert_eq!(core.broke(), []);
}

/// The stock TFT_eSPI start writes LCMCTRL `0Ch`, which flips the colour order: its MADCTL
/// `08h` on a 240 by 240 glass then shows red as red.
#[test]
fn the_tft_espi_lcmctrl_and_bgr_show_a_colour_as_written() {
    let mut core = ready();
    core.command(ms(140), LCMCTRL, &[0x0c]);
    core.command(ms(140), MADCTL, &[BGR]);
    fill(&mut core, ms(141), [0, 0, 0, 0], &[0xf8, 0x00]);
    let panel = crate::display::panel(core.native.shows(), core.native.view());
    let pixels = super::glass(&panel, &core.frame());
    assert_eq!(pixels[..4], [255, 0, 0, 255]);
}

#[test]
fn a_whole_byte_phase_on_one_lane_is_a_command_byte() {
    let mut core = ready();
    core.dc(ms(140), false);
    let phases = vec![SpiPhase {
        bits: 8,
        lanes: Lanes::One,
        value: u32::from(MADCTL),
    }];
    core.take(
        ms(140),
        shaped(phases, Lanes::One, &[], Cs::Released, Miso::None, Some(DIN)),
    );
    core.data(ms(140), &[MY], Cs::Released);
    assert_eq!(core.panel().settings.get("madctl"), Some(u32::from(MY)));
    assert_eq!(core.broke(), []);
}

/// A 9-bit transaction, a command phase of one bit for `DC` and then the byte, is 3-wire SPI,
/// which the controller does not read on this bus.
#[test]
fn a_phase_that_is_not_whole_bytes_breaks_bus_and_runs_nothing() {
    let mut core = ready();
    core.dc(ms(140), true);
    let phases = vec![SpiPhase {
        bits: 1,
        lanes: Lanes::One,
        value: 0,
    }];
    core.take(
        ms(140),
        shaped(
            phases,
            Lanes::One,
            &[DISPON],
            Cs::Released,
            Miso::None,
            Some(DIN),
        ),
    );
    assert_eq!(core.broke(), [ProtocolRule::Bus]);
}

/// A byte clocked on the pins with `CS` low, as bit-banged SPI or a host that is not sending
/// records clocks it, reaches the panel as no record. The model cannot read those bits, so
/// it says `bit_bang` once, at the eighth rise, and the glass keeps what it had.
#[test]
fn a_byte_clocked_on_the_pins_with_cs_low_is_not_modeled() {
    let mut core = ready();
    let before = core.frame();
    core.clocks(ms(140), false, 7);
    assert_eq!(core.unmodeled(), []);
    core.clocks(ms(141), false, 1);
    core.clocks(ms(142), false, 64);
    assert_eq!(core.unmodeled(), [(Feature::BitBang, ms(141))]);
    assert_eq!(core.broke(), []);
    assert_eq!(core.frame(), before);
}

/// Clocks with `CS` high are for another target, a record between clocks is the byte they
/// carried, and `CS` rising starts the count again, so none of these count.
#[test]
fn clocks_with_cs_high_or_a_record_between_them_break_nothing() {
    let mut core = ready();
    core.clocks(ms(140), true, 64);
    core.clocks(ms(141), false, 7);
    core.pins(ms(142), true, false);
    core.clocks(ms(143), false, 7);
    core.command(ms(144), INVON, &[]);
    core.clocks(ms(145), false, 7);
    assert_eq!(core.unmodeled(), []);
    assert!(core.panel().inverted);
}

/// An unpowered panel, or one held in reset, reads no clock.
#[test]
fn clocks_while_unpowered_or_in_reset_break_nothing() {
    let mut core = Core::new(false);
    core.clocks(ms(1), false, 16);
    core.set(ms(2), false, false, true);
    core.clocks(ms(3), false, 16);
    assert_eq!(core.unmodeled(), []);
}

/// An Arduino write on the S3 or an AVR is full duplex, so its record reads MISO, here a lane
/// on no net. The panel has no MISO, so the host reads it, and the panel takes the bytes. A
/// target that drives MISO takes only a record whose MISO is its own pin.
#[test]
fn a_target_with_no_miso_takes_a_full_duplex_write() {
    for miso in [false, true] {
        let mut core = Core::new(miso);
        core.set(Time::ZERO, false, true, true);
        let duplex = shaped(
            Vec::new(),
            Lanes::One,
            &[INVON],
            Cs::Released,
            Miso::Duplex,
            None,
        );
        core.take(ms(10), duplex);
        assert_eq!(core.panel().inverted, !miso, "miso {miso}");
    }
}

#[test]
fn the_glass_is_a_window_of_the_frame_memory_its_params_place() {
    let fields = [
        ("glass_x", orbe_model::Value::Int(0)),
        ("glass_y", orbe_model::Value::Int(80)),
        ("glass_width", orbe_model::Value::Int(240)),
        ("glass_height", orbe_model::Value::Int(240)),
    ];
    let panel = Tft::<St7789v>::new(&Fields::new(&fields)).unwrap();
    assert_eq!(
        panel.shows(),
        orbe_model::Shows::Screen {
            kind: "st7789",
            width: 240,
            height: 240,
            format: "rgb565"
        }
    );
    let View::Screen { frame, panel, .. } = panel.view() else {
        unreachable!()
    };
    assert_eq!(frame.len(), 240 * 320 * 2);
    assert_eq!(panel.settings.get("glass_y"), Some(80));
    let past = [("glass_y", orbe_model::Value::Int(81)), fields[3]];
    assert!(Tft::<St7789v>::new(&Fields::new(&past)).is_err());
}

/// An `st7789` part with `extra` fields, beside a source on its supply.
fn part_json(extra: &str) -> Vec<u8> {
    format!(
        r#"{{ "version": 1, "seed": 0, "analysis": {{ "op": {{}} }}, "ground": "gnd",
          "nets": ["gnd", "v3v3", "cs", "sclk", "din", "dc", "rst"],
          "parts": [
            {{ "name": "lcd1", "kind": "st7789",
              "pins": {{ "VCC": "v3v3", "GND": "gnd", "CS": "cs", "SCLK": "sclk", "DIN": "din",
                        "DC": "dc", "RST": "rst", "BL": "v3v3" }},
              "input_threshold": {{ "low": {{ "value": 0.3, "unit": "1" }},
                                    "high": {{ "value": 0.7, "unit": "1" }} }}{extra} }},
            {{ "name": "v1", "kind": "voltage_source", "pins": {{ "p": "v3v3", "n": "gnd" }},
              "voltage": {{ "value": 3.3, "unit": "V" }} }}
          ] }}"#
    )
    .into_bytes()
}

fn parsed(extra: &str) -> Result<super::St7789, Vec<crate::diagnostic::Diagnostic>> {
    let netlist = crate::netlist::parse(&part_json(extra))?;
    let (_, part) = netlist.parts().next().unwrap();
    let crate::netlist::Model::Chip(crate::netlist::Chip::St7789(panel)) = &part.model else {
        panic!("lcd1 is an st7789");
    };
    Ok((**panel).clone())
}

/// With no `glass` the glass is the whole frame memory, and with no `ratings` nothing is rated.
/// A glass past the frame memory names the field it breaks. `rail_margin` and `supply_voltage`
/// are required and may be `null`, and `rail_margin` rates `VCC` and each logic input.
#[test]
fn a_netlist_part_places_its_glass_and_rates_its_pins() {
    let panel = parsed("").unwrap();
    assert_eq!(
        (
            panel.glass.x,
            panel.glass.y,
            panel.glass.width,
            panel.glass.height
        ),
        (0, 0, 240, 320)
    );
    assert!(super::pin_ratings(&panel).is_none());

    let glass = r#", "glass": { "x": 0, "y": 80, "width": 240, "height": 240 }"#;
    assert_eq!(parsed(glass).unwrap().glass.y, 80);
    let past = r#", "glass": { "x": 0, "y": 81, "width": 240, "height": 240 }"#;
    let errors = parsed(past).unwrap_err();
    assert!(
        errors.iter().any(|error| matches!(
            error,
            crate::diagnostic::Diagnostic::NetlistValue { field, .. } if field == "glass.height"
        )),
        "{errors:?}"
    );

    let volts = |value: f64| format!(r#"{{ "value": {value}, "unit": "V" }}"#);
    let rated = format!(
        r#", "ratings": {{ "rail_margin": {}, "supply_voltage": {}, "supply_min": {} }}"#,
        volts(0.3),
        volts(4.6),
        volts(1.65)
    );
    let ratings = super::pin_ratings(&parsed(&rated).unwrap()).unwrap();
    let pins: Vec<&str> = ratings.windows.iter().map(|window| window.pin).collect();
    assert_eq!(pins, ["VCC", "CS", "SCLK", "DIN", "DC", "RST"]);
    assert_eq!(ratings.supply_mins.len(), 1);
    let nulls = r#", "ratings": { "rail_margin": null, "supply_voltage": null }"#;
    assert!(
        super::pin_ratings(&parsed(nulls).unwrap())
            .unwrap()
            .windows
            .is_empty()
    );
    let missing = r#", "ratings": { "supply_voltage": null }"#;
    assert!(parsed(missing).is_err(), "rail_margin is required");
}

fn power<C: Sheet>() -> Host<C> {
    let mut core = Host::<C>::new(false);
    core.set(Time::ZERO, false, true, true);
    core
}

/// `SLPOUT` at 200 ms, past the ILI9341's 120 ms reset settle and with 10 ms before the next
/// command, then 16-bit colour and the display on. The glass is awake by 210 ms.
fn awake<C: Sheet>() -> Host<C> {
    let mut core = power();
    core.command(ms(200), SLPOUT, &[]);
    core.command(ms(210), COLMOD, &[0x55]);
    core.command(ms(210), DISPON, &[]);
    assert_eq!(core.run_until(ms(210)).map(|stop| stop.at), Some(ms(205)));
    core
}

fn shown<C: Sheet>(core: &Host<C>) -> Vec<u8> {
    let panel = crate::display::panel(core.native.shows(), core.native.view());
    super::glass(&panel, &core.frame())
}

fn rgba(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
    pixels[(y * width + x) * 4..][..4].try_into().unwrap()
}

fn setting<C: Sheet>(core: &Host<C>, name: &str) -> u32 {
    core.panel().settings.get(name).unwrap()
}

/// One red pixel, the frame memory bytes a raw rgb565 file would hold, and the glass.
#[test]
fn an_ili9341_red_pixel_is_rgb565_in_memory_and_red_on_the_glass() {
    let mut core = awake::<Ili9341>();
    fill(&mut core, ms(220), [10, 20, 10, 20], &[0xf8, 0x00]);
    assert_eq!(core.frame().len(), 240 * 320 * 2);
    assert_eq!(pixel(&core.frame(), 10, 20), [0xf8, 0x00]);
    assert_eq!(rgba(&shown(&core), 240, 10, 20), [255, 0, 0, 255]);
    core.command(ms(230), INVON, &[]);
    assert_eq!(pixel(&core.frame(), 10, 20), [0xf8, 0x00]);
    assert_eq!(rgba(&shown(&core), 240, 10, 20), [0, 255, 255, 255]);
    assert!(core.broke().is_empty());
}

/// The centre is on the round glass and a corner is not. The frame memory still holds the corner.
#[test]
fn a_gc9a01_corner_is_off_the_glass_and_the_centre_is_a_red_pixel() {
    let mut core = awake::<Gc9a01>();
    fill(&mut core, ms(220), [0, 0, 0, 0], &[0xf8, 0x00]);
    fill(&mut core, ms(230), [120, 120, 120, 120], &[0xf8, 0x00]);
    assert_eq!(core.frame().len(), 240 * 240 * 2);
    assert_eq!(pixel(&core.frame(), 0, 0), [0xf8, 0x00]);
    assert_eq!(pixel(&core.frame(), 120, 120), [0xf8, 0x00]);
    let glass = shown(&core);
    assert_eq!(rgba(&glass, 240, 0, 0), [0, 0, 0, 0]);
    assert_eq!(rgba(&glass, 240, 120, 120), [255, 0, 0, 255]);
}

/// Row 300 is inside the ILI9341's 320 rows and past the GC9A01's 240.
#[test]
fn a_row_past_239_is_stored_on_the_ili9341_and_dropped_on_the_gc9a01() {
    let mut ili = awake::<Ili9341>();
    fill(&mut ili, ms(220), [0, 300, 0, 300], &[0xf8, 0x00]);
    assert_eq!(pixel(&ili.frame(), 0, 300), [0xf8, 0x00]);
    assert!(ili.broke().is_empty());

    let mut round = awake::<Gc9a01>();
    fill(&mut round, ms(220), [0, 300, 0, 300], &[0xf8, 0x00]);
    assert!(round.frame().iter().all(|byte| *byte == 0));
    assert_eq!(round.broke(), [ProtocolRule::Command]);
}

/// MADCTL `28h` is MV and BGR. Columns 10 to 12 and pages 20 to 21, then eight pixels.
/// Section 9.3's counter table steps the column first for every MADCTL setting, MV exchanges
/// that address into the frame memory, and the two pixels past the window wrap onto the first
/// two. 8.2.24 and 8.2.34 step the page first. The GC9A01's 5.2 table is the same column step.
fn lands_the_column_counter<C: Sheet>() {
    let pixels = [
        0xf8, 0x00, 0x07, 0xe0, 0x00, 0x1f, 0xff, 0xff, 0xf8, 0x1f, 0x07, 0xff, 0xff, 0xe0, 0x84,
        0x10,
    ];
    let landed = [
        (20, 10, [0xff, 0xe0]),
        (21, 10, [0xff, 0xff]),
        (20, 11, [0x84, 0x10]),
        (21, 11, [0xf8, 0x1f]),
        (20, 12, [0x00, 0x1f]),
        (21, 12, [0x07, 0xff]),
    ];
    let mut core = awake::<C>();
    core.command(ms(220), MADCTL, &[MV | BGR]);
    fill(&mut core, ms(220), [10, 20, 12, 21], &pixels);
    let frame = core.frame();
    for (x, y, bytes) in landed {
        assert_eq!(pixel(&frame, x, y), bytes, "({x}, {y})");
    }
}

#[test]
fn madctl_28h_lands_the_3_by_2_window_as_the_column_counter_steps() {
    lands_the_column_counter::<Ili9341>();
    lands_the_column_counter::<Gc9a01>();
}

/// ILI9341 8.2.34 marks RAMWRC unavailable in Sleep In. The warning is `command` and the pixels
/// are not written. RAMWR stays available (8.2.22) and writes. GC9A01 6.2.23 and ST7789V 9.1.33
/// mark RAMWRC available, and those rows write with no warning.
#[test]
fn an_ili9341_ramwrc_in_sleep_warns_and_does_not_write() {
    let mut ili = awake::<Ili9341>();
    ili.command(ms(400), SLPIN, &[]);
    ili.command(ms(410), RAMWRC, &[]);
    ili.data(ms(410), &[0x00, 0x1f, 0xff, 0xff], Cs::Released);
    assert!(ili.frame().iter().all(|byte| *byte == 0));
    assert!(ili.rows.is_empty());
    assert_eq!(ili.broke(), [ProtocolRule::Command]);
    ili.command(ms(420), RAMWR, &[]);
    ili.data(ms(420), &[0xf8, 0x00], Cs::Released);
    assert_eq!(pixel(&ili.frame(), 0, 0), [0xf8, 0x00]);
    assert_eq!(ili.broke(), [ProtocolRule::Command]);

    ramwrc_in_sleep_writes::<Gc9a01>();
    ramwrc_in_sleep_writes::<St7789v>();
}

fn ramwrc_in_sleep_writes<C: Sheet>() {
    let mut core = awake::<C>();
    core.command(ms(400), SLPIN, &[]);
    core.command(ms(410), RAMWRC, &[]);
    core.data(ms(410), &[0xf8, 0x00], Cs::Released);
    assert_eq!(pixel(&core.frame(), 0, 0), [0xf8, 0x00]);
    assert!(core.broke().is_empty());
}

#[test]
fn my_mirrors_inside_each_rows_frame_memory() {
    let mut ili = awake::<Ili9341>();
    ili.command(ms(220), MADCTL, &[MY]);
    fill(&mut ili, ms(220), [0, 0, 0, 0], &[0x12, 0x34]);
    assert_eq!(pixel(&ili.frame(), 0, 319), [0x12, 0x34]);

    let mut round = awake::<Gc9a01>();
    round.command(ms(220), MADCTL, &[MY]);
    fill(&mut round, ms(220), [0, 0, 0, 0], &[0x12, 0x34]);
    assert_eq!(pixel(&round.frame(), 0, 239), [0x12, 0x34]);
}

#[test]
fn an_ili9341_command_inside_5_ms_warns_once_and_still_runs() {
    let mut core = power::<Ili9341>();
    core.command(ms(1), MADCTL, &[MY]);
    core.command(ms(2), COLMOD, &[0x55]);
    assert_eq!(core.broke(), [ProtocolRule::Timing]);
    assert_eq!(setting(&core, "madctl"), u32::from(MY));
    assert_eq!(setting(&core, "colmod"), 0x55);
}

#[test]
fn a_gc9a01_takes_a_command_after_power_on_and_warns_once_inside_5_ms_of_slpout() {
    let mut core = power::<Gc9a01>();
    core.command(ms(1), MADCTL, &[MY]);
    core.command(ms(1), SLPOUT, &[]);
    assert!(core.broke().is_empty());
    core.command(ms(2), COLMOD, &[0x55]);
    core.command(ms(3), DISPON, &[]);
    assert_eq!(core.broke(), [ProtocolRule::Timing]);
    assert_eq!(setting(&core, "colmod"), 0x55);
    assert!(core.panel().on);
}

fn keeps_its_pixel_through_sleep_and_reset<C: Sheet>() {
    let mut core = awake::<C>();
    fill(&mut core, ms(220), [120, 120, 120, 120], &[0xf8, 0x00]);
    core.command(ms(220), MADCTL, &[MY]);
    core.command(ms(400), SLPIN, &[]);
    assert_eq!(pixel(&core.frame(), 120, 120), [0xf8, 0x00]);
    assert!(core.panel().asleep);
    assert_eq!(rgba(&shown(&core), 240, 120, 120), [0, 0, 0, 255]);
    core.set(ms(410), false, false, true);
    assert_eq!(pixel(&core.frame(), 120, 120), [0xf8, 0x00]);
    assert_eq!(setting(&core, "madctl"), 0);
    assert_eq!(setting(&core, "colmod"), 0x66);
    assert!(core.broke().is_empty());
}

#[test]
fn sleep_and_hardware_reset_keep_each_rows_frame_memory() {
    keeps_its_pixel_through_sleep_and_reset::<Ili9341>();
    keeps_its_pixel_through_sleep_and_reset::<Gc9a01>();
}

/// A software reset while asleep does not add the 120 ms (8.2.2). One while awake does.
/// MADCTL and COLMOD stay (8.2.29 and 8.2.33, SW reset is "no change").
#[test]
fn an_ili9341_swreset_keeps_madctl_and_holds_slpout_only_when_it_was_awake() {
    let mut asleep = power::<Ili9341>();
    asleep.command(ms(200), MADCTL, &[MY]);
    asleep.command(ms(200), COLMOD, &[0x55]);
    asleep.command(ms(200), SWRESET, &[]);
    asleep.command(ms(210), SLPOUT, &[]);
    assert!(asleep.broke().is_empty());
    assert_eq!(setting(&asleep, "madctl"), u32::from(MY));
    assert_eq!(setting(&asleep, "colmod"), 0x55);

    let mut awake = awake::<Ili9341>();
    awake.command(ms(300), MADCTL, &[MY]);
    awake.command(ms(400), SWRESET, &[]);
    awake.command(ms(410), SLPOUT, &[]);
    assert_eq!(awake.broke(), [ProtocolRule::Timing]);
    assert_eq!(setting(&awake, "madctl"), u32::from(MY));
    assert_eq!(setting(&awake, "colmod"), 0x55);
    assert!(!awake.panel().on);
}

/// `01h` is not in the command list (6.1), so it is stored and the registers stay.
#[test]
fn a_gc9a01_software_reset_byte_does_not_reset() {
    let mut core = awake::<Gc9a01>();
    core.command(ms(300), MADCTL, &[MY]);
    core.command(ms(300), SWRESET, &[]);
    assert!(core.broke().is_empty());
    assert_eq!(setting(&core, "madctl"), u32::from(MY));
    assert_eq!(setting(&core, "colmod"), 0x55);
    assert!(core.panel().on);
    assert_eq!(core.panel().registers, 1);
}

/// Power-on column end is `013Fh` (6.2.11). A pixel at column 240 is past the 240-wide RAM.
/// Hardware reset sets the column end to `00EFh` and COLMOD back to `66h`, and keeps the pixel.
#[test]
fn a_gc9a01_powers_on_with_column_end_013f_and_a_reset_restores_66h() {
    let mut core = power::<Gc9a01>();
    core.command(ms(1), COLMOD, &[0x55]);
    let mut bytes = vec![0; 241 * 2];
    bytes[239 * 2] = 0xf8;
    bytes[239 * 2 + 1] = 0x00;
    bytes[240 * 2] = 0x07;
    bytes[240 * 2 + 1] = 0xe0;
    core.command(ms(1), RAMWR, &[]);
    core.data(ms(1), &bytes, Cs::Released);
    assert_eq!(pixel(&core.frame(), 239, 0), [0xf8, 0x00]);
    assert_eq!(pixel(&core.frame(), 0, 1), [0, 0]);
    assert_eq!(core.broke(), [ProtocolRule::Command]);

    core.set(ms(2), false, false, true);
    assert_eq!(pixel(&core.frame(), 239, 0), [0xf8, 0x00]);
    assert_eq!(setting(&core, "colmod"), 0x66);
    core.set(ms(3), false, true, true);
    core.command(ms(3), RAMWR, &[]);
    core.data(ms(3), &[0x00, 0x1f], Cs::Released);
    assert_eq!(pixel(&core.frame(), 0, 0), [0, 0]);
    assert_eq!(core.unmodeled(), [(Feature::PixelFormat, ms(3))]);
}

#[test]
fn an_ili9341_and_a_gc9a01_part_take_the_st7789_pins() {
    let parse = |kind: &str| {
        let json = String::from_utf8(part_json(""))
            .unwrap()
            .replace("\"kind\": \"st7789\"", &format!("\"kind\": \"{kind}\""));
        crate::netlist::parse(json.as_bytes()).unwrap_or_else(|errors| panic!("{kind}: {errors:?}"))
    };
    let glass = |netlist: &crate::netlist::Netlist| {
        let (_, part) = netlist.parts().next().unwrap();
        match &part.model {
            crate::netlist::Model::Chip(
                crate::netlist::Chip::Ili9341(panel) | crate::netlist::Chip::Gc9a01(panel),
            ) => panel.glass,
            other => panic!("lcd1 is a tft, {other:?}"),
        }
    };
    let ili = glass(&parse("ili9341"));
    assert_eq!((ili.width, ili.height), (240, 320));
    let round = glass(&parse("gc9a01"));
    assert_eq!((round.width, round.height), (240, 240));
    let square = String::from_utf8(part_json(
        r#", "glass": { "x": 0, "y": 0, "width": 120, "height": 120 }"#,
    ))
    .unwrap()
    .replace("\"kind\": \"st7789\"", "\"kind\": \"gc9a01\"");
    assert!(crate::netlist::parse(square.as_bytes()).is_ok());
    let past = String::from_utf8(part_json(
        r#", "glass": { "x": 0, "y": 0, "width": 240, "height": 320 }"#,
    ))
    .unwrap()
    .replace("\"kind\": \"st7789\"", "\"kind\": \"gc9a01\"");
    assert!(crate::netlist::parse(past.as_bytes()).is_err());
    let half = String::from_utf8(part_json(
        r#", "glass": { "x": 0, "y": 0, "width": 240, "height": 120 }"#,
    ))
    .unwrap()
    .replace("\"kind\": \"st7789\"", "\"kind\": \"gc9a01\"");
    let errors = crate::netlist::parse(half.as_bytes()).unwrap_err();
    let message = errors
        .iter()
        .map(|error| error.message_with(&|r| r.to_string()))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        errors.iter().any(|error| matches!(
            error,
            crate::diagnostic::Diagnostic::NetlistValue { field, rule, value, .. }
                if field == "glass.height"
                    && *rule == crate::diagnostic::ValueRule::Square
                    && *value == 120.0
        )),
        "{message}"
    );
    assert!(
        message.contains("#lcd1") && message.contains("round"),
        "{message}"
    );
}
