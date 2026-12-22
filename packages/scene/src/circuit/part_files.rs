//! `scene.part_file`: a part whose files do not agree. Its model is not there or cannot be
//! drawn, a pin's lead has no anchor, an anchor's lead has no pin, or a value rests on a sheet
//! the part does not list. orbe reads such a part, and then draws nothing, joins no hole or
//! names a source nobody can open, so the lint says so.

use std::collections::BTreeSet;

use serde_json::Value;

use super::Circuit;
use super::footprint::three;
use crate::diagnostic::{Code, Findings, Lint};
use crate::glb::{glb_chunks, glb_root};
use crate::model::{Part, PinDef};
use crate::source::Span;
use crate::syntax::{self, Node, Prop};

/// Where the rules for a part's files are written.
const RULES: &str = "`orbe skills get parts` says what a part's files hold";

impl Circuit<'_> {
    /// The findings on each part file the scene reads, once a file.
    pub(super) fn part_files(&self, out: &mut Findings) {
        for part in &self.project.parts {
            let sources = &self.project.sources;
            let Some(tree) = syntax::parse(sources, part.file, &mut Findings::default()) else {
                continue;
            };
            unlisted_sheets(&tree, out);
            self.model_files(part, &tree, out);
        }
    }

    fn model_files(&self, part: &Part, tree: &Node, out: &mut Findings) {
        // A part whose pins are all pins of the parts inside it may lack both files. One it has
        // is checked like any other.
        let needed = part.pins.iter().any(|pin| matches!(pin.def, PinDef::Leads));
        let mut warn = |span: Span, message: String, hint: &str| {
            out.push(Code::Lint(Lint::PartFile), span, message, hint.into());
        };
        let top = tree
            .get("part")
            .map_or(Span::start_of(part.file), |name| name.span);
        let (id, beside) = part.model_id();
        if !beside && !crate::model::is_id(id) {
            if needed {
                warn(
                    top,
                    "this file has no `part`, so orbe finds no 3D model for it".into(),
                    "name the part, as \"part\": \"my-part\", and put my-part.glb and my-part.anchors.json beside the file",
                );
            }
            return;
        }
        let (glb, anchors) = (format!("{id}.glb"), format!("{id}.anchors.json"));
        match self.model_file(part, "glb") {
            None if needed => warn(
                top,
                format!("{glb} is not beside this file, so the part is not drawn"),
                RULES,
            ),
            None => {}
            Some(bytes) => {
                let read = glb_chunks(&bytes).and_then(|(json, _)| glb_root(&json));
                if let Err(why) = read {
                    warn(top, format!("{glb} cannot be drawn: {why}"), RULES);
                }
            }
        }
        let Some(bytes) = self.model_file(part, "anchors.json") else {
            if needed {
                warn(
                    top,
                    format!("{anchors} is not beside this file, so no pin has a place"),
                    RULES,
                );
            }
            return;
        };
        let file = serde_json::from_slice::<Value>(&bytes).unwrap_or_default();
        let Some(list) = file["anchors"].as_array() else {
            warn(
                top,
                format!("{anchors} is not JSON with a list of `anchors`, so no pin has a place"),
                RULES,
            );
            return;
        };
        let mut placed = BTreeSet::new();
        for (index, one) in list.iter().enumerate() {
            let lead = one["lead"].as_u64();
            let whose = lead.map_or(format!("anchor {}", index + 1), |lead| {
                format!("lead {lead}")
            });
            for (what, hint) in anchor_faults(one) {
                warn(top, format!("in {anchors}, {whose}'s {what}"), hint);
            }
            if let Some(lead) = lead
                && !placed.insert(lead)
            {
                warn(
                    top,
                    format!("{anchors} places lead {lead} twice"),
                    "keep the anchor at the lead's tip, and remove the other",
                );
            }
        }
        let mut used = BTreeSet::new();
        for pin in tree.get("pins").and_then(Node::props).unwrap_or_default() {
            let leads = pin.value.items().unwrap_or_default().iter();
            for lead in leads.filter_map(|lead| lead.to_value().as_u64()) {
                used.insert(lead);
                if !placed.contains(&lead) {
                    warn(
                        pin.key_span,
                        format!(
                            "`{}` is lead {lead}, and {anchors} has no anchor for it",
                            pin.key
                        ),
                        "add the lead's anchor, or give the pin the lead it is on",
                    );
                }
            }
        }
        let pins = tree.get("pins").map_or(top, |pins| pins.span);
        for lead in &placed {
            if !used.contains(lead) {
                warn(
                    pins,
                    format!("{anchors} places lead {lead}, which no pin is on"),
                    "name the lead's pin in `pins`, or remove the anchor",
                );
            }
        }
    }
}

/// How far an axis may be from length 1, so three rounded decimals still do.
const AXIS_TOLERANCE: f64 = 1e-3;

/// What is wrong with one entry of an anchors file, each with what to write instead.
fn anchor_faults(one: &Value) -> Vec<(String, &'static str)> {
    let mut faults = Vec::new();
    if three(&one["at"]).is_none() {
        faults.push((
            "`at` is not three numbers".into(),
            "write the lead's tip in mm, as \"at\": [0, 0, -3]",
        ));
    }
    let length = three(&one["axis"]).map(|axis| axis.iter().map(|v| v * v).sum::<f64>().sqrt());
    if !length.is_some_and(|length| (length - 1.0).abs() < AXIS_TOLERANCE) {
        faults.push((
            "`axis` is not three numbers of length 1".into(),
            "point it out of the part along the lead, as \"axis\": [0, 0, -1] for a leg that goes down",
        ));
    }
    if !(one["kind"].as_str()).is_some_and(|kind| ["leg", "pad", "socket"].contains(&kind)) {
        faults.push((
            format!("`kind` is {}, which orbe does not know", one["kind"]),
            "write leg, pad or socket",
        ));
    }
    faults
}

/// Each `source` and `real` in `tree` that names a sheet `docs` does not list.
fn unlisted_sheets(tree: &Node, out: &mut Findings) {
    let docs: Vec<&str> = (tree.get("docs").and_then(Node::props).unwrap_or_default())
        .iter()
        .map(|doc| doc.key.as_str())
        .collect();
    let mut named = Vec::new();
    sheets(tree, &mut named);
    if let Some(sheet) = tree.get("real").and_then(|real| real.get("datasheet")) {
        named.push(sheet);
    }
    let mut said = BTreeSet::new();
    for sheet in named {
        let Some(name) = sheet.str() else { continue };
        if docs.contains(&name) || !said.insert(name) {
            continue;
        }
        let hint = match &docs[..] {
            [] => format!("list it, as \"docs\": {{ \"{name}\": \"<its link>\" }}"),
            docs => format!(
                "add it to `docs` with its link, or name one listed there: {}",
                docs.join("; ")
            ),
        };
        out.push(
            Code::Lint(Lint::PartFile),
            sheet.span,
            format!("this names the sheet \"{name}\", which `docs` does not list"),
            hint,
        );
    }
}

/// The `doc` of each `{ "datasheet": { "doc" } }` source under `node`.
fn sheets<'n>(node: &'n Node, found: &mut Vec<&'n Node>) {
    for Prop { key, value, .. } in node.props().unwrap_or_default() {
        if key == "datasheet" {
            found.extend(value.get("doc"));
        }
        sheets(value, found);
    }
    for item in node.items().unwrap_or_default() {
        sheets(item, found);
    }
}
