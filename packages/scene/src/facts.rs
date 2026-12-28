//! What a hand needs to build a scene, each fact by the name the scene gives it: which hole
//! each leg goes in and how to tell the legs apart, each wire with both ends and its colour,
//! the rails, the power, and what loads the program. `orbe sheet` prints them. It orders no
//! step. Every fact comes from the scene, the part files and the parts' anchors.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde::Serialize;

use crate::circuit::{Instance, Netlist, PartData, Placement, Seat};
use crate::diagnostic::Diagnostic;
use crate::files::Files;
use crate::listed::WrittenValue;
use crate::sheet::{Jumpers, Place, Sheet, SheetWire, sheet_with, text};
use crate::summary::si_amount;
use crate::syntax::Node;

/// The colours a jumper takes in turn when the scene sets none.
const JUMPERS: [&str; 6] = [
    "#ff8a1e", "#f2d21b", "#2f9e44", "#2f5fd0", "#7b3ff0", "#f4f4f4",
];

/// The colour a scene's jumper number `index`, from 0, is drawn in when the scene sets none.
/// The viewer, the pictures and `orbe sheet` all take it from here.
pub fn jumper_colour(index: usize) -> &'static str {
    JUMPERS[index % JUMPERS.len()]
}

/// The word for a colour, the nearest of these.
const COLOURS: [(&str, [i32; 3]); 11] = [
    ("red", [0xd1, 0x2b, 0x2b]),
    ("black", [0x16, 0x16, 0x16]),
    ("blue", [0x2f, 0x5f, 0xd0]),
    ("purple", [0x7b, 0x3f, 0xf0]),
    ("orange", [0xff, 0x8a, 0x1e]),
    ("yellow", [0xf2, 0xd2, 0x1b]),
    ("green", [0x2f, 0x9e, 0x44]),
    ("white", [0xf4, 0xf4, 0xf4]),
    ("brown", [0x6b, 0x3a, 0x1f]),
    ("grey", [0x8d, 0x8d, 0x8d]),
    ("pink", [0xff, 0x8a, 0xc0]),
];

/// The word for `colour`, a CSS hex text such as `#d12b2b`. Any other text is its own word.
fn colour_word(colour: &str) -> String {
    let hex = colour.strip_prefix('#').unwrap_or("");
    let digits: Vec<i32> = match hex.len() {
        3 => (hex.chars())
            .filter_map(|c| c.to_digit(16).map(|d| d as i32 * 17))
            .collect(),
        6 if hex.is_ascii() => (0..3)
            .filter_map(|i| i32::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
            .collect(),
        _ => Vec::new(),
    };
    if digits.len() != 3 {
        return colour.to_string();
    }
    let far = |c: &[i32; 3]| (0..3).map(|i| (c[i] - digits[i]).pow(2)).sum::<i32>();
    (COLOURS.iter().min_by_key(|(_, c)| far(c)))
        .map_or_else(|| colour.to_string(), |(word, _)| (*word).to_string())
}

/// The bands of a resistor by IEC 60062: two digits and gold on a 5 % part, three digits and
/// brown on a 1 % one. `None` for a value that code does not show, such as 49.9 kohm in two
/// digits.
pub(crate) fn bands(ohms: f64, digits: i32) -> Option<String> {
    const DIGIT: [&str; 10] = [
        "black", "brown", "red", "orange", "yellow", "green", "blue", "violet", "grey", "white",
    ];
    if !(ohms > 0.0 && ohms.is_finite()) {
        return None;
    }
    let mut exponent = libm::floor(libm::log10(ohms)) as i32 - (digits - 1);
    let mut number = (ohms / libm::pow(10.0, f64::from(exponent))).round() as u64;
    if number >= 10u64.pow(digits as u32) {
        number /= 10;
        exponent += 1;
    }
    let shown = number as f64 * libm::pow(10.0, f64::from(exponent));
    if (shown / ohms - 1.0).abs() > 1e-6 {
        return None;
    }
    let times = match exponent {
        -2 => "silver",
        -1 => "gold",
        0..=9 => DIGIT[exponent as usize],
        _ => return None,
    };
    let mut words: Vec<&str> = number
        .to_string()
        .bytes()
        .map(|b| DIGIT[usize::from(b - b'0')])
        .collect();
    words.push(times);
    words.push(if digits == 2 { "gold" } else { "brown" });
    Some(words.join(" "))
}

/// What [`facts`] reads from a scene.
#[derive(Clone, Debug, Serialize)]
pub struct Facts {
    pub boards: Vec<Board>,
    /// The scene's other parts, one row for each part at one value, as the parts list has them.
    pub parts: Vec<PartRow>,
    /// The wires to run.
    pub wires: Vec<FactWire>,
    /// What the scene joins with no wire to run, such as a leg in a hole.
    pub touching: Vec<Touch>,
    pub supplies: Vec<SupplyFact>,
    /// The ground net and each pin on it.
    pub ground: Net,
    /// The ground of each circuit that shares nothing with it, which no wire joins to it.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub own_grounds: Vec<Net>,
    pub tabs: Vec<Tab>,
    pub programs: Vec<Program>,
    /// Parts whose pins share no net with another part.
    pub wired_to_nothing: Vec<String>,
    /// What the build sheet reads from the same scene.
    #[serde(skip)]
    pub sheet: Sheet,
}

/// A board other parts plug into, such as a breadboard.
#[derive(Clone, Debug, Serialize)]
pub struct Board {
    pub r#ref: String,
    pub part: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// How far the scene turns it, in degrees. Every other fact names its holes, whichever way
    /// it lies.
    pub turn: f64,
    /// The first and last row of each run of holes a column joins, such as `a` and `e`.
    pub joined: Vec<[String; 2]>,
    pub rails: Vec<Rail>,
    /// The rows whose holes one strip joins, and which its file gives no `+` or `-`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rails_without_sign: Vec<String>,
    pub buy: Vec<Shop>,
}

/// One rail of a board, or one piece of a rail the board cuts.
#[derive(Clone, Debug, Serialize)]
pub struct Rail {
    /// The words for it, such as `bottom + rail`, with the board held with column 1 on the left
    /// and row a at the bottom.
    pub say: String,
    /// The letter of its holes.
    pub row: String,
    pub sign: String,
    /// Its first and last column.
    pub columns: [u32; 2],
    /// The columns a leg or a wire goes in at.
    pub used: Vec<u32>,
    /// It is used on both sides of its middle, and the board is one some makers cut there: a
    /// full-size one whose rail the part has in one piece. A cut needs a jumper across it.
    pub both_halves: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// What the net carries, in words.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub carries: String,
    /// The pins of parts it reaches.
    pub pins: Vec<String>,
}

/// One part at one value, and each place the scene uses it.
#[derive(Clone, Debug, Serialize)]
pub struct PartRow {
    pub part: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Its value, such as `220 ohm`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bands: Option<Bands>,
    pub way_round: Way,
    /// Its legs do not tell their pins apart by eye.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub legs_look_alike: bool,
    /// What each of its own notes is about. Empty when it has none.
    pub notes: Vec<String>,
    /// The parts inside it that have notes.
    pub notes_inside: Vec<String>,
    /// The notes to check on the real part before it is wired.
    pub look: Vec<Look>,
    pub buy: Vec<Shop>,
    pub uses: Vec<Use>,
}

/// The colour bands of a resistor with four of them, and with five.
#[derive(Clone, Debug, Serialize)]
pub struct Bands {
    pub four: Option<String>,
    pub five: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    /// Its two legs are the same, so it goes in either way round.
    Either,
    /// It goes in one way round only.
    One,
    /// Its two pins differ only in which way it turns, as a DC motor's do.
    Reverses,
    /// Half a turn puts every pin back in its own holes.
    HalfTurn,
    /// Nothing orbe holds says.
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct Look {
    pub what: String,
    pub why: String,
    /// How to tell whether the real part differs as `why` says.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tell: Option<String>,
    /// What to do when it does. A note has both or neither.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub r#do: Option<String>,
}

/// The notes of a `part.jsonc` it says to check on the real part. A file that does not parse
/// has none.
pub fn part_looks(text: &str) -> Vec<Look> {
    crate::outline::tree(text).map_or_else(Vec::new, |tree| looks(&tree))
}

fn looks(tree: &Node) -> Vec<Look> {
    (tree.get("not_simulated").and_then(Node::items))
        .into_iter()
        .flatten()
        .filter(|note| note.get("look").and_then(Node::bool) == Some(true))
        .filter_map(|note| {
            Some(Look {
                what: text(note, "what")?,
                why: text(note, "why")?,
                tell: text(note, "tell"),
                r#do: text(note, "do"),
            })
        })
        .collect()
}

/// A shop link, and what it shows when that is not the value the build takes.
#[derive(Clone, Debug, Serialize)]
pub struct Shop {
    pub seller: String,
    pub url: String,
    pub checked: String,
    /// The value the link shows, when the build takes another.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shows: Option<String>,
}

/// One part the scene places.
#[derive(Clone, Debug, Serialize)]
pub struct Use {
    pub r#ref: String,
    pub sits: Sits,
    /// Where each mark on it points, such as a notch.
    pub faces: Vec<Face>,
    /// Each leg in a hole. A pin on two legs has two.
    pub legs: Vec<Leg>,
    /// Marks by the pins of a part that is in no board, such as an LED on its own wires, in the
    /// order of its leads.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub marks: Vec<PinMark>,
    /// It is in no board, its pins differ, and nothing orbe holds says what marks them, or what
    /// marks two or more that `marks` leaves out.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub pins_unmarked: bool,
    /// Why the scene leaves it out of the simulation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub not_simulated: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "how", rename_all = "snake_case")]
pub enum Sits {
    /// Its legs are in a board's holes.
    Board,
    PlugsInto {
        into: String,
        /// What is printed beside that socket.
        #[serde(skip_serializing_if = "Option::is_none")]
        mark: Option<String>,
    },
    Mounted {
        on: String,
    },
    /// Its pins touch others with no wire, as [`Facts::touching`] lists.
    Touches,
    /// Beside the board.
    Loose,
}

#[derive(Clone, Debug, Serialize)]
pub struct Face {
    pub what: String,
    /// What is printed beside it, when it is a socket.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
    /// Such as `toward column 1`.
    pub points: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Leg {
    pub pin: String,
    /// The hole, such as `bb.b36`.
    pub hole: String,
    /// The words for the hole, such as `b36` or `bottom + rail at 25`.
    pub say: String,
    /// What tells the leg from the others by eye, such as `longer leg`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mark: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct PinMark {
    pub pin: String,
    pub mark: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct FactWire {
    /// `w1` for the scene's first wire.
    pub id: String,
    pub colour: String,
    pub hex: String,
    pub from: WireSide,
    pub to: WireSide,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    /// What it carries, such as `ground`, `9 V from bat.pos` or `nano.D11`.
    pub carries: String,
}

/// Two pins or holes that join with no wire to run.
#[derive(Clone, Debug, Serialize)]
pub struct Touch {
    /// Its name among the scene's wires, such as `w1`.
    #[serde(skip)]
    pub id: String,
    pub from: WireSide,
    pub to: WireSide,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    pub carries: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct WireSide {
    /// A hole, such as `bb.a12`, or a pin, such as `bat.pos`.
    pub at: String,
    pub say: String,
    /// The pins of parts in that strip, or the pin itself.
    pub pins: Vec<String>,
    /// The end a jumper needs there. Absent when the pin is a part's own lead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub takes: Option<&'static str>,
}

#[derive(Clone, Debug, Serialize)]
pub struct SupplyFact {
    pub r#ref: String,
    pub part: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volts: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rated_amps: Option<f64>,
    /// The socket it plugs into.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub into: Option<String>,
    pub feeds: Vec<Net>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Net {
    pub net: String,
    pub pins: Vec<String>,
}

/// A metal tab, on the net of the pin it is joined to.
#[derive(Clone, Debug, Serialize)]
pub struct Tab {
    pub r#ref: String,
    pub pin: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub net: Option<String>,
    pub carries: String,
    /// The other pins on that net.
    pub pins: Vec<String>,
}

/// What a board runs, and how to load it.
#[derive(Clone, Debug, Serialize)]
pub struct Program {
    pub r#ref: String,
    /// Each file the scene gives it, by param.
    pub files: BTreeMap<String, String>,
    /// How the part's file says a program goes in. Absent when it does not say.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load: Option<Load>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Load {
    pub fqbn: String,
    pub arduino_ide: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub if_it_fails: Option<String>,
}

/// The facts of `scene`. A scene whose only errors are firmware not built yet still gives
/// them, with those errors in the sheet's `unbuilt`. Any other error is the `Err`.
pub fn facts(files: &Files, scene: &Path) -> Result<Facts, Vec<Diagnostic>> {
    sheet_with(files, scene, |netlist, trees, sheet| {
        Reader::new(netlist, trees, sheet).facts()
    })
    .map(|(_, facts)| facts)
}

/// The scene's jumpers, counted by the ends they take, those with a part's own lead last.
pub(crate) fn jumpers(
    netlist: &Netlist,
    trees: &BTreeMap<String, Node>,
    sheet: &Sheet,
) -> Vec<Jumpers> {
    let reader = Reader::new(netlist, trees, sheet);
    let mut counts: BTreeMap<[&'static str; 2], usize> = BTreeMap::new();
    let mut own = 0;
    for (_, wire) in sheet.split_wires().0 {
        match (reader.takes(&wire.from), reader.takes(&wire.to)) {
            (Some(from), Some(to)) => {
                let mut ends = [from, to];
                ends.sort_unstable();
                *counts.entry(ends).or_default() += 1;
            }
            _ => own += 1,
        }
    }
    (counts.into_iter())
        .map(|(ends, qty)| (qty, Some(ends)))
        .chain((own > 0).then_some((own, None)))
        .map(|(qty, ends)| Jumpers { qty, ends })
        .collect()
}

/// A hole's row and column, as `W` and 12 for `W12`.
pub(crate) fn row_column(hole: &str) -> Option<(&str, u32)> {
    let at = hole.find(|c: char| c.is_ascii_digit())?;
    let (row, column) = hole.split_at(at);
    Some((row, column.parse().ok()?))
}

/// The rows of `data` that one strip runs along and `board` gives no sign. A project's older copy
/// of a breadboard has them.
fn unsigned_rails(data: &PartData, board: &BoardPart) -> Vec<String> {
    let rows: BTreeSet<&str> = (data.strips.iter())
        .filter_map(|strip| {
            let mut rows = strip
                .iter()
                .map(|hole| row_column(hole).map(|(row, _)| row));
            let row = rows.next()??;
            (strip.len() > 1 && rows.all(|other| other == Some(row))).then_some(row)
        })
        .filter(|row| !board.rails.contains_key(*row))
        .collect();
    rows.into_iter().map(str::to_string).collect()
}

/// `v` turned by a layout's `rotate`: about X, then Y, then Z.
fn turned(v: [f64; 3], rotate: [f64; 3]) -> [f64; 3] {
    let [(sx, cx), (sy, cy), (sz, cz)] = rotate.map(|d| libm::sincos(d.to_radians()));
    let [x, y, z] = v;
    let (y, z) = (y * cx - z * sx, y * sx + z * cx);
    let (x, z) = (x * cy + z * sy, z * cy - x * sy);
    [x * cz - y * sz, x * sz + y * cz, z]
}

/// A board's rail row: its sign, and whether it lies by the board's first row.
struct RailRow {
    sign: String,
    bottom: bool,
}

struct BoardPart {
    placement: Option<Placement>,
    rails: BTreeMap<String, RailRow>,
    /// The way columns count, and the way from row a, in the board's own frame.
    along: Option<[[f64; 3]; 2]>,
    /// Its last column and its last row that is no rail.
    last: (u32, String),
}

struct Reader<'a> {
    netlist: &'a Netlist,
    trees: &'a BTreeMap<String, Node>,
    sheet: &'a Sheet,
    boards: BTreeMap<&'a str, BoardPart>,
}

/// The least columns of a full-size breadboard. A half-size one has 30.
const FULL_SIZE: u32 = 55;

impl<'a> Reader<'a> {
    fn new(
        netlist: &'a Netlist,
        trees: &'a BTreeMap<String, Node>,
        sheet: &'a Sheet,
    ) -> Reader<'a> {
        let boards = (netlist.view.instances.iter())
            .filter_map(|instance| {
                let data = netlist.view.parts.get(&instance.part)?;
                (!data.strips.is_empty())
                    .then(|| (instance.name.as_str(), board_part(instance, data, trees)))
            })
            .collect();
        Reader {
            netlist,
            trees,
            sheet,
            boards,
        }
    }

    fn facts(&self) -> Facts {
        let shops = |part: &str| -> Vec<Shop> {
            let row = self.sheet.parts.iter().find(|row| row.part == part);
            row.map(|row| row.buy.clone()).unwrap_or_default()
        };
        let boards = (self.netlist.view.instances.iter())
            .filter_map(|instance| {
                let board = self.boards.get(instance.name.as_str())?;
                Some(Board {
                    r#ref: instance.name.clone(),
                    part: instance.part.clone(),
                    title: self.title(&instance.part),
                    turn: board.placement.map_or(0.0, |p| p.rotate[2]),
                    joined: self.data(instance).map(joined).unwrap_or_default(),
                    rails: self.rails(instance, board),
                    rails_without_sign: (self.data(instance))
                        .map(|data| unsigned_rails(data, board))
                        .unwrap_or_default(),
                    buy: shops(&instance.part),
                })
            })
            .collect();
        let parts = (self.sheet.parts.iter())
            .filter(|row| {
                !row.refs
                    .iter()
                    .any(|r| self.boards.contains_key(r.as_str()))
            })
            .map(|row| self.row(row))
            .collect();
        let (wires, touching) = self.wires();
        let net = |net: &String| Net {
            net: net.clone(),
            pins: self.pins_on(net),
        };
        Facts {
            boards,
            parts,
            wires,
            touching,
            supplies: self.supplies(),
            ground: net(&self.sheet.ground),
            own_grounds: self.sheet.own_grounds.iter().map(net).collect(),
            tabs: self.tabs(),
            programs: self.programs(),
            wired_to_nothing: self.wired_to_nothing(),
            sheet: self.sheet.clone(),
        }
    }

    fn title(&self, part: &str) -> Option<String> {
        self.trees.get(part).and_then(|tree| text(tree, "title"))
    }

    fn instance(&self, name: &str) -> Option<&'a Instance> {
        (self.netlist.view.instances.iter()).find(|instance| instance.name == name)
    }

    fn data(&self, instance: &Instance) -> Option<&'a PartData> {
        self.netlist.view.parts.get(&instance.part)
    }

    /// The net `pin` of a scene part is on.
    fn net_of(&self, part: &str, pin: &str) -> Option<&'a str> {
        self.netlist.net_of(part, pin)
    }

    /// Each pin of a scene part on `net`. A board's holes are no pins of a part.
    fn pins_on(&self, net: &str) -> Vec<String> {
        (self.netlist.view.instances.iter())
            .filter(|instance| !self.boards.contains_key(instance.name.as_str()))
            .filter_map(|instance| {
                let part = self.netlist.refs.parts.get(&instance.name)?;
                Some((instance, &part.pins))
            })
            .flat_map(|(instance, pins)| {
                (pins.keys())
                    .filter(|pin| self.net_of(&instance.name, pin) == Some(net))
                    .map(|pin| format!("{}.{pin}", instance.name))
            })
            .collect()
    }

    /// The words for a hole, and any other name unchanged. A rail reads as its side and its
    /// sign, since no board prints a letter there.
    fn say(&self, end: &str) -> String {
        let Some((name, hole)) = end.split_once('.') else {
            return end.to_string();
        };
        let Some(board) = self.boards.get(name) else {
            return end.to_string();
        };
        let of = if self.boards.len() > 1 {
            format!("{name} ")
        } else {
            String::new()
        };
        match row_column(hole).and_then(|(row, column)| Some((board.rails.get(row)?, column))) {
            Some((rail, column)) => format!("{of}{} at {column}", rail.say()),
            None => format!("{of}{hole}"),
        }
    }

    fn rails(&self, instance: &Instance, board: &BoardPart) -> Vec<Rail> {
        let name = &instance.name;
        let Some(data) = self.data(instance) else {
            return Vec::new();
        };
        let used: BTreeSet<&str> = (self.netlist.seats.iter())
            .filter(|seat| seat.board == *name)
            .map(|seat| seat.hole.as_str())
            .chain((self.sheet.wires.iter()).flat_map(|wire| {
                [&wire.from, &wire.to]
                    .into_iter()
                    .filter_map(|end| end.strip_prefix(name.as_str())?.strip_prefix('.'))
            }))
            .collect();
        let of = if self.boards.len() > 1 {
            format!("{name} ")
        } else {
            String::new()
        };
        let mut rails = Vec::new();
        for strip in &data.strips {
            let mut holes = strip.iter().filter_map(|hole| row_column(hole));
            let Some((row, first)) = holes.next() else {
                continue;
            };
            let Some(rail) = board.rails.get(row) else {
                continue;
            };
            let last = holes.map(|(_, column)| column).max().unwrap_or(first);
            let columns: Vec<u32> = (strip.iter())
                .filter(|hole| used.contains(hole.as_str()))
                .filter_map(|hole| Some(row_column(hole)?.1))
                .collect();
            let cut = (data.strips.iter())
                .filter(|other| {
                    (other.first().and_then(|hole| row_column(hole))).is_some_and(|(r, _)| r == row)
                })
                .count()
                > 1;
            let piece = if cut {
                format!(", columns {first} to {last}")
            } else {
                String::new()
            };
            let net = (strip.iter())
                .find_map(|hole| self.net_of(name, hole))
                .filter(|_| !columns.is_empty());
            let middle = f64::from(first + last) / 2.0;
            rails.push(Rail {
                say: format!("{of}{}{piece}", rail.say()),
                row: row.to_string(),
                sign: rail.sign.clone(),
                columns: [first, last],
                both_halves: !cut
                    && board.last.0 >= FULL_SIZE
                    && columns.iter().any(|c| f64::from(*c) < middle)
                    && columns.iter().any(|c| f64::from(*c) > middle),
                used: columns,
                carries: net.map(|net| self.carries(net)).unwrap_or_default(),
                pins: net.map(|net| self.pins_on(net)).unwrap_or_default(),
                net: net.map(str::to_string),
            });
        }
        rails
    }

    /// Each scene part with a regulator that feeds `net`.
    fn regulators(&self, net: &str) -> Vec<&str> {
        (self.netlist.refs.parts.iter())
            .filter(|(_, part)| {
                (part.engine.iter())
                    .filter(|engine| engine.kind == "linear_regulator")
                    .any(|engine| engine.pins.get("out").is_some_and(|out| out == net))
            })
            .map(|(path, _)| path.split('.').next().unwrap_or(path))
            .collect()
    }

    /// What `net` carries: ground, and whose when a circuit has its own, a supply's volts, or else the pin a reader knows it by. That
    /// is a regulator's that feeds it, then the pin of a board that runs a program, and of two
    /// regulators such a board's own.
    fn carries(&self, net: &str) -> String {
        let own_ground = self.sheet.own_grounds.iter().any(|own| own == net);
        if own_ground && let Some(pin) = self.pins_on(net).first() {
            return format!("the separate ground of {pin}");
        }
        if net == self.sheet.ground {
            return "ground".into();
        }
        for supply in &self.sheet.supplies {
            for feed in &supply.feeds {
                if feed.net == net && feed.into.is_none() {
                    return match supply.volts {
                        Some(volts) => format!("{volts} V from {}", feed.pin),
                        None => feed.pin.clone(),
                    };
                }
            }
        }
        let pins = self.pins_on(net);
        let programs: Vec<&str> = (self.sheet.files.iter())
            .map(|file| file.r#ref.as_str())
            .collect();
        let mut feeds = self.regulators(net);
        feeds.sort_by_key(|part| !programs.contains(part));
        (feeds.iter().chain(&programs))
            .find_map(|part| {
                let own = format!("{part}.");
                pins.iter().find(|pin| pin.starts_with(&own))
            })
            .or_else(|| pins.first())
            .cloned()
            .unwrap_or_default()
    }

    fn row(&self, row: &crate::SheetPart) -> PartRow {
        let instance = row.refs.first().and_then(|name| self.instance(name));
        let bench = (self.sheet.bench.iter()).find(|bench| bench.part == row.part);
        let notes = bench.map(|bench| {
            (bench.notes.iter())
                .map(|note| note.what.clone())
                .collect::<Vec<_>>()
        });
        let marks = instance.map(|i| self.pin_marks(i)).unwrap_or_default();
        let way_round = instance.map_or(Way::Unknown, |i| self.way(i, !marks.is_empty()));
        let values: Vec<String> = row.values.iter().filter_map(value_words).collect();
        let legs_look_alike = matches!(way_round, Way::One | Way::Reverses)
            && marks.is_empty()
            && instance.is_some_and(|i| self.faces(i).is_empty());
        // The row says it of two pins that differ, and pins that are the same need no mark.
        let unmarked = marks.is_empty() && !legs_look_alike && way_round != Way::Either;
        PartRow {
            part: row.part.clone(),
            title: row.title.clone(),
            value: (!values.is_empty()).then(|| values.join(", ")),
            bands: row.bands.clone(),
            legs_look_alike,
            way_round,
            notes: notes.unwrap_or_default(),
            notes_inside: bench.map(|b| b.inside.clone()).unwrap_or_default(),
            look: self.look(&row.part),
            buy: row.buy.clone(),
            uses: (row.refs.iter())
                .filter_map(|name| self.instance(name))
                .map(|instance| self.one_use(instance, &marks, unmarked))
                .collect(),
        }
    }

    /// The notes of `part` its file says to check on the real part.
    fn look(&self, part: &str) -> Vec<Look> {
        self.trees.get(part).map(looks).unwrap_or_default()
    }

    /// What is printed beside the socket `child` of `instance`.
    fn socket_mark(&self, instance: &Instance, child: &str) -> Option<String> {
        (self.marks(instance).iter())
            .find(|mark| text(mark, "socket").as_deref() == Some(child))
            .and_then(|mark| text(mark, "what"))
    }

    fn one_use(
        &self,
        instance: &Instance,
        marks: &BTreeMap<String, String>,
        unmarked: bool,
    ) -> Use {
        let name = &instance.name;
        let legs = self.legs(instance, marks);
        let place = (self.sheet.placed.iter())
            .find(|placed| placed.r#ref == *name)
            .map(|placed| &placed.at);
        let own = format!("{name}.");
        let touches = (self.sheet.split_wires().1.iter())
            .any(|(_, wire)| wire.from.starts_with(&own) || wire.to.starts_with(&own));
        let sits = match place {
            Some(Place::On { .. }) => Sits::Board,
            Some(Place::Mate { into }) => Sits::PlugsInto {
                into: into.clone(),
                mark: into
                    .split_once('.')
                    .and_then(|(part, socket)| self.socket_mark(self.instance(part)?, socket)),
            },
            Some(Place::Mount { on }) => Sits::Mounted { on: on.clone() },
            _ if touches => Sits::Touches,
            _ => Sits::Loose,
        };
        let pins = self
            .netlist
            .refs
            .parts
            .get(name)
            .map_or(0, |p| p.pins.len());
        let leads = self.data(instance).map(|data| &data.leads);
        // The last pin with no mark is known by the marks of the others.
        let unmarked = match marks.len() {
            0 => unmarked && pins > 1,
            marked => pins >= marked + 2,
        };
        let lead = |pin: &str| leads.and_then(|leads| leads.get(pin)?.first().copied());
        Use {
            r#ref: name.clone(),
            pins_unmarked: unmarked && matches!(sits, Sits::Loose | Sits::Touches),
            sits,
            faces: self.faces(instance),
            marks: if legs.is_empty() {
                let mut marks: Vec<PinMark> = (marks.iter())
                    .map(|(pin, mark)| PinMark {
                        pin: pin.clone(),
                        mark: mark.clone(),
                    })
                    .collect();
                marks.sort_by_key(|mark| lead(&mark.pin));
                marks
            } else {
                Vec::new()
            },
            legs,
            not_simulated: instance.not_simulated.clone(),
        }
    }

    /// Each leg of `instance` in a hole. A part of a few legs lists them in the order of its
    /// leads, and a board in the order of the holes.
    fn legs(&self, instance: &Instance, marks: &BTreeMap<String, String>) -> Vec<Leg> {
        let own = format!("{}.", instance.name);
        let leads = self.data(instance).map(|data| &data.leads);
        let mut seats: Vec<(&str, &Seat)> = (self.netlist.seats.iter())
            .filter_map(|seat| Some((seat.pin.strip_prefix(&own)?, seat)))
            .collect();
        let few = seats.len() <= 8;
        seats.sort_by_key(|(pin, seat)| {
            let lead = (leads.filter(|_| few))
                .and_then(|leads| leads.get(*pin)?.first().copied())
                .unwrap_or(0);
            let hole = row_column(&seat.hole).map(|(row, column)| (row.to_string(), column));
            (lead, hole)
        });
        (seats.into_iter())
            .map(|(pin, seat)| {
                let hole = format!("{}.{}", seat.board, seat.hole);
                Leg {
                    pin: pin.to_string(),
                    say: self.say(&hole),
                    hole,
                    mark: marks.get(pin).cloned(),
                }
            })
            .collect()
    }

    /// What tells each pin of a small part from the others by eye: the marks its file lists,
    /// and a leg its model draws longer or shorter.
    fn pin_marks(&self, instance: &Instance) -> BTreeMap<String, String> {
        let mut marks: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let Some(data) = self.data(instance) else {
            return BTreeMap::new();
        };
        let ends: BTreeMap<u64, f64> = (data.anchors.iter())
            .filter(|anchor| anchor["kind"] == "leg" && anchor["axis"][2] == -1.0)
            .filter_map(|anchor| Some((anchor["lead"].as_u64()?, anchor["at"][2].as_f64()?)))
            .collect();
        let low = ends.values().copied().fold(f64::INFINITY, f64::min);
        let high = ends.values().copied().fold(f64::NEG_INFINITY, f64::max);
        if (2..=4).contains(&ends.len()) && high - low > 1.0 {
            for (pin, leads) in &data.leads {
                let Some(end) = leads.first().and_then(|lead| ends.get(lead)) else {
                    continue;
                };
                let long = end - low < 0.1;
                if long || ends.len() == 2 {
                    let word = match (long, ends.len()) {
                        (true, 2) => "longer leg",
                        (true, _) => "longest leg",
                        _ => "shorter leg",
                    };
                    marks.entry(pin.clone()).or_default().push(word.into());
                }
            }
        }
        for mark in self.marks(instance) {
            if let (Some(what), Some(pin)) = (text(mark, "what"), text(mark, "pin")) {
                marks.entry(pin).or_default().push(what);
            }
        }
        (marks.into_iter())
            .map(|(pin, words)| (pin, words.join(", ")))
            .collect()
    }

    fn marks(&self, instance: &Instance) -> &'a [Node] {
        (self.trees.get(&instance.part))
            .and_then(|tree| tree.get("marks"))
            .and_then(Node::items)
            .unwrap_or_default()
    }

    fn way(&self, instance: &Instance, marked: bool) -> Way {
        let kinds: Vec<&str> = (self.netlist.refs.parts.get(&instance.name))
            .map(|part| part.engine.iter().map(|e| e.kind.as_str()).collect())
            .unwrap_or_default();
        if kinds == ["dc_motor"] {
            return Way::Reverses;
        }
        if marked || !self.faces(instance).is_empty() {
            return Way::One;
        }
        let pins: Vec<&str> = (self.netlist.refs.parts.get(&instance.name))
            .map(|part| part.pins.keys().map(String::as_str).collect())
            .unwrap_or_default();
        let polar = |pin: &&str| matches!(*pin, "+" | "-" | "pos" | "neg" | "anode" | "cathode");
        if pins.len() == 2 && pins.iter().all(polar) {
            return Way::One;
        }
        let legs = (self.data(instance)).map_or(0, |data| {
            (data.anchors.iter()).filter(|a| a["kind"] == "leg").count()
        });
        let same_ends = pins.len() == 2
            && matches!(
                kinds[..],
                ["resistor" | "capacitor" | "inductor" | "switch"]
            );
        if same_ends && legs <= 2 {
            return Way::Either;
        }
        if self.half_turn(instance, same_ends) {
            return Way::HalfTurn;
        }
        Way::Unknown
    }

    /// Half a turn about the middle of its legs puts a leg of the same pin where each leg was,
    /// or of the other pin when its two pins are the same, as a button's are.
    fn half_turn(&self, instance: &Instance, same_ends: bool) -> bool {
        let Some(data) = self.data(instance) else {
            return false;
        };
        let pin_of: BTreeMap<u64, &str> = (data.leads.iter())
            .flat_map(|(pin, leads)| leads.iter().map(move |lead| (*lead, pin.as_str())))
            .collect();
        let legs: Vec<(&str, f64, f64)> = (data.anchors.iter())
            .filter(|anchor| anchor["kind"] == "leg")
            .filter_map(|anchor| {
                Some((
                    *pin_of.get(&anchor["lead"].as_u64()?)?,
                    anchor["at"][0].as_f64()?,
                    anchor["at"][1].as_f64()?,
                ))
            })
            .collect();
        let many = legs.len() as f64;
        let (x, y) = legs.iter().fold((0.0, 0.0), |(x, y), leg| {
            (x + leg.1 / many, y + leg.2 / many)
        });
        let lands = |swapped: bool| {
            legs.iter().all(|(pin, lx, ly)| {
                legs.iter().any(|(other, ox, oy)| {
                    (pin == other) != swapped
                        && (ox - (2.0 * x - lx)).abs() < 0.1
                        && (oy - (2.0 * y - ly)).abs() < 0.1
                })
            })
        };
        legs.len() > 2 && (lands(false) || (same_ends && lands(true)))
    }

    /// Where each mark and each cable socket of `instance` points.
    fn faces(&self, instance: &Instance) -> Vec<Face> {
        let mut found: Vec<(String, Option<String>, [f64; 3])> = Vec::new();
        for mark in self.marks(instance) {
            let way: Option<Vec<f64>> = (mark.get("toward").and_then(Node::items))
                .map(|items| items.iter().filter_map(Node::number).collect());
            if let (Some(what), Some([x, y, z])) = (text(mark, "what"), way.as_deref()) {
                found.push((what, None, [*x, *y, *z]));
            }
        }
        for child in &instance.children {
            let mate = (self.trees.get(&child.part)).and_then(|tree| tree.get("mate"));
            let Some(mate) = mate.filter(|m| text(m, "as").as_deref() == Some("socket")) else {
                continue;
            };
            let rotate: Vec<f64> = (mate.get("rotate").and_then(Node::items))
                .into_iter()
                .flatten()
                .filter_map(Node::number)
                .collect();
            let inner = child.placement.map_or([0.0; 3], |p| p.rotate);
            if let [x, y, z] = rotate[..] {
                let out = turned(turned([0.0, 0.0, 1.0], [x, y, z]), inner);
                let kind = text(mate, "kind").unwrap_or_default();
                let mark = self.socket_mark(instance, &child.name);
                found.push((format!("{} socket ({kind})", child.name), mark, out));
            }
        }
        (found.into_iter())
            .filter_map(|(what, mark, way)| {
                Some(Face {
                    what,
                    mark,
                    points: self.points(instance, way)?,
                })
            })
            .collect()
    }

    /// The words for `way`, a direction in the part's own frame: by the board's columns and
    /// rows for a part in its holes, else as seen from above.
    fn points(&self, instance: &Instance, way: [f64; 3]) -> Option<String> {
        let world = turned(way, instance.placement?.rotate);
        if world[2].abs() > 0.7 {
            return Some(if world[2] > 0.0 { "up" } else { "down" }.into());
        }
        let own = format!("{}.", instance.name);
        let seat = (self.netlist.seats.iter()).find(|seat| seat.pin.starts_with(&own));
        let board = seat.and_then(|seat| self.boards.get(seat.board.as_str()));
        let on = board.and_then(|board| Some((board, board.along?, board.placement?)));
        let Some((board, [columns, rows], placement)) = on else {
            let across = world[0].abs() > world[1].abs();
            return Some(
                match (across, world[0] > 0.0, world[1] > 0.0) {
                    (true, true, _) => "to the right, seen from above",
                    (true, false, _) => "to the left, seen from above",
                    (false, _, true) => "to the top, seen from above",
                    (false, _, false) => "to the bottom, seen from above",
                }
                .into(),
            );
        };
        let dot = |axis: [f64; 3]| {
            let axis = turned(axis, placement.rotate);
            (0..3).map(|i| axis[i] * world[i]).sum::<f64>()
        };
        let (column, row) = (dot(columns), dot(rows));
        Some(if column.abs() > row.abs() {
            let toward = if column < 0.0 { 1 } else { board.last.0 };
            format!("toward column {toward}")
        } else {
            let toward = if row < 0.0 { "a" } else { &board.last.1 };
            format!("toward row {toward}")
        })
    }

    /// The scene's jumpers, which a hand runs, and its other wires, which stand for pins that
    /// touch or copper that joins them.
    fn wires(&self) -> (Vec<FactWire>, Vec<Touch>) {
        let touch = |(index, wire): (usize, &SheetWire)| {
            let side = |at: &String, pins: &Vec<String>| WireSide {
                at: at.clone(),
                say: self.say(at),
                pins: pins.clone(),
                takes: self.takes(at),
            };
            Touch {
                id: format!("w{}", index + 1),
                from: side(&wire.from, &wire.from_pins),
                to: side(&wire.to, &wire.to_pins),
                net: wire.net.clone(),
                carries: (wire.net.as_deref().map(|net| self.carries(net))).unwrap_or_default(),
            }
        };
        let (jumpers, touching) = self.sheet.split_wires();
        let wires = (jumpers.into_iter().enumerate())
            .map(|(nth, at)| {
                let hex = (at.1.color.clone()).unwrap_or_else(|| jumper_colour(nth).into());
                let Touch {
                    id,
                    from,
                    to,
                    net,
                    carries,
                } = touch(at);
                FactWire {
                    id,
                    colour: colour_word(&hex),
                    hex,
                    from,
                    to,
                    net,
                    carries,
                }
            })
            .collect();
        (wires, touching.into_iter().map(touch).collect())
    }

    /// The end a jumper needs at `end`: a pin into a hole or a board's socket, a socket over a
    /// header pin. `None` for a part's own lead, such as a battery's.
    fn takes(&self, end: &str) -> Option<&'static str> {
        let (name, pin) = end.split_once('.')?;
        if self.boards.contains_key(name) {
            return Some("pin");
        }
        let instance = self.instance(name)?;
        let data = self.data(instance)?;
        let kind = |data: &PartData, pin: &str| -> Option<String> {
            let lead = data.leads.get(pin)?.first()?;
            (data.anchors.iter())
                .find(|anchor| anchor["lead"].as_u64() == Some(*lead))
                .and_then(|anchor| anchor["kind"].as_str().map(str::to_string))
        };
        if let Some(kind) = kind(data, pin) {
            // A part of two pins has bare leads or tabs. One of more has a header, or a
            // connector on its cable, as a servo has.
            return match kind.as_str() {
                _ if data.leads.len() <= 2 => None,
                "leg" => Some("socket"),
                "socket" => Some("pin"),
                _ => None,
            };
        }
        // A board's pin is a lead of a part inside it, such as its header.
        let (child, lead) = data.labels.get(pin)?.first()?.split_once('.')?;
        let child = instance.children.iter().find(|c| c.name == child)?;
        match kind(self.data(child)?, lead)?.as_str() {
            "socket" => Some("pin"),
            "leg" => Some("socket"),
            _ => None,
        }
    }

    fn supplies(&self) -> Vec<SupplyFact> {
        (self.sheet.supplies.iter())
            .map(|supply| SupplyFact {
                r#ref: supply.r#ref.clone(),
                part: supply.part.clone(),
                volts: supply.volts,
                rated_amps: supply.rated_amps,
                into: (self.sheet.placed.iter())
                    .find(|placed| placed.r#ref == supply.r#ref)
                    .and_then(|placed| match &placed.at {
                        Place::Mate { into } => Some(into.clone()),
                        _ => None,
                    }),
                feeds: (supply.feeds.iter())
                    .filter(|feed| !feed.pins.is_empty())
                    .map(|feed| Net {
                        net: feed.net.clone(),
                        pins: feed.pins.clone(),
                    })
                    .collect(),
            })
            .collect()
    }

    /// The metal tabs of the scene's own parts, each a lead its model ends on a tab.
    fn tabs(&self) -> Vec<Tab> {
        let mut tabs = Vec::new();
        for instance in &self.netlist.view.instances {
            let Some(data) = self.data(instance) else {
                continue;
            };
            for anchor in data.anchors.iter().filter(|a| a["node"] == "tab") {
                let lead = anchor["lead"].as_u64();
                let pin = (data.leads.iter())
                    .find(|(_, leads)| lead.is_some_and(|lead| leads.contains(&lead)));
                let Some((pin, _)) = pin else { continue };
                let net = self.net_of(&instance.name, pin);
                let own = format!("{}.{pin}", instance.name);
                tabs.push(Tab {
                    r#ref: instance.name.clone(),
                    carries: net.map(|net| self.carries(net)).unwrap_or_default(),
                    pins: net
                        .map(|net| self.pins_on(net))
                        .unwrap_or_default()
                        .into_iter()
                        .filter(|p| *p != own)
                        .collect(),
                    net: net.map(str::to_string),
                    pin: pin.clone(),
                });
            }
        }
        tabs
    }

    fn programs(&self) -> Vec<Program> {
        let mut programs: Vec<Program> = Vec::new();
        for file in &self.sheet.files {
            if let Some(program) = programs.iter_mut().find(|p| p.r#ref == file.r#ref) {
                program.files.insert(file.param.clone(), file.path.clone());
                continue;
            }
            let load = (self.instance(&file.r#ref))
                .and_then(|instance| self.trees.get(&instance.part))
                .and_then(|tree| tree.get("load"))
                .and_then(|load| {
                    Some(Load {
                        fqbn: text(load, "fqbn")?,
                        arduino_ide: text(load, "arduino_ide")?,
                        if_it_fails: text(load, "if_it_fails"),
                    })
                });
            programs.push(Program {
                r#ref: file.r#ref.clone(),
                files: BTreeMap::from([(file.param.clone(), file.path.clone())]),
                load,
            });
        }
        programs
    }

    fn wired_to_nothing(&self) -> Vec<String> {
        let mut on: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
        let parts: Vec<&str> = (self.netlist.view.instances.iter())
            .map(|instance| instance.name.as_str())
            .filter(|name| !self.boards.contains_key(name))
            .collect();
        for name in &parts {
            let pins = self.netlist.refs.parts.get(*name).map(|part| &part.pins);
            for net in pins
                .into_iter()
                .flatten()
                .filter_map(|(_, net)| net.as_ref())
            {
                on.entry(net).or_default().insert(name);
            }
        }
        // A part left out of the simulation has no nets, and its wires still count.
        let wired = |name: &str| {
            let own = format!("{name}.");
            (self.sheet.wires.iter()).any(|wire| {
                (wire.from_pins.iter().chain(&wire.to_pins)).any(|pin| pin.starts_with(&own))
            })
        };
        (parts.iter())
            .filter(|name| !on.values().any(|set| set.len() > 1 && set.contains(*name)))
            .filter(|name| !wired(name))
            .map(|name| (*name).to_string())
            .collect()
    }
}

impl RailRow {
    fn say(&self) -> String {
        let side = if self.bottom { "bottom" } else { "top" };
        format!("{side} {} rail", self.sign)
    }
}

/// The runs of rows a column of `data` joins, in the order of its strips.
fn joined(data: &PartData) -> Vec<[String; 2]> {
    let mut runs: Vec<[String; 2]> = Vec::new();
    for strip in &data.strips {
        let holes: Vec<(&str, u32)> = strip.iter().filter_map(|hole| row_column(hole)).collect();
        if let (Some(first), Some(last)) = (holes.first(), holes.last())
            && first.0 != last.0
            && first.1 == last.1
        {
            let run = [first.0.to_string(), last.0.to_string()];
            if !runs.contains(&run) {
                runs.push(run);
            }
        }
    }
    runs
}

/// The value a scene writes, in words, such as `220 ohm`.
pub(crate) fn value_words(value: &WrittenValue) -> Option<String> {
    match (value.amount, &value.unit, &value.text) {
        (Some(amount), Some(unit), _) => Some(si_amount(amount, unit)),
        (_, _, Some(text)) => Some(text.clone()),
        _ => None,
    }
}

/// A board's rails and directions, from its file and the places of its holes.
fn board_part(instance: &Instance, data: &PartData, trees: &BTreeMap<String, Node>) -> BoardPart {
    let places: BTreeMap<&str, [f64; 3]> = (data.leads.iter())
        .filter_map(|(hole, leads)| {
            let lead = leads.first()?;
            let anchor = (data.anchors.iter()).find(|a| a["lead"].as_u64() == Some(*lead))?;
            let at = |i: usize| anchor["at"][i].as_f64();
            Some((hole.as_str(), [at(0)?, at(1)?, at(2)?]))
        })
        .collect();
    let signs: BTreeMap<String, String> = (trees.get(&instance.part))
        .and_then(|tree| tree.get("holes")?.get("rails")?.props())
        .into_iter()
        .flatten()
        .filter_map(|rail| Some((rail.key.clone(), rail.value.str()?.to_string())))
        .collect();
    let holes = || places.keys().filter_map(|hole| row_column(hole));
    let own = || holes().filter(|(row, _)| !signs.contains_key(*row));
    let last = (
        own().map(|(_, column)| column).max().unwrap_or(1),
        (own().map(|(row, _)| row).max().unwrap_or("a")).to_string(),
    );
    let way = |from: &str, to: &str| -> Option<[f64; 3]> {
        let (a, b) = (places.get(from)?, places.get(to)?);
        let v: [f64; 3] = std::array::from_fn(|i| b[i] - a[i]);
        let long = libm::sqrt(v.iter().map(|x| x * x).sum());
        (long > 0.0).then(|| v.map(|x| x / long))
    };
    let along = way("a1", &format!("a{}", last.0))
        .zip(way("a1", &format!("{}1", last.1)))
        .map(|(columns, rows)| [columns, rows]);
    let far = |hole: [f64; 3], from: &str| {
        (places.get(from)).map_or(f64::INFINITY, |at| {
            along.map_or(0.0, |[_, rows]| {
                (0..3)
                    .map(|i| rows[i] * (hole[i] - at[i]))
                    .sum::<f64>()
                    .abs()
            })
        })
    };
    let rails = (signs.into_iter())
        .filter_map(|(row, sign)| {
            let hole = (places.iter())
                .find(|(hole, _)| row_column(hole).is_some_and(|(r, _)| r == row))?;
            let bottom = far(*hole.1, "a1") < far(*hole.1, &format!("{}1", last.1));
            Some((row, RailRow { sign, bottom }))
        })
        .collect();
    BoardPart {
        placement: instance.placement,
        rails,
        along,
        last,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_resistor_reads_its_four_and_its_five_bands() {
        let both = |ohms| [bands(ohms, 2), bands(ohms, 3)].map(Option::unwrap);
        assert_eq!(
            both(220.0),
            ["red red brown gold", "red red black black brown"]
        );
        assert_eq!(
            both(4700.0),
            ["yellow violet red gold", "yellow violet black brown brown"]
        );
        assert_eq!(bands(49_900.0, 2), None);
        assert_eq!(bands(49_900.0, 3).unwrap(), "yellow white white red brown");
        assert_eq!(bands(0.1, 2).unwrap(), "brown black silver gold");
        assert_eq!(bands(0.0, 2), None);
    }

    #[test]
    fn a_colour_reads_as_its_nearest_word() {
        let words = ["#d12b2b", "#161616", "#f4f4f4", "#00f", "teal"].map(colour_word);
        assert_eq!(words, ["red", "black", "white", "blue", "teal"]);
        let turn = (0..7).map(|i| colour_word(jumper_colour(i)));
        assert_eq!(
            turn.collect::<Vec<_>>(),
            [
                "orange", "yellow", "green", "blue", "purple", "white", "orange"
            ]
        );
    }

    #[test]
    fn a_direction_turns_about_x_then_y_then_z() {
        let v = turned([0.0, 0.0, 1.0], [0.0, -90.0, 90.0]);
        assert!(v[0].abs() < 1e-9 && (v[1] + 1.0).abs() < 1e-9 && v[2].abs() < 1e-9);
    }
}
