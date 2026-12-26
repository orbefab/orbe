//! The wiring allowance: the capacitance a scene's wires and breadboard strips add to a net,
//! which the engine's edge check counts on top of its parts' pins. It never enters the solver.
//!
//! A wire adds its kind's allowance per meter of the length its hint gives. A wire whose hint
//! gives none counts the straight distance between its ends in the layout, or its kind's
//! default length when an end has no place, times its kind's slack for the way a real wire runs
//! longer than its ends are apart. A breadboard strip adds its board's
//! allowance once for each strip a net reaches. The values are estimates, since no sheet in
//! the catalog gives them. Each says what it rests on, and `orbe part` and the table in
//! `docs/engine/diagnostics.md` show them.

use serde::Serialize;

/// One wire kind's allowance.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct WireAllowance {
    /// The kind a scene wire's hint names.
    pub kind: &'static str,
    /// Farad per meter of wire.
    pub per_meter: f64,
    /// How much longer than the distance between its ends a real wire of this kind runs, as a
    /// factor.
    pub slack: f64,
    /// Meter, the distance a wire of this kind counts between its ends when its hint gives no
    /// length and an end has no place in the layout.
    pub default_length: f64,
    /// What the numbers rest on.
    pub basis: &'static str,
}

/// The allowance of each wire kind, in the order the hint lists them.
pub const WIRE_ALLOWANCES: [WireAllowance; 5] = [
    WireAllowance {
        kind: "jumper",
        per_meter: 100e-12,
        slack: 1.5,
        default_length: 0.10,
        basis: "Estimate. A lone hookup wire over a bench holds a few tenths of a pF per cm, and one bundled beside others or a ground wire nearer 1 pF per cm. orbe takes 1 pF per cm of the length a wire gives. A wire that gives none counts the distance between its ends in the layout times 1.5, since a real wire runs longer than its ends are apart, or 10 cm times 1.5 when an end has no place in the layout.",
    },
    WireAllowance {
        kind: "trace",
        per_meter: 0.0,
        slack: 1.0,
        default_length: 0.0,
        basis: "orbe has no circuit board geometry yet, so a trace adds nothing. A board's own traces are part of its pins.",
    },
    WireAllowance {
        kind: "contact",
        per_meter: 0.0,
        slack: 1.0,
        default_length: 0.0,
        basis: "A lead in a hole or a header in a socket adds no wire. The breadboard strip it sits in counts on the board's own card.",
    },
    WireAllowance {
        kind: "under",
        per_meter: 100e-12,
        slack: 1.2,
        default_length: 0.05,
        basis: "Estimate. A soldered wire under a hole board is a hookup wire as a jumper is, cut closer to length.",
    },
    WireAllowance {
        kind: "bridge",
        per_meter: 0.0,
        slack: 1.0,
        default_length: 0.0,
        basis: "Solder or bare wire over neighbouring pads is a few mm long, and orbe leaves its capacitance out.",
    },
];

impl WireAllowance {
    /// What a wire of this kind adds, in words, such as "1 pF per cm of its length; with no
    /// length, its ends' distance in the layout times 1.5, or 10 cm times 1.5 when an end has no
    /// place".
    pub fn text(&self) -> String {
        if self.per_meter == 0.0 {
            return "nothing".to_string();
        }
        let per_cm = self.per_meter * 1e-2 * 1e12;
        let mut text = format!("{} pF per cm of its length", trim(per_cm));
        if self.default_length > 0.0 {
            text += &format!(
                "; with no length, its ends' distance in the layout times {}, or {} cm times {} when an end has no place",
                trim(self.slack),
                trim(self.default_length * 100.0),
                trim(self.slack)
            );
        }
        text
    }
}

/// `value` with at most three decimals and no trailing zeros.
fn trim(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The allowance of wire kind `kind`, the jumper's for a kind orbe does not know.
pub fn wire_allowance(kind: &str) -> &'static WireAllowance {
    WIRE_ALLOWANCES
        .iter()
        .find(|allowance| allowance.kind == kind)
        .unwrap_or(&WIRE_ALLOWANCES[0])
}

/// Farad a wire of `kind` adds: by the `length` it gives, or else by `apart`, meters between its
/// ends in the layout, or its kind's default length when an end has no place, times its
/// kind's slack.
pub(crate) fn wire_farads(kind: &str, length: Option<f64>, apart: Option<f64>) -> f64 {
    let allowance = wire_allowance(kind);
    match length {
        Some(length) => allowance.per_meter * length,
        None => allowance.per_meter * allowance.slack * apart.unwrap_or(allowance.default_length),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jumper_counts_its_length_or_its_ends_apart_with_slack() {
        let farads = wire_farads("jumper", Some(0.6), None);
        assert!((farads - 60e-12).abs() < 1e-18, "{farads}");
        let farads = wire_farads("jumper", None, Some(0.04));
        assert!((farads - 6e-12).abs() < 1e-18, "{farads}");
        let farads = wire_farads("jumper", None, None);
        assert!((farads - 15e-12).abs() < 1e-18, "{farads}");
        assert_eq!(wire_farads("contact", Some(1.0), None), 0.0);
        assert_eq!(wire_farads("trace", None, Some(1.0)), 0.0);
    }

    #[test]
    fn the_docs_table_has_each_kind_as_it_is() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../docs/engine/diagnostics.md"
        );
        let docs = std::fs::read_to_string(path).unwrap();
        for wire in &WIRE_ALLOWANCES {
            let row = format!("| `{}` | {} | {} |", wire.kind, wire.text(), wire.basis);
            assert!(docs.contains(&row), "{path} has no row {row}");
        }
    }
}
