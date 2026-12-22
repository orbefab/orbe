//! `scene.part_file`: a part whose files do not agree. Its model is not there or cannot be
//! drawn, a pin's lead has no anchor, an anchor's lead has no pin, or a value rests on a sheet
//! the part does not list. orbe reads such a part, and then draws nothing, joins no hole or
//! names a source nobody can open, so the lint says so.

use std::collections::BTreeSet;

use serde_json::Value;

use super::Circuit;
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
            // A part whose pins are all pins of the parts inside it needs no body of its own.
            if part.pins.iter().any(|pin| matches!(pin.def, PinDef::Leads)) {
                self.model_files(part, &tree, out);
            }
        }
    }

    fn model_files(&self, part: &Part, tree: &Node, out: &mut Findings) {
        let mut warn = |span: Span, message: String, hint: &str| {
            out.push(Code::Lint(Lint::PartFile), span, message, hint.into());
        };
        let top = tree
            .get("part")
            .map_or(Span::start_of(part.file), |name| name.span);
        let (id, beside) = part.model_id();
        if !beside && !crate::model::is_id(id) {
            warn(
                top,
                "this file has no `part`, so orbe finds no 3D model for it".into(),
                "name the part, as \"part\": \"my-part\", and put my-part.glb and my-part.anchors.json beside the file",
            );
            return;
        }
        let (glb, anchors) = (format!("{id}.glb"), format!("{id}.anchors.json"));
        match self.model_file(part, "glb") {
            None => warn(
                top,
                format!("{glb} is not beside this file, so the part is not drawn"),
                RULES,
            ),
            Some(bytes) => {
                let read = glb_chunks(&bytes).and_then(|(json, _)| glb_root(&json));
                if let Err(why) = read {
                    warn(top, format!("{glb} cannot be drawn: {why}"), RULES);
                }
            }
        }
        let placed: Option<Vec<u64>> = match self.model_file(part, "anchors.json") {
            None => {
                warn(
                    top,
                    format!("{anchors} is not beside this file, so no pin has a place"),
                    RULES,
                );
                return;
            }
            Some(bytes) => (serde_json::from_slice::<Value>(&bytes).ok())
                .and_then(|file| file["anchors"].as_array().cloned())
                .map(|list| list.iter().filter_map(|one| one["lead"].as_u64()).collect()),
        };
        let Some(placed) = placed else {
            warn(
                top,
                format!("{anchors} is not JSON with a list of `anchors`, so no pin has a place"),
                RULES,
            );
            return;
        };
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
        for lead in placed.iter().collect::<BTreeSet<_>>() {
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
