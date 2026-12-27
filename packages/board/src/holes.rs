//! A generic hole board on the 2.54 mm grid: perfboard, where every pad is alone, or stripboard,
//! where each row is one strip of copper. Holes are named as a breadboard's are, row `a` at the
//! bottom and column 1 on the left, seen from the parts' side.

use crate::letters::print;
use crate::{Board, Look, P, Pad, Shape, Track};

const PITCH: f64 = 2.54;

/// Each side, and how far what is printed on it is turned. The letters below read upright on a board
/// turned over front to back, as the solder list says to.
const SIDES: [(&str, f64); 2] = [("F", 0.0), ("B", 180.0)];

/// A solderable breadboard, half size: the holes, names and joins of `breadboard-400`, so a scene
/// moves onto it by the board's type alone.
pub fn proto() -> Board {
    const RAILS: [(&str, f64); 4] = [("W", -24.13), ("X", -21.59), ("Y", 21.59), ("Z", 24.13)];
    let column = |n: usize| (n as f64 - 15.5) * PITCH;
    let mut pads = Vec::new();
    let mut strips = Vec::new();
    let mut tracks = Vec::new();
    let mut silk = Vec::new();
    let mut strip = |holes: Vec<(String, P)>| {
        let (from, to) = (holes[0].1, holes[holes.len() - 1].1);
        tracks.push(Track {
            from,
            to,
            width: 1.2,
            layer: "B.Cu".into(),
            net: None,
        });
        strips.push(holes.iter().map(|h| h.0.clone()).collect());
        pads.extend(holes.into_iter().map(|(name, at)| Pad {
            print: None,
            name,
            at,
            size: [1.9, 1.9],
            angle: 0.0,
            shape: Shape::Round,
            drill: Some(1.0),
            layers: vec!["B.Cu".into()],
            net: None,
            function: None,
        }));
    };
    for (letters, start) in [("abcde", -13.97), ("fghij", 3.81)] {
        for n in 1..=30 {
            let hole =
                |(k, c): (usize, char)| (format!("{c}{n}"), [column(n), start + k as f64 * PITCH]);
            strip(letters.chars().enumerate().map(hole).collect());
        }
    }
    for (name, y) in RAILS {
        let holes = (1..=29).filter(|n| n % 6 != 0);
        strip(
            holes
                .map(|n| (format!("{name}{n}"), [column(n), y]))
                .collect(),
        );
    }
    for (side, turned) in SIDES {
        for n in (5..=30).step_by(5) {
            for y in [-16.4, 16.4] {
                silk.extend(print(&n.to_string(), [column(n), y], 1.0, turned, side));
            }
        }
        for (letters, start) in [("abcde", -13.97), ("fghij", 3.81)] {
            for (k, c) in letters.chars().enumerate() {
                for x in [-39.0, 39.0] {
                    silk.extend(print(
                        &c.to_string(),
                        [x, start + k as f64 * PITCH],
                        1.0,
                        turned,
                        side,
                    ));
                }
            }
        }
    }
    let (w, h) = (40.6, 27.0);
    Board {
        title: "Solderable breadboard, 30 columns".into(),
        from: "A half-size solderable breadboard with the holes and joins of `breadboard-400`: columns 1 to 30 of two 5-hole strips, and four rails.".into(),
        outline: vec![[-w, -h], [w, -h], [w, h], [-w, h]],
        thickness: 1.6,
        pads,
        tracks,
        vias: Vec::new(),
        fills: Vec::new(),
        silk,
        drills: Vec::new(),
        prints: Vec::new(),
        strips,
        look: Look { body: "#1f4f3a", copper: "#c9a23a" },
    }
}

pub fn board(columns: usize, rows: usize, strips: bool) -> Result<Board, String> {
    if !(2..=26).contains(&rows) || !(2..=99).contains(&columns) {
        return Err("a hole board has 2 to 99 columns and 2 to 26 rows, as 30x20".into());
    }
    let middle = |n: usize| (n as f64 - 1.0) / 2.0;
    let at = |column: usize, row: usize| -> P {
        [
            (column as f64 - middle(columns)) * PITCH,
            (row as f64 - middle(rows)) * PITCH,
        ]
    };
    let name = |column: usize, row: usize| format!("{}{}", (b'a' + row as u8) as char, column + 1);
    let mut pads = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            pads.push(Pad {
                print: None,
                name: name(column, row),
                at: at(column, row),
                size: [1.9, 1.9],
                angle: 0.0,
                shape: Shape::Round,
                drill: Some(1.0),
                layers: vec!["B.Cu".into()],
                net: None,
                function: None,
            });
        }
    }
    let half = PITCH * 0.45;
    let run = |row: usize| Track {
        from: [at(0, row)[0] - half, at(0, row)[1]],
        to: [at(columns - 1, row)[0] + half, at(0, row)[1]],
        width: 2.0,
        layer: "B.Cu".into(),
        net: None,
    };
    let (w, h) = (
        (columns as f64 + 1.0) * PITCH / 2.0,
        (rows as f64 + 1.0) * PITCH / 2.0,
    );
    let mut silk = Vec::new();
    // Each fifth column's number and each row's letter, as a scene names the holes.
    for (side, turned) in SIDES {
        for column in (4..columns).step_by(5) {
            for y in [-h + 0.75, h - 0.75] {
                let x = at(column, 0)[0];
                silk.extend(print(&(column + 1).to_string(), [x, y], 1.0, turned, side));
            }
        }
        for row in 0..rows {
            let letter = char::from(b'a' + row as u8).to_string();
            for x in [-w + 0.75, w - 0.75] {
                silk.extend(print(&letter, [x, at(0, row)[1]], 1.0, turned, side));
            }
        }
    }
    let kind = if strips { "Stripboard" } else { "Perfboard" };
    Ok(Board {
        title: format!("{kind}, {columns} by {rows} holes"),
        from: if strips {
            format!(
                "{kind} on 2.54 mm: rows a to {} are copper strips along columns 1 to {columns}. A scene cuts a strip with `cuts`.",
                name(0, rows - 1).trim_end_matches('1')
            )
        } else {
            format!(
                "{kind} on 2.54 mm: rows a to {} by columns 1 to {columns}, each hole with a pad of its own on the underside.",
                name(0, rows - 1).trim_end_matches('1')
            )
        },
        outline: vec![[-w, -h], [w, -h], [w, h], [-w, h]],
        thickness: 1.6,
        tracks: if strips {
            (0..rows).map(run).collect()
        } else {
            Vec::new()
        },
        strips: if strips {
            (0..rows)
                .map(|row| (0..columns).map(|column| name(column, row)).collect())
                .collect()
        } else {
            Vec::new()
        },
        pads,
        vias: Vec::new(),
        fills: Vec::new(),
        silk,
        drills: Vec::new(),
        prints: Vec::new(),
        look: Look {
            body: "#b98a4b",
            copper: "#c9783a",
        },
    })
}
