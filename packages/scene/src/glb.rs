//! What every reader of a part's GLB checks first: that the file is a GLB, and that its one root
//! node carries only glTF's -90 degree turn about X. The viewer drops that turn and draws the
//! root's children, so a model with any other root is drawn wrong or not at all.

use serde_json::Value;

/// How far the root's turn may sit from glTF's -90 degrees about X.
const TURN_TOLERANCE: f64 = 1e-6;

/// The turn as a quaternion, and as a matrix in column order.
pub(crate) const TURN: [f64; 4] = [
    -std::f64::consts::FRAC_1_SQRT_2,
    0.0,
    0.0,
    std::f64::consts::FRAC_1_SQRT_2,
];
const TURN_MATRIX: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];

/// A GLB's JSON and its binary chunk, or why they cannot be read.
pub fn glb_chunks(bytes: &[u8]) -> Result<(Value, &[u8]), String> {
    if bytes.get(0..4) != Some(b"glTF") {
        return Err("not a GLB".into());
    }
    const ENDS_IN_JSON: &str = "the GLB ends in its JSON";
    const ENDS_IN_DATA: &str = "the GLB ends in its data";
    let json_length = u32_at(bytes, 12).ok_or("the GLB ends in its header")?;
    let json_end = usize::try_from(json_length)
        .ok()
        .and_then(|length| length.checked_add(20))
        .ok_or(ENDS_IN_JSON)?;
    let json_bytes = bytes.get(20..json_end).ok_or(ENDS_IN_JSON)?;
    let json: Value = serde_json::from_slice(json_bytes).map_err(|e| e.to_string())?;
    let bin = match u32_at(bytes, json_end) {
        Some(length) => {
            let bin_start = json_end.checked_add(8).ok_or(ENDS_IN_DATA)?;
            let bin_end = usize::try_from(length)
                .ok()
                .and_then(|length| length.checked_add(bin_start))
                .ok_or(ENDS_IN_DATA)?;
            bytes.get(bin_start..bin_end).ok_or(ENDS_IN_DATA)?
        }
        None => &[],
    };
    Ok((json, bin))
}

/// The index of the one root node in a GLB's `json`, or why the viewer cannot draw under it.
pub fn glb_root(json: &Value) -> Result<usize, String> {
    let index = |value: &Value| {
        value
            .as_u64()
            .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
    };
    let scene = &json["scenes"][index(&json["scene"]).unwrap_or(0)];
    let roots: Vec<usize> = scene["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(index)
        .collect();
    let [root] = roots[..] else {
        return Err(format!(
            "the GLB has {} root nodes, and the viewer takes one",
            roots.len()
        ));
    };
    let node = json["nodes"]
        .get(root)
        .ok_or("the GLB's root node is missing")?;
    if !only_turn(node) {
        return Err("the GLB's root must carry exactly glTF's -90 degree turn about X".into());
    }
    if node.get("mesh").is_some() {
        return Err(
            "the GLB's root node has a mesh, and the viewer draws only the root's children".into(),
        );
    }
    Ok(root)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let word = bytes.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
}

/// Whether a root node carries glTF's turn to +Y up and nothing else, as the viewer checks it.
/// A quaternion and the one with each of its signs changed are the same turn, and exporters
/// write either.
pub(crate) fn only_turn(node: &Value) -> bool {
    let near = |got: &[f64], want: &[f64]| {
        (got.iter().zip(want)).all(|(a, b)| (a - b).abs() < TURN_TOLERANCE)
    };
    if let Some(matrix) = node.get("matrix") {
        return numbers::<16>(matrix)
            .is_some_and(|m| near(&m, &TURN_MATRIX) && m[12..15] == [0.0; 3]);
    }
    let turned = (node.get("rotation").and_then(numbers::<4>))
        .is_some_and(|q| near(&q, &TURN) || near(&q.map(|part| -part), &TURN));
    let still = |key: &str, at: f64| {
        (node.get(key)).is_none_or(|value| numbers::<3>(value) == Some([at; 3]))
    };
    turned && still("translation", 0.0) && still("scale", 1.0)
}

/// `value` as a list of exactly `N` numbers.
fn numbers<const N: usize>(value: &Value) -> Option<[f64; N]> {
    let items: Vec<f64> = (value.as_array()?.iter())
        .map(Value::as_f64)
        .collect::<Option<_>>()?;
    items.try_into().ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::only_turn;

    #[test]
    fn a_root_may_write_its_turn_with_either_sign() {
        let s = std::f64::consts::FRAC_1_SQRT_2;
        assert!(only_turn(&json!({ "rotation": [-s, 0, 0, s] })));
        assert!(only_turn(&json!({ "rotation": [s, 0, 0, -s] })));
        assert!(
            !only_turn(&json!({ "rotation": [s, 0, 0, s] })),
            "+90 degrees"
        );
        assert!(!only_turn(&json!({ "rotation": [0, 0, 0, 1] })));
        assert!(!only_turn(&json!({})));
        assert!(!only_turn(
            &json!({ "rotation": [s, 0, 0, -s], "scale": [2, 2, 2] })
        ));
    }
}
