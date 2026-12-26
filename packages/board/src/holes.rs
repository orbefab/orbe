//! A generic hole board on the 2.54 mm grid: perfboard, where every pad is alone, or stripboard,
//! where each row is one strip of copper. Holes are named as a breadboard's are, row `a` at the
//! bottom and column 1 on the left, seen from the parts' side.

use crate::{Board, Look, P, Pad, Shape, Track};

const PITCH: f64 = 2.54;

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
    // A tick beside every fifth column and row, on both sides, to count by.
    let mut silk = Vec::new();
    for side in ["F", "B"] {
        let mut tick = |from: P, to: P| {
            silk.push(Track {
                from,
                to,
                width: 0.3,
                layer: side.into(),
                net: None,
            });
        };
        for column in (4..columns).step_by(5) {
            let x = at(column, 0)[0];
            tick([x, -h + 0.3], [x, -h + 1.1]);
            tick([x, h - 1.1], [x, h - 0.3]);
        }
        for row in (4..rows).step_by(5) {
            let y = at(0, row)[1];
            tick([-w + 0.3, y], [-w + 1.1, y]);
            tick([w - 1.1, y], [w - 0.3, y]);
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
