//! Letters as single strokes, for what is printed on a board: a line costs two triangles and stays
//! sharp at any size.

use crate::{P, Track};

/// Each letter on a grid 4 wide and 6 high, as runs of points: `03 43|21 25` is two strokes.
fn runs(letter: char) -> &'static str {
    match letter.to_ascii_uppercase() {
        'A' => "00 04 26 44 40|02 42",
        'B' => "00 06 36 45 44 33 42 41 30 00|03 33",
        'C' => "45 36 16 05 01 10 30 41",
        'D' => "00 06 36 45 41 30 00",
        'E' => "46 06 00 40|03 33",
        'F' => "46 06 00|03 33",
        'G' => "45 36 16 05 01 10 30 41 43 23",
        'H' => "00 06|40 46|03 43",
        'I' => "20 26|10 30|16 36",
        'J' => "46 41 30 10 01",
        'K' => "00 06|46 02|13 40",
        'L' => "06 00 40",
        'M' => "00 06 23 46 40",
        'N' => "00 06 40 46",
        'O' | '0' => "10 01 05 16 36 45 41 30 10",
        'P' => "00 06 36 45 44 33 03",
        'Q' => "10 01 05 16 36 45 41 30 10|22 40",
        'R' => "00 06 36 45 44 33 03|23 40",
        'S' => "45 36 16 05 04 13 33 42 41 30 10 01",
        'T' => "20 26|06 46",
        'U' => "06 01 10 30 41 46",
        'V' => "06 20 46",
        'W' => "06 10 23 30 46",
        'X' => "00 46|06 40",
        'Y' => "06 23 46|23 20",
        'Z' => "06 46 00 40",
        '1' => "15 26 20",
        '2' => "05 16 36 45 44 00 40",
        '3' => "06 46 24 42 41 30 10 01",
        '4' => "30 36 02 42",
        '5' => "46 06 03 33 42 41 30 00",
        '6' => "36 16 05 01 10 30 41 42 33 03",
        '7' => "06 46 10",
        '8' => "13 04 05 16 36 45 44 33 13 02 01 10 30 41 42 33",
        '9' => "10 30 41 45 36 16 05 04 13 43",
        '-' => "13 33",
        '+' => "03 43|21 25",
        '_' => "00 40",
        '/' => "00 46",
        _ => "",
    }
}

/// `word` printed `size` tall about `at`, turned `angle` degrees counterclockwise, on side `F` or
/// `B`, where it reads from below.
pub fn print(word: &str, at: P, size: f64, angle: f64, side: &str) -> Vec<Track> {
    let unit = size / 6.0;
    let wide = word.chars().count() as f64 * 5.4 - 1.4;
    let (s, c) = libm::sincos(angle.to_radians());
    let flip = if side == "B" { -1.0 } else { 1.0 };
    let mut out = Vec::new();
    for (k, letter) in word.chars().enumerate() {
        let left = k as f64 * 5.4 - wide / 2.0;
        for run in runs(letter).split('|') {
            let points: Vec<P> = (run.split(' '))
                .filter(|p| p.len() == 2)
                .map(|p| {
                    let on = |k: usize| f64::from(p.as_bytes()[k] - b'0');
                    let (x, y) = ((left + on(0)) * unit * flip, (on(1) - 3.0) * unit);
                    [at[0] + x * c - y * s, at[1] + x * s + y * c]
                })
                .collect();
            out.extend(points.windows(2).map(|p| Track {
                from: p[0],
                to: p[1],
                width: size * 0.15,
                layer: side.into(),
                net: None,
            }));
        }
    }
    out
}
