//! `orbe render --cards <src> --out <folder>`: the pictures on the site's parts list and Blocks
//! list. Each listed part with a model is drawn on its own, as its part page shows it, and each
//! Block from its scene as it runs, at the moment [`MOMENTS`] gives. `scripts/pictures.sh` runs
//! it in the release and packs the pictures the site shows.

use std::collections::BTreeMap;
use std::fs;
use std::ops::ControlFlow;
use std::path::Path;
use std::process::ExitCode;
use std::time::{Duration, Instant};

use orbe_session::viewer::Feed;
use orbe_session::{Command, Files, Live, StepTimeoutHint};
use serde_json::Value;

/// A card's picture, as the site's cards show it.
const WIDTH: usize = 480;
const HEIGHT: usize = 360;
/// How long a Block may run, in wall time, to reach its moment.
const LIMIT: Duration = Duration::from_secs(300);

/// About a second in, when a Block is doing what it is for, with nothing pressed.
const MOMENT: (u64, Option<&str>) = (1000, None);
/// A Block whose picture shows another moment: the milliseconds it runs, and the part held
/// pressed from the start. Each is still the Block as it runs.
const MOMENTS: &[(&str, u64, Option<&str>)] = &[
    // LiquidCrystal_I2C's init keeps the glass dark until about 1.15 s, and both lines are
    // written by 1.19 s.
    ("nano-lcd1602-i2c", 1200, None),
    // MD_Parola scrolls "ORBE" to the centre of the 32 x 8 display at 666 ms, 600 ms after the
    // sketch starts.
    ("nano-max7219-scroll", 666, None),
    // The clock's OLED stays dark until SNTP answers at 6.14 s, and its frame is lit by 6.22 s.
    ("devkitc-wifi-ntp-clock", 6300, None),
    // The LED lights only while the button is down.
    ("nano-button-led", 1000, Some("@btn1")),
    ("uno-button-led", 1000, Some("@btn1")),
];

fn moment(id: &str) -> (u64, Option<&'static str>) {
    MOMENTS
        .iter()
        .find(|(each, ..)| *each == id)
        .map_or(MOMENT, |&(_, ms, press)| (ms, press))
}

pub(crate) fn cards(src: &Path, out: &Path) -> ExitCode {
    match draw_all(src, out) {
        Ok(count) => {
            println!("drew {count} pictures into {}", out.display());
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("error[cards]: {message}");
            ExitCode::FAILURE
        }
    }
}

fn draw_all(src: &Path, out: &Path) -> Result<usize, String> {
    let registry = fs::read_to_string(src.join("registry.jsonc"))
        .map_err(|error| format!("cannot read {}/registry.jsonc: {error}", src.display()))?;
    let registry = orbe_scene::read_value(&registry)?;
    let unlisted: Vec<&str> = registry["unlisted"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    for folder in ["parts", "blocks"] {
        fs::create_dir_all(out.join(folder))
            .map_err(|error| format!("cannot make {}/{folder}: {error}", out.display()))?;
    }
    let mut count = 0;
    let parts = catalog(&src.join("parts"))?;
    for id in folders(&src.join("parts"))? {
        if unlisted.contains(&id.as_str()) {
            continue;
        }
        let (scene, models) = orbe_session::viewer::part_layout(&id, parts.clone())
            .map_err(|why| format!("part {id}: {why}"))?;
        if models.is_empty() {
            println!("part {id} has no model, so no picture");
            continue;
        }
        write(out, "parts", &id, &scene, &Value::Null, &models)?;
        println!("drew parts/{id}.png");
        count += 1;
    }
    for id in folders(&src.join("blocks"))? {
        let dir = src.join("blocks").join(&id);
        if !dir.join("block.jsonc").is_file() {
            continue;
        }
        let started = wall();
        let (ms, press) = moment(&id);
        let mut live = Live::new("cards", Files::disk());
        let mut lines = vec![format!("open {}", dir.join("scene.jsonc").display())];
        lines.extend(press.map(|r| format!("press {r}")));
        lines.push(format!("step {ms}ms"));
        for line in &lines {
            let command = if line.starts_with("open ") {
                Command::Open(dir.join("scene.jsonc"))
            } else {
                Command::parse(line, &dir)
                    .map_err(|error| format!("Block {id}: {line}: {error}"))?
                    .ok_or_else(|| format!("Block {id}: {line} is no command"))?
            };
            let reply =
                live.run_with_budget(&command, LIMIT, StepTimeoutHint::Test, &mut |_, _| {
                    ControlFlow::Continue(())
                });
            if !reply.ok() {
                return Err(format!("Block {id}: {line}: {}", reply.text()));
            }
        }
        let mut messages = Feed::default().join(&live).into_iter();
        let scene = messages
            .next()
            .ok_or_else(|| format!("Block {id} opened no scene"))?;
        let frame = messages.next().unwrap_or(Value::Null);
        write(out, "blocks", &id, &scene, &frame, &live.models())?;
        let held = press.map_or(String::new(), |r| format!(", holding {r}"));
        println!(
            "drew blocks/{id}.png at {ms} ms{held}, after {:.1} s",
            started.elapsed().as_secs_f64()
        );
        count += 1;
    }
    Ok(count)
}

fn write(
    out: &Path,
    folder: &str,
    id: &str,
    scene: &Value,
    frame: &Value,
    models: &BTreeMap<String, std::sync::Arc<[u8]>>,
) -> Result<(), String> {
    let input = orbe_render::Input {
        scene,
        frame,
        models,
        pins: &BTreeMap::new(),
    };
    let options = orbe_render::Options {
        labels: orbe_render::Labels::None,
        width: WIDTH,
        height: HEIGHT,
        card: true,
        threads: std::thread::available_parallelism().map_or(1, |n| n.get().min(8)),
        ..orbe_render::Options::default()
    };
    let picture =
        orbe_render::render(&input, &options).map_err(|why| format!("{folder}/{id}: {why}"))?;
    if !picture.notes.is_empty() {
        return Err(format!(
            "{folder}/{id} did not draw as its scene says: {}",
            picture.notes.join("; ")
        ));
    }
    let file = out.join(folder).join(format!("{id}.png"));
    fs::write(&file, &picture.png)
        .map_err(|error| format!("cannot write {}: {error}", file.display()))
}

/// The folder names in `dir`, sorted.
fn folders(dir: &Path) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let entries =
        fs::read_dir(dir).map_err(|error| format!("cannot read {}: {error}", dir.display()))?;
    for entry in entries.flatten() {
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            out.push(entry.file_name().to_string_lossy().into_owned());
        }
    }
    out.sort();
    Ok(out)
}

/// Every file of every part in `dir`, by `<id>/<path>`, as the site's part pages read them.
fn catalog(dir: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.to_path_buf(), String::new())];
    while let Some((at, prefix)) = stack.pop() {
        let entries =
            fs::read_dir(&at).map_err(|error| format!("cannot read {}: {error}", at.display()))?;
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = if prefix.is_empty() {
                name
            } else {
                format!("{prefix}/{name}")
            };
            let kind = entry
                .file_type()
                .map_err(|error| format!("cannot read {path}: {error}"))?;
            if kind.is_dir() {
                stack.push((entry.path(), path));
            } else if kind.is_file() && path.contains('/') {
                let bytes = fs::read(entry.path())
                    .map_err(|error| format!("cannot read {path}: {error}"))?;
                out.push((path, bytes));
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The wall clock, which only says in the log how long each Block took to reach its moment.
#[expect(
    clippy::disallowed_methods,
    reason = "the log says how long each Block ran"
)]
fn wall() -> Instant {
    Instant::now()
}
