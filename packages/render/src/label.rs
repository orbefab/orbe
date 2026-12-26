//! Labels over the picture: a dark tag with light text, set beside the point it names, on the
//! first side where it covers no other label's point and no tag already placed, with a thin line
//! back to the point.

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
/// The radius of the dot on the point.
const DOT: i64 = 2;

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

    /// The square of how far `(x, y)` is from the box, 0 inside it.
    fn apart(&self, (x, y): (i64, i64)) -> i64 {
        let dx = (self.x - x).max(x - (self.x + self.w - 1)).max(0);
        let dy = (self.y - y).max(y - (self.y + self.h - 1)).max(0);
        dx * dx + dy * dy
    }
}

/// The places to try for a tag `w` by `h` about `(x, y)`: above, below, right and left, then
/// above and below slid along by up to half the tag, then all of these again further out, so
/// tags of close points fall on alternate sides. Last come the rows above and below, slid by more.
fn candidates(x: i64, y: i64, w: i64, h: i64) -> impl Iterator<Item = Rect> {
    const RINGS: i64 = 10;
    let far = move |ring: i64| GAP + ring * (h + 2);
    let slid = move |ring: i64, step: i64| {
        let (left, aside) = (x - w / 2, step * (w / 4));
        [left - aside, left + aside]
            .into_iter()
            .flat_map(move |left| [(left, y - far(ring) - h), (left, y + far(ring))])
    };
    let near = (0..RINGS).flat_map(move |ring| {
        [
            (x - w / 2, y - far(ring) - h),
            (x - w / 2, y + far(ring)),
            (x + far(ring), y - h / 2),
            (x - far(ring) - w, y - h / 2),
        ]
        .into_iter()
        .chain((1..=2).flat_map(move |step| slid(ring, step)))
    });
    let wide = (0..RINGS).flat_map(move |ring| (3..=8).flat_map(move |step| slid(ring, step)));
    near.chain(wide).map(move |(x, y)| Rect { x, y, w, h })
}

/// A label's tag, and the point it names, in pixels.
struct Tag {
    /// The label's place in the list it came in.
    label: usize,
    at: (i64, i64),
    tag: Rect,
}

/// What is wrong with a place for a tag, the worst first: how many other labels' points it
/// covers, how many tags placed before it stand nearer its point while it stands nearer theirs,
/// and the area it shares with them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Fault {
    covers: usize,
    swaps: usize,
    overlap: i64,
}

impl Fault {
    const NONE: Fault = Fault {
        covers: 0,
        swaps: 0,
        overlap: 0,
    };
}

/// Where each label's tag goes, for a picture `width` by `height`: the nearest place that covers
/// no other label's point and no tag before it, else the one with the least [`Fault`]. A label
/// with no text, or whose point is outside the picture, has none.
fn place(labels: &[Label], width: usize, height: usize) -> Vec<Tag> {
    let (iw, ih) = (width as i64, height as i64);
    let points: Vec<(i64, i64)> = labels
        .iter()
        .map(|label| {
            (
                libm::round(label.at.0) as i64,
                libm::round(label.at.1) as i64,
            )
        })
        .collect();
    let mut placed: Vec<Tag> = Vec::new();
    for (k, label) in labels.iter().enumerate() {
        let at = points[k];
        let letters = printed(&label.text).count() as i64;
        if letters == 0 || at.0 < 0 || at.1 < 0 || at.0 >= iw || at.1 >= ih {
            continue;
        }
        let swatch = if label.swatch.is_some() { SWATCH } else { 0 };
        let size = (letters * ADVANCE + 2 * PAD + swatch, GH as i64 + 2);
        let tag = best(at, size, (iw, ih), &points, &placed);
        placed.push(Tag { label: k, at, tag });
    }
    placed
}

/// The place for a tag of `size` that names `at`, in a picture of `within`, clear of the other
/// `points` and of the tags `placed`.
fn best(
    at: (i64, i64),
    (w, h): (i64, i64),
    within: (i64, i64),
    points: &[(i64, i64)],
    placed: &[Tag],
) -> Rect {
    let fault = |r: &Rect| Fault {
        // Two wires may end on one point, and a tag beside it names both.
        covers: points
            .iter()
            .filter(|&&p| p != at && r.apart(p) <= DOT * DOT)
            .count(),
        swaps: placed
            .iter()
            .filter(|p| r.apart(p.at) < r.apart(at) && p.tag.apart(at) < p.tag.apart(p.at))
            .count(),
        overlap: placed.iter().map(|p| p.tag.overlap(r)).sum(),
    };
    let mut least: Option<(Fault, Rect)> = None;
    for mut r in candidates(at.0, at.1, w, h) {
        r.x = r.x.clamp(2, (within.0 - w - 2).max(2));
        r.y = r.y.clamp(2, (within.1 - h - 2).max(2));
        let found = fault(&r);
        if found == Fault::NONE {
            return r;
        }
        if least.is_none_or(|(worse, _)| found < worse) {
            least = Some((found, r));
        }
    }
    least.expect("a tag has a place to try").1
}

/// The characters of `text` the font has.
fn printed(text: &str) -> impl Iterator<Item = u8> {
    text.bytes().filter(|b| (32..127).contains(b))
}

/// Draws `labels` over `rgba`, straight-alpha 8-bit pixels `width` by `height`: every line and
/// dot, then every tag, so no line crosses a tag's text.
pub(crate) fn draw(rgba: &mut [u8], width: usize, height: usize, labels: &[Label]) {
    let placed = place(labels, width, height);
    for Tag { at, tag: r, .. } in &placed {
        // The line from the point to the tag's nearest edge, then a dot on the point.
        let to = (
            at.0.clamp(r.x, r.x + r.w - 1),
            at.1.clamp(r.y, r.y + r.h - 1),
        );
        line(rgba, width, height, *at, to);
        for dy in -DOT..=DOT {
            for dx in -DOT..=DOT {
                if dx * dx + dy * dy <= DOT * DOT + 1 {
                    blend(rgba, width, height, at.0 + dx, at.1 + dy, LINE, 1.0);
                }
            }
        }
    }
    for Tag { label, tag: r, .. } in &placed {
        let label = &labels[*label];
        for yy in r.y..r.y + r.h {
            for xx in r.x..r.x + r.w {
                blend(rgba, width, height, xx, yy, TAG, 0.88);
            }
        }
        let mut gx0 = r.x + PAD;
        if let Some(c) = label.swatch {
            gx0 += SWATCH;
            for yy in r.y + 3..r.y + r.h - 3 {
                for xx in r.x + 3..r.x + SWATCH {
                    blend(rgba, width, height, xx, yy, c, 1.0);
                }
            }
        }
        for b in printed(&label.text) {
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

    /// A row of `count` labels, `step` pixels apart, as wires on a header's pins are.
    fn row(count: usize, step: f64) -> Vec<Label> {
        (0..count)
            .map(|k| Label {
                at: (200.0 + step * k as f64, 200.0),
                text: format!("bb.j{k}"),
                swatch: Some([255, 0, 0]),
            })
            .collect()
    }

    #[test]
    fn a_tag_covers_no_point_and_no_tag_of_another_label() {
        for (count, step) in [(2, 12.0), (3, 20.0), (8, 9.0), (12, 14.0)] {
            let placed = place(&row(count, step), 640, 480);
            assert_eq!(placed.len(), count);
            for a in &placed {
                for b in placed.iter().filter(|b| b.label != a.label) {
                    assert!(a.tag.apart(b.at) > DOT * DOT, "{count} labels {step} apart");
                    assert_eq!(a.tag.overlap(&b.tag), 0, "{count} labels {step} apart");
                }
            }
        }
    }

    #[test]
    fn no_two_tags_each_stand_nearer_the_point_of_the_other() {
        for (count, step) in [(2, 12.0), (3, 20.0), (8, 9.0), (12, 14.0)] {
            let placed = place(&row(count, step), 640, 480);
            for a in &placed {
                for b in &placed {
                    let swapped = a.tag.apart(b.at) < a.tag.apart(a.at)
                        && b.tag.apart(a.at) < b.tag.apart(b.at);
                    assert!(!swapped, "{count} labels {step} apart");
                }
            }
        }
    }
}
