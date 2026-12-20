//! The wiring allowance: the capacitance a scene's wires and breadboard strips add to a net,
//! which the engine's edge check counts on top of its parts' pins. It never enters the solver.
//!
//! A wire adds its kind's allowance per meter of its length, times its kind's slack for the
//! way a real wire runs longer than the straight path. A breadboard strip adds its board's
//! allowance once for each strip a net reaches. The values are estimates, since no sheet in
//! the catalog gives them. Each says what it rests on, and `orbe part` and the site's wire
//! card show them.

use serde::Serialize;

/// One wire kind's allowance.
#[derive(Clone, Copy, Debug, Serialize)]
pub struct WireAllowance {
    /// The kind a scene wire's hint names.
    pub kind: &'static str,
    /// Farad per meter of wire.
    pub per_meter: f64,
    /// How much longer than its length a real wire of this kind runs, as a factor.
    pub slack: f64,
    /// Meter, the length a wire of this kind counts when its hint gives none.
    pub default_length: f64,
    /// What the numbers rest on.
    pub basis: &'static str,
}

/// The allowance of each wire kind, in the order the hint lists them.
pub const WIRE_ALLOWANCES: [WireAllowance; 3] = [
    WireAllowance {
        kind: "jumper",
        per_meter: 100e-12,
        slack: 1.5,
        default_length: 0.10,
        basis: "Estimate. A lone hookup wire over a bench holds a few tenths of a pF per cm, and one bundled beside others or a ground wire nearer 1 pF per cm. orbe takes 1 pF per cm, times 1.5 for a wire that runs longer than its ends are apart, and 10 cm for a jumper whose hint gives no length.",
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
];

impl WireAllowance {
    /// What a wire of this kind adds, in words, such as "1 pF per cm, times 1.5 for slack, and
    /// 10 cm when the wire gives no length".
    pub fn text(&self) -> String {
        if self.per_meter == 0.0 {
            return "nothing".to_string();
        }
        let per_cm = self.per_meter * 1e-2 * 1e12;
        let mut text = format!("{} pF per cm", trim(per_cm));
        if self.slack != 1.0 {
            text += &format!(", times {} for slack", trim(self.slack));
        }
        if self.default_length > 0.0 {
            text += &format!(
                ", and {} cm when the wire gives no length",
                trim(self.default_length * 100.0)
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

/// Farad a wire of `kind` adds, `length` meters long or its kind's default length.
pub(crate) fn wire_farads(kind: &str, length: Option<f64>) -> f64 {
    let allowance = wire_allowance(kind);
    allowance.per_meter * allowance.slack * length.unwrap_or(allowance.default_length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_jumper_counts_its_length_with_slack() {
        let farads = wire_farads("jumper", Some(0.6));
        assert!((farads - 90e-12).abs() < 1e-18, "{farads}");
        let farads = wire_farads("jumper", None);
        assert!((farads - 15e-12).abs() < 1e-18, "{farads}");
        assert_eq!(wire_farads("contact", Some(1.0)), 0.0);
        assert_eq!(wire_farads("trace", None), 0.0);
    }

    #[test]
    fn each_kind_says_its_allowance_in_words() {
        let texts: Vec<String> = WIRE_ALLOWANCES.iter().map(WireAllowance::text).collect();
        assert_eq!(
            texts,
            [
                "1 pF per cm, times 1.5 for slack, and 10 cm when the wire gives no length",
                "nothing",
                "nothing",
            ]
        );
    }
}
