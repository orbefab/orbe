//! What a TFT controller's glass shows: the window of its frame memory its settings place.

use crate::display::{Panel, widen};

use super::model::{BGR, Gc9a01, Ili9341, Sheet, St7789v, Table, XINV, effective};

/// Red, green, blue and alpha, a byte each.
const RGBA: usize = 4;

/// The row of the controller a panel of `kind` is.
fn table(kind: &str) -> Table {
    match kind {
        "st7789" => St7789v::TABLE,
        "ili9341" => Ili9341::TABLE,
        "gc9a01" => Gc9a01::TABLE,
        kind => panic!("a {kind} is no TFT controller"),
    }
}

/// Whether glass pixel `(x, y)` is on a round panel: its centre lies inside the circle of
/// diameter `side` about the panel's centre. Doubled, the centre is `(2x + 1, 2y + 1)` and the
/// circle's is `(side, side)`, so the test is exact in integers.
fn on_round(x: usize, y: usize, side: i32) -> bool {
    let offset = |k: usize| 2 * i32::try_from(k).expect("a column fits") + 1 - side;
    let (dx, dy) = (offset(x), offset(y));
    dx * dx + dy * dy <= side * side
}

/// What the glass shows of `frame`, the whole frame memory as `traces/display-<part>.rgb565`
/// holds it, under `panel`: `panel.width` by `panel.height` pixels of red, green, blue and
/// alpha, a byte each, rows top to bottom and each row left to right. Glass pixel `(x, y)` is
/// frame memory column `glass_x + x` and row `glass_y + y`, or `glass_x + width - 1 - x` on a
/// glass whose `glass_flip_x` is 1 and `glass_y + height - 1 - y` on one whose `glass_flip_y`
/// is 1. A panel that carries none of these three settings has them 0.
///
/// - A pixel off a round glass is transparent. On the glass, with the display flag clear, the
///   sleep flag set, or `RST` low, the pixel is opaque black.
/// - Otherwise each pixel is its two bytes as big-endian RGB565, each channel widened to 8 bits
///   by bit replication. MADCTL's `BGR` bit swaps red and blue. INVON inverts each channel
///   (ST7789V v1.6, 9.1.16; ILI9341 V1.11, 8.2.16, every bit inverted; GC9A01A rev 1.0, 6.2.8,
///   the same sentence). Each of LCMCTRL's `XBGR` and `XINV` that differs from its reset value
///   flips that one more time, on a row that has LCMCTRL (ST7789V v1.6, 9.2.10). A glass
///   whose `glass_inverted` is 1 is built inverted and flips it once more.
///
/// The backlight dims nothing here. Its duty stays in the panel state, and
/// [`light`](crate::display::light) gives the share of full light a viewer applies.
///
/// Panics on a kind with no row, or a frame that is not its row's size.
pub fn glass(panel: &Panel, frame: &[u8]) -> Vec<u8> {
    let table = table(panel.kind);
    let ram_width = usize::from(table.width);
    assert_eq!(
        frame.len(),
        ram_width * usize::from(table.height) * 2,
        "a {} frame memory is two bytes a pixel",
        table.kind
    );
    let setting = |name| {
        panel
            .settings
            .get(name)
            .unwrap_or_else(|| panic!("a {} panel carries {name}", table.kind))
    };
    let built = |name| panel.settings.get(name).unwrap_or(0) != 0;
    let (x, y) = (setting("glass_x") as usize, setting("glass_y") as usize);
    let (flip_x, flip_y) = (built("glass_flip_x"), built("glass_flip_y"));
    let lcmctrl = setting("lcmctrl") as u8;
    let reset = table.lcmctrl.unwrap_or(lcmctrl);
    let bgr = effective(setting("madctl") as u8, lcmctrl, reset) & BGR != 0;
    let inverted =
        (panel.flags.inverted != ((lcmctrl ^ reset) & XINV != 0)) != built("glass_inverted");
    let invert = if inverted { 0xff } else { 0 };
    let flags = panel.flags;
    let lit = flags.display_on && !flags.sleep && !flags.reset;
    let (width, height) = (usize::from(panel.width), usize::from(panel.height));
    let mut pixels = vec![0; width * height * RGBA];
    for (row, out) in pixels.chunks_exact_mut(width * RGBA).enumerate() {
        let from = if flip_y { height - 1 - row } else { row };
        let start = ((y + from) * ram_width + x) * 2;
        let line = frame[start..start + width * 2].as_chunks::<2>().0;
        for (column, out) in out.as_chunks_mut::<RGBA>().0.iter_mut().enumerate() {
            let pixel = &line[if flip_x { width - 1 - column } else { column }];
            if table.round && !on_round(column, row, i32::try_from(width).expect("a glass fits")) {
                continue;
            }
            if lit {
                let [red, green, blue] = widen(u16::from_be_bytes(*pixel));
                let rgb = if bgr {
                    [blue, green, red]
                } else {
                    [red, green, blue]
                };
                out[..3].copy_from_slice(&rgb.map(|channel| channel ^ invert));
            }
            out[3] = 0xff;
        }
    }
    pixels
}

#[cfg(test)]
mod tests {
    use orbe_model::Settings;

    use super::*;
    use crate::device::tft::model::{BUILT_SETTINGS, SETTINGS};
    use crate::display::Flags;

    const W: usize = 240;
    const H: usize = 320;

    fn panel(madctl: u8, lcmctrl: u8, inverted: bool, glass: (u16, u16, u16, u16)) -> Panel {
        let (x, y, width, height) = glass;
        Panel {
            kind: "st7789",
            width,
            height,
            format: "rgb565",
            flags: Flags {
                display_on: true,
                inverted,
                reset: false,
                sleep: false,
            },
            settings: Settings::new(
                &SETTINGS,
                [
                    u32::from(madctl),
                    0x55,
                    u32::from(lcmctrl),
                    u32::from(x),
                    u32::from(y),
                ],
            ),
            registers: 0,
            brightness: None,
        }
    }

    /// Red in the top 160 rows of the frame memory and blue in the rest, high byte first.
    fn halves() -> Vec<u8> {
        (0..H)
            .flat_map(|y| {
                let pixel: u16 = if y < H / 2 { 0xf800 } else { 0x001f };
                (0..W).flat_map(move |_| pixel.to_be_bytes())
            })
            .collect()
    }

    fn at(pixels: &[u8], width: usize, x: usize, y: usize) -> [u8; 4] {
        pixels[(y * width + x) * RGBA..][..RGBA].try_into().unwrap()
    }

    #[test]
    fn invoff_shows_the_frame_memory_as_written_and_invon_inverts_each_channel() {
        let whole = (0, 0, 240, 320);
        let off = glass(&panel(0, 0x2c, false, whole), &halves());
        assert_eq!(at(&off, W, 10, 10), [255, 0, 0, 255]);
        assert_eq!(at(&off, W, 10, 300), [0, 0, 255, 255]);
        let on = glass(&panel(0, 0x2c, true, whole), &halves());
        assert_eq!(at(&on, W, 10, 10), [0, 255, 255, 255]);
    }

    #[test]
    fn bgr_swaps_red_and_blue_and_an_lcmctrl_xbgr_flips_it_back() {
        let whole = (0, 0, 240, 320);
        let bgr = glass(&panel(BGR, 0x2c, false, whole), &halves());
        assert_eq!(at(&bgr, W, 10, 10), [0, 0, 255, 255]);
        let flipped = glass(&panel(0, 0x0c, false, whole), &halves());
        assert_eq!(at(&flipped, W, 10, 10), [0, 0, 255, 255]);
        let both = glass(&panel(BGR, 0x0c, false, whole), &halves());
        assert_eq!(at(&both, W, 10, 10), [255, 0, 0, 255]);
        let xinv = glass(&panel(0, 0x3c, false, whole), &halves());
        assert_eq!(at(&xinv, W, 10, 10), [0, 255, 255, 255]);
    }

    #[test]
    fn a_window_glass_shows_its_rows_of_the_frame_memory() {
        let low = glass(&panel(0, 0x2c, false, (0, 80, 240, 240)), &halves());
        assert_eq!(low.len(), 240 * 240 * RGBA);
        assert_eq!(at(&low, 240, 0, 79), [255, 0, 0, 255]);
        assert_eq!(at(&low, 240, 0, 80), [0, 0, 255, 255]);
    }

    /// `panel` with its glass built flipped on `x` and `y` and inverted as given.
    fn built(mut panel: Panel, flip_x: bool, flip_y: bool, inverted: bool) -> Panel {
        let values: Vec<u32> = SETTINGS
            .iter()
            .map(|name| panel.settings.get(name).unwrap())
            .chain([flip_x, flip_y, inverted].map(u32::from))
            .collect();
        panel.settings = Settings::new(&BUILT_SETTINGS, values.try_into().unwrap());
        panel
    }

    /// Red at frame memory column 239, row 239, and black elsewhere.
    fn corner() -> Vec<u8> {
        let mut frame = vec![0; W * H * 2];
        frame[(239 * W + 239) * 2..][..2].copy_from_slice(&0xf800u16.to_be_bytes());
        frame
    }

    #[test]
    fn a_glass_scanned_from_its_last_column_and_row_shows_that_corner_at_its_top_left() {
        let window = (0, 0, 240, 240);
        let plain = glass(&panel(0, 0x2c, false, window), &corner());
        assert_eq!(at(&plain, 240, 239, 239), [255, 0, 0, 255]);
        assert_eq!(at(&plain, 240, 0, 0), [0, 0, 0, 255]);
        let turned = glass(
            &built(panel(0, 0x2c, false, window), true, true, false),
            &corner(),
        );
        assert_eq!(at(&turned, 240, 0, 0), [255, 0, 0, 255]);
        assert_eq!(at(&turned, 240, 239, 239), [0, 0, 0, 255]);
        let across = glass(
            &built(panel(0, 0x2c, false, window), true, false, false),
            &corner(),
        );
        assert_eq!(at(&across, 240, 0, 239), [255, 0, 0, 255]);
        let down = glass(
            &built(panel(0, 0x2c, false, window), false, true, false),
            &corner(),
        );
        assert_eq!(at(&down, 240, 239, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn a_glass_built_inverted_shows_true_colour_under_invon() {
        let whole = (0, 0, 240, 320);
        let invon = glass(
            &built(panel(0, 0x2c, true, whole), false, false, true),
            &halves(),
        );
        assert_eq!(at(&invon, W, 10, 10), [255, 0, 0, 255]);
        assert_eq!(at(&invon, W, 10, 300), [0, 0, 255, 255]);
        let invoff = glass(
            &built(panel(0, 0x2c, false, whole), false, false, true),
            &halves(),
        );
        assert_eq!(at(&invoff, W, 10, 10), [0, 255, 255, 255]);
    }

    #[test]
    fn a_dark_panel_is_opaque_black() {
        let mut dark = panel(0, 0x2c, false, (0, 0, 240, 320));
        dark.flags.sleep = true;
        let pixels = glass(&dark, &halves());
        assert!(
            pixels
                .as_chunks::<RGBA>()
                .0
                .iter()
                .all(|p| *p == [0, 0, 0, 255])
        );
    }
}
