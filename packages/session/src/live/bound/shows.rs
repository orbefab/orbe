//! The files of a `shows` line against the glass, for what `orbe test` draws and saves of a
//! screen that changed.

use std::io::ErrorKind;
use std::path::Path;

use super::{Bound, Open, narrow};
use crate::reply::Error;
use crate::target::Ref;

/// A file of a `shows` line against the glass, `width` dots a row, rows top to bottom. A dot is
/// RGB565, white or black for a `.screen` file, and `None` off a round glass.
#[derive(Clone, Debug)]
pub struct Against {
    pub file: String,
    pub width: usize,
    pub now: Vec<Option<u16>>,
    /// What the file holds. `None` when it is missing or holds a glass of another size.
    pub old: Option<Vec<Option<u16>>>,
    pub missing: bool,
}

impl Against {
    /// How many dots differ from the file's.
    pub fn differ(&self) -> Option<usize> {
        let pairs = self.old.as_ref()?.iter().zip(&self.now);
        Some(pairs.filter(|(old, now)| old != now).count())
    }

    /// Which file of a line a new screen goes to first: one that fits, one not saved yet, since
    /// that loses nothing, then the closest.
    fn rank(&self) -> usize {
        match self.differ() {
            Some(0) => 0,
            _ if self.missing => 1,
            differ => differ.map_or(usize::MAX, |dots| dots + 1),
        }
    }

    /// The file that holds the glass as it is, as `get --out` writes it.
    pub fn bytes(&self) -> Vec<u8> {
        if self.file.ends_with(".rgb565") {
            let dots = self.now.iter().flatten();
            return dots.flat_map(|dot| dot.to_be_bytes()).collect();
        }
        let glyph = |dot: &Option<u16>| match dot {
            None => b' ',
            Some(0) => b'.',
            Some(_) => b'#',
        };
        let rows = self.now.chunks(self.width.max(1));
        rows.flat_map(|row| row.iter().map(glyph).chain(*b"\n"))
            .collect()
    }
}

impl Open {
    /// Whether nothing is at `file`, a path from the scene's folder that stays inside it.
    pub(super) fn missing(&self, file: &str) -> bool {
        let dir = Path::new(&self.scene).parent().unwrap_or(Path::new(""));
        let found = self.files.reach_inside(&dir.join(file), dir);
        found.is_err_and(|error| error.kind() == ErrorKind::NotFound)
    }

    fn against(&self, engines: &[String], file: &str) -> Result<Against, Error> {
        let missing = self.missing(file);
        let glass = self.glass_of(engines);
        let in_colour = file.ends_with(".rgb565");
        let dot = |glyph| match glyph {
            ' ' => None,
            '.' => Some(0),
            '#' => Some(0xffff),
            // Like no dot of a glass.
            _ => Some(1),
        };
        let dots = |rows: Vec<String>| -> Vec<Option<u16>> {
            rows.iter().flat_map(|row| row.chars().map(dot)).collect()
        };
        let now = if in_colour {
            let pixels = glass.rgba.as_chunks::<4>().0.iter();
            let dot = |&[r, g, b, a]: &[u8; 4]| (a != 0).then(|| narrow([r, g, b]));
            pixels.map(dot).collect()
        } else {
            dots(self.screens(engines).rows)
        };
        let saved = match file {
            _ if missing => Vec::new(),
            _ if in_colour => self.colour_picture(file)?,
            _ => dots(self.picture(file)?).into_iter().flatten().collect(),
        };
        // Both list the dots on the glass alone, in one order.
        let same_size = !missing && saved.len() == now.iter().flatten().count();
        let mut saved = saved.into_iter();
        let old = now
            .iter()
            .map(|dot| dot.and_then(|_| saved.next()))
            .collect();
        Ok(Against {
            file: file.to_string(),
            width: usize::from(glass.width),
            now,
            old: same_size.then_some(old),
            missing,
        })
    }

    /// Each of `files` against the screen `r`, the one a new screen goes to first.
    pub(in crate::live) fn ranked(
        &mut self,
        r: &Ref,
        files: &[String],
    ) -> Result<Vec<Against>, Error> {
        let (_, engines) = self.screen_target(r)?;
        let all = files.iter().map(|file| self.against(&engines, file));
        let mut all = all.collect::<Result<Vec<_>, _>>()?;
        all.sort_by_key(Against::rank);
        let files = Vec::new();
        self.note_read(&Bound::ShowsOneOf { engines, files });
        Ok(all)
    }
}
