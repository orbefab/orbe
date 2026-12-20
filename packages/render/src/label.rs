//! Labels over the picture: a dark tag with light text, set beside the point it names, on the
//! first side where it overlaps no tag already placed, with a thin line back to the point.

/// The glyphs of ASCII 32 to 126, each `GW` by `GH` bytes of coverage, rows top to bottom,
/// baked from DejaVu Sans Mono Bold at 14 px by `font/bake.py`.
const FONT: &[u8] = include_bytes!("../font/font.bin");
const GW: usize = 9;
const GH: usize = 17;
const ADVANCE: i64 = 8;
const PAD: i64 = 4;
const SWATCH: i64 = 8;
/// The gap between the point and its tag.
const GAP: i64 = 10;

const TAG: [u8; 3] = [20, 22, 26];
const TEXT: [u8; 3] = [230, 235, 242];
const LINE: [u8; 3] = [200, 205, 214];

pub(crate) struct Label {
    /// Where it points, in pixels.
    pub(crate) at: (f64, f64),
    pub(crate) text: String,
    /// A wire's colour beside the text, as sRGB.
    pub(crate) swatch: Option<[u8; 3]>,
}

#[derive(Clone, Copy)]
struct Rect {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Rect {
    fn overlap(&self, o: &Rect) -> i64 {
        let w = (self.x + self.w).min(o.x + o.w) - self.x.max(o.x);
        let h = (self.y + self.h).min(o.y + o.h) - self.y.max(o.y);
        if w > 0 && h > 0 { w * h } else { 0 }
    }
}

/// The places to try for a tag `w` by `h` about `(x, y)`: above, below, right and left, then
/// each again further out, so tags of close points fall on alternate sides.
fn candidates(x: i64, y: i64, w: i64, h: i64) -> Vec<Rect> {
    let mut out = Vec::new();
    for ring in 0..6 {
        let d = GAP + ring * (h + 2);
        out.push(Rect {
            x: x - w / 2,
            y: y - d - h,
            w,
            h,
        });
        out.push(Rect {
            x: x - w / 2,
            y: y + d,
            w,
            h,
        });
        out.push(Rect {
            x: x + d,
            y: y - h / 2,
            w,
            h,
        });
        out.push(Rect {
            x: x - d - w,
            y: y - h / 2,
            w,
            h,
        });
    }
    out
}

/// Draws `labels` over `rgba`, straight-alpha 8-bit pixels `width` by `height`, in order.
pub(crate) fn draw(rgba: &mut [u8], width: usize, height: usize, labels: &[Label]) {
    let (iw, ih) = (width as i64, height as i64);
    let mut placed: Vec<Rect> = Vec::new();
    for label in labels {
        let text: Vec<u8> = label
            .text
            .bytes()
            .filter(|b| (32..127).contains(b))
            .collect();
        if text.is_empty() {
            continue;
        }
        let swatch = if label.swatch.is_some() { SWATCH } else { 0 };
        let w = text.len() as i64 * ADVANCE + 2 * PAD + swatch;
        let h = GH as i64 + 2;
        let (x, y) = (
            libm::round(label.at.0) as i64,
            libm::round(label.at.1) as i64,
        );
        if x < 0 || y < 0 || x >= iw || y >= ih {
            continue;
        }
        // The first place clear of every tag, else the one that overlaps least.
        let mut best: Option<(i64, Rect)> = None;
        for mut r in candidates(x, y, w, h) {
            r.x = r.x.clamp(2, (iw - w - 2).max(2));
            r.y = r.y.clamp(2, (ih - h - 2).max(2));
            let hit: i64 = placed.iter().map(|p| p.overlap(&r)).sum();
            if best.is_none_or(|(least, _)| hit < least) {
                best = Some((hit, r));
            }
            if hit == 0 {
                break;
            }
        }
        let Some((_, r)) = best else { continue };
        // The line from the point to the tag's nearest edge, then a dot on the point.
        let tx = x.clamp(r.x, r.x + r.w - 1);
        let ty = y.clamp(r.y, r.y + r.h - 1);
        line(rgba, width, height, (x, y), (tx, ty));
        for dy in -2..=2i64 {
            for dx in -2..=2i64 {
                if dx * dx + dy * dy <= 5 {
                    blend(rgba, width, height, x + dx, y + dy, LINE, 1.0);
                }
            }
        }
        for yy in r.y..r.y + r.h {
            for xx in r.x..r.x + r.w {
                blend(rgba, width, height, xx, yy, TAG, 0.88);
            }
        }
        if let Some(c) = label.swatch {
            for yy in r.y + 3..r.y + r.h - 3 {
                for xx in r.x + 3..r.x + SWATCH {
                    blend(rgba, width, height, xx, yy, c, 1.0);
                }
            }
        }
        let mut gx0 = r.x + PAD + swatch;
        for &b in &text {
            let g = &FONT[(b as usize - 32) * GW * GH..][..GW * GH];
            for gy in 0..GH {
                for gx in 0..GW {
                    let a = f32::from(g[gy * GW + gx]) / 255.0;
                    if a > 0.0 {
                        blend(
                            rgba,
                            width,
                            height,
                            gx0 + gx as i64,
                            r.y + 1 + gy as i64,
                            TEXT,
                            a,
                        );
                    }
                }
            }
            gx0 += ADVANCE;
        }
        placed.push(r);
    }
}

fn line(rgba: &mut [u8], width: usize, height: usize, from: (i64, i64), to: (i64, i64)) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let steps = dx.abs().max(dy.abs()).max(1);
    for k in 0..=steps {
        let x = from.0 + (dx * k + steps / 2 * dx.signum()) / steps;
        let y = from.1 + (dy * k + steps / 2 * dy.signum()) / steps;
        blend(rgba, width, height, x, y, LINE, 0.9);
    }
}

/// `c` over the pixel at `(x, y)` with coverage `a`.
fn blend(rgba: &mut [u8], width: usize, height: usize, x: i64, y: i64, c: [u8; 3], a: f32) {
    if x < 0 || y < 0 || x >= width as i64 || y >= height as i64 {
        return;
    }
    let i = (y as usize * width + x as usize) * 4;
    let below = f32::from(rgba[i + 3]) / 255.0;
    let out = a + below * (1.0 - a);
    for k in 0..3 {
        let mixed =
            (f32::from(c[k]) * a + f32::from(rgba[i + k]) * below * (1.0 - a)) / out.max(1e-6);
        rgba[i + k] = libm::roundf(mixed).clamp(0.0, 255.0) as u8;
    }
    rgba[i + 3] = libm::roundf(out * 255.0) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_labels_on_one_point_fall_on_two_sides() {
        let (w, h) = (200, 120);
        let mut px = vec![0u8; w * h * 4];
        let one = |text: &str| Label {
            at: (100.0, 60.0),
            text: text.into(),
            swatch: None,
        };
        draw(&mut px, w, h, &[one("first"), one("second")]);
        // Each tag's dark fill is opaque: above the point and below it.
        let alpha = |x: usize, y: usize| px[(y * w + x) * 4 + 3];
        assert!(alpha(100, 60 - GAP as usize - 3) > 200);
        assert!(alpha(100, 60 + GAP as usize + 3) > 200);
    }
}
