//! What a scene says about a board that is soldered: the holes where a strip's copper is cut, and
//! the pads a bridge runs over. Both are names of holes, such as `c12`, or a run of them, such as
//! `a8 to o8`.

use crate::diagnostic::{Code, Findings};
use crate::facts::row_column;
use crate::source::Span;
use crate::syntax::Node;

/// Each hole from `a` to `b`, both included, when they share a row or a column.
pub(crate) fn run(a: &str, b: &str) -> Option<Vec<String>> {
    let ((ra, ca), (rb, cb)) = (row_column(a)?, row_column(b)?);
    if ra == rb {
        let step = |k: u32| if cb >= ca { ca + k } else { ca - k };
        let count = ca.abs_diff(cb);
        return Some((0..=count).map(|k| format!("{ra}{}", step(k))).collect());
    }
    if ca != cb || ra.len() != 1 || rb.len() != 1 {
        return None;
    }
    let (from, to) = (ra.as_bytes()[0], rb.as_bytes()[0]);
    if from.is_ascii_lowercase() != to.is_ascii_lowercase() {
        return None;
    }
    let step = |k: u8| if to >= from { from + k } else { from - k };
    let count = from.abs_diff(to);
    Some(
        (0..=count)
            .map(|k| format!("{}{ca}", step(k) as char))
            .collect(),
    )
}

/// `"cuts": ["c12", "a8 to o8"]` as single holes, each with the text that names it.
pub(crate) fn decode_cuts(node: &Node, out: &mut Findings) -> Vec<(String, Span)> {
    let mut cuts = Vec::new();
    let mut wrong = |span: Span, message: String| {
        out.push(
            Code::Layout,
            span,
            message,
            "list each hole where the copper is cut, as \"cuts\": [\"c12\", \"a8 to o8\"]".into(),
        );
    };
    let Some(items) = node.items() else {
        wrong(node.span, "`cuts` is a list of holes".into());
        return cuts;
    };
    for item in items {
        let Some(text) = item.str() else {
            wrong(item.span, "a cut is a hole's name".into());
            continue;
        };
        let holes = match text.split_once(" to ") {
            Some((a, b)) => run(a.trim(), b.trim()),
            None => Some(vec![text.to_string()]),
        };
        match holes {
            Some(holes) => cuts.extend(holes.into_iter().map(|hole| (hole, item.span))),
            None => wrong(
                item.span,
                format!("`{text}` does not run along one row or one column"),
            ),
        }
    }
    cuts
}

/// `strips` with the copper gone at each cut hole. What is left on each side is its own strip.
pub(crate) fn cut(strips: &[Vec<String>], cuts: &[(String, Span)]) -> Vec<Vec<String>> {
    let gone = |hole: &String| cuts.iter().any(|(cut, _)| cut == hole);
    (strips.iter())
        .flat_map(|strip| strip.split(gone))
        .filter(|piece| !piece.is_empty())
        .map(<[String]>::to_vec)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_goes_along_a_row_or_down_a_column_either_way() {
        assert_eq!(run("c3", "c6").unwrap(), ["c3", "c4", "c5", "c6"]);
        assert_eq!(run("d2", "b2").unwrap(), ["d2", "c2", "b2"]);
        assert_eq!(run("c3", "d4"), None);
        assert_eq!(run("a1", "J1"), None);
    }
}
