//! Which orbe part a footprint most likely is, from its shape and value. A person or an agent
//! says the rest, since a board file does not hold what was really soldered on.

use crate::{Board, Print};

pub enum Guess {
    /// The part, its params, how it sits (`None` by pad numbers), and what differs.
    Part {
        id: String,
        params: Vec<(&'static str, String)>,
        pins: Vec<(&'static str, &'static str)>,
        differs: Option<&'static str>,
    },
    /// Nothing electrical, such as a logo or a screw hole.
    Nothing,
    Unknown,
}

/// `4K7`, `330 Ω`, `22pF` or `1kOm` as orbe writes an amount: `4.7k`, `330`, `22p`, `1k`.
pub fn amount(value: &str) -> Option<String> {
    let mut digits = String::new();
    let mut unit = None;
    // `4K7` writes its letter where the point is.
    let mut after = false;
    for c in value.trim().chars() {
        match c {
            '0'..='9' | '.' if unit.is_none() || after => digits.push(c),
            ' ' => {}
            'k' | 'K' | 'M' | 'm' | 'u' | 'µ' | 'n' | 'p' | 'R' if unit.is_none() => {
                unit = Some(c);
                after = !digits.contains('.');
                digits.push(if after { '.' } else { ' ' });
            }
            _ => break,
        }
    }
    let digits = digits.trim().trim_end_matches('.');
    digits.parse::<f64>().ok()?;
    Some(match unit {
        Some('K') => format!("{digits}k"),
        Some('µ') => format!("{digits}u"),
        Some('R') | None => digits.to_string(),
        Some(c) => format!("{digits}{c}"),
    })
}

pub fn guess(board: &Board, k: usize) -> Guess {
    let print = &board.prints[k];
    let pads = board.pads.iter().filter(|p| p.print == Some(k)).count();
    let shape = print.shape.to_ascii_lowercase();
    let value = print.value.to_ascii_lowercase();
    let is = |start: &str| shape.starts_with(start);
    let part = |id: &str| Guess::Part {
        id: id.into(),
        params: Vec::new(),
        pins: Vec::new(),
        differs: None,
    };
    let with = |id: &str, param, differs| match amount(&print.value) {
        Some(value) => Guess::Part {
            id: id.into(),
            params: vec![(param, value)],
            pins: Vec::new(),
            differs,
        },
        None => Guess::Unknown,
    };
    let lit = |id: &str| Guess::Part {
        id: id.into(),
        params: Vec::new(),
        pins: vec![("cathode", "1"), ("anode", "2")],
        differs: None,
    };
    if pads == 0 || is("mountinghole") {
        return Guess::Nothing;
    }
    let chip = |id: &str| Guess::Part {
        id: id.into(),
        params: vec![("firmware", "build/sketch.hex".into())],
        pins: Vec::new(),
        differs: Some("with the firmware still to build"),
    };
    let small = !shape.contains("0603");
    if is("led_d5") || (value == "led" && is("r_axial")) {
        return lit("led-5mm");
    }
    match () {
        () if is("led_d3") => lit("led-3mm"),
        () if is("led_0603") => lit("led-0603"),
        () if is("led_") || (value.contains("led") && is("c_0805")) => lit("led-0805"),
        () if is("r_axial") => with("resistor-axial", "resistance", None),
        () if is("r_array") => Guess::Unknown,
        () if is("r_") || (print.reference.starts_with('R') && is("c_")) => with(
            "resistor-0603",
            "resistance",
            small.then_some("drawn and rated as a 0603"),
        ),
        () if is("c_disc") => with("capacitor-ceramic-disc", "capacitance", None),
        () if is("cp_radial") => with("capacitor-electrolytic-radial", "capacitance", None),
        () if is("cp_elec") || is("c_elec") => {
            with("capacitor-electrolytic-smd", "capacitance", None)
        }
        () if is("c_0") || is("c_1") => with(
            "capacitor-0603",
            "capacitance",
            small.then_some("drawn as a 0603"),
        ),
        () if is("d_sod-123") => part("diode-sod123"),
        () if is("dip-28") && value.contains("328") => chip("atmega328p-dip28"),
        () if is("tqfp-32") && value.contains("328") => chip("atmega328p-tqfp32"),
        () if is("esp32-s3-wroom-1") => chip("esp32s3-wroom-1-n16r8"),
        () if is("qfn-56") && value.contains("esp32-s3") => chip("esp32s3-qfn56"),
        () if is("sot-223") && value.contains("1117") && !value.contains("3.3") => {
            part("ams1117-sot223")
        }
        () if is("crystal_hc") => part("crystal-hc49us"),
        () if is("crystal_smd_3215") => part("crystal-3215"),
        () if is("sw_push_6mm") => Guess::Part {
            id: "tactile-switch-6mm".into(),
            params: Vec::new(),
            pins: vec![("a", "1"), ("b", "2")],
            differs: None,
        },
        () if is("barreljack") => Guess::Part {
            id: "barrel-jack-dc21".into(),
            params: vec![("voltage", "9".into())],
            pins: Vec::new(),
            differs: Some("the voltage of its supply is a guess"),
        },
        () if is("to-92") && value.contains("2222") => part("npn-2n2222-to92"),
        () if is("arduino_nano") => Guess::Part {
            id: "nano-board".into(),
            params: Vec::new(),
            pins: vec![("D1", "1"), ("D13", "16")],
            differs: None,
        },
        () => header(print, &shape).map_or(Guess::Unknown, |id| part(&id)),
    }
}

/// orbe's pin header for a one-row header of the same length.
fn header(print: &Print, shape: &str) -> Option<String> {
    const LONG: [u32; 8] = [3, 4, 5, 6, 8, 15, 16, 22];
    let _ = print;
    let rest = shape.strip_prefix("pinheader_1x")?;
    let count: u32 = rest.get(..2)?.parse().ok()?;
    (LONG.contains(&count) && shape.contains("2.54")).then(|| format!("pin-header-1x{count}"))
}

/// A scene with the board and each part [`guess`] knows, for a person or an agent to finish.
pub fn scene(board: &Board, path: &str) -> String {
    let mut parts = vec![format!("    \"pcb\": {{ \"type\": \"{path}\" }},")];
    let mut layout = vec!["    \"pcb\": { \"at\": [0, 0, 5] },".to_string()];
    for (k, print) in board.prints.iter().enumerate() {
        let name = &print.name;
        match guess(board, k) {
            Guess::Nothing => {}
            Guess::Unknown => parts.push(format!(
                "    // {name}: {} on {}. orbe knows no part for it.",
                print.value.replace('\n', " "),
                print.shape
            )),
            Guess::Part {
                id,
                params,
                pins,
                differs,
            } => {
                let params: String = params
                    .iter()
                    .map(|(k, v)| format!(", \"{k}\": \"{v}\""))
                    .collect();
                let note = differs.map_or(String::new(), |d| format!(", {d}"));
                parts.push(format!(
                    "    \"{name}\": {{ \"type\": \"{id}\"{params} }}, // {} on {}{note}",
                    print.value.replace('\n', " "),
                    print.shape
                ));
                let on = if pins.is_empty() {
                    format!("\"pcb.{name}\"")
                } else {
                    let each = pins
                        .iter()
                        .map(|(pin, pad)| format!("\"{pin}\": \"pcb.{name}_{pad}\""));
                    format!("{{ {} }}", each.collect::<Vec<_>>().join(", "))
                };
                layout.push(format!("    \"{name}\": {{ \"on\": {on} }},"));
            }
        }
    }
    let ground = (board.pads.iter())
        .find(|p| {
            p.net
                .as_deref()
                .is_some_and(|n| n.trim_start_matches('/').eq_ignore_ascii_case("gnd"))
        })
        .map_or(String::new(), |p| {
            format!("  \"ground\": \"pcb.{}\",\n", p.name)
        });
    format!(
        "// {}\n// Written by `orbe board read` as a first draft. Check each part, add the supply and the firmware.\n{{\n  \"format\": 4,\n  \"parts\": {{\n{}\n  }},\n  \"layout\": {{\n{}\n  }},\n{ground}  \"wires\": [],\n}}\n",
        board.title,
        parts.join("\n"),
        layout.join("\n")
    )
}

#[cfg(test)]
mod tests {
    use super::amount;

    #[test]
    fn a_value_reads_as_orbe_writes_it() {
        for (from, to) in [
            ("4K7", "4.7k"),
            ("330 Ω", "330"),
            ("22pF", "22p"),
            ("1kOm", "1k"),
            ("10k", "10k"),
            ("100nf", "100n"),
            ("5.1k OHM", "5.1k"),
            ("75R", "75"),
            ("0.1uF", "0.1u"),
        ] {
            assert_eq!(amount(from).as_deref(), Some(to), "{from}");
        }
        assert_eq!(amount("LED"), None);
    }
}
