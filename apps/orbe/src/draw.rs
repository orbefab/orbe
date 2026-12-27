//! `orbe draw`: one picture of the scene at rest, aimed at what the caller names, with the
//! joints it drew, what it left out and each wire something else hides. It takes the names
//! `orbe sheet` prints. `orbe render` draws a running session as the viewer shows it instead.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use orbe_render::aim::{Over, Ruled, Scene, Shot, Shown, Side, Tag};
use orbe_scene::{Facts, Files, Leg, Sits};
use serde_json::{Value, json};

#[derive(clap::Args, Debug)]
#[command(after_help = "\
ITEMS is a list with commas of names `orbe sheet` prints: a part (r1), a leg (led1.anode), a wire
(w3), a hole (bb.a12), a run of parts or wires (led1-led8, w1-w6), or one of the words `parts`,
`wires`, `all` and `rest`. `rest` is what the other flag of --show and --fade does not name.")]
pub(crate) struct Aim {
    /// The scene file, such as scene.jsonc. scene.jsonc when omitted.
    pub(crate) scene: Option<PathBuf>,
    /// The PNG to write.
    #[arg(long, value_name = "FILE")]
    out: PathBuf,
    /// Draw these in full. Everything when omitted. A breadboard draws with what sits in it.
    #[arg(long, value_name = "ITEMS")]
    show: Option<String>,
    /// Draw these pale. What neither --show nor --fade names is left out.
    #[arg(long, value_name = "ITEMS")]
    fade: Option<String>,
    /// Number these in the order given, a wire at both ends. The numbers replace the hole labels
    /// a picture has by default, and --holes adds those back.
    #[arg(long, value_name = "ITEMS")]
    number: Option<String>,
    /// The first number of --number.
    #[arg(long, value_name = "N", default_value_t = 1)]
    number_from: usize,
    /// Label each leg and wire end of these with its hole. A part of over 8 legs gets its corner
    /// legs only, so name a leg to label it. With none of --number, --holes and --pins, what --show
    /// names has these labels.
    #[arg(long, value_name = "ITEMS")]
    holes: Option<String>,
    /// Label each leg of these with its pin.
    #[arg(long, value_name = "ITEMS")]
    pins: Option<String>,
    /// Draw no label.
    #[arg(long, conflicts_with_all = ["number", "holes", "pins"])]
    no_labels: bool,
    /// Frame only these, close up. What is shown, with the breadboard's whole depth, when
    /// omitted.
    #[arg(long, value_name = "ITEMS")]
    crop: Option<String>,
    /// From straight above, from below as a board turned over front to back shows it, at an angle, or at an angle from the far side.
    #[arg(long, value_enum, default_value = "top")]
    view: From,
    /// The picture's width in pixels. Its height follows. Labels keep their size, so a wider
    /// picture has room for more of them and shows them smaller on a phone.
    #[arg(long, value_name = "PIXELS", default_value_t = 720, value_parser = clap::value_parser!(u32).range(200..=2000))]
    width: u32,
    /// Print one JSON envelope instead of text.
    #[arg(long)]
    pub(crate) json: bool,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum From {
    Top,
    Below,
    Angle,
    Behind,
}

impl From {
    fn is_above(self) -> bool {
        matches!(self, From::Top | From::Below)
    }

    /// The view that may show what this one hides.
    fn other(self) -> &'static str {
        match self {
            From::Angle => "--view behind",
            From::Top | From::Below | From::Behind => "--view angle",
        }
    }
}

/// How strong a faded thing draws.
const FADED: f32 = 0.22;
/// A part with more legs than this gets labels on its corner legs only.
const FEW_LEGS: usize = 8;
/// How far a wire's housing stands over the hole, in mm, where its label points.
const HOUSING_TOP: f64 = 11.5;
/// What a picture shows about a thing it frames, in mm across and in mm deep.
const MARGIN: [f64; 2] = [7.0, 4.0];
/// The least a picture that is no close crop shows, in mm across.
const LEAST_ACROSS: f64 = 70.0;

pub(crate) fn draw(scene: &Path, aim: &Aim) -> ExitCode {
    if let Some(exit) = crate::no_scene(scene, aim.json) {
        return exit;
    }
    let files = Files::disk();
    let facts = match orbe_scene::facts(&files, scene) {
        Ok(facts) => facts,
        Err(errors) => return crate::invalid(scene, errors, aim.json),
    };
    let (message, models) = match orbe_session::viewer::layout_scene(&files, scene) {
        Ok(drawn) => drawn,
        Err(message) => return crate::io_exit(&message, aim.json),
    };
    let input = orbe_render::Input {
        scene: &message,
        frame: &Value::Null,
        models: &models,
        pins: &BTreeMap::new(),
    };
    let stage = Scene::new(&input);
    let layout = Layout::new(&facts, &message, &stage);
    let notes = stage.notes().to_vec();
    let plan = match Plan::new(&layout, aim, &notes) {
        Ok(plan) => plan,
        Err(message) => return crate::usage_exit(&message, aim.json),
    };
    let shown = stage.shoot(&plan.shot(&layout, aim));
    if let Err(e) = std::fs::write(&aim.out, &shown.png) {
        let message = format!("cannot write `{}`: {e}", aim.out.display());
        return crate::io_exit(&message, aim.json);
    }
    crate::log::picture(&aim.out);
    let told = Told::new(&layout, &plan, &shown, notes);
    if aim.json {
        let data = told.json(scene, aim, &layout, &plan, &shown);
        crate::print_json(&json!({ "ok": true, "data": data }));
    } else {
        print!("{}", told.text(aim, &shown));
    }
    ExitCode::SUCCESS
}

/// Something a flag names.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Item {
    Part(String),
    Leg(String, String),
    /// A wire, by its place in the scene.
    Wire(usize),
    /// A board and one of its holes.
    Hole(String, String),
}

/// The scene's facts with the place each thing draws at.
struct Layout<'a> {
    facts: &'a Facts,
    message: &'a Value,
    /// Every top-level part, the boards too, in the scene's order.
    names: Vec<String>,
    /// Each leg in a hole, with its part.
    legs: Vec<(&'a str, &'a Leg)>,
    /// Each scene wire's place among the wires drawn. `None` for one that could not draw.
    drawn: Vec<Option<usize>>,
    boxes: BTreeMap<String, [[f64; 3]; 2]>,
}

impl<'a> Layout<'a> {
    fn new(facts: &'a Facts, message: &'a Value, stage: &Scene) -> Layout<'a> {
        let uses = || facts.parts.iter().flat_map(|row| &row.uses);
        let built = message["built"]["wires"].as_array();
        let mut taken = BTreeSet::new();
        let drawn = (facts.wires.iter())
            .map(|wire| {
                let ends = [&wire.from.at, &wire.to.at];
                let at = built?.iter().enumerate().position(|(k, w)| {
                    let same = |e: usize| {
                        let name = w["between"][e].as_str().unwrap_or("");
                        name.trim_start_matches('@') == ends[e]
                    };
                    !taken.contains(&k) && same(0) && same(1)
                })?;
                taken.insert(at);
                Some(at)
            })
            .collect();
        Layout {
            facts,
            message,
            names: (message["instances"].as_array().into_iter().flatten())
                .filter_map(|instance| instance["name"].as_str().map(str::to_string))
                .collect(),
            legs: uses()
                .flat_map(|part| part.legs.iter().map(|leg| (part.r#ref.as_str(), leg)))
                .collect(),
            drawn,
            boxes: stage.boxes(),
        }
    }

    /// Whether the picture has `item`. One the scene gives no place does not draw.
    fn has(&self, item: &Item) -> bool {
        match item {
            Item::Part(part) | Item::Leg(part, _) => self.boxes.contains_key(part),
            Item::Wire(wire) => self.drawn[*wire].is_some(),
            Item::Hole(board, _) => self.boxes.contains_key(board),
        }
    }

    fn is_board(&self, name: &str) -> bool {
        self.facts.boards.iter().any(|board| board.r#ref == name)
    }

    /// Whether `name` hangs on another part by its plug, as a cable does.
    fn plugs_in(&self, name: &str) -> bool {
        (self.facts.parts.iter().flat_map(|row| &row.uses))
            .any(|part| part.r#ref == name && matches!(part.sits, Sits::PlugsInto { .. }))
    }

    /// A hole's place in the world, in mm, +Y up.
    fn hole(&self, board: &str, hole: &str) -> Option<[f64; 3]> {
        let of = |list: &'a Value, key: &str, name: &str| {
            (list.as_array()?.iter()).find(|item| item[key] == name)
        };
        let part = of(&self.message["instances"], "name", board)?["part"].as_str()?;
        let data = &self.message["parts"][part];
        let lead = data["leads"][hole].get(0)?;
        let anchor = (data["anchors"].as_array()?.iter()).find(|a| &a["lead"] == lead)?;
        let matrix = &of(&self.message["built"]["instances"], "path", board)?["matrix"];
        let number = |v: &Value| v.as_f64().unwrap_or(0.0);
        let world: [f64; 3] = std::array::from_fn(|i| {
            (0..3)
                .map(|k| number(&matrix[k * 4 + i]) * number(&anchor["at"][k]))
                .sum::<f64>()
                + number(&matrix[12 + i])
        });
        Some([world[0], world[2], -world[1]])
    }

    /// The top of the housing at one end of a wire.
    fn tip(&self, wire: usize, end: usize) -> Option<[f64; 3]> {
        let end = &self.message["built"]["wires"][self.drawn[wire]?]["ends"][end];
        let at = |key: &str, i: usize| end[key][i].as_f64().unwrap_or(0.0);
        Some(std::array::from_fn(|i| {
            at("at", i) + at("axis", i) * HOUSING_TOP
        }))
    }

    /// The hole a label writes. A rail reads as its sign, since the picture shows which side.
    fn short(&self, at: &str, say: &str) -> String {
        let (board, hole) = at.split_once('.').unwrap_or(("", at));
        let row = hole.trim_end_matches(|c: char| c.is_ascii_digit());
        (self.facts.boards.iter())
            .filter(|b| b.r#ref == board)
            .flat_map(|b| &b.rails)
            .find(|rail| rail.row == row)
            .map_or_else(|| say.to_string(), |rail| format!("{} rail", rail.sign))
    }

    fn legs_of(&self, part: &str) -> Vec<usize> {
        (0..self.legs.len())
            .filter(|&i| self.legs[i].0 == part)
            .collect()
    }

    /// The first and last leg along each row of holes a part of many legs has.
    fn corners(&self, part: &str) -> Vec<usize> {
        let mut rows: BTreeMap<&str, Vec<(u32, usize)>> = BTreeMap::new();
        for i in self.legs_of(part) {
            let hole = &self.legs[i].1.hole;
            let row = hole.trim_end_matches(|c: char| c.is_ascii_digit());
            let column = hole[row.len()..].parse().unwrap_or(0);
            rows.entry(row).or_default().push((column, i));
        }
        let ends: BTreeSet<usize> = (rows.values())
            .flat_map(|row| [row.iter().min(), row.iter().max()])
            .flatten()
            .map(|(_, i)| *i)
            .collect();
        ends.into_iter().collect()
    }

    /// The items `text` names. `rest` stands for every part and wire `taken` lacks.
    fn items(&self, text: &str, taken: &[Item]) -> Result<Vec<Item>, String> {
        let parts = || self.names.iter().cloned().map(Item::Part);
        let wires = || (0..self.facts.wires.len()).map(Item::Wire);
        let one = |word: &str| -> Option<Item> {
            if self.names.iter().any(|name| name == word) {
                return Some(Item::Part(word.into()));
            }
            (self.facts.wires.iter())
                .position(|wire| wire.id == word)
                .map(Item::Wire)
        };
        let mut found = Vec::new();
        for word in (text.split([',', ' ']))
            .map(|word| word.trim_start_matches('@'))
            .filter(|word| !word.is_empty())
        {
            if let Some(item) = one(word) {
                found.push(item);
                continue;
            }
            if let Some(touch) = self.touch(word) {
                return Err(touch);
            }
            match word {
                "parts" => found.extend(parts()),
                "wires" => found.extend(wires()),
                "all" => found.extend(parts().chain(wires())),
                "rest" => found.extend(parts().chain(wires()).filter(|i| !taken.contains(i))),
                _ => {
                    if let Some((first, last)) = word.split_once('-') {
                        let run = run(first, last).ok_or_else(|| {
                            format!("`{word}` is no run of names. Write one as led1-led8 or w1-w6")
                        })?;
                        for name in run {
                            let item = one(&name).ok_or_else(|| {
                                self.touch(&name).unwrap_or_else(|| self.unknown(&name))
                            })?;
                            found.push(item);
                        }
                    } else if let Some((part, pin)) = word.split_once('.') {
                        found.push(self.leg_or_hole(part, pin)?);
                    } else {
                        return Err(self.unknown(word));
                    }
                }
            }
        }
        let mut seen = BTreeSet::new();
        found.retain(|item| seen.insert(item.clone()));
        Ok(found)
    }

    fn leg_or_hole(&self, part: &str, pin: &str) -> Result<Item, String> {
        if self.is_board(part) {
            return match self.hole(part, pin) {
                Some(_) => Ok(Item::Hole(part.into(), pin.into())),
                None => Err(format!("the board `{part}` has no hole `{pin}`")),
            };
        }
        if (self.legs.iter()).any(|(of, leg)| *of == part && leg.pin == pin) {
            return Ok(Item::Leg(part.into(), pin.into()));
        }
        Err(format!(
            "no leg `{part}.{pin}` sits in a board. `orbe sheet` lists the legs"
        ))
    }

    /// What to say of `word` when the scene joins it with no wire.
    fn touch(&self, word: &str) -> Option<String> {
        let touch = (self.facts.touching.iter()).find(|touch| touch.id == word)?;
        Some(format!(
            "`{word}` is no wire to draw. {} touches {}",
            touch.from.say, touch.to.say
        ))
    }

    fn unknown(&self, word: &str) -> String {
        let ids: Vec<String> = self
            .facts
            .wires
            .iter()
            .map(|wire| wire.id.clone())
            .collect();
        let wires = if ids.is_empty() {
            "The scene has no wires".to_string()
        } else {
            format!("Its wires are {}", shorten(&ids))
        };
        format!(
            "the scene has no part or wire `{word}`. Its parts are {}. {wires}",
            self.names.join(", ")
        )
    }
}

/// The names from `first` to `last`, such as `led1` to `led8`.
fn run(first: &str, last: &str) -> Option<Vec<String>> {
    let split = |name: &str| -> Option<(String, u32)> {
        let stem = name.trim_end_matches(|c: char| c.is_ascii_digit());
        Some((stem.to_string(), name[stem.len()..].parse().ok()?))
    };
    let last = last.trim_start_matches('@');
    let ((stem, a), (other, b)) = (split(first)?, split(last)?);
    // A run past any scene's size is a typing error, not a list to make.
    (stem == other && a <= b && b - a < 10_000)
        .then(|| (a..=b).map(|n| format!("{stem}{n}")).collect())
}

/// `names` with each run of three or more in a row as its two ends, such as `led1-led8`.
fn shorten(names: &[String]) -> String {
    let next = |a: &str, b: &str| run(a, b).is_some_and(|run| run.len() == 2);
    let mut words = Vec::new();
    let mut from = 0;
    while from < names.len() {
        let mut to = from;
        while to + 1 < names.len() && next(&names[to], &names[to + 1]) {
            to += 1;
        }
        if to - from >= 2 {
            words.push(format!("{}-{}", names[from], names[to]));
        } else {
            words.extend(names[from..=to].iter().cloned());
        }
        from = to + 1;
    }
    words.join(", ")
}

/// Where a label points: a leg, one end of a wire, a hole, or a part's body.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Spot {
    Leg(usize),
    End(usize, usize),
    Hole(String, String),
    Body(String),
}

/// The words of one label.
#[derive(Default)]
struct Words {
    number: Option<usize>,
    hole: Option<String>,
    pin: Option<String>,
    mark: Option<String>,
}

impl Words {
    fn text(&self) -> String {
        let number = self.number.map(|n| n.to_string());
        [&number, &self.hole, &self.pin, &self.mark]
            .into_iter()
            .flatten()
            .cloned()
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// Why the scene part `name`, or a part inside it, did not draw, from the stage's `notes`.
fn note_on<'n>(notes: &'n [String], name: &str) -> Option<&'n String> {
    notes.iter().find(|note| {
        (note
            .strip_prefix('@')
            .and_then(|note| note.strip_prefix(name)))
        .is_some_and(|rest| rest.starts_with([':', '.']))
    })
}

/// What one picture shows, from the flags.
struct Plan {
    parts: BTreeMap<String, f32>,
    /// Each wire shown or faded, by its place in the scene.
    wires: BTreeMap<usize, f32>,
    show: Vec<Item>,
    /// Whether `--show` named it. Without it everything draws.
    named: bool,
    crop: Option<Vec<Item>>,
    labels: BTreeMap<Spot, Words>,
    /// What the flags name and the scene gives no place.
    unplaced: BTreeSet<String>,
    /// What the flags name and whose 3D file does not draw, as `notes` say.
    broken: BTreeSet<String>,
}

impl Plan {
    fn new(layout: &Layout, aim: &Aim, notes: &[String]) -> Result<Plan, String> {
        let (mut show, mut fade) = shown(layout, aim)?;
        let mut unplaced = BTreeSet::new();
        for list in [&mut show, &mut fade] {
            list.retain(|item| {
                let has = layout.has(item);
                if !has {
                    unplaced.insert(match item {
                        Item::Wire(wire) => layout.facts.wires[*wire].id.clone(),
                        Item::Part(part) | Item::Leg(part, _) | Item::Hole(part, _) => part.clone(),
                    });
                }
                has
            });
        }
        let (broken, unplaced): (BTreeSet<String>, BTreeSet<String>) = unplaced
            .into_iter()
            .partition(|name| note_on(notes, name).is_some());
        if show.is_empty() && fade.is_empty() {
            let why = if let Some(why) = broken.iter().find_map(|name| note_on(notes, name)) {
                format!("a 3D file is wrong. {why}")
            } else if unplaced.is_empty() {
                "--show and --fade name nothing in the scene".to_string()
            } else {
                let names: Vec<String> = unplaced.into_iter().collect();
                format!("the scene gives no place to {}", shorten(&names))
            };
            return Err(format!("nothing to draw, since {why}"));
        }
        let mut parts: BTreeMap<String, f32> = BTreeMap::new();
        let mut wires: BTreeMap<usize, f32> = BTreeMap::new();
        for (list, strength) in [(&fade, FADED), (&show, 1.0)] {
            for item in list {
                match item {
                    Item::Part(part) | Item::Leg(part, _) => {
                        parts.insert(part.clone(), strength);
                    }
                    Item::Wire(wire) => {
                        wires.insert(*wire, strength);
                    }
                    Item::Hole(board, _) => {
                        parts.insert(board.clone(), 1.0);
                    }
                }
            }
        }
        // A board draws in full with anything that sits in it, so its holes can be counted.
        for board in layout.facts.boards.iter().map(|board| &board.r#ref) {
            let own = format!("{board}.");
            let sits = (layout.legs.iter())
                .any(|(part, leg)| leg.hole.starts_with(&own) && parts.contains_key(*part));
            let wired = wires.keys().any(|&wire| {
                let wire = &layout.facts.wires[wire];
                wire.from.at.starts_with(&own) || wire.to.at.starts_with(&own)
            });
            if sits || wired || parts.contains_key(board) {
                parts.insert(board.clone(), 1.0);
            }
        }
        Ok(Plan {
            parts,
            wires,
            labels: labels(layout, aim, &show)?,
            crop: (aim.crop.as_deref())
                .map(|text| layout.items(text, &[]))
                .transpose()?,
            show,
            named: aim.show.is_some(),
            unplaced,
            broken,
        })
    }

    fn full_part(&self, part: &str) -> bool {
        self.parts.get(part).is_some_and(|&k| k >= 1.0)
    }

    fn full_wire(&self, wire: usize) -> bool {
        self.wires.get(&wire).is_some_and(|&k| k >= 1.0)
    }

    fn shot(&self, layout: &Layout, aim: &Aim) -> Shot {
        let at = |spot: &Spot| -> Option<[f64; 3]> {
            match spot {
                Spot::Leg(leg) => {
                    let (board, hole) = layout.legs[*leg].1.hole.split_once('.')?;
                    layout.hole(board, hole)
                }
                Spot::End(wire, end) => layout.tip(*wire, *end),
                Spot::Hole(board, hole) => layout.hole(board, hole),
                Spot::Body(part) => {
                    let [lo, hi] = layout.boxes.get(part)?;
                    Some([(lo[0] + hi[0]) / 2.0, hi[1], (lo[2] + hi[2]) / 2.0])
                }
            }
        };
        let side = match aim.view {
            From::Top => Side::Above,
            From::Below => Side::Below,
            From::Angle => Side::Angle,
            From::Behind => Side::Behind,
        };
        let points: Vec<[f64; 3]> = self.labels.keys().filter_map(at).collect();
        let frame = self.frame(layout, &points);
        let boards: Vec<&str> = (layout.facts.boards.iter())
            .map(|board| board.r#ref.as_str())
            .filter(|board| self.parts.contains_key(*board))
            .collect();
        let (columns, rows) = match boards[..] {
            [board] if matches!(side, Side::Above | Side::Below) => ruler(layout, board),
            _ => (Vec::new(), Vec::new()),
        };
        Shot {
            parts: self.parts.clone(),
            wires: (self.wires.iter())
                .filter_map(|(&wire, &k)| Some((layout.drawn[wire]?, k)))
                .collect(),
            tags: (self.labels.iter())
                .filter_map(|(spot, words)| {
                    Some(Tag {
                        at: at(spot)?,
                        text: words.text(),
                        edge: match spot {
                            Spot::End(wire, _) => Some(layout.facts.wires[*wire].hex.clone()),
                            _ => None,
                        },
                    })
                })
                .collect(),
            boards: boards.iter().map(|board| (*board).to_string()).collect(),
            frame,
            columns,
            rows,
            side,
            width: aim.width as usize,
            threads: std::thread::available_parallelism().map_or(1, |n| n.get().min(4)),
        }
    }

    /// The boxes to frame: what `--crop` names and a margin, or what is shown with its labels
    /// and the whole depth of the board under it, so its rails and rows always show.
    fn frame(&self, layout: &Layout, points: &[[f64; 3]]) -> Vec<[[f64; 3]; 2]> {
        let about = |p: [f64; 3]| {
            let [x, y, z] = p;
            [
                [x - MARGIN[0], y, z - MARGIN[1]],
                [x + MARGIN[0], y, z + MARGIN[1]],
            ]
        };
        let framed: Vec<&Item> = match &self.crop {
            Some(crop) => crop.iter().collect(),
            // A cable runs off a picture of the whole scene, so what it feeds shows larger.
            None => (self.show.iter())
                .filter(|item| {
                    !matches!(item, Item::Part(part) if layout.is_board(part)
                        || (!self.named && layout.plugs_in(part)))
                })
                .collect(),
        };
        let mut frame = Vec::new();
        for item in framed {
            match item {
                Item::Part(part) | Item::Leg(part, _) => {
                    // One box, so a picture at an angle has the far corners of its top too.
                    if let Some([lo, hi]) = layout.boxes.get(part) {
                        frame.push([about(*lo)[0], about(*hi)[1]]);
                    }
                }
                Item::Wire(wire) => {
                    frame.extend((0..2).filter_map(|end| layout.tip(*wire, end)).map(about));
                }
                Item::Hole(board, hole) => {
                    frame.extend(layout.hole(board, hole).map(about));
                }
            }
        }
        if self.crop.is_some() && !frame.is_empty() {
            return frame;
        }
        frame.extend(points.iter().copied().map(about));
        let boards: Vec<[[f64; 3]; 2]> = (layout.facts.boards.iter())
            .filter(|board| self.parts.contains_key(&board.r#ref))
            .filter_map(|board| layout.boxes.get(&board.r#ref).copied())
            .collect();
        if frame.is_empty() {
            return boards;
        }
        for [lo, hi] in boards {
            let least = frame.iter().map(|b| b[0][0]).fold(f64::MAX, f64::min);
            let most = frame.iter().map(|b| b[1][0]).fold(f64::MIN, f64::max);
            let short = ((LEAST_ACROSS - (most - least)) / 2.0).max(0.0);
            // Widen a narrow frame, but not past the board's own ends.
            let (mut left, mut right) = (least - short, most + short);
            let (first, last) = (lo[0] - 1.0, hi[0] + 1.0);
            if left < first && least >= first {
                right += first - left;
                left = first;
            }
            if right > last && most <= last {
                left -= right - last;
                right = last;
            }
            // Most of a board reads better whole.
            if !self.named || right - left > 0.7 * (last - first) {
                (left, right) = (left.min(first), right.max(last));
            }
            frame.push([
                [left, lo[1], lo[2] - 1.0],
                [right, hi[1].min(lo[1] + 12.0), hi[2] + 1.0],
            ]);
        }
        frame
    }
}

/// What `--show` and `--fade` name.
fn shown(layout: &Layout, aim: &Aim) -> Result<(Vec<Item>, Vec<Item>), String> {
    let has_rest = |text: &str| text.split([',', ' ']).any(|word| word == "rest");
    let show = aim.show.as_deref();
    let fade = aim.fade.as_deref().unwrap_or("");
    match show {
        Some(show) if has_rest(show) && has_rest(fade) => {
            Err("`rest` goes in --show or in --fade, not in both".into())
        }
        Some(show) if has_rest(show) => {
            let fade = layout.items(fade, &[])?;
            Ok((layout.items(show, &fade)?, fade))
        }
        Some(show) => {
            let show = layout.items(show, &[])?;
            let fade = layout.items(fade, &show)?;
            Ok((show, fade))
        }
        // Everything the flags do not fade.
        None if has_rest(fade) => Err("`rest` in --fade needs a --show".into()),
        None => {
            let fade = layout.items(fade, &[])?;
            Ok((layout.items("rest", &fade)?, fade))
        }
    }
}

/// The labels the flags ask for, or the holes of what `--show` names when none does.
fn labels(layout: &Layout, aim: &Aim, show: &[Item]) -> Result<BTreeMap<Spot, Words>, String> {
    let mut labels: BTreeMap<Spot, Words> = BTreeMap::new();
    if aim.no_labels {
        return Ok(labels);
    }
    let list = |text: &Option<String>| layout.items(text.as_deref().unwrap_or(""), &[]);
    let many = |part: &str| layout.legs_of(part).len() > FEW_LEGS;
    let spots = |item: &Item| -> Vec<Spot> {
        match item {
            Item::Wire(wire) => vec![Spot::End(*wire, 0), Spot::End(*wire, 1)],
            Item::Hole(board, hole) => vec![Spot::Hole(board.clone(), hole.clone())],
            Item::Part(part) if many(part) => {
                layout.corners(part).into_iter().map(Spot::Leg).collect()
            }
            Item::Part(part) => layout.legs_of(part).into_iter().map(Spot::Leg).collect(),
            Item::Leg(part, pin) => (layout.legs_of(part).into_iter())
                .filter(|&leg| layout.legs[leg].1.pin == *pin)
                .map(Spot::Leg)
                .collect(),
        }
    };
    let asked = [&aim.number, &aim.holes, &aim.pins];
    let holes = match (&aim.show, asked.iter().all(|flag| flag.is_none())) {
        (Some(_), true) => show.to_vec(),
        _ => list(&aim.holes)?,
    };
    for item in &holes {
        for spot in spots(item) {
            let mut words = Words::default();
            match &spot {
                Spot::Leg(leg) => {
                    let leg = layout.legs[*leg].1;
                    words.hole = Some(layout.short(&leg.hole, &leg.say));
                    // A part's own left is the picture's right when the part is turned round.
                    words.mark = (leg.mark.as_ref())
                        .map(|mark| mark.split([' ', ',']).next().unwrap_or(mark))
                        .filter(|first| !["left", "right"].contains(first))
                        .map(str::to_string);
                    // A corner leg of a big part means little without its pin.
                    if matches!(item, Item::Part(part) if many(part)) {
                        words.pin = Some(leg.pin.clone());
                    }
                }
                Spot::End(wire, end) => {
                    let wire = &layout.facts.wires[*wire];
                    let side = if *end == 0 { &wire.from } else { &wire.to };
                    words.hole = Some(layout.short(&side.at, &side.say));
                }
                Spot::Hole(board, hole) => {
                    words.hole = Some(layout.short(&format!("{board}.{hole}"), hole));
                }
                Spot::Body(_) => {}
            }
            labels.insert(spot, words);
        }
    }
    for item in list(&aim.pins)? {
        for spot in spots(&item) {
            if let Spot::Leg(leg) = spot {
                labels.entry(spot).or_default().pin = Some(layout.legs[leg].1.pin.clone());
            }
        }
    }
    for (n, item) in list(&aim.number)?.into_iter().enumerate() {
        let named = match &item {
            Item::Part(part) => vec![Spot::Body(part.clone())],
            _ => spots(&item),
        };
        for spot in named {
            labels.entry(spot).or_default().number = Some(aim.number_from + n);
        }
    }
    Ok(labels)
}

type Points = Vec<(String, [f64; 3])>;

/// The columns and the rows of `board`, each named with the place of one of its holes.
fn ruler(layout: &Layout, board: &str) -> (Points, Points) {
    let Some(rails) = (layout.facts.boards.iter())
        .find(|b| b.r#ref == board)
        .map(|b| &b.rails)
    else {
        return (Vec::new(), Vec::new());
    };
    let columns = (1..=100)
        .map_while(|n| Some((n.to_string(), layout.hole(board, &format!("a{n}"))?)))
        .collect();
    let mut rows: Points = ('a'..='z')
        .map_while(|row| Some((row.to_string(), layout.hole(board, &format!("{row}1"))?)))
        .collect();
    for rail in rails {
        let first = format!("{}{}", rail.row, rail.columns[0]);
        if let Some(at) = layout.hole(board, &first) {
            rows.push((rail.sign.clone(), at));
        }
    }
    rows.sort_by(|a, b| a.1[2].total_cmp(&b.1[2]));
    (columns, rows)
}

/// A wire under another thing in the picture.
struct Covered {
    wire: String,
    /// The wire or the part over it.
    by: String,
    share: f64,
}

/// What the command says of its picture.
struct Told {
    /// Each part drawn in full with the hole of each leg.
    parts: Vec<(String, Vec<String>)>,
    wires: Vec<String>,
    faded: Vec<String>,
    left_out: Vec<String>,
    hidden: Vec<Covered>,
    unplaced: Vec<String>,
    broken: Vec<String>,
    /// What of the ruler on its edges had no room.
    unruled: Vec<&'static str>,
    notes: Vec<String>,
}

impl Told {
    fn new(layout: &Layout, plan: &Plan, shown: &Shown, notes: Vec<String>) -> Told {
        let mut parts: Vec<(String, Vec<String>)> = Vec::new();
        // Without --show it is the whole scene, which `orbe sheet` lists. Say what has a number.
        let told = |spots: &[Spot]| {
            let numbered = |spot| plan.labels.get(spot).is_some_and(|w| w.number.is_some());
            plan.named || spots.iter().any(numbered)
        };
        for (i, (part, leg)) in layout.legs.iter().enumerate() {
            if !plan.full_part(part) || !told(&[Spot::Leg(i), Spot::Body((*part).to_string())]) {
                continue;
            }
            let joint = format!("{} in {}", leg.pin, leg.say);
            match parts.iter_mut().find(|(of, _)| of == part) {
                Some((_, joints)) => joints.push(joint),
                None => parts.push(((*part).to_string(), vec![joint])),
            }
        }
        let number = |spot: Spot| plan.labels.get(&spot).and_then(|words| words.number);
        for (part, _) in &mut parts {
            if let Some(n) = number(Spot::Body(part.clone())) {
                let _ = write!(part, ", number {n}");
            }
        }
        let wires = (layout.facts.wires.iter().enumerate())
            .filter(|(k, _)| plan.full_wire(*k) && told(&[Spot::End(*k, 0)]))
            .map(|(k, wire)| {
                let numbered = number(Spot::End(k, 0))
                    .map(|n| format!(", number {n}"))
                    .unwrap_or_default();
                format!(
                    "{} {}: {} to {}{numbered}",
                    wire.id, wire.colour, wire.from.say, wire.to.say
                )
            })
            .collect();
        let every = || {
            let parts = (layout.names.iter()).map(|name| (name, plan.parts.get(name)));
            let wires = layout.facts.wires.iter().enumerate();
            let wires = wires.map(|(k, wire)| (&wire.id, plan.wires.get(&k)));
            parts.chain(wires)
        };
        let id = |drawn: usize| {
            let wire = layout.drawn.iter().position(|&at| at == Some(drawn));
            wire.map(|wire| layout.facts.wires[wire].id.clone())
        };
        Told {
            parts,
            wires,
            faded: every()
                .filter(|(_, k)| k.is_some_and(|&k| k < 1.0))
                .map(|(name, _)| name.clone())
                .collect(),
            left_out: every()
                .filter(|(name, k)| {
                    k.is_none() && !plan.unplaced.contains(*name) && !plan.broken.contains(*name)
                })
                .map(|(name, _)| name.clone())
                .collect(),
            hidden: (shown.hidden.iter())
                .filter_map(|hidden| {
                    Some(Covered {
                        wire: id(hidden.wire)?,
                        by: match &hidden.by {
                            Over::Wire(wire) => id(*wire)?,
                            Over::Part(part) => part.clone(),
                        },
                        share: hidden.share,
                    })
                })
                .collect(),
            unplaced: plan.unplaced.iter().cloned().collect(),
            broken: plan.broken.iter().cloned().collect(),
            unruled: [
                (shown.rows != Ruled::Every).then_some("the row letters"),
                match shown.columns {
                    Ruled::Every => None,
                    Ruled::Fifths => Some("the column numbers but each fifth"),
                    Ruled::Nothing => Some("the column numbers"),
                },
            ]
            .into_iter()
            .flatten()
            .collect(),
            notes,
        }
    }

    fn text(&self, aim: &Aim, shown: &Shown) -> String {
        let mut lines = vec![format!(
            "{}: {} by {}",
            aim.out.display(),
            shown.width,
            shown.height
        )];
        lines.extend((self.parts.iter()).map(|(part, on)| format!("  {part}: {}", on.join(", "))));
        lines.extend(self.wires.iter().map(|wire| format!("  {wire}")));
        if !self.faded.is_empty() {
            lines.push(format!("Pale: {}", shorten(&self.faded)));
        }
        if !self.left_out.is_empty() {
            lines.push(format!("Left out: {}", shorten(&self.left_out)));
        }
        if !self.unplaced.is_empty() {
            lines.push(format!(
                "Not drawn, since the scene gives no place to: {}",
                shorten(&self.unplaced)
            ));
        }
        if !self.broken.is_empty() {
            lines.push(format!(
                "Not drawn, since a 3D file is wrong: {}",
                shorten(&self.broken)
            ));
        }
        for hidden in &self.hidden {
            lines.push(format!(
                "Hidden: {} lies {} {} for {:.0}% of its length. Leave one out, or try {}.",
                hidden.wire,
                if aim.view.is_above() {
                    "under"
                } else {
                    "behind"
                },
                hidden.by,
                hidden.share * 100.0,
                aim.view.other()
            ));
        }
        let behind: Vec<&str> = (shown.placed.iter())
            .filter(|label| label.behind)
            .map(|label| label.text.as_str())
            .collect();
        if !behind.is_empty() {
            lines.push(format!(
                "Behind something from this side, so the label's point is not in sight: {}. Try {}.",
                behind.join(", "),
                aim.view.other()
            ));
        }
        if !shown.no_room.is_empty() {
            lines.push(format!(
                "Not labelled, with no clear place in the picture: {}. Label fewer, or crop closer.",
                shown.no_room.join(", ")
            ));
        }
        if !self.unruled.is_empty() {
            lines.push(format!(
                "Left off the edges, with no room at this width: {}.",
                self.unruled.join(", and ")
            ));
        }
        lines.extend(self.notes.iter().cloned());
        lines.join("\n") + "\n"
    }

    fn json(&self, scene: &Path, aim: &Aim, layout: &Layout, plan: &Plan, shown: &Shown) -> Value {
        let label = |spot: Spot| plan.labels.get(&spot).map(Words::text);
        let legs: Vec<Value> = (layout.legs.iter().enumerate())
            .filter(|(_, (part, _))| plan.full_part(part))
            .map(|(i, (part, leg))| {
                json!({
                    "ref": part, "pin": leg.pin, "hole": leg.hole, "say": leg.say,
                    "label": label(Spot::Leg(i)),
                })
            })
            .collect();
        let wires: Vec<Value> = (layout.facts.wires.iter().enumerate())
            .filter(|(k, _)| plan.full_wire(*k))
            .map(|(k, wire)| {
                json!({
                    "id": wire.id, "colour": wire.colour,
                    "from": wire.from.at, "to": wire.to.at,
                    "say": [wire.from.say, wire.to.say],
                    "labels": [label(Spot::End(k, 0)), label(Spot::End(k, 1))],
                })
            })
            .collect();
        json!({
            "scene": scene.display().to_string(),
            "scene_hash": layout.message["scene_hash"],
            "out": aim.out.display().to_string(),
            "size": [shown.width, shown.height],
            "legs": legs,
            "wires": wires,
            "faded": self.faded,
            "left_out": self.left_out,
            "hidden": (self.hidden.iter())
                .map(|h| json!({ "wire": h.wire, "by": h.by, "share": h.share }))
                .collect::<Vec<_>>(),
            "labels": (shown.placed.iter())
                .map(|p| json!({ "text": p.text, "at": p.at, "box": p.tag, "behind": p.behind }))
                .collect::<Vec<_>>(),
            "not_labelled": shown.no_room,
            "not_placed": self.unplaced,
            "not_drawn": self.broken,
            "left_off_the_edges": self.unruled,
            "notes": self.notes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{run, shorten};

    #[test]
    fn a_run_of_names_reads_and_prints_as_its_two_ends() {
        assert_eq!(
            run("led7", "led10").unwrap(),
            ["led7", "led8", "led9", "led10"]
        );
        assert_eq!(run("led1", "r3"), None);
        assert_eq!(run("w4", "w1"), None);
        assert_eq!(run("nano", "usb"), None);
        let names = [
            "nano", "r1", "r2", "led1", "led2", "led3", "w9", "w10", "w11",
        ];
        let names = names.map(String::from);
        assert_eq!(shorten(&names), "nano, r1, r2, led1-led3, w9-w11");
    }
}
