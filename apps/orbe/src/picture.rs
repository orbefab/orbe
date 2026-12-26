//! The picture `orbe test` draws of a changed or a new screen, in the project's `.orbe/changed/`.
//! Each file has one, which a later run writes over and accepting the screen removes.

use std::collections::BTreeSet;
use std::fs;
use std::io::Result;
use std::path::{Path, PathBuf};

use orbe_session::Against;

use crate::verdict;

const FRAME: [u8; 3] = [62, 74, 92];
const CHANGED: [u8; 3] = [255, 122, 60];

/// Writes the picture of `change` in the `.orbe/changed/` of the project at `root`.
pub(crate) fn draw(
    root: &Path,
    change: &Against,
    drawn: &mut BTreeSet<PathBuf>,
) -> Result<PathBuf> {
    let folder = root.join(".orbe/changed");
    verdict::own_folder(root, &folder)?;
    let mut paths = paths(root, change);
    let path = paths.find(|path| drawn.insert(path.clone()));
    let path = path.expect("the names never end");
    verdict::write_whole(&path, &png(change))?;
    crate::log::picture(&path);
    Ok(path)
}

/// The names a picture of the file of `change` takes, in order.
fn paths(root: &Path, change: &Against) -> impl Iterator<Item = PathBuf> {
    let name = change.file.trim_start_matches("tests/");
    let name = name.trim_end_matches(".screen").replace('/', "-");
    let folder = root.join(".orbe/changed");
    (1..).map(move |n| match n {
        1 => folder.join(format!("{name}.png")),
        _ => folder.join(format!("{name}-{n}.png")),
    })
}

/// The pictures already there of this very change. None when it was never drawn, or when the
/// screen or its file is another one since.
pub(crate) fn drawn_before(root: &Path, change: &Against) -> Vec<PathBuf> {
    let png = png(change);
    let there = paths(root, change).map_while(|path| Some((fs::read(&path).ok()?, path)));
    let same = there.filter(|(bytes, _)| *bytes == png);
    same.map(|(_, path)| path).collect()
}

/// The old screen, the new one and what changed, left to right, or only the new one.
fn png(change: &Against) -> Vec<u8> {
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
    crate::png::rgb(across as u32, down as u32, &rgb)
}
