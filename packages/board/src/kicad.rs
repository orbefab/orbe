//! Reads a KiCad board file, versions 4 to 10: the outline, the footprints with their pads, the
//! tracks, vias and filled zones, and the net of each. It reads the file alone, so the
//! schematic, the libraries and the design rules stay out.

use std::collections::{BTreeMap, BTreeSet};

use crate::letters::print;
use crate::sexpr::{Item, parse};
use crate::{Board, Fill, Look, P, Pad, Print, Shape, Track, far};

/// Points a curve is drawn with, for each half turn.
const CURVE: f64 = 16.0;

fn at(item: Option<&Item>) -> Option<P> {
    match item?.numbers()[..] {
        [x, y, ..] => Some([x, y]),
        _ => None,
    }
}

/// The points of a line, arc, circle, rectangle or polygon, open unless it closes itself.
fn points(item: &Item) -> Vec<P> {
    let get = |name: &str| at(item.get(name));
    let around = |c: P, from: P, sweep: f64| -> Vec<P> {
        let r = far(c, from);
        let start = libm::atan2(from[1] - c[1], from[0] - c[0]);
        let steps = (sweep.abs() / std::f64::consts::PI * CURVE).ceil().max(1.0);
        (0..=steps as usize)
            .map(|k| start + sweep * k as f64 / steps)
            .map(|a| [c[0] + r * libm::cos(a), c[1] + r * libm::sin(a)])
            .collect()
    };
    let kind = item
        .head()
        .trim_start_matches("gr_")
        .trim_start_matches("fp_");
    let found = match kind {
        "line" | "segment" => get("start").zip(get("end")).map(|(a, b)| vec![a, b]),
        "rect" => get("start")
            .zip(get("end"))
            .map(|(a, b)| vec![a, [b[0], a[1]], b, [a[0], b[1]], a]),
        "circle" => get("center")
            .zip(get("end"))
            .map(|(c, e)| around(c, e, std::f64::consts::TAU)),
        "arc" => match (get("start"), get("mid"), get("end")) {
            (Some(a), Some(m), Some(b)) => middle(a, m, b).map(|c| {
                let angle = |p: P| libm::atan2(p[1] - c[1], p[0] - c[0]);
                let turn = |from: f64, to: f64| (to - from).rem_euclid(std::f64::consts::TAU);
                let sweep = turn(angle(a), angle(b));
                let passes = turn(angle(a), angle(m)) <= sweep;
                around(
                    c,
                    a,
                    if passes {
                        sweep
                    } else {
                        sweep - std::f64::consts::TAU
                    },
                )
            }),
            // Before version 6 `start` is the middle, and `angle` the sweep.
            (Some(c), None, Some(from)) => {
                let sweep = item.get("angle").and_then(|a| a.numbers().first().copied());
                sweep.map(|sweep| around(c, from, sweep.to_radians()))
            }
            _ => None,
        },
        "poly" | "polygon" | "filled_polygon" => item
            .get("pts")
            .map(|pts| pts.all("xy").filter_map(|xy| at(Some(xy))).collect()),
        _ => None,
    };
    found.unwrap_or_default()
}

/// The middle of the circle through three points.
fn middle(a: P, b: P, c: P) -> Option<P> {
    let d = 2.0 * (a[0] * (b[1] - c[1]) + b[0] * (c[1] - a[1]) + c[0] * (a[1] - b[1]));
    if d.abs() < 1e-9 {
        return None;
    }
    let [sa, sb, sc] = [a, b, c].map(|p| p[0] * p[0] + p[1] * p[1]);
    Some([
        (sa * (b[1] - c[1]) + sb * (c[1] - a[1]) + sc * (a[1] - b[1])) / d,
        (sa * (c[0] - b[0]) + sb * (a[0] - c[0]) + sc * (b[0] - a[0])) / d,
    ])
}

/// The largest closed loop the pieces join into.
fn outline(mut pieces: Vec<Vec<P>>) -> Vec<P> {
    const MEETS: f64 = 0.05;
    let size = |edge: &[P]| -> f64 {
        let next = |k: usize| edge[(k + 1) % edge.len()];
        let area = |(k, p): (usize, &P)| p[0] * next(k)[1] - next(k)[0] * p[1];
        edge.iter().enumerate().map(area).sum::<f64>() / 2.0
    };
    let mut best: Vec<P> = Vec::new();
    while let Some(mut run) = pieces.pop() {
        while far(run[0], run[run.len() - 1]) > MEETS {
            let end = run[run.len() - 1];
            let near = |p: &Vec<P>| far(p[0], end).min(far(p[p.len() - 1], end));
            let next =
                (0..pieces.len()).min_by(|&a, &b| near(&pieces[a]).total_cmp(&near(&pieces[b])));
            let Some(next) = next.filter(|&k| near(&pieces[k]) <= MEETS) else {
                break;
            };
            let mut piece = pieces.swap_remove(next);
            if far(piece[0], end) > MEETS {
                piece.reverse();
            }
            run.extend(piece.into_iter().skip(1));
        }
        if far(run[0], run[run.len() - 1]) <= MEETS {
            run.pop();
            if run.len() > 2 && size(&run).abs() > size(&best).abs() {
                best = run;
            }
        }
    }
    if !best.is_empty() && size(&best) > 0.0 {
        best.reverse(); // KiCad's y runs down, so this is counterclockwise once turned up.
    }
    best
}

/// `text` as a name a scene can write: letters, digits and single underscores.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_ascii_alphanumeric() { c } else { '_' };
        if c != '_' || !(out.is_empty() || out.ends_with('_')) {
            out.push(c);
        }
    }
    let out = out.trim_end_matches('_');
    match out.chars().next() {
        Some(c) if c.is_ascii_alphabetic() => out.to_string(),
        _ => format!("X{out}"),
    }
}

/// The net of a pad, a track or a zone. A pad and version 10 give its name, the rest its number.
fn net_of(item: &Item, names: &BTreeMap<&str, &str>) -> Option<String> {
    let net = item.get("net")?;
    let name = match (net.text(0), net.text(1)) {
        (_, Some(name)) => name,
        (Some(one), None) => names.get(one).copied().unwrap_or(one),
        _ => return None,
    };
    (!name.is_empty()).then(|| name.to_string())
}

pub fn read(text: &str, title: &str) -> Result<Board, String> {
    let root = parse(text)?;
    if root.head() != "kicad_pcb" {
        return Err("this is no KiCad board file; name the .kicad_pcb".into());
    }
    let names: BTreeMap<&str, &str> = root
        .all("net")
        .filter_map(|net| Some((net.text(0)?, net.text(1)?)))
        .collect();
    let layer = |item: &Item| {
        item.get("layer")
            .and_then(|l| l.text(0))
            .unwrap_or("")
            .to_string()
    };
    let number = |item: &Item, name: &str| item.get(name)?.numbers().first().copied();
    let width = |item: &Item| {
        number(item, "width")
            .or_else(|| number(item.get("stroke")?, "width"))
            .unwrap_or(0.12)
    };
    let (mut pads, mut prints, mut drills, mut silk) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut edges: Vec<Vec<P>> = (root.items().iter())
        .filter(|item| item.head().starts_with("gr_") && layer(item) == "Edge.Cuts")
        .map(points)
        .filter(|run| run.len() > 1)
        .collect();
    let mut letters: Vec<(P, Track)> = Vec::new();
    let mut used: BTreeSet<String> = BTreeSet::new();
    for item in root
        .items()
        .iter()
        .filter(|i| matches!(i.head(), "footprint" | "module"))
    {
        let place = item.get("at").map(Item::numbers).unwrap_or_default();
        let (origin, angle) = match place[..] {
            [x, y] => ([x, y], 0.0),
            [x, y, a, ..] => ([x, y], a),
            _ => continue,
        };
        let (s, c) = libm::sincos(f64::to_radians(angle));
        let put = |p: P| {
            [
                origin[0] + p[0] * c + p[1] * s,
                origin[1] - p[0] * s + p[1] * c,
            ]
        };
        let text = |old: &str, new: &str| {
            let property = item.all("property").find(|p| p.text(0) == Some(new));
            let text = item.all("fp_text").find(|t| t.text(0) == Some(old));
            property
                .or(text)
                .and_then(|t| t.text(1))
                .unwrap_or("")
                .to_string()
        };
        let reference = text("reference", "Reference");
        let base = plain(&reference);
        let mut name = base.clone();
        let mut again = 2;
        while !used.insert(name.clone()) {
            name = format!("{base}n{again}");
            again += 1;
        }
        let under = layer(item) == "B.Cu";
        for line in item.items().iter().filter(|i| i.head().starts_with("fp_")) {
            let on = layer(line);
            let run: Vec<P> = points(line).into_iter().map(put).collect();
            if on == "Edge.Cuts" && run.len() > 1 {
                edges.push(run);
            } else if let Some(side) = on.strip_suffix(".SilkS") {
                silk.extend(run.windows(2).map(|p| Track {
                    from: p[0],
                    to: p[1],
                    width: width(line),
                    layer: side.into(),
                    net: None,
                }));
            }
        }
        let printed = (item.all("property"))
            .filter(|t| t.text(0) == Some("Reference"))
            .chain(
                item.all("fp_text")
                    .filter(|t| t.text(0) == Some("reference")),
            );
        for text in printed {
            let hidden =
                text.get("hide").is_some() || text.items().iter().any(|i| i.word() == Some("hide"));
            let on = layer(text);
            let (Some(side), Some(place), false) =
                (on.strip_suffix(".SilkS"), at(text.get("at")), hidden)
            else {
                continue;
            };
            let turn = text
                .get("at")
                .and_then(|a| a.numbers().get(2).copied())
                .unwrap_or(0.0);
            // KiCad keeps a text upright, so a half turn reads as none.
            let turn = if (90.5..270.5).contains(&turn.rem_euclid(360.0)) {
                turn - 180.0
            } else {
                turn
            };
            let size = (text.get("effects").and_then(|e| e.get("font")))
                .and_then(|f| f.get("size"))
                .and_then(|s| s.numbers().first().copied())
                .unwrap_or(1.0);
            letters.extend(
                print(&reference, put(place), size, turn, side)
                    .into_iter()
                    .map(|t| (put(place), t)),
            );
        }
        for pad in item.all("pad") {
            let Some(at) = at(pad.get("at")) else {
                continue;
            };
            let turned = pad
                .get("at")
                .and_then(|at| at.numbers().get(2).copied())
                .unwrap_or(0.0);
            let size = match pad.get("size").map(Item::numbers).unwrap_or_default()[..] {
                [w, h, ..] => [w, h],
                _ => continue,
            };
            let drill = pad
                .get("drill")
                .and_then(|d| d.numbers().into_iter().reduce(f64::min));
            let number = pad.text(0).unwrap_or("");
            if number.is_empty() || pad.text(1) == Some("np_thru_hole") {
                drills.extend(drill.map(|d| (put(at), d)));
                continue;
            }
            let layers: Vec<String> = (pad.get("layers").into_iter())
                .flat_map(|l| l.items().iter().skip(1).filter_map(Item::word))
                .filter_map(|l| {
                    l.strip_suffix(".Cu").map(|on| {
                        if on.contains(['*', '&']) {
                            "*".into()
                        } else {
                            l.to_string()
                        }
                    })
                })
                .collect();
            if layers.is_empty() {
                continue; // Only paste or mask, as under a chip's middle.
            }
            pads.push(Pad {
                print: Some(prints.len()),
                name: format!(
                    "{name}_{}",
                    plain(&format!("N{number}")).trim_start_matches('N')
                ),
                at: put(at),
                size,
                angle: turned,
                shape: match pad.text(2) {
                    Some("circle" | "oval") => Shape::Round,
                    _ => Shape::Rect,
                },
                drill,
                layers,
                net: net_of(pad, &names),
                function: pad
                    .get("pinfunction")
                    .and_then(|f| f.text(0))
                    .map(str::to_string),
            });
        }
        prints.push(Print {
            reference,
            name,
            value: text("value", "Value"),
            shape: item
                .text(0)
                .unwrap_or("")
                .rsplit(':')
                .next()
                .unwrap_or("")
                .to_string(),
            under,
        });
    }
    let mut tracks = Vec::new();
    for item in root
        .items()
        .iter()
        .filter(|i| matches!(i.head(), "segment" | "arc"))
    {
        let run = points(item);
        tracks.extend(run.windows(2).map(|p| Track {
            from: p[0],
            to: p[1],
            width: width(item),
            layer: layer(item),
            net: net_of(item, &names),
        }));
    }
    let mut vias: Vec<(P, f64, Option<String>)> = (root.all("via"))
        .filter_map(|via| {
            Some((
                at(via.get("at"))?,
                *via.get("size")?.numbers().first()?,
                net_of(via, &names),
            ))
        })
        .collect();
    let mut fills = Vec::new();
    for zone in root.all("zone") {
        let named = zone
            .get("net_name")
            .and_then(|n| n.text(0))
            .filter(|n| !n.is_empty());
        let net = named.map(str::to_string).or_else(|| net_of(zone, &names));
        for fill in zone.all("filled_polygon") {
            let own = layer(fill);
            fills.push(Fill {
                edge: points(fill),
                layer: if own.is_empty() { layer(zone) } else { own },
                net: net.clone(),
            });
        }
    }
    let mut edge = outline(edges);
    if edge.is_empty() {
        return Err("the board has no closed outline on Edge.Cuts".into());
    }
    if pads.is_empty() {
        return Err("the board has no pads".into());
    }
    // From the page's frame to the board's: about its middle, y up.
    let span = |k: usize| {
        let v = || edge.iter().map(move |p| p[k]);
        (v().fold(f64::MAX, f64::min) + v().fold(f64::MIN, f64::max)) / 2.0
    };
    let (cx, cy) = (span(0), span(1));
    let up = |p: &mut P| *p = [p[0] - cx, cy - p[1]];
    edge.iter_mut().for_each(up);
    pads.iter_mut().for_each(|pad| up(&mut pad.at));
    tracks.iter_mut().chain(&mut silk).for_each(|t| {
        up(&mut t.from);
        up(&mut t.to);
    });
    // A letter is drawn upright about its own place, in a frame whose y already runs up.
    silk.extend(letters.into_iter().map(|(place, mut t)| {
        let mut to = place;
        up(&mut to);
        for p in [&mut t.from, &mut t.to] {
            *p = [p[0] - place[0] + to[0], p[1] - place[1] + to[1]];
        }
        t
    }));
    vias.iter_mut().for_each(|via| up(&mut via.0));
    fills.iter_mut().flat_map(|f| &mut f.edge).for_each(up);
    drills.iter_mut().for_each(|drill| up(&mut drill.0));
    let mut nets: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for pad in &pads {
        if let Some(net) = &pad.net {
            let on = nets.entry(net).or_default();
            if !on.contains(&pad.name) {
                on.push(pad.name.clone());
            }
        }
    }
    let thickness = root
        .get("general")
        .and_then(|g| number(g, "thickness"))
        .unwrap_or(1.6);
    Ok(Board {
        title: title.to_string(),
        from: format!(
            "{title}, a circuit board read from its KiCad file: {} footprints.",
            prints.len()
        ),
        outline: edge,
        thickness,
        strips: nets.into_values().filter(|pads| pads.len() > 1).collect(),
        pads,
        tracks,
        vias,
        fills,
        silk,
        drills,
        prints,
        look: Look {
            body: "#1f5c3a",
            copper: "#58a86c",
        },
    })
}
