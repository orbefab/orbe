//! The picture `orbe test` draws of a changed or a new screen, in the project's `.orbe/changed/`.
//! The folder holds the pictures of the last run alone.

use std::collections::BTreeSet;
use std::fs;
use std::io::Result;
use std::path::{Path, PathBuf};

use orbe_session::Against;

use crate::verdict;

const FRAME: [u8; 3] = [62, 74, 92];
const CHANGED: [u8; 3] = [255, 122, 60];
/// The keyword of the note in each picture, before the file it is of. So two files never have one
/// picture, and a file that orbe did not draw is known.
const NOTE: &str = "orbe screen\0\0\0\0\0";
/// Where the note starts in a PNG, after its signature and size.
const NOTE_AT: usize = 41;

/// Takes the pictures of the last run out of the project at `root`. One that cannot be removed is
/// left out, since it would still be there after the next run.
pub(crate) fn take(root: &Path) -> Vec<Vec<u8>> {
    let there = fs::read_dir(root.join(".orbe/changed"));
    let paths = there.into_iter().flatten().flatten().map(|at| at.path());
    let read = paths.filter_map(|path| Some((fs::read(&path).ok()?, path)));
    let own = read.filter(|(png, _)| {
        png.get(NOTE_AT..)
            .is_some_and(|note| note.starts_with(NOTE.as_bytes()))
    });
    own.filter_map(|(png, path)| fs::remove_file(path).ok().map(|()| png))
        .collect()
}

/// Writes the picture of `change` in the `.orbe/changed/` of the project at `root`.
pub(crate) fn draw(
    root: &Path,
    change: &Against,
    drawn: &mut BTreeSet<PathBuf>,
) -> Result<PathBuf> {
    let folder = root.join(".orbe/changed");
    verdict::own_folder(root, &folder)?;
    let name = change.file.trim_start_matches("tests/");
    let name = name.trim_end_matches(".screen").replace('/', "-");
    let mut paths = (1..).map(|n| match n {
        1 => folder.join(format!("{name}.png")),
        _ => folder.join(format!("{name}-{n}.png")),
    });
    let path = paths.find(|path| drawn.insert(path.clone()));
    let path = path.expect("the names never end");
    verdict::write_whole(&path, &png(change))?;
    crate::log::picture(&path);
    Ok(path)
}

/// The old screen, the new one and what changed, left to right, or only the new one.
pub(crate) fn png(change: &Against) -> Vec<u8> {
    let in_colour = change.file.ends_with(".rgb565");
    let colour = |dot: &Option<u16>| match *dot {
        None => FRAME,
        Some(dot) if in_colour => {
            let channel = |at: u16, full: u16| ((dot >> at & full) * 255 / full) as u8;
            [channel(11, 31), channel(5, 63), channel(0, 31)]
        }
        Some(0xffff) => [190, 225, 255],
        Some(_) => [8, 12, 20],
    };
    let now = &change.now;
    let mut panels: Vec<Vec<[u8; 3]>> = vec![now.iter().map(colour).collect()];
    if let Some(old) = &change.old {
        // What stayed is dim, so what changed stands out.
        let pairs = old.iter().zip(now);
        let changed = pairs.map(|(old, now)| match old == now {
            true => colour(now).map(|channel| channel / 3),
            false => CHANGED,
        });
        panels.push(changed.collect());
        panels.insert(0, old.iter().map(colour).collect());
    }
    let (width, edge) = (change.width.max(1), 8);
    let height = now.len() / width;
    let scale = (1536 / (3 * width)).min(1000 / height.max(1)).clamp(1, 16);
    let (step, down) = (width * scale + edge, height * scale + 2 * edge);
    let across = panels.len() * step + edge;
    let mut rgb = Vec::with_capacity(across * down * 3);
    for (y, x) in (0..down).flat_map(|y| (0..across).map(move |x| (y, x))) {
        let inside = x % step >= edge && (edge..down - edge).contains(&y);
        let dot = || (y - edge) / scale * width + (x % step - edge) / scale;
        let panel = inside.then(|| panels[x / step][dot()]);
        rgb.extend(panel.unwrap_or(FRAME));
    }
    let words: &[&str] = match panels.len() {
        1 => &["New"],
        _ => &["Old", "New", "What changed"],
    };
    rgb.extend(orbe_render::aim::captions(words, step, across));
    let down = rgb.len() / 3 / across;
    let note = format!("{NOTE}{}", change.file);
    crate::png::rgb(across as u32, down as u32, &rgb, &note)
}
