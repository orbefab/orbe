//! Trial. How a scene says what moves. A layout entry mounted on another part may `turns` or
//! `slides` about the Z axis of the mount it sits on, or stand `loose` on the ground, and a
//! `gear` names the motor that turns it. A scene's `motion` turns the mechanics on: `pins` close
//! a loop and `ground` is what the pieces touch. A part's `weight` says what it weighs.
//!
//! ```jsonc
//! "layout": { "wheel": { "mount": "chassis.axle", "turns": {}, "gear": { "motor": "m1", "ratio": 48 } } },
//! "motion": { "pins": [["rod.far", "lid.lug"]], "ground": [{ "floor": 0 }] }
//! ```

use crate::diagnostic::{Code, Findings};
use crate::model::Ref;
use crate::shape::{self, Shape};
use crate::source::Span;
use crate::syntax::Node;

/// What a layout entry adds beside `mount`, or beside `at` for `loose`.
pub(crate) const PLACE: &[(&str, Shape)] = &[
    (
        "turns",
        Shape::Obj(
            "`turns`",
            &[("range", Shape::Any), ("friction", Shape::Num)],
        ),
    ),
    (
        "slides",
        Shape::Obj(
            "`slides`",
            &[("range", Shape::Any), ("friction", Shape::Num)],
        ),
    ),
    ("loose", Shape::Bool),
    (
        "gear",
        Shape::Obj("`gear`", &[("motor", Shape::Str), ("ratio", Shape::Num)]),
    ),
];

const MOTION: Shape = Shape::Obj(
    "`motion`",
    &[
        ("pins", Shape::List(&Shape::List(&Shape::Str))),
        (
            "ground",
            Shape::List(&Shape::Obj(
                "a ground",
                &[
                    ("floor", Shape::Num),
                    ("ramp", Shape::Num),
                    ("wall", Shape::Num),
                    ("x", Shape::Num),
                    ("grip", Shape::Num),
                ],
            )),
        ),
        ("engine", Shape::Word(&["own", "rapier"])),
        ("tick_us", Shape::Num),
        ("steps", Shape::Num),
    ],
);

/// A part's `weight`: `{ "g": 9 }` as weighed, or `{ "material": "pla", "fill": 0.4 }`, which
/// weighs its mesh. `wheel` is a rim that rolls about the part's Z axis.
pub(crate) const WEIGHT: Shape = Shape::Obj(
    "`weight`",
    &[
        ("g", Shape::Num),
        ("material", Shape::Str),
        ("fill", Shape::Num),
        ("source", Shape::Str),
    ],
);
pub(crate) const WHEEL: Shape =
    Shape::Obj("`wheel`", &[("radius", Shape::Num), ("at", Shape::Any)]);

/// Grams in a cubic centimetre, solid.
const MATERIALS: &[(&str, f64)] = &[
    ("pla", 1.24),
    ("petg", 1.27),
    ("abs", 1.04),
    ("acrylic", 1.18),
    ("plywood", 0.65),
    ("aluminium", 2.70),
    ("steel", 7.85),
];

/// Rubber or a print on a table. An estimate.
const GRIP: f64 = 0.6;

#[derive(Clone, Copy)]
pub(crate) enum Weight {
    Grams(f64),
    /// Grams in a cubic centimetre of the mesh.
    Dense(f64),
}

#[derive(Clone, Copy)]
pub(crate) struct Wheel {
    pub(crate) at: [f64; 3],
    pub(crate) radius: f64,
}

pub(crate) struct Motion {
    pub(crate) moves: Vec<Move>,
    pub(crate) pins: Vec<[Ref; 2]>,
    /// Each plane's normal, its offset in mm and its friction.
    pub(crate) ground: Vec<([f64; 3], f64, f64)>,
    pub(crate) engine: String,
    pub(crate) tick_us: u64,
    pub(crate) steps: u32,
}

/// A layout entry that moves on its own.
pub(crate) struct Move {
    pub(crate) name: String,
    pub(crate) span: Span,
    pub(crate) how: How,
    /// The motor and how many times it turns for one turn of this part.
    pub(crate) gear: Option<(Ref, f64)>,
}

/// Ranges are in degrees or mm, friction in N*mm or N.
#[derive(Clone, Copy)]
pub(crate) enum How {
    Turns {
        range: Option<[f64; 2]>,
        friction: f64,
    },
    Slides {
        range: Option<[f64; 2]>,
        friction: f64,
    },
    Loose,
}

pub(crate) fn decode(root: &Node, out: &mut Findings) -> Option<Motion> {
    let entries = root.get("layout").and_then(Node::props).unwrap_or_default();
    let moves: Vec<Move> = (entries.iter())
        .filter_map(|entry| moves(&entry.key, &entry.value, out))
        .collect();
    let Some(node) = root.get("motion") else {
        if let Some(first) = moves.first() {
            out.push(
                Code::Layout,
                first.span,
                format!("`{}` moves, and the scene has no `motion`", first.name),
                "add \"motion\": {} to the scene, so orbe moves its pieces".into(),
            );
        }
        return None;
    };
    shape::check(node, &MOTION, Some("motion"), out);
    let pins = list(node, "pins").iter().filter_map(|pin| {
        let ends = pin.items().unwrap_or_default();
        let [a, b] = ends else {
            say(
                out,
                pin.span,
                "a pin joins two mounts",
                "write [\"rod.far\", \"lid.lug\"]",
            );
            return None;
        };
        Some([dotted(a, out)?, dotted(b, out)?])
    });
    let pins = pins.collect();
    let ground = (list(node, "ground").iter())
        .filter_map(|plane| ground(plane, out))
        .collect();
    let whole = |key: &str, or: f64| node.get(key).and_then(Node::number).unwrap_or(or);
    // A motor's current settles in a tenth of a millisecond, and at this tick its speed stays
    // within 0.03% of a motor the circuit turns by itself. A servo's shaft takes a coarser one.
    let geared = moves.iter().any(|m| m.gear.is_some());
    let (tick, steps) = if geared { (100.0, 1.0) } else { (500.0, 2.0) };
    Some(Motion {
        moves,
        pins,
        ground,
        engine: node
            .get("engine")
            .and_then(Node::str)
            .unwrap_or("own")
            .into(),
        tick_us: whole("tick_us", tick).clamp(10.0, 10_000.0) as u64,
        steps: whole("steps", steps).clamp(1.0, 100.0) as u32,
    })
}

fn say(out: &mut Findings, span: Span, message: &str, hint: &str) {
    out.push(Code::Layout, span, message, hint.into());
}

fn list<'n>(node: &'n Node, key: &str) -> &'n [Node] {
    node.get(key).and_then(Node::items).unwrap_or_default()
}

/// A part and a name in it, such as `rod.far`.
fn dotted(node: &Node, out: &mut Findings) -> Option<Ref> {
    let text = node.str()?;
    let segs: Vec<String> = text.split('.').map(str::to_string).collect();
    if segs.len() < 2 || segs.iter().any(String::is_empty) {
        let message = format!("`{text}` does not name a part's mount");
        say(
            out,
            node.span,
            &message,
            "write the part, a dot and its mount, such as \"rod.far\"",
        );
        return None;
    }
    Some(Ref {
        text: text.into(),
        segs,
        span: node.span,
    })
}

fn ground(node: &Node, out: &mut Findings) -> Option<([f64; 3], f64, f64)> {
    let number = |key: &str| node.get(key).and_then(Node::number);
    let grip = number("grip").unwrap_or(GRIP);
    let plane = match (number("floor"), number("ramp"), number("wall")) {
        (Some(z), None, None) => ([0.0, 0.0, 1.0], z),
        // Rises along +X from the floor's height 0 at `x`.
        (None, Some(deg), None) => {
            let (s, c) = libm::sincos(deg.to_radians());
            ([-s, 0.0, c], -s * number("x").unwrap_or(0.0))
        }
        (None, None, Some(x)) => ([-1.0, 0.0, 0.0], -x),
        _ => {
            let hint = "write { \"floor\": 0 }, { \"ramp\": 12, \"x\": 300 } or { \"wall\": 800 }, in mm and degrees";
            say(out, node.span, "a ground is one floor, ramp or wall", hint);
            return None;
        }
    };
    Some((plane.0, plane.1, grip))
}

fn moves(name: &str, place: &Node, out: &mut Findings) -> Option<Move> {
    let mut found = None;
    let mut count = 0;
    for prop in place.props()? {
        let Some((key, value_shape)) = PLACE.iter().find(|(key, _)| *key == prop.key) else {
            continue;
        };
        shape::check(&prop.value, value_shape, Some(key), out);
        let value = &prop.value;
        let friction = value.get("friction").and_then(Node::number).unwrap_or(0.0);
        let range = value.get("range").and_then(|node| {
            let ends: Option<Vec<f64>> = node.items()?.iter().map(Node::number).collect();
            match ends?.as_slice() {
                &[lo, hi] if lo <= 0.0 && hi >= 0.0 => Some([lo, hi]),
                _ => {
                    let hint = "write \"range\": [-10, 80], counted from where the layout draws it";
                    say(
                        out,
                        node.span,
                        "a range runs from 0 or less to 0 or more",
                        hint,
                    );
                    None
                }
            }
        });
        let how = match *key {
            "turns" => How::Turns { range, friction },
            "slides" => How::Slides { range, friction },
            "loose" if value.bool() == Some(true) => How::Loose,
            _ => continue,
        };
        count += 1;
        found = Some((prop.key_span, how));
    }
    let gear = place.get("gear");
    let Some((span, how)) = found else {
        if let Some(gear) = gear {
            say(
                out,
                gear.span,
                "a gear turns a part that `turns`",
                "add \"turns\": {} beside `gear`",
            );
        }
        return None;
    };
    let mounted = place.get("mount").is_some();
    let wrong = match how {
        _ if count > 1 => Some((
            "moves in more than one way",
            "keep one of turns, slides and loose",
        )),
        How::Loose if mounted => Some((
            "is mounted, so it is not loose",
            "remove `mount` or `loose`",
        )),
        How::Turns { .. } | How::Slides { .. } if !mounted => Some((
            "has no axis",
            "mount it, as \"mount\": \"box.hinge\"; it moves about that mount's Z axis",
        )),
        _ => None,
    };
    if let Some((what, hint)) = wrong {
        say(out, span, &format!("`{name}` {what}"), hint);
        return None;
    }
    let gear = gear.and_then(|node| {
        let motor = node.get("motor")?;
        let segs = motor.str()?.split('.').map(str::to_string).collect();
        let name = Ref {
            text: motor.str()?.into(),
            segs,
            span: motor.span,
        };
        Some((
            name,
            node.get("ratio").and_then(Node::number).unwrap_or(1.0),
        ))
    });
    Some(Move {
        name: name.into(),
        span,
        how,
        gear,
    })
}

pub(crate) fn weight(node: &Node, out: &mut Findings) -> Option<Weight> {
    let number = |key: &str| node.get(key).and_then(Node::number);
    let material = node.get("material").and_then(Node::str);
    let found = match (number("g"), material) {
        (Some(g), None) if g > 0.0 => Some(Weight::Grams(g)),
        (None, Some(name)) => (MATERIALS.iter().find(|(m, _)| *m == name)).map(|(_, dense)| {
            Weight::Dense(dense * number("fill").unwrap_or(1.0).clamp(0.01, 1.0))
        }),
        _ => None,
    };
    if found.is_none() {
        let names: Vec<&str> = MATERIALS.iter().map(|(name, _)| *name).collect();
        let hint = format!(
            "write {{ \"g\": 9 }} as weighed, or {{ \"material\": \"pla\", \"fill\": 0.4 }}; materials are {}",
            names.join(", ")
        );
        out.push(
            Code::Syntax,
            node.span,
            "`weight` is grams above 0 or a material",
            hint,
        );
    }
    found
}

pub(crate) fn wheel(node: &Node) -> Option<Wheel> {
    let at: Option<Vec<f64>> = node
        .get("at")
        .and_then(Node::items)
        .map(|items| items.iter().filter_map(Node::number).collect());
    Some(Wheel {
        at: at.and_then(|at| at.try_into().ok()).unwrap_or([0.0; 3]),
        radius: node
            .get("radius")
            .and_then(Node::number)
            .filter(|r| *r > 0.0)?,
    })
}
