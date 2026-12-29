//! What a QSPI panel's glass shows: its frame memory as visible pixels on a round panel.

use crate::device::glass::{Look, draw};
use crate::display::{Panel, widen};

use super::model::co5300::Co5300;
use super::model::st77916::St77916;
use super::model::{BGR, Chip, Table};

/// What the glass shows of `frame`, the frame memory as `traces/display-<part>.<format>` holds
/// it, under `panel`: `panel.width` by `panel.height` pixels of red, green, blue and alpha, a byte
/// each, rows top to bottom and each row left to right.
///
/// - A pixel off the round glass is `[0, 0, 0, 0]`.
/// - With the display flag clear, the sleep flag set, or `RST` low, every pixel on the glass is
///   opaque black.
/// - Otherwise an `st77916` widens each pixel of two bytes to 8 bits a channel by bit replication.
///   It shows the frame memory as written with the inverted flag set, and each channel inverted
///   with it clear.
/// - A `co5300` shows its three bytes a pixel as written with the inverted flag clear, and each
///   channel inverted with it set. MADCTL's `BGR` bit swaps red and blue. Its glass shows the
///   window of the frame memory `glass_x` and `glass_y` place.
///
/// The light dims nothing here. [`light`](crate::display::light) gives the share of full light a
/// viewer applies.
///
/// Panics when `frame` is not its kind's size.
pub fn glass(panel: &Panel, frame: &[u8]) -> Vec<u8> {
    let table = match panel.kind {
        "st77916" => St77916::TABLE,
        "co5300" => Co5300::TABLE,
        kind => panic!("a {kind} is no QSPI panel"),
    };
    let Table { width, height, .. } = table;
    assert_eq!(
        frame.len(),
        usize::from(width) * usize::from(height) * table.format.bytes(),
        "a frame memory is whole pixels"
    );
    let setting = |name| panel.settings.get(name).unwrap_or(0);
    let look = Look {
        memory_width: usize::from(width),
        x: setting("glass_x") as usize,
        y: setting("glass_y") as usize,
        flip_x: false,
        flip_y: false,
        round: true,
        bgr: false,
        invert: panel.flags.inverted,
    };
    if panel.kind == "co5300" {
        let bgr = setting("madctl") as u8 & BGR != 0;
        return draw(panel, frame, Look { bgr, ..look }, |rgb: [u8; 3]| rgb);
    }
    // With the vendor start-up and INVON, a board showed red, green, blue, white and black bands
    // written high byte first as those colours. So INVON shows the frame memory as written.
    let invert = !panel.flags.inverted;
    draw(panel, frame, Look { invert, ..look }, |pixel| {
        widen(u16::from_be_bytes(pixel))
    })
}

#[cfg(test)]
mod tests {
    use orbe_model::Settings;

    use super::*;
    use crate::display::Flags;

    const RGBA: usize = 4;
    const W: usize = 360;
    const H: usize = 360;

    fn glass(flags: Flags, frame: &[u8]) -> Vec<u8> {
        let panel = Panel {
            kind: "st77916",
            width: 360,
            height: 360,
            format: "rgb565",
            flags,
            settings: Settings::new(&[], []),
            registers: 0,
            brightness: None,
        };
        super::glass(&panel, frame)
    }

    fn flags() -> Flags {
        Flags {
            display_on: true,
            inverted: true,
            reset: false,
            sleep: false,
        }
    }

    /// Five bands of 72 rows, each one RGB565 colour written high byte first: red, green, blue,
    /// white and black, as the board showed them.
    fn bands() -> Vec<u8> {
        let colours: [u16; 5] = [0xf800, 0x07e0, 0x001f, 0xffff, 0x0000];
        (0..H)
            .flat_map(|y| {
                let pixel = colours[y / (H / 5)].to_be_bytes();
                (0..W).flat_map(move |_| pixel)
            })
            .collect()
    }

    fn at(pixels: &[u8], x: usize, y: usize) -> [u8; 4] {
        pixels[(y * W + x) * RGBA..][..RGBA].try_into().unwrap()
    }

    /// The pixel at the centre column of each band's middle row.
    fn band_middles(pixels: &[u8]) -> Vec<[u8; 4]> {
        (0..5).map(|k| at(pixels, W / 2, k * 72 + 36)).collect()
    }

    #[test]
    fn with_invon_five_bands_show_red_green_blue_white_black() {
        assert_eq!(
            band_middles(&glass(flags(), &bands())),
            [
                [255, 0, 0, 255],
                [0, 255, 0, 255],
                [0, 0, 255, 255],
                [255, 255, 255, 255],
                [0, 0, 0, 255],
            ]
        );
    }

    #[test]
    fn with_invoff_five_bands_show_each_colour_inverted() {
        let off = Flags {
            inverted: false,
            ..flags()
        };
        assert_eq!(
            band_middles(&glass(off, &bands())),
            [
                [0, 255, 255, 255],
                [255, 0, 255, 255],
                [255, 255, 0, 255],
                [0, 0, 0, 255],
                [255, 255, 255, 255],
            ]
        );
    }

    #[test]
    fn display_off_sleep_and_reset_each_show_opaque_black_on_the_glass() {
        let white = vec![0xff; W * H * 2];
        let dark = [
            Flags {
                display_on: false,
                ..flags()
            },
            Flags {
                sleep: true,
                ..flags()
            },
            Flags {
                reset: true,
                ..flags()
            },
        ];
        for flags in dark {
            let pixels = glass(flags, &white);
            assert_eq!(at(&pixels, W / 2, H / 2), [0, 0, 0, 255], "{flags:?}");
            assert_eq!(at(&pixels, 0, 0), [0, 0, 0, 0], "{flags:?}");
        }
        assert_eq!(at(&glass(flags(), &white), W / 2, H / 2), [255; 4]);
    }

    /// Row 0 holds the 26 pixels from column 167 to 192, and by symmetry so do the last row and
    /// the first and last columns. 101780 of the 129600 pixels are on the glass.
    #[test]
    fn the_glass_is_the_circle_through_the_middle_of_each_edge() {
        let pixels = glass(flags(), &vec![0xff; W * H * 2]);
        let opaque = |x: usize, y: usize| at(&pixels, x, y)[3] == 255;
        let row: Vec<usize> = (0..W).filter(|&x| opaque(x, 0)).collect();
        assert_eq!(row, (167..=192).collect::<Vec<_>>());
        for k in 0..W {
            let edges = [
                opaque(k, 0),
                opaque(k, H - 1),
                opaque(0, k),
                opaque(W - 1, k),
            ];
            assert_eq!(edges, [opaque(k, 0); 4], "edge pixel {k}");
        }
        for y in 0..H {
            for x in 0..W {
                assert_eq!(opaque(x, y), opaque(W - 1 - x, y), "({x}, {y}) mirrors");
                assert_eq!(opaque(x, y), opaque(y, x), "({x}, {y}) transposes");
            }
        }
        assert_eq!(at(&pixels, 166, 0), [0; 4]);
        assert_eq!(at(&pixels, 0, 166), [0; 4]);
        let count = (0..W * H).filter(|k| opaque(k % W, k / W)).count();
        assert_eq!(count, 101780);
    }
}
