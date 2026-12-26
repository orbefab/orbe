//! A [`Board`] as the three files of an orbe part.

use std::collections::BTreeMap;
use std::fmt::Write;

use serde_json::json;

use crate::Board;

pub struct Files {
    pub part: String,
    pub anchors: String,
    pub model: Vec<u8>,
}

/// The files of `board` as a part named `id`.
pub fn files(board: &Board, id: &str) -> Files {
    // A pad with several places is one pin on several leads.
    let mut pins: BTreeMap<&str, (usize, Vec<usize>)> = BTreeMap::new();
    let mut anchors = Vec::new();
    for (k, pad) in board.pads.iter().enumerate() {
        let lead = k + 1;
        pins.entry(&pad.name)
            .or_insert((k, Vec::new()))
            .1
            .push(lead);
        let under = match pad.print {
            Some(print) => board.prints[print].under,
            None => false,
        };
        let (z, up) = if under {
            (0.0, -1.0)
        } else {
            (board.thickness, 1.0)
        };
        let mm = |v: f64| (v * 1e4).round() / 1e4;
        anchors.push(json!({ "lead": lead, "at": [mm(pad.at[0]), mm(pad.at[1]), z], "axis": [0, 0, up], "kind": "socket" }));
    }
    let mut out = String::new();
    let mut line = |text: String| {
        let _ = writeln!(out, "{text}");
    };
    line(format!("// Written by `orbe board`. {}", board.from));
    line("{".into());
    line("  \"format\": 14,".into());
    line(format!("  \"part\": {},", json!(id)));
    line("  \"version\": \"0.1.0\",".into());
    line(format!("  \"title\": {},", json!(board.title)));
    line(format!("  \"summary\": {},", json!(board.from)));
    // A board read from a file keeps its design's own licence, which the file does not say.
    if board.prints.is_empty() {
        line("  \"license\": \"MIT OR Apache-2.0\",".into());
    }
    line("  \"joins_only\": true,".into());
    line("  \"pins\": {".into());
    let row = |name: &str| -> String {
        let hole = name
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(name.len());
        name.rsplit_once('_')
            .map_or(&name[..hole], |(print, _)| print)
            .to_string()
    };
    let mut order: Vec<(&str, &(usize, Vec<usize>))> = pins.iter().map(|(n, l)| (*n, l)).collect();
    order.sort_by_key(|(_, (first, _))| *first);
    for group in order.chunk_by(|a, b| row(a.0) == row(b.0)) {
        let each = group
            .iter()
            .map(|(name, (_, leads))| format!("{}: {}", json!(name), json!(leads)));
        line(format!("    {},", each.collect::<Vec<_>>().join(", ")));
    }
    line("  },".into());
    line("  \"holes\": {".into());
    line("    \"solder\": true,".into());
    line(format!("    \"depth\": {},", board.thickness));
    let named: BTreeMap<&str, &str> = board
        .pads
        .iter()
        .filter_map(|p| Some((p.name.as_str(), p.function.as_deref()?)))
        .collect();
    if !named.is_empty() {
        line("    // What the design calls each pad.".into());
        line(format!("    \"functions\": {},", json!(named)));
    }
    line("    // Each piece of copper, by the pads it joins.".into());
    line("    \"strips\": [".into());
    for strip in &board.strips {
        line(format!("      {},", json!(strip)));
    }
    line("    ],".into());
    line("  },".into());
    line("}".into());
    Files {
        part: out,
        anchors: format!("{}\n", json!({ "anchors": anchors })),
        model: crate::mesh::glb(board),
    }
}
