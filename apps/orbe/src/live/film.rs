//! `step --out <file>.gif`: a screen filmed while the session steps. A picture starts at the
//! simulated time the glass stood still after a change, so the film runs at the board's speed
//! however slow the run is, and a glass that rests adds none. Each picture is packed as it is
//! taken. A step to the same file, from where the last one ended, goes on with the film, so a
//! press lands inside it.

use std::path::{Path, PathBuf};

use orbe_session::{Code, Error, Glass, Live, Ref, narrow, time_text};

use super::rgb;

/// The least time between two pictures. A browser shows one of under 20 ms for 100 ms. A change
/// that comes sooner shows in the next picture.
const APART_PS: u64 = 20_000_000_000;
/// The longest slice of a step, after which the film looks at the glass.
const SLICE_PS: u64 = 1_000_000_000;
/// The longest a due picture waits for the glass to stand still for a slice, which ends most
/// drawings. An SSD1306 stood still within 3 ms when a sketch drew a small ball, and within 6 ms
/// when it drew the whole glass. A glass that never stands still is filmed all the same.
const WAIT_PS: u64 = 10_000_000_000;
/// The longest one picture stands. A GIF counts at most 655 s, so a glass that rests for longer
/// takes another.
const LONGEST_PS: u64 = 600_000_000_000_000;
/// The most bytes of pictures one film holds.
const MOST_BYTES: usize = 32_000_000;
/// A smaller glass is enlarged by whole dots up to this many pixels, so a phone shows them sharp.
const WIDE: usize = 512;

pub(super) struct Film {
    file: PathBuf,
    panels: Vec<usize>,
    from_ps: u64,
    /// The time the film has reached.
    at_ps: u64,
    /// When the last picture was taken, and the glass on it.
    last: (u64, Vec<Glass>),
    /// The glass a slice ago, and when it last was as on the last picture.
    before: (Vec<Glass>, u64),
    /// When a picture no longer fitted, which is where the film ends.
    full_ps: Option<u64>,
    gif: Gif,
}

impl Film {
    /// The film a step to `out` goes on with: `old` when it is of that file and screen and ends
    /// now, else a new one that starts with what the glass shows.
    pub(super) fn to(
        old: &mut Option<Film>,
        live: &Live,
        cwd: &Path,
        out: &Path,
        screen: Option<&Ref>,
    ) -> Result<Film, Error> {
        let shown = out.display();
        if out.extension().is_none_or(|e| e != "gif") {
            let message = format!("`{shown}` is not a film orbe writes");
            return Err(Error::new(Code::Usage, message, "name it `.gif`"));
        }
        let panels = live.panels(screen)?;
        let file = cwd.join(out);
        if !file.parent().is_some_and(Path::is_dir) {
            let message = format!("cannot write `{shown}`: its folder is not there");
            return Err(Error::new(Code::IoError, message, ""));
        }
        let now = live.report(orbe_session::Data::None).t_ps;
        let same = |old: &mut Film| old.file == file && old.panels == panels && old.at_ps == now;
        if let Some(old) = old.take_if(same) {
            return Ok(old);
        }
        let glass = live.glass(&panels);
        let width = glass.iter().map(|g| usize::from(g.width)).sum();
        let height = glass.iter().map(|g| usize::from(g.height)).max();
        let mut film = Film {
            file,
            panels,
            from_ps: now,
            at_ps: now,
            last: (now, Vec::new()),
            before: (Vec::new(), now),
            full_ps: None,
            gif: Gif::new(width, height.unwrap_or(0), MOST_BYTES),
        };
        film.take(now, glass);
        Ok(film)
    }

    /// Looks at the `glass` of the film's panels after a slice of a step that ended at `now`, and
    /// takes a picture when it changed and the drawing is done.
    pub(super) fn see(&mut self, now: u64, glass: impl FnOnce(&[usize]) -> Vec<Glass>) {
        let due = self.last.0 + APART_PS;
        if now + SLICE_PS < due || self.full_ps.is_some() {
            return;
        }
        let glass = glass(&self.panels);
        let still = glass == self.before.0;
        self.before.0.clone_from(&glass);
        let ready = if glass == self.last.1 {
            self.before.1 = now;
            now - self.last.0 >= LONGEST_PS
        } else {
            still || now >= self.before.1.max(due) + WAIT_PS
        };
        if ready && now >= due {
            self.take(now, glass);
        }
    }

    fn take(&mut self, now: u64, glass: Vec<Glass>) {
        let mut dots = Vec::with_capacity(self.gif.width * self.gif.height);
        for y in 0..self.gif.height {
            for tile in &glass {
                // The light's share, near what an sRGB screen shows it with.
                let light = (tile.light.sqrt() * 256.0) as u32;
                let width = usize::from(tile.width);
                let row = tile.rgba.as_chunks::<4>().0.get(y * width..(y + 1) * width);
                dots.extend(row.map_or(vec![0; width], |row| {
                    let lit = |c: u8| ((u32::from(c) * light) >> 8) as u8;
                    (row.iter().map(|&[r, g, b, _]| narrow([r, g, b].map(lit)))).collect()
                }));
            }
        }
        if self.gif.add(self.hundredths(now), dots) {
            self.last = (now, glass);
        } else {
            self.full_ps = Some(now);
        }
    }

    /// Hundredths of a second from the film's start to `at`, a GIF's unit. Each picture's delay
    /// is between two of these, so their rounding never adds up.
    fn hundredths(&self, at: u64) -> u64 {
        (at - self.from_ps + 5_000_000_000) / 10_000_000_000
    }

    /// Writes the whole film up to `now`, and says what it is. `out` is the file as the command
    /// names it.
    pub(super) fn write(&mut self, now: u64, out: &Path) -> Result<String, Error> {
        self.at_ps = now;
        let end = self.full_ps.unwrap_or(now);
        let (bytes, pictures) = self.gif.file(self.hundredths(end));
        let shown = out.display();
        std::fs::write(&self.file, &bytes)
            .map_err(|e| Error::new(Code::IoError, format!("cannot write `{shown}`: {e}"), ""))?;
        let full = match self.full_ps {
            Some(_) => format!(
                ", where it reached the {} MB a film holds",
                MOST_BYTES / 1_000_000
            ),
            None => String::new(),
        };
        Ok(format!(
            "{shown}, {}x{}, {pictures} picture{}, {} kB, t={} to t={}{full}",
            self.gif.width * self.gif.scale,
            self.gif.height * self.gif.scale,
            if pictures == 1 { "" } else { "s" },
            bytes.len().div_ceil(1000),
            time_text(self.from_ps),
            time_text(end),
        ))
    }
}

/// A GIF of pictures of RGB565 dots. Each holds only the box that changed, with colours of its
/// own, which are exact unless the box has over 256.
struct Gif {
    width: usize,
    height: usize,
    scale: usize,
    last: Vec<u16>,
    /// When each picture starts, and what follows its delay in the file.
    pictures: Vec<(u64, Vec<u8>)>,
    /// How many bytes more they may take.
    room: usize,
}

fn u16s(out: &mut Vec<u8>, values: &[usize]) {
    out.extend(values.iter().flat_map(|&v| (v as u16).to_le_bytes()));
}

impl Gif {
    fn new(width: usize, height: usize, room: usize) -> Gif {
        Gif {
            width,
            height,
            scale: (WIDE / width.max(height).max(1)).max(1),
            last: Vec::new(),
            pictures: Vec::new(),
            room,
        }
    }

    /// Adds the picture `dots`, which starts at `at`. False when it no longer fits.
    fn add(&mut self, at: u64, dots: Vec<u16>) -> bool {
        let (width, scale) = (self.width, self.scale);
        let changed = |k: &usize| self.last.get(*k) != Some(&dots[*k]);
        let changed: Vec<usize> = (0..dots.len()).filter(changed).collect();
        let columns = || changed.iter().map(|k| k % width);
        // One dot when none changed, so the picture still stands for its time.
        let (left, right) = (columns().min().unwrap_or(0), columns().max().unwrap_or(0));
        let row = |k: Option<&usize>| k.map_or(0, |k| k / width);
        let (top, bottom) = (row(changed.first()), row(changed.last()));
        let rows = (top..=bottom).map(|y| &dots[y * width + left..=y * width + right]);
        let (colours, index) = palette(rows.clone().flatten());
        let bits = colours.len().next_power_of_two().ilog2().max(1) as usize;
        let mut out = vec![0, 0, 0x2c];
        let size = [right - left + 1, bottom - top + 1];
        u16s(&mut out, &[left, top, size[0], size[1]].map(|v| v * scale));
        out.push(0x80 | (bits - 1) as u8);
        out.extend(colours.iter().flatten());
        out.resize(out.len() + 3 * ((1 << bits) - colours.len()), 0);
        let enlarged = rows
            .flat_map(|row| std::iter::repeat_n(row, scale))
            .flatten()
            .flat_map(|&dot| std::iter::repeat_n(index[usize::from(dot)], scale));
        lzw(&mut out, bits.max(2), enlarged);
        let fits = out.len() <= self.room;
        if fits {
            self.room -= out.len();
            self.pictures.push((at, out));
            self.last = dots;
        }
        fits
    }

    /// The file and how many pictures it shows, each until the next starts and the last until
    /// `end`. It plays again from the start.
    fn file(&self, end: u64) -> (Vec<u8>, usize) {
        let mut pictures = &self.pictures[..];
        // The run ended too soon after the last picture for a browser to show it in time. It
        // stays in the film for a step that goes on.
        if let [before @ .., (at, _)] = pictures
            && !before.is_empty()
            && end - at < 2
        {
            pictures = before;
        }
        let mut out = b"GIF89a".to_vec();
        u16s(&mut out, &[self.width, self.height].map(|v| v * self.scale));
        out.extend(b"\x70\0\0\x21\xff\x0bNETSCAPE2.0\x03\x01\0\0\0");
        let ends = pictures.iter().skip(1).map(|(at, _)| *at).chain([end]);
        for ((at, picture), end) in pictures.iter().zip(ends) {
            out.extend([0x21, 0xf9, 4, 4]);
            u16s(&mut out, &[(end - at) as usize]);
            out.extend(picture);
        }
        out.push(0x3b);
        (out, pictures.len())
    }
}

/// At most 256 colours for `dots`, and by each RGB565 colour which one it takes. More than 256 are
/// parted into groups of near ones, and each group takes its mean.
fn palette<'a>(dots: impl Iterator<Item = &'a u16>) -> (Vec<[u8; 3]>, Vec<u8>) {
    let mut counts = vec![0u32; 1 << 16];
    dots.for_each(|&dot| counts[usize::from(dot)] += 1);
    let all: Vec<u16> = (0..=u16::MAX)
        .filter(|&c| counts[usize::from(c)] > 0)
        .collect();
    // Each group after how far its colours spread, and in which channel.
    let spread = |group: Vec<u16>| {
        let channel = |c: usize| {
            let values = || group.iter().map(|&dot| rgb(dot)[c]);
            (values().max().unwrap_or(0) - values().min().unwrap_or(0), c)
        };
        let widest = [0, 1, 2].map(channel).into_iter().max();
        (widest.unwrap_or_default(), group)
    };
    let mut groups = match all.len() {
        ..=256 => all.chunks(1).map(|c| ((0, 0), c.to_vec())).collect(),
        _ => vec![spread(all.clone())],
    };
    while groups.len() < all.len().min(256) {
        groups.sort_unstable();
        let ((_, channel), mut group) = groups.pop().expect("there is a group");
        group.sort_by_key(|&dot| rgb(dot)[channel]);
        let rest = group.split_off(group.len() / 2);
        groups.extend([spread(group), spread(rest)]);
    }
    let mut index = vec![0; 1 << 16];
    let mut colours = Vec::new();
    for (k, (_, group)) in groups.iter().enumerate() {
        let (mut sum, mut total) = ([0u64; 3], 0);
        for &dot in group {
            index[usize::from(dot)] = k as u8;
            let count = u64::from(counts[usize::from(dot)]);
            total += count;
            (sum.iter_mut().zip(rgb(dot))).for_each(|(sum, c)| *sum += u64::from(c) * count);
        }
        colours.push(sum.map(|sum| (sum / total) as u8));
    }
    (colours, index)
}

/// GIF's LZW of `dots`, each below `1 << bits`, in blocks of at most 255 bytes.
fn lzw(out: &mut Vec<u8>, bits: usize, dots: impl Iterator<Item = u8>) {
    let clear = 1usize << bits;
    let (mut packed, mut held, mut have) = (Vec::new(), 0u32, 0);
    let mut put = |code: usize, size: usize| {
        held |= (code as u32) << have;
        have += size;
        while have >= 8 {
            packed.push(held as u8);
            held >>= 8;
            have -= 8;
        }
    };
    // By a run's code and the dot after it, the code of the longer run, or 0 for none yet. The
    // first codes are the dots, the clear and the end.
    let first = vec![[0u16; 256]; clear + 2];
    let (mut runs, mut size, mut run) = (first.clone(), bits + 1, None);
    put(clear, size);
    for dot in dots.map(usize::from) {
        let Some(so_far) = run else {
            run = Some(dot);
            continue;
        };
        let longer = usize::from(runs[so_far][dot]);
        if longer > 0 {
            run = Some(longer);
            continue;
        }
        put(so_far, size);
        run = Some(dot);
        let next = runs.len();
        if next == 4096 {
            put(clear, size);
            runs.clone_from(&first);
            size = bits + 1;
        } else {
            runs[so_far][dot] = next as u16;
            runs.push([0; 256]);
            size += usize::from(next == 1 << size);
        }
    }
    put(run.expect("a picture has a dot"), size);
    // The reader has made one code more by now, which may have made its codes longer.
    size += usize::from(runs.len() == 1 << size && size < 12);
    put(clear + 1, size);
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
    use std::path::PathBuf;
    use std::sync::Arc;

    use orbe_session::Glass;

    use super::{Film, Gif, MOST_BYTES, SLICE_PS};

    /// The delays of the pictures in `gif`, in hundredths of a second.
    fn delays(gif: &[u8]) -> Vec<u16> {
        (gif.windows(4).enumerate())
            .filter(|(_, bytes)| *bytes == [0x21, 0xf9, 4, 4])
            .map(|(k, _)| u16::from_le_bytes([gif[k + 4], gif[k + 5]]))
            .collect()
    }

    /// When a film takes its pictures, in slices, and what each shows, of a glass that shows
    /// `drawn(k)` after slice `k`.
    fn filmed(slices: u64, drawn: impl Fn(u64) -> u8) -> Vec<(u64, u8)> {
        let glass = |dot: u8| Glass {
            kind: "ssd1306",
            width: 1,
            height: 1,
            rgba: Arc::new([dot; 4]),
            light: 1.0,
            wrong: false,
        };
        let mut film = Film {
            file: PathBuf::new(),
            panels: vec![0],
            from_ps: 0,
            at_ps: 0,
            last: (0, Vec::new()),
            before: (Vec::new(), 0),
            full_ps: None,
            gif: Gif::new(1, 1, MOST_BYTES),
        };
        let mut shown = glass(drawn(0));
        film.take(0, vec![shown.clone()]);
        let mut taken = Vec::new();
        for k in 1..slices {
            // A glass that did not change shares its pixels with the one before.
            if shown.rgba[0] != drawn(k) {
                shown = glass(drawn(k));
            }
            film.see(k * SLICE_PS, |_| vec![shown.clone()]);
            if film.last.0 == k * SLICE_PS {
                taken.push((k, film.last.1[0].rgba[0]));
            }
        }
        taken
    }

    #[test]
    fn a_picture_waits_for_the_end_of_a_drawing() {
        // Every 20 ms a drawing changes the glass for 3 slices. It is whole at each multiple of 3.
        for first in 1..=20 {
            let drawn = |k: u64| match (k + 20 - first) / 20 {
                0 => 0,
                n => ((n - 1) * 3 + ((k - first) % 20 + 1).min(3)) as u8,
            };
            let taken = filmed(200, drawn);
            let torn = taken.iter().filter(|(_, dot)| dot % 3 != 0).count();
            assert_eq!(torn, 0, "first drawn at {first} ms: {taken:?}");
            // Each drawing has its picture.
            assert!(taken.len() >= 9, "{first}: {}", taken.len());
        }
    }

    #[test]
    fn a_glass_that_never_stands_still_is_filmed() {
        let taken = filmed(200, |k| k as u8);
        assert!(taken[0].0 <= 30, "{taken:?}");
        assert!(taken.windows(2).all(|two| two[1].0 - two[0].0 <= 30));
    }

    #[test]
    fn a_last_picture_too_short_to_show_waits_for_a_step_that_goes_on() {
        let mut gif = Gif::new(512, 1, 10_000);
        for (at, dot) in [(0, 0), (2, 9), (100, 0)] {
            assert!(gif.add(at, vec![dot; 512]));
        }
        let (bytes, pictures) = gif.file(101);
        assert_eq!((delays(&bytes), pictures), (vec![2, 99], 2));
        assert_eq!(delays(&gif.file(150).0), [2, 98, 50]);
    }

    #[test]
    fn a_film_takes_no_picture_past_its_room() {
        let mut gif = Gif::new(512, 1, 1000);
        let fitted = (0..100).take_while(|&k| gif.add(u64::from(k) * 2, vec![k; 512]));
        let fitted = fitted.count();
        let (bytes, pictures) = gif.file(200);
        assert!(
            fitted > 1 && bytes.len() < 1800,
            "{fitted}, {}",
            bytes.len()
        );
        assert_eq!(pictures, fitted);
    }

    #[test]
    fn a_picture_of_many_colours_keeps_each_near_its_own() {
        let dots: Vec<u16> = (0..4096).map(|k| k * 16).collect();
        let (colours, index) = super::palette(dots.iter());
        assert_eq!(colours.len(), 256);
        for dot in dots {
            let shown = colours[usize::from(index[usize::from(dot)])];
            let off = (shown.iter().zip(super::rgb(dot))).map(|(&a, b)| a.abs_diff(b));
            assert!(off.max() < Some(40), "{dot:04x} {shown:?}");
        }
    }
}
