//! A GIF. Each picture holds only the box that changed, with its own 256 colours, which is every
//! colour of most screens. A box with more keeps the ones a median cut picks.

use std::collections::{BTreeMap, HashMap};

type Dot = [u8; 3];

pub(super) struct Film {
    width: usize,
    height: usize,
    scale: usize,
    last: Vec<Dot>,
    /// Each picture after its delay: its box, colours and packed dots.
    pictures: Vec<Vec<u8>>,
}

fn u16s(out: &mut Vec<u8>, values: &[usize]) {
    (values.iter()).for_each(|&v| out.extend((v as u16).to_le_bytes()));
}

impl Film {
    pub(super) fn new(width: usize, height: usize, scale: usize) -> Film {
        Film {
            width,
            height,
            scale,
            last: Vec::new(),
            pictures: Vec::new(),
        }
    }

    pub(super) fn add(&mut self, dots: Vec<Dot>) {
        let changed = |x: usize, y: usize| {
            let k = y * self.width + x;
            self.last.get(k) != Some(&dots[k])
        };
        let (xs, ys) = (0..self.width, 0..self.height);
        let row = |&y: &usize| xs.clone().any(|x| changed(x, y));
        let column = |&x: &usize| ys.clone().any(|y| changed(x, y));
        // A picture always holds a dot, so its time counts even when only the light changed.
        let top = ys.clone().find(row).unwrap_or(0);
        let bottom = ys.clone().rfind(row).unwrap_or(0);
        let left = xs.clone().find(column).unwrap_or(0);
        let right = xs.clone().rfind(column).unwrap_or(0);
        let part: Vec<Dot> = (top..=bottom)
            .flat_map(|y| &dots[y * self.width + left..=y * self.width + right])
            .copied()
            .collect();
        let (colours, index) = palette(&part);
        let bits = (usize::BITS - (colours.len() - 1).leading_zeros()).clamp(1, 8) as usize;
        let across = right - left + 1;
        let s = self.scale;
        let mut out = vec![0x2c];
        let down = bottom - top + 1;
        u16s(&mut out, &[left * s, top * s, across * s, down * s]);
        out.push(0x80 | (bits - 1) as u8);
        for k in 0..1 << bits {
            out.extend(colours.get(k).unwrap_or(&[0; 3]));
        }
        let rows = part.chunks(across);
        let enlarged = rows
            .flat_map(|row| std::iter::repeat_n(row, s))
            .flat_map(|row| {
                row.iter()
                    .flat_map(|dot| std::iter::repeat_n(index[dot], s))
            });
        lzw(&mut out, bits.max(2), enlarged);
        self.pictures.push(out);
        self.last = dots;
    }

    /// The file, where picture `k` shows from `ms[k]` to `ms[k + 1]`. It plays again from the start.
    pub(super) fn file(&self, ms: &[u64]) -> Vec<u8> {
        let mut out = b"GIF89a".to_vec();
        u16s(
            &mut out,
            &[self.width * self.scale, self.height * self.scale],
        );
        out.extend([0x70, 0, 0]);
        out.extend(b"\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0");
        let mut at: Vec<u64> = ms.iter().map(|ms| (ms + 5) / 10).collect();
        // A browser shows a picture of under 20 ms for 100. Only the last one can be that short,
        // where the step ended just after it, and it gives its time to the one before.
        if let [.., before, last, end] = at[..]
            && end - last < 2
            && last > before
        {
            at.truncate(at.len() - 2);
            at.push(end);
        }
        for (picture, span) in self.pictures.iter().zip(at.windows(2)) {
            let shown = span[1] - span[0];
            out.extend([0x21, 0xf9, 4, 4]);
            u16s(&mut out, &[shown.min(0xffff) as usize]);
            out.extend([0, 0]);
            out.extend(picture);
        }
        out.push(0x3b);
        out
    }
}

/// At most 256 colours for `dots`, and which one each colour takes.
fn palette(dots: &[Dot]) -> (Vec<Dot>, HashMap<Dot, u8>) {
    let mut counts: BTreeMap<Dot, u64> = BTreeMap::new();
    dots.iter()
        .for_each(|dot| *counts.entry(*dot).or_default() += 1);
    let mut boxes = vec![counts.into_iter().collect::<Vec<_>>()];
    let exact = boxes[0].len() <= 256;
    let spread = |of: &Vec<(Dot, u64)>| {
        let channel = |c: usize| {
            let values = of.iter().map(|(dot, _)| dot[c]);
            (
                values.clone().max().unwrap_or(0) - values.min().unwrap_or(0),
                c,
            )
        };
        (0..3).map(channel).max().expect("a dot has three channels")
    };
    while boxes.len() < 256 {
        let widest = (0..boxes.len()).max_by_key(|&k| spread(&boxes[k]).0);
        let k = widest.expect("there is a box");
        let (width, channel) = spread(&boxes[k]);
        if width == 0 {
            break;
        }
        boxes[k].sort_by_key(|(dot, _)| dot[channel]);
        let half: u64 = boxes[k].iter().map(|(_, n)| n).sum::<u64>() / 2;
        let mut before = 0;
        let cut = boxes[k].iter().position(|(_, n)| {
            before += n;
            before > half
        });
        let cut = cut.unwrap_or(1).clamp(1, boxes[k].len() - 1);
        let rest = boxes[k].split_off(cut);
        boxes.push(rest);
    }
    let mean = |of: &Vec<(Dot, u64)>| {
        let total: u64 = of.iter().map(|(_, n)| n).sum();
        [0, 1, 2]
            .map(|c| (of.iter().map(|(dot, n)| u64::from(dot[c]) * n).sum::<u64>() / total) as u8)
    };
    debug_assert!(!exact || boxes.iter().all(|of| of.len() == 1));
    let colours = boxes.iter().map(mean).collect();
    let index = (boxes.iter().enumerate())
        .flat_map(|(k, of)| of.iter().map(move |(dot, _)| (*dot, k as u8)))
        .collect();
    (colours, index)
}

/// GIF's LZW of `dots`, each below `1 << bits`, in blocks of at most 255 bytes.
fn lzw(out: &mut Vec<u8>, bits: usize, dots: impl Iterator<Item = u8>) {
    let (clear, end) = (1u16 << bits, (1u16 << bits) + 1);
    let (mut packed, mut held, mut have) = (Vec::new(), 0u32, 0);
    let mut put = |code: u16, size: usize| {
        held |= u32::from(code) << have;
        have += size;
        while have >= 8 {
            packed.push(held as u8);
            held >>= 8;
            have -= 8;
        }
    };
    let mut known: HashMap<(u16, u8), u16> = HashMap::new();
    let (mut size, mut next, mut run) = (bits + 1, end + 1, None);
    put(clear, size);
    for dot in dots {
        let Some(so_far) = run else {
            run = Some(u16::from(dot));
            continue;
        };
        if let Some(&code) = known.get(&(so_far, dot)) {
            run = Some(code);
            continue;
        }
        put(so_far, size);
        run = Some(u16::from(dot));
        if next == 4096 {
            put(clear, size);
            known.clear();
            (size, next) = (bits + 1, end + 1);
            continue;
        }
        known.insert((so_far, dot), next);
        size += usize::from(next == 1 << size);
        next += 1;
    }
    if let Some(code) = run {
        put(code, size);
    }
    // The reader has made one code more by now, which may have made its codes longer.
    size += usize::from(next == 1 << size && size < 12);
    put(end, size);
    put(0, 7);
    out.push(bits as u8);
    for block in packed.chunks(255) {
        out.push(block.len() as u8);
        out.extend(block);
    }
    out.push(0);
}

#[cfg(test)]
mod tests {
    use super::Film;

    /// The delays of the pictures in `gif`, in hundredths of a second.
    fn delays(gif: &[u8]) -> Vec<u16> {
        (gif.windows(4).enumerate())
            .filter(|(_, bytes)| *bytes == [0x21, 0xf9, 4, 4])
            .map(|(k, _)| u16::from_le_bytes([gif[k + 4], gif[k + 5]]))
            .collect()
    }

    #[test]
    fn a_gif_lasts_as_long_as_the_run_it_films() {
        let mut film = Film::new(2, 1, 1);
        for dot in [0, 9, 0] {
            film.add(vec![[dot; 3], [0; 3]]);
        }
        assert_eq!(delays(&film.file(&[0, 21, 1000, 1500])), [2, 98, 50]);
        assert_eq!(delays(&film.file(&[0, 21, 1000, 1008])), [2, 99]);
    }
}
