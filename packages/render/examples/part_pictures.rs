//! One PNG of a part's 3D model as the viewer shows it, for `scripts/part-pictures.sh`.
//!
//! ```text
//! part_pictures <id> <out.png> <name>=<parts folder>...
//! ```
//!
//! Each folder, such as `main=.scratch/main/parts`, is a band of the PNG under its name, the first
//! on top. In a band are the viewer's usual view, a close-up of its middle and the view on a phone,
//! below them the part from above and under that its underside, a long one that stands across the
//! band in two halves each time.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::{env, fs, io};

use orbe_render::{Input, Labels, MAX_SIDE, Options, View};
use orbe_session::viewer::part_layout;
use serde_json::Value;

#[path = "../src/label.rs"]
mod label;
#[path = "../src/png.rs"]
mod png;

/// The sheet's width, and the room a band's name takes.
const WIDE: usize = 1816;
const NAME: usize = 30;
/// The usual view and the close-up, and the same height at a phone's width.
const VIEW: (usize, usize) = (700, 520);
const PHONE: usize = 416;
/// The most a band's view from above, or of the underside, is high.
const ABOVE: usize = 700;
/// How much closer than the usual view the close-up is.
const CLOSER: usize = 2;
const FLOOR: [u8; 4] = [24, 26, 30, 255];

struct Pixels {
    wide: usize,
    high: usize,
    rgba: Vec<u8>,
}

impl Pixels {
    fn new(wide: usize, high: usize) -> Pixels {
        Pixels {
            wide,
            high,
            rgba: FLOOR.repeat(wide * high),
        }
    }

    /// The `wide` by `high` pixels from `(x, y)`, less what lies outside.
    fn cut(&self, x: usize, y: usize, wide: usize, high: usize) -> Pixels {
        let (wide, high) = (wide.min(self.wide - x), high.min(self.high - y));
        let mut out = Pixels::new(wide, high);
        for row in 0..high {
            let from = ((y + row) * self.wide + x) * 4;
            out.rgba[row * wide * 4..][..wide * 4].copy_from_slice(&self.rgba[from..][..wide * 4]);
        }
        out
    }

    fn put(&mut self, from: &Pixels, x: usize, y: usize) {
        for row in 0..from.high {
            let to = ((y + row) * self.wide + x) * 4;
            self.rgba[to..][..from.wide * 4]
                .copy_from_slice(&from.rgba[row * from.wide * 4..][..from.wide * 4]);
        }
    }
}

/// The pixels of a PNG `orbe_render` wrote, which is opaque 8-bit RGB with one `IDAT`.
fn read_png(bytes: &[u8]) -> Option<Pixels> {
    let number = |at: usize| Some(u32::from_be_bytes(*bytes.get(at..)?.first_chunk()?) as usize);
    let (wide, high) = (number(16)?, number(20)?);
    let data = bytes.get(41..41 + number(33)?)?;
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(data).ok()?;
    let row = wide * 3;
    if bytes.get(24..26)? != [8, 2] || raw.len() != (row + 1) * high {
        return None;
    }
    let mut out = Pixels::new(wide, high);
    let mut above = vec![0u8; row];
    for (y, line) in raw.chunks_exact(row + 1).enumerate() {
        let mut now = line[1..].to_vec();
        for i in 0..row {
            let left = if i >= 3 { now[i - 3] } else { 0 };
            let corner = if i >= 3 { above[i - 3] } else { 0 };
            let guess = match line[0] {
                0 => 0,
                1 => left,
                2 => above[i],
                3 => u8::midpoint(left, above[i]),
                _ => png::paeth(left, above[i], corner),
            };
            now[i] = now[i].wrapping_add(guess);
        }
        for (x, rgb) in now.as_chunks::<3>().0.iter().enumerate() {
            out.rgba[(y * wide + x) * 4..][..3].copy_from_slice(rgb);
        }
        above = now;
    }
    Some(out)
}

type Files = Vec<(String, Vec<u8>)>;

/// The files a drawing of any part in `parts` reads, each as `<id>/<name>`.
fn read_parts(parts: &Path) -> io::Result<Files> {
    let mut files = Vec::new();
    for folder in fs::read_dir(parts)? {
        let folder = folder?;
        if !folder.file_type()?.is_dir() {
            continue;
        }
        let id = folder.file_name().to_string_lossy().into_owned();
        for file in fs::read_dir(folder.path())? {
            let file = file?;
            let name = file.file_name().to_string_lossy().into_owned();
            if file.file_type()?.is_file() && !name.ends_with(".py") {
                files.push((format!("{id}/{name}"), fs::read(file.path())?));
            }
        }
    }
    Ok(files)
}

/// One band: what `scene` shows, under `name`.
fn band(name: &str, scene: &Input) -> Result<Pixels, String> {
    let draw = |scene: &Input, view: View, width: usize, height: usize| {
        let picture = orbe_render::render(
            scene,
            &Options {
                view,
                labels: Labels::None,
                width,
                height,
                threads: 4,
                ..Options::default()
            },
        )?;
        if let Some(note) = picture.notes.first() {
            return Err(note.clone());
        }
        read_png(&picture.png).ok_or_else(|| "the drawn PNG does not read back".to_string())
    };
    let usual = draw(scene, View::Iso, VIEW.0, VIEW.1)?;
    let near = draw(scene, View::Iso, VIEW.0 * CLOSER, VIEW.1 * CLOSER)?;
    let middle = |of: usize, cut: usize| (of - cut) / 2;
    let near = near.cut(
        middle(near.wide, VIEW.0),
        middle(near.high, VIEW.1),
        VIEW.0,
        VIEW.1,
    );
    let phone = draw(scene, View::Iso, PHONE, VIEW.1)?;
    let above = from_above(scene, &|view, w, h| draw(scene, view, w, h))?;
    let turned = turned_over(scene.scene);
    let turned = Input {
        scene: &turned,
        frame: scene.frame,
        models: scene.models,
        pins: scene.pins,
    };
    let under = from_above(&turned, &|view, w, h| draw(&turned, view, w, h))?;

    let mut out = Pixels::new(WIDE, NAME + VIEW.1 + above.high + NAME + under.high);
    out.put(&usual, 0, NAME);
    out.put(&near, VIEW.0, NAME);
    out.put(&phone, 2 * VIEW.0, NAME);
    out.put(&above, 0, NAME + VIEW.1);
    out.put(&under, 0, out.high - under.high);
    for (text, y) in [(name, 0), ("underside", NAME + VIEW.1 + above.high)] {
        let named = label::Label {
            at: (6.0, NAME as f64 / 2.0),
            text: text.to_string(),
            swatch: None,
        };
        label::draw(&mut out.rgba[y * WIDE * 4..], WIDE, NAME, &[named]);
    }
    Ok(out)
}

/// `scene` with the part turned over, left to right, in the room it took, so a view from above
/// sees its underside.
fn turned_over(scene: &Value) -> Value {
    let span = |axis: usize| {
        let boxes = scene["built"]["boxes"].as_array();
        let ends = |key: &'static str| {
            (boxes.into_iter().flatten()).filter_map(move |b| b[key][axis].as_f64())
        };
        ends("min").fold(f64::MAX, f64::min) + ends("max").fold(f64::MIN, f64::max)
    };
    let (across, up) = (span(0), span(1));
    let mut out = scene.clone();
    let instances = out["built"]["instances"].as_array_mut();
    for instance in instances.into_iter().flatten() {
        // What hangs on another instance turns with it.
        if instance["on"]["instance"].is_u64() {
            continue;
        }
        // Columns of a 4 by 4 matrix with +z up, turned half round the axis that runs front to
        // back. The boxes have +y up.
        for column in 0..4 {
            let at = |matrix: &Value, row: usize| matrix[column * 4 + row].as_f64().unwrap_or(0.0);
            let matrix = &mut instance["matrix"];
            let w = at(matrix, 3);
            matrix[column * 4] = (across * w - at(matrix, 0)).into();
            matrix[column * 4 + 2] = (up * w - at(matrix, 2)).into();
        }
    }
    out
}

/// The part from straight above, as large as a band has room for: whole, or a long part that stands
/// across the band as its far half beside its near half.
fn from_above(
    scene: &Input,
    draw: &dyn Fn(View, usize, usize) -> Result<Pixels, String>,
) -> Result<Pixels, String> {
    // The picture keeps 56 px clear on each side, and frames at least 16 mm.
    const CLEAR: f64 = 112.0;
    const LEAST: f64 = 16.0;
    const MARGIN: f64 = 1.0;
    const LONG: f64 = 1.6;
    let side = |axis: usize| {
        let ends = |key: &'static str| {
            let boxes = scene.scene["built"]["boxes"].as_array();
            (boxes.into_iter().flatten()).filter_map(move |b| b[key][axis].as_f64())
        };
        ends("max").fold(f64::MIN, f64::max) - ends("min").fold(f64::MAX, f64::min)
    };
    let (wide, deep) = (side(0), side(2));
    if !(wide.is_finite() && deep.is_finite() && wide > 0.0 && deep > 0.0) {
        return Err("the part draws nothing".to_string());
    }
    let (room, high) = (WIDE as f64, ABOVE as f64);
    let (across, down) = (wide + 2.0 * MARGIN, deep + 2.0 * MARGIN);
    let halves = down > LONG * across;
    let fit = if halves {
        (room / 2.0 / across).min(high * 2.0 / down)
    } else {
        (room / across).min(high / down)
    };
    let most = (MAX_SIDE as f64 - CLEAR) / wide.max(deep).max(LEAST);
    let scale = fit.min(most);
    let pixels = |mm: f64| (mm * scale) as usize;
    let drawn = draw(
        View::Top,
        pixels(wide.max(LEAST)) + CLEAR as usize,
        pixels(deep.max(LEAST)) + CLEAR as usize,
    )?;
    let (w, h) = (pixels(across).min(drawn.wide), pixels(down).min(drawn.high));
    let part = drawn.cut((drawn.wide - w) / 2, (drawn.high - h) / 2, w, h);
    if !halves {
        let mut out = Pixels::new(WIDE, h);
        out.put(&part, (WIDE - w) / 2, 0);
        return Ok(out);
    }
    let half = h.div_ceil(2);
    let mut out = Pixels::new(WIDE, half);
    let left = (WIDE / 2 - w) / 2;
    out.put(&part.cut(0, 0, w, half), left, 0);
    out.put(&part.cut(0, half, w, half), WIDE / 2 + left, 0);
    Ok(out)
}

fn sheet(id: &str, folders: &[(&str, &Path)]) -> Result<Vec<u8>, String> {
    let mut bands = Vec::new();
    for (name, parts) in folders {
        let files = read_parts(parts).map_err(|e| format!("{}: {e}", parts.display()))?;
        let (scene, models) = part_layout(id, files).map_err(|e| format!("{name}: {e}"))?;
        let input = Input {
            scene: &scene,
            frame: &Value::Null,
            models: &models,
            pins: &BTreeMap::new(),
        };
        bands.push(band(name, &input).map_err(|e| format!("{name}: {e}"))?);
    }
    let mut out = Pixels::new(WIDE, bands.iter().map(|band| band.high).sum());
    let mut y = 0;
    for band in &bands {
        out.put(band, 0, y);
        y += band.high;
    }
    Ok(png::encode(out.wide, out.high, &out.rgba))
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let [id, out, folders @ ..] = args.as_slice() else {
        eprintln!("usage: part_pictures <id> <out.png> <name>=<parts folder>...");
        return ExitCode::from(2);
    };
    let folders: Option<Vec<(&str, &Path)>> = folders
        .iter()
        .map(|each| each.split_once('=').map(|(n, p)| (n, Path::new(p))))
        .collect();
    let Some(folders) = folders.filter(|folders| !folders.is_empty()) else {
        eprintln!("part_pictures: give each folder as <name>=<parts folder>");
        return ExitCode::from(2);
    };
    let wrote =
        sheet(id, &folders).and_then(|png| fs::write(out, png).map_err(|e| format!("{out}: {e}")));
    match wrote {
        Ok(()) => ExitCode::SUCCESS,
        Err(why) => {
            eprintln!("part_pictures: {id}: {why}");
            ExitCode::FAILURE
        }
    }
}
