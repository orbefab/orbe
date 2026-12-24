//! The colours a file gives its faces, solids and parts.

use std::collections::BTreeMap;

use crate::part21::{File, Id, Val};

/// Red, green, blue and how solid it looks, each from 0 to 1, as a screen shows them.
pub type Colour = [f64; 4];

fn arg(args: &[Val], i: usize) -> Val {
    args.get(i).copied().unwrap_or(Val::Null)
}

/// The colour of every styled record.
pub fn colours(f: &File<'_>) -> BTreeMap<Id, Colour> {
    let mut out: BTreeMap<Id, (bool, Colour)> = BTreeMap::new();
    for id in f.ids() {
        let over = f.kind(id) == "OVER_RIDING_STYLED_ITEM";
        if !over && f.kind(id) != "STYLED_ITEM" {
            continue;
        }
        let args = f.args(id);
        let Some(item) = f.id(arg(args, 2)) else {
            continue;
        };
        let Some(c) = f.ids_of(arg(args, 1)).find_map(|s| surface_colour(f, s)) else {
            continue;
        };
        match out.get(&item) {
            Some((true, _)) if !over => {}
            _ => {
                out.insert(item, (over, c));
            }
        }
    }
    out.into_iter().map(|(k, v)| (k, v.1)).collect()
}

/// The colour of the surfaces in one style assignment.
fn surface_colour(f: &File<'_>, assignment: Id) -> Option<Colour> {
    let args = f.args(assignment);
    let usage = f
        .ids_of(arg(args, 0))
        .find(|s| f.kind(*s) == "SURFACE_STYLE_USAGE")?;
    let side = f.id(arg(f.args(usage), 1))?;
    let mut colour = None;
    let mut alpha = 1.0;
    for style in f.ids_of(arg(f.args(side), 1)) {
        let args = f.args(style);
        match f.kind(style) {
            "SURFACE_STYLE_FILL_AREA" => {
                let area = f.id(arg(args, 0))?;
                colour = f
                    .ids_of(arg(f.args(area), 1))
                    .filter(|s| f.kind(*s) == "FILL_AREA_STYLE_COLOUR")
                    .find_map(|s| rgb(f, f.id(arg(f.args(s), 1))?))
                    .or(colour);
            }
            "SURFACE_STYLE_RENDERING" | "SURFACE_STYLE_RENDERING_WITH_PROPERTIES" => {
                if colour.is_none() {
                    colour = f.id(arg(args, 1)).and_then(|c| rgb(f, c));
                }
                for p in f.ids_of(arg(args, 2)) {
                    if f.kind(p) == "SURFACE_STYLE_TRANSPARENT"
                        && let Some(t) = f.num(arg(f.args(p), 0))
                    {
                        alpha = 1.0 - t.clamp(0.0, 1.0);
                    }
                }
            }
            _ => {}
        }
    }
    let [r, g, b] = colour?;
    Some([r, g, b, alpha])
}

fn rgb(f: &File<'_>, id: Id) -> Option<[f64; 3]> {
    let args = f.args(id);
    match f.kind(id) {
        "COLOUR_RGB" => {
            let n = |i| f.num(arg(args, i)).map(|n| n.clamp(0.0, 1.0));
            Some([n(1)?, n(2)?, n(3)?])
        }
        "DRAUGHTING_PRE_DEFINED_COLOUR" => match f.text(arg(args, 0)).as_str() {
            "black" => Some([0.0, 0.0, 0.0]),
            "red" => Some([1.0, 0.0, 0.0]),
            "green" => Some([0.0, 1.0, 0.0]),
            "blue" => Some([0.0, 0.0, 1.0]),
            "yellow" => Some([1.0, 1.0, 0.0]),
            "magenta" => Some([1.0, 0.0, 1.0]),
            "cyan" => Some([0.0, 1.0, 1.0]),
            "white" => Some([1.0, 1.0, 1.0]),
            _ => None,
        },
        _ => None,
    }
}
