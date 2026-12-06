//! A number param's unit and the value grammar: `"220"`, `"10k"`, `"10kohm"`, `"4.7 kΩ"`, `"1ms"`.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    Ohm,
    Farad,
    Henry,
    Volt,
    Ampere,
    Second,
    Hertz,
    Watt,
    Meter,
    G,
    DegPerSec,
    One,
}

impl Unit {
    pub(crate) fn parse(text: &str) -> Option<Unit> {
        Some(match text {
            "ohm" => Unit::Ohm,
            "F" => Unit::Farad,
            "H" => Unit::Henry,
            "V" => Unit::Volt,
            "A" => Unit::Ampere,
            "s" => Unit::Second,
            "Hz" => Unit::Hertz,
            "W" => Unit::Watt,
            "m" => Unit::Meter,
            "g" => Unit::G,
            "deg/s" => Unit::DegPerSec,
            "1" => Unit::One,
            _ => return None,
        })
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Unit::Ohm => "ohm",
            Unit::Farad => "F",
            Unit::Henry => "H",
            Unit::Volt => "V",
            Unit::Ampere => "A",
            Unit::Second => "s",
            Unit::Hertz => "Hz",
            Unit::Watt => "W",
            Unit::Meter => "m",
            Unit::G => "g",
            Unit::DegPerSec => "deg/s",
            Unit::One => "1",
        }
    }

    /// The oldest part format that accepts this unit.
    pub(crate) fn min_format(self) -> u32 {
        match self {
            Unit::Meter | Unit::G | Unit::DegPerSec => crate::model::LIVE_FORMAT,
            _ => 1,
        }
    }

    fn written(self) -> &'static [&'static str] {
        match self {
            Unit::Ohm => &["ohm", "ohms", "Ω"],
            Unit::Farad => &["F"],
            Unit::Henry => &["H"],
            Unit::Volt => &["V"],
            Unit::Ampere => &["A"],
            Unit::Second => &["s"],
            Unit::Hertz => &["Hz"],
            Unit::Watt => &["W"],
            Unit::Meter => &["m"],
            Unit::G => &["g"],
            Unit::DegPerSec => &["deg/s"],
            Unit::One => &[],
        }
    }

    /// An example for an error message.
    pub(crate) fn example(self) -> &'static str {
        match self {
            Unit::Ohm => "\"220\" or \"10k\"",
            Unit::Farad => "\"100n\" or \"10u\"",
            Unit::Henry => "\"10u\" or \"10uH\"",
            Unit::Volt => "\"5\" or \"3.3V\"",
            Unit::Ampere => "\"20m\" or \"1mA\"",
            Unit::Second => "\"1ms\"",
            Unit::Hertz => "\"16M\"",
            Unit::Watt => "\"0.25\"",
            Unit::Meter => "\"0.5\" or \"50cm\"",
            Unit::G => "\"1\" or \"0.5g\"",
            Unit::DegPerSec => "\"90\" or \"45deg/s\"",
            Unit::One => "3",
        }
    }
}

const PREFIXES: &[(&str, i32, u32)] = &[
    ("p", -12, 1),
    ("n", -9, 1),
    ("u", -6, 1),
    ("µ", -6, 1),
    ("μ", -6, 1),
    ("m", -3, 1),
    ("c", -2, crate::model::LIVE_FORMAT),
    ("k", 3, 1),
    ("M", 6, 1),
    ("G", 9, 1),
];

/// Whether `text` writes a quantity with the `c` (centi) SI prefix.
pub(crate) fn uses_centi_prefix(text: &str, unit: Unit) -> bool {
    let text = text.trim();
    let digits = number_prefix(text);
    if digits.is_empty() {
        return false;
    }
    let rest = text[digits.len()..].trim_start();
    if rest.is_empty() || unit.written().contains(&rest) {
        return false;
    }
    rest.strip_prefix('c')
        .is_some_and(|tail| tail.is_empty() || unit.written().contains(&tail))
}

/// The value of `text` in `unit`, with `shift` added to its decimal exponent, so a duration can
/// come back in picoseconds with no rounding from a multiplication. `format` is the declaring
/// part's `format`, which gates prefixes added in newer formats (such as `c` in format 8). A
/// non-zero number an f64 cannot hold, rounding to 0 or to infinity, is an error.
pub(crate) fn parse(text: &str, unit: Unit, shift: i32, format: u32) -> Result<f64, String> {
    let text = text.trim();
    let digits = number_prefix(text);
    if digits.is_empty() {
        return Err(format!("`{text}` does not start with a number"));
    }
    let rest = text[digits.len()..].trim_start();
    let exponent = if rest.is_empty() || unit.written().contains(&rest) {
        0
    } else {
        PREFIXES
            .iter()
            .find(|(p, _, min_format)| {
                format >= *min_format
                    && rest
                        .strip_prefix(p)
                        .is_some_and(|tail| tail.is_empty() || unit.written().contains(&tail))
            })
            .map(|(_, e, _)| *e)
            .ok_or_else(|| format!("`{rest}` is not a prefix or unit of {}", unit.as_str()))?
    };
    let (mantissa, written_exponent) = match digits.find(['e', 'E']) {
        Some(i) => (&digits[..i], &digits[i + 1..]),
        None => (digits, "0"),
    };
    // An exponent past i64 is far past what an f64 holds either way, so it is pinned to an
    // i64 edge of its sign, and the sum is in i128 so no exponent can wrap into a small one.
    let edge = if written_exponent.starts_with('-') {
        i64::MIN
    } else {
        i64::MAX
    };
    let written_exponent = written_exponent.parse::<i64>().unwrap_or(edge);
    let total = i128::from(written_exponent) + i128::from(exponent) + i128::from(shift);
    let value: f64 = format!("{mantissa}e{total}")
        .parse()
        .map_err(|_| format!("`{text}` is not a number"))?;
    let written_zero = !mantissa.bytes().any(|b| (b'1'..=b'9').contains(&b));
    if value.is_infinite() {
        Err(format!("`{text}` is too large to represent"))
    } else if value == 0.0 && !written_zero {
        Err(format!("`{text}` is too small to represent"))
    } else {
        Ok(value)
    }
}

fn number_prefix(text: &str) -> &str {
    let bytes = text.as_bytes();
    let mut i = usize::from(bytes.first() == Some(&b'-'));
    let digits = |i: &mut usize| {
        let from = *i;
        while bytes.get(*i).is_some_and(u8::is_ascii_digit) {
            *i += 1;
        }
        *i > from
    };
    if !digits(&mut i) {
        return "";
    }
    if bytes.get(i) == Some(&b'.') {
        let mut j = i + 1;
        if digits(&mut j) {
            i = j;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        if matches!(bytes.get(j), Some(b'+' | b'-')) {
            j += 1;
        }
        if digits(&mut j) {
            i = j;
        }
    }
    &text[..i]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grammar() {
        assert_eq!(parse("220", Unit::Ohm, 0, 1), Ok(220.0));
        assert_eq!(parse("10k", Unit::Ohm, 0, 1), Ok(10_000.0));
        assert_eq!(parse("10kohm", Unit::Ohm, 0, 1), Ok(10_000.0));
        assert_eq!(parse("4.7 kΩ", Unit::Ohm, 0, 1), Ok(4_700.0));
        assert_eq!(parse("100n", Unit::Farad, 0, 1), Ok(1e-7));
        assert_eq!(parse("1ms", Unit::Second, 12, 1), Ok(1e9));
        assert_eq!(parse("2.5e3", Unit::Ohm, 0, 1), Ok(2_500.0));
        assert_eq!(parse("2m", Unit::Meter, 0, 8), Ok(2.0));
        assert_eq!(parse("50cm", Unit::Meter, 0, 8), Ok(0.5));
        assert_eq!(parse("20mm", Unit::Meter, 0, 8), Ok(0.02));
        assert_eq!(parse("1g", Unit::G, 0, 8), Ok(1.0));
        assert_eq!(parse("500mg", Unit::G, 0, 8), Ok(0.5));
        assert_eq!(parse("-45deg/s", Unit::DegPerSec, 0, 8), Ok(-45.0));
        assert_eq!(parse("500mdeg/s", Unit::DegPerSec, 0, 8), Ok(0.5));
        assert_eq!(
            parse("90c", Unit::One, 0, 4),
            Err("`c` is not a prefix or unit of 1".to_string())
        );
        assert_eq!(
            parse("1000000cohm", Unit::Ohm, 0, 7),
            Err("`cohm` is not a prefix or unit of ohm".to_string())
        );
        assert_eq!(
            parse("50cm", Unit::Meter, 0, 7),
            Err("`cm` is not a prefix or unit of m".to_string())
        );
        assert!(uses_centi_prefix("50cm", Unit::Meter));
        assert!(uses_centi_prefix("50c", Unit::Meter));
        assert!(!uses_centi_prefix("50mm", Unit::Meter));
        assert!(!uses_centi_prefix("2m", Unit::Meter));
        assert!(parse("10kV", Unit::Ohm, 0, 1).is_err());
        assert!(parse("k10", Unit::Ohm, 0, 1).is_err());
    }

    fn too_small(text: &str) -> Result<f64, String> {
        Err(format!("`{text}` is too small to represent"))
    }

    fn too_large(text: &str) -> Result<f64, String> {
        Err(format!("`{text}` is too large to represent"))
    }

    #[test]
    fn a_number_too_small_for_an_f64_is_refused_not_read_as_zero() {
        for text in ["1e-2147483648m", "1e-400", "1e-325", "-1e-400m"] {
            assert_eq!(parse(text, Unit::Meter, 0, 8), too_small(text));
        }
        assert_eq!(parse("1e-400s", Unit::Second, 12, 8), too_small("1e-400s"));
        assert_eq!(parse("1e-320p", Unit::Ohm, 0, 1), too_small("1e-320p"));
        assert_eq!(
            parse("1e-2147483648p", Unit::Ohm, 0, 1),
            too_small("1e-2147483648p")
        );
        assert_eq!(parse("1e-310", Unit::Ohm, 0, 1), Ok(1e-310));
    }

    #[test]
    fn a_number_too_large_for_an_f64_is_refused() {
        assert_eq!(parse("1e400", Unit::Ohm, 0, 1), too_large("1e400"));
        assert_eq!(parse("-1e400", Unit::Volt, 0, 1), too_large("-1e400"));
        assert_eq!(parse("1e308k", Unit::Ohm, 0, 1), too_large("1e308k"));
        assert_eq!(
            parse("1e2147483647k", Unit::Ohm, 0, 1),
            too_large("1e2147483647k")
        );
        assert_eq!(
            parse("1e2147483647ms", Unit::Second, 12, 1),
            too_large("1e2147483647ms")
        );
        let digits = format!("1{}", "0".repeat(400));
        assert_eq!(parse(&digits, Unit::Ohm, 0, 1), too_large(&digits));
    }

    #[test]
    fn an_exponent_past_any_integer_is_too_small_or_too_large() {
        assert_eq!(
            parse("1e-2147483649m", Unit::Meter, 0, 8),
            too_small("1e-2147483649m")
        );
        assert_eq!(
            parse("1e2147483648k", Unit::Ohm, 0, 1),
            too_large("1e2147483648k")
        );
        let huge = format!("1e-{}", "9".repeat(40));
        assert_eq!(parse(&huge, Unit::Ohm, 0, 1), too_small(&huge));
        let huge = format!("1e+{}", "9".repeat(40));
        assert_eq!(parse(&huge, Unit::Ohm, 0, 1), too_large(&huge));
    }

    #[test]
    fn a_written_zero_still_reads_as_zero() {
        assert_eq!(parse("0", Unit::Meter, 0, 8), Ok(0.0));
        assert_eq!(parse("0m", Unit::Meter, 0, 8), Ok(0.0));
        assert_eq!(parse("0e-400", Unit::Meter, 0, 8), Ok(0.0));
        assert_eq!(parse("0.000e400k", Unit::Ohm, 0, 1), Ok(0.0));
        assert_eq!(parse("0e-2147483649s", Unit::Second, 12, 8), Ok(0.0));
        assert_eq!(
            parse(&format!("0e{}", "9".repeat(40)), Unit::Ohm, 0, 1),
            Ok(0.0)
        );
    }
}
