//! How a colour panel's glass draws a frame memory, for every controller that has one: the window
//! of it the glass shows, the way the glass is built, and the round edge.

use crate::display::Panel;

/// Red, green, blue and alpha, a byte each.
const RGBA: usize = 4;

/// What one glass makes of its frame memory.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Look {
    /// The frame memory's columns.
    pub(crate) memory_width: usize,
    /// The frame memory's column and row at the glass's top left.
    pub(crate) x: usize,
    pub(crate) y: usize,
    /// The glass scans its columns or its rows from the last.
    pub(crate) flip_x: bool,
    pub(crate) flip_y: bool,
    /// The glass is the circle of diameter `panel.width` about its centre.
    pub(crate) round: bool,
    /// Red and blue change places.
    pub(crate) bgr: bool,
    /// Each channel shows inverted.
    pub(crate) invert: bool,
}

/// `panel.width` by `panel.height` pixels of red, green, blue and alpha, a byte each, rows top to
/// bottom and each row left to right. `rgb` reads a pixel of `frame`, which is `N` bytes. A pixel
/// off a round glass is transparent. On the glass, with the display flag clear, the sleep flag
/// set, or `RST` low, the pixel is opaque black.
pub(crate) fn draw<const N: usize>(
    panel: &Panel,
    frame: &[u8],
    look: Look,
    rgb: impl Fn([u8; N]) -> [u8; 3],
) -> Vec<u8> {
    let invert = if look.invert { 0xff } else { 0 };
    let flags = panel.flags;
    let lit = flags.display_on && !flags.sleep && !flags.reset;
    let (width, height) = (usize::from(panel.width), usize::from(panel.height));
    let side = i32::from(panel.width);
    let mut pixels = vec![0; width * height * RGBA];
    for (row, out) in pixels.chunks_exact_mut(width * RGBA).enumerate() {
        let from = if look.flip_y { height - 1 - row } else { row };
        let start = ((look.y + from) * look.memory_width + look.x) * N;
        let line = frame[start..start + width * N].as_chunks::<N>().0;
        for (column, out) in out.as_chunks_mut::<RGBA>().0.iter_mut().enumerate() {
            if look.round && !on_round(column, row, side) {
                continue;
            }
            if lit {
                let [red, green, blue] = rgb(line[if look.flip_x {
                    width - 1 - column
                } else {
                    column
                }]);
                let rgb = if look.bgr {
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

/// Whether glass pixel `(x, y)` is on a round panel: its centre lies inside the circle of
/// diameter `side` about the panel's centre. Doubled, the centre is `(2x + 1, 2y + 1)` and the
/// circle's is `(side, side)`, so the test is exact in integers. No centre lies on the circle of
/// an even `side`, because two odd squares never sum to its square.
fn on_round(x: usize, y: usize, side: i32) -> bool {
    let offset = |k: usize| 2 * i32::try_from(k).expect("a column fits") + 1 - side;
    let (dx, dy) = (offset(x), offset(y));
    dx * dx + dy * dy <= side * side
}
