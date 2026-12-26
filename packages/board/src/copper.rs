//! Whether each net of a board is one piece of copper. A pad's net says what the design meant.
//! The tracks, vias and filled zones say what the board has.

use std::collections::BTreeMap;

use crate::{Board, P, Pad, far, inside, off};

/// A net whose copper falls apart, and the pads of each piece.
#[derive(Clone, Debug)]
pub struct Split {
    pub net: String,
    pub pieces: Vec<Vec<String>>,
}

enum Piece<'b> {
    Pad(&'b Pad),
    Track(&'b crate::Track),
    Via(P, f64),
    Fill(&'b crate::Fill),
}

/// Slack for numbers a file rounds, in mm.
const CLOSE: f64 = 0.01;

fn touch(a: &Piece, b: &Piece) -> bool {
    use Piece::{Fill, Pad, Track, Via};
    let steps = |t: &crate::Track| -> Vec<P> {
        let n = (far(t.from, t.to) / 0.1).ceil().max(1.0) as usize;
        let at = |k: usize| [0, 1].map(|i| t.from[i] + (t.to[i] - t.from[i]) * k as f64 / n as f64);
        (0..=n).map(at).collect()
    };
    match (a, b) {
        (Track(a), Track(b)) => {
            let reach = (a.width + b.width) / 2.0 + CLOSE;
            a.layer == b.layer
                && (off(a.from, b.from, b.to) <= reach
                    || off(a.to, b.from, b.to) <= reach
                    || off(b.from, a.from, a.to) <= reach
                    || off(b.to, a.from, a.to) <= reach)
        }
        (Pad(pad), Track(t)) => {
            let edge = pad.edge(t.width / 2.0 + CLOSE);
            pad.on(&t.layer) && steps(t).into_iter().any(|p| inside(p, &edge))
        }
        (Pad(pad), Via(at, wide)) => inside(*at, &pad.edge(wide / 2.0)),
        (Pad(a), Pad(b)) => {
            let shared = a.layers.iter().any(|l| l == "*" || b.on(l)) || b.on("*");
            let edge = b.edge(CLOSE);
            shared
                && (a.edge(0.0).into_iter().any(|p| inside(p, &edge))
                    || inside(b.at, &a.edge(CLOSE)))
        }
        (Pad(pad), Fill(fill)) => {
            let edge = pad.edge(CLOSE);
            pad.on(&fill.layer)
                && (inside(pad.at, &fill.edge)
                    || fill.edge.iter().any(|p| inside(*p, &edge))
                    || edge.iter().any(|p| inside(*p, &fill.edge)))
        }
        (Track(t), Via(at, wide)) => off(*at, t.from, t.to) <= (wide + t.width) / 2.0,
        (Track(t), Fill(fill)) => {
            t.layer == fill.layer && steps(t).into_iter().any(|p| inside(p, &fill.edge))
        }
        (Via(a, x), Via(b, y)) => far(*a, *b) <= (x + y) / 2.0,
        (Via(at, wide), Fill(fill)) => {
            inside(*at, &fill.edge) || fill.edge.iter().any(|p| far(*p, *at) <= wide / 2.0 + CLOSE)
        }
        (Fill(a), Fill(b)) => a.layer == b.layer && a.edge.iter().any(|p| inside(*p, &b.edge)),
        (a, b) => touch(b, a),
    }
}

/// Each net with pads on more than one piece of copper.
pub fn splits(board: &Board) -> Vec<Split> {
    let mut nets: BTreeMap<&str, Vec<Piece>> = BTreeMap::new();
    let pads = board.pads.iter().map(|p| (&p.net, Piece::Pad(p)));
    let tracks = board.tracks.iter().map(|t| (&t.net, Piece::Track(t)));
    let vias = board.vias.iter().map(|v| (&v.2, Piece::Via(v.0, v.1)));
    let fills = board.fills.iter().map(|f| (&f.net, Piece::Fill(f)));
    for (net, piece) in pads.chain(tracks).chain(vias).chain(fills) {
        // KiCad names the net of a pad that joins nothing `unconnected-...`.
        if let Some(net) = net.as_ref().filter(|n| !n.starts_with("unconnected-")) {
            nets.entry(net).or_default().push(piece);
        }
    }
    let mut out = Vec::new();
    for (net, pieces) in nets {
        let mut group: Vec<usize> = (0..pieces.len()).collect();
        for a in 0..pieces.len() {
            for b in a + 1..pieces.len() {
                if group[a] != group[b] && touch(&pieces[a], &pieces[b]) {
                    let (from, to) = (group[b], group[a]);
                    group
                        .iter_mut()
                        .filter(|g| **g == from)
                        .for_each(|g| *g = to);
                }
            }
        }
        let mut by: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        for (piece, group) in pieces.iter().zip(&group) {
            if let Piece::Pad(pad) = piece {
                by.entry(*group).or_default().push(pad.name.clone());
            }
        }
        if by.len() > 1 {
            out.push(Split {
                net: net.to_string(),
                pieces: by.into_values().collect(),
            });
        }
    }
    out
}
