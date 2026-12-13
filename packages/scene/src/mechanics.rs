//! A part's mechanics are its `mounts`, where a screw or another part attaches, its
//! `keepouts`, the boxes a case leaves clear, and `fit`, which marks a printed part such as a
//! case. A scene's layout puts a part on another part's mount or joint with `mount`.
//!
//! Only this crate's own tests read them for now. A part file that writes them takes part
//! format 13, a scene that mounts takes scene format 5, and this binary reads neither.

use crate::diagnostic::{Code, Findings};
use crate::model::{Ref, name_ok};
use crate::name::NameKind;
use crate::shape::{Shape, schema};
use crate::source::Span;
use crate::syntax::{Node, Prop};

/// A kilometre, in mm. A board, a case or an arm never places a point this far out.
pub(crate) const LENGTH_MM: f64 = 1e6;
/// A million degrees. A placement never writes a turn this large, and its sine stays finite.
pub(crate) const TURN_DEG: f64 = 1e6;

/// Whether every number in `numbers` is finite and within `bound`. A miss is one finding.
pub(crate) fn in_bound(
    out: &mut Findings,
    code: Code,
    span: Span,
    numbers: &[f64],
    bound: f64,
    unit: &str,
    what: &str,
) -> bool {
    let Some(&bad) = numbers
        .iter()
        .find(|n| !(n.is_finite() && n.abs() <= bound))
    else {
        return true;
    };
    let limit = format!("{bound:.0e}");
    let hint = if unit == "mm" {
        format!("{limit} mm is a kilometre, further than a build places a part")
    } else {
        format!("{limit} degrees is further than a placement turns")
    };
    out.push(
        code,
        span,
        format!("{what} is {bad:?} {unit}, past {limit} {unit}"),
        hint,
    );
    false
}

/// Whether this build reads part format 13 and scene format 5.
pub(crate) const READS: bool = cfg!(test);
/// The oldest part format that writes `mounts`, `keepouts` and `fit`.
pub(crate) const PART_FORMAT: u32 = 13;
/// The oldest scene format whose layout mounts a part with `mount`.
pub(crate) const SCENE_FORMAT: u32 = 5;
/// [`crate::PART_FORMATS`] and part format 13.
pub(crate) const PART_FORMATS: &[u32] = &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13];
/// [`crate::SCENE_FORMATS`] and scene format 5.
pub(crate) const SCENE_FORMATS: &[u32] = &[1, 2, 3, 4, 5];

const MOUNT: Shape = Shape::Obj(
    "a mount",
    &[
        ("at", Shape::Any),
        ("rotate", Shape::Any),
        ("hole", Shape::Num),
    ],
);

const KEEPOUT: Shape = Shape::Obj("a keepout", &[("box", Shape::Any)]);

/// The part file keys this module reads.
pub(crate) const PART: &[(&str, Shape)] = &[
    ("mounts", Shape::Map(&MOUNT)),
    ("keepouts", Shape::Map(&KEEPOUT)),
    ("fit", Shape::Word(&["mesh"])),
];

/// What a part file says of its mechanics.
#[derive(Default)]
pub(crate) struct Mechanics {
    pub(crate) mounts: Vec<MountDecl>,
    pub(crate) keepouts: Vec<Keepout>,
    /// `"fit": "mesh"`, at that value: other parts are checked against this part's mesh.
    pub(crate) fit: Option<Span>,
    /// The id in the `part` of a file a scene names by path, such as `case` for `./case`, which
    /// names its model `case/case.glb`.
    pub(crate) model: Option<String>,
}

/// A frame in the part's frame where a screw or another part attaches. Its +Z points out of
/// the face that a standoff or the other part touches.
pub(crate) struct MountDecl {
    pub(crate) name: String,
    pub(crate) at: [f64; 3],
    pub(crate) rotate: [f64; 3],
    /// The drill diameter, in mm.
    pub(crate) hole: Option<f64>,
}

/// A box in the part's frame that a case leaves clear, from its lowest corner to its highest.
pub(crate) struct Keepout {
    pub(crate) name: String,
    pub(crate) min: [f64; 3],
    pub(crate) max: [f64; 3],
}

/// Decodes one of [`PART`]'s keys into `mech`. `shape` has checked each value's type.
pub(crate) fn decode(prop: &Prop, format: u32, mech: &mut Mechanics, out: &mut Findings) {
    if format < PART_FORMAT {
        out.push(
            Code::Syntax,
            prop.key_span,
            format!(
                "`{}` needs part format {PART_FORMAT}; this file is format {format}",
                prop.key
            ),
            format!("set \"format\": {PART_FORMAT} in this part file"),
        );
    }
    let entries = prop.value.props().unwrap_or_default();
    match prop.key.as_str() {
        "mounts" => mech.mounts = entries.iter().filter_map(|e| mount(e, out)).collect(),
        "keepouts" => mech.keepouts = entries.iter().filter_map(|e| keepout(e, out)).collect(),
        "fit" if prop.value.str() == Some("mesh") => mech.fit = Some(prop.value.span),
        _ => {}
    }
}

fn mount(entry: &Prop, out: &mut Findings) -> Option<MountDecl> {
    let named = name_ok(&entry.key, entry.key_span, NameKind::Name, "mount", out);
    let node = &entry.value;
    node.props()?;
    let at = match node.get("at") {
        Some(at) => three(at, "`at` is [x, y, z] in mm", "`at`", LENGTH_MM, "mm", out),
        None => {
            out.push(
                Code::Syntax,
                node.span,
                format!("mount `{}` has no `at`", entry.key),
                "write its origin in the part's frame, as \"at\": [x, y, z] in mm".into(),
            );
            None
        }
    };
    let rotate = match node.get("rotate") {
        Some(rotate) => three(
            rotate,
            "`rotate` is [rx, ry, rz] in degrees",
            "`rotate`",
            TURN_DEG,
            "degrees",
            out,
        ),
        None => Some([0.0; 3]),
    };
    let hole = node.get("hole").and_then(Node::number);
    if let (Some(node), Some(hole)) = (node.get("hole"), hole)
        && hole <= 0.0
    {
        out.push(
            Code::Syntax,
            node.span,
            "`hole` is the drill diameter, above 0 mm",
            "write the diameter in mm, such as \"hole\": 3.0, or leave `hole` out".into(),
        );
        return None;
    }
    let (at, rotate) = (at?, rotate?);
    named.then(|| MountDecl {
        name: entry.key.clone(),
        at,
        rotate,
        hole,
    })
}

fn keepout(entry: &Prop, out: &mut Findings) -> Option<Keepout> {
    let named = name_ok(&entry.key, entry.key_span, NameKind::Name, "keepout", out);
    let node = &entry.value;
    node.props()?;
    let what = "`box` is [[x0, y0, z0], [x1, y1, z1]] in mm, its lowest corner first";
    let Some(written) = node.get("box") else {
        out.push(
            Code::Syntax,
            node.span,
            format!("keepout `{}` has no `box`", entry.key),
            format!("write {what}"),
        );
        return None;
    };
    let corners: Option<Vec<[f64; 3]>> = written.items().and_then(|items| {
        items
            .iter()
            .map(|corner| {
                let numbers: Vec<f64> = corner
                    .items()?
                    .iter()
                    .map(Node::number)
                    .collect::<Option<_>>()?;
                numbers.try_into().ok()
            })
            .collect()
    });
    let Some(&[min, max]) = corners.as_deref() else {
        out.push(
            Code::Syntax,
            written.span,
            what,
            "write [[x0, y0, z0], [x1, y1, z1]]".into(),
        );
        return None;
    };
    if let Some(axis) = (0..3).find(|&k| min[k] >= max[k]) {
        let letter = ["x", "y", "z"][axis];
        out.push(
            Code::Syntax,
            written.span,
            format!(
                "keepout `{}` runs from {letter} = {} to {letter} = {}, so it holds no space",
                entry.key, min[axis], max[axis]
            ),
            "write the lowest corner first, with each of its numbers below the other corner's"
                .into(),
        );
        return None;
    }
    let corners = [min[0], min[1], min[2], max[0], max[1], max[2]];
    if !in_bound(
        out,
        Code::Syntax,
        written.span,
        &corners,
        LENGTH_MM,
        "mm",
        &format!("keepout `{}`'s box", entry.key),
    ) {
        return None;
    }
    named.then(|| Keepout {
        name: entry.key.clone(),
        min,
        max,
    })
}

/// Three numbers within `bound`, or a finding that says `shape` they are.
fn three(
    node: &Node,
    shape: &str,
    label: &str,
    bound: f64,
    unit: &str,
    out: &mut Findings,
) -> Option<[f64; 3]> {
    let numbers: Option<Vec<f64>> = node
        .items()
        .and_then(|items| items.iter().map(Node::number).collect());
    match numbers.as_deref() {
        Some(&[x, y, z]) => {
            let got = [x, y, z];
            in_bound(out, Code::Syntax, node.span, &got, bound, unit, label).then_some(got)
        }
        _ => {
            out.push(Code::Syntax, node.span, shape, format!("write {shape}"));
            None
        }
    }
}

/// A scene's `mount` names a mount or a joint, so a part may not give one name to both.
pub(crate) fn check_names(root: &Node, mech: &Mechanics, out: &mut Findings) {
    let joints = root.get("joints").and_then(Node::props).unwrap_or_default();
    let mounts = root.get("mounts").and_then(Node::props).unwrap_or_default();
    for mount in mounts {
        if mech.mounts.iter().any(|m| m.name == mount.key)
            && joints.iter().any(|j| j.key == mount.key)
        {
            out.push(
                Code::Name,
                mount.key_span,
                format!("`{}` names both a mount and a joint", mount.key),
                "rename one, since a scene's `mount` names either".into(),
            );
        }
    }
}

/// A layout entry's `mount` sets the part on a mount or a joint of another part, such as
/// `"arm": { "mount": "servo.horn" }`. The entry's own `at` and `rotate` shift it inside that
/// frame.
pub(crate) struct Mount {
    /// The scene instance mounted.
    pub(crate) name: String,
    /// The part, then the mount or joint, such as `servo.horn` or `nano.usb.shell`.
    pub(crate) target: Ref,
    pub(crate) at: [f64; 3],
    pub(crate) rotate: [f64; 3],
}

/// `"mount": "<part>.<mount or joint>"`. A part that also has `on` or `mate` has two parents,
/// so it is refused. A malformed `at` or `rotate` is the layout's own finding.
pub(crate) fn decode_mount(
    name: &str,
    placement: &Node,
    mount: &Prop,
    format: u32,
    out: &mut Findings,
) -> Option<Mount> {
    if format < SCENE_FORMAT {
        out.push(
            Code::Layout,
            mount.key_span,
            format!("`mount` needs scene format {SCENE_FORMAT}; this scene is format {format}"),
            format!("set \"format\": {SCENE_FORMAT} at the top of the scene"),
        );
        return None;
    }
    let fields = placement.props().unwrap_or_default();
    let mut placed = true;
    for field in fields {
        let what = match field.key.as_str() {
            "on" => "plugged into a board",
            "mate" => "mated",
            _ => continue,
        };
        out.push(
            Code::Layout,
            field.key_span,
            format!(
                "`{name}` has both `{}` and `mount`; a part is {what} or mounted, not both",
                field.key
            ),
            format!("remove `{}` or `mount`", field.key),
        );
        placed = false;
    }
    let Some(text) = mount.value.str() else {
        schema(out, &mount.value, "a mount or joint such as \"servo.horn\"");
        return None;
    };
    let segs: Vec<String> = text.split('.').map(str::to_string).collect();
    if segs.len() < 2 || segs.iter().any(String::is_empty) {
        out.push(
            Code::Layout,
            mount.value.span,
            format!("`{text}` does not name a part's mount or joint"),
            "write the part, a dot and its mount or joint, such as \"servo.horn\"".into(),
        );
        return None;
    }
    let numbers = |key: &str| -> Option<Vec<f64>> {
        let field = fields.iter().find(|f| f.key == key)?;
        field.value.items()?.iter().map(Node::number).collect()
    };
    let at = match numbers("at").as_deref() {
        Some(&[x, y]) => [x, y, 0.0],
        Some(&[x, y, z]) => [x, y, z],
        _ => [0.0; 3],
    };
    let rotate = match numbers("rotate").as_deref() {
        Some(&[x, y, z]) => [x, y, z],
        _ => [0.0; 3],
    };
    placed.then(|| Mount {
        name: name.to_string(),
        target: Ref {
            text: text.to_string(),
            segs,
            span: mount.value.span,
        },
        at,
        rotate,
    })
}

#[cfg(test)]
mod tests {
    use crate::diagnostic::{Code, Diagnostic};
    use crate::project::part_diagnostics;

    /// A part file of format 13 with `fields` beside its other keys.
    fn part(fields: &str) -> Vec<Diagnostic> {
        part_at(13, fields)
    }

    fn part_at(format: u32, fields: &str) -> Vec<Diagnostic> {
        let text = format!(
            "{{ \"format\": {format}, \"part\": \"arm\", \"version\": \"0.1.0\", \"title\": \"Arm\", \
             \"license\": \"MIT\", {fields} }}"
        );
        part_diagnostics("arm", &text)
    }

    /// The one finding, its code and message.
    fn one(found: &[Diagnostic]) -> (Code, &str) {
        assert_eq!(found.len(), 1, "one finding, got {found:#?}");
        (found[0].code, found[0].message.as_str())
    }

    /// A Block's own part reads as the scene reads it, under the Block's folder, and a file
    /// that is not a part, such as `{}`, is refused.
    #[test]
    fn a_blocks_own_part_reads_as_its_scene_reads_it() {
        let case = r#"{ "format": 13, "part": "case", "version": "0.1.0", "title": "Case",
                        "license": "MIT", "fit": "mesh" }"#;
        assert_eq!(
            crate::block_part_findings("clock", "case", case),
            Vec::new()
        );
        let found = crate::block_part_findings("clock", "case", "{}");
        assert!(!found.is_empty());
        assert!(
            found
                .iter()
                .all(|d| d.file.ends_with("blocks/clock/case/part.jsonc")),
            "{found:#?}"
        );
    }

    #[test]
    fn mounts_keepouts_and_fit_read_at_part_format_13() {
        let found = part(
            r#""mounts": { "h1": { "at": [-66, -13, 4.14], "rotate": [180, 0, 0], "hole": 3.0 } },
               "keepouts": { "jumpers": { "box": [[64.77, -6.35, 6.68], [67.31, 6.35, 24.68]] } },
               "fit": "mesh""#,
        );
        assert_eq!(found, Vec::new());
    }

    #[test]
    fn each_field_needs_part_format_13() {
        for (field, written) in [
            ("mounts", r#""mounts": { "h1": { "at": [0, 0, 0] } }"#),
            (
                "keepouts",
                r#""keepouts": { "k": { "box": [[0, 0, 0], [1, 1, 1]] } }"#,
            ),
            ("fit", r#""fit": "mesh""#),
        ] {
            let found = part_at(12, written);
            assert_eq!(
                one(&found),
                (
                    Code::Syntax,
                    format!("`{field}` needs part format 13; this file is format 12").as_str()
                )
            );
            assert_eq!(found[0].hint, "set \"format\": 13 in this part file");
        }
    }

    #[test]
    fn a_hole_is_above_zero() {
        for hole in ["0", "-3"] {
            let found = part(&format!(
                r#""mounts": {{ "h1": {{ "at": [0, 0, 0], "hole": {hole} }} }}"#
            ));
            assert_eq!(
                one(&found),
                (Code::Syntax, "`hole` is the drill diameter, above 0 mm")
            );
        }
    }

    #[test]
    fn a_mount_or_keepout_name_keeps_the_name_rule() {
        let found = part(r#""mounts": { "1h": { "at": [0, 0, 0] } }"#);
        assert_eq!(
            one(&found),
            (Code::Name, "mount `1h` does not start with a letter")
        );
        let found = part(r#""keepouts": { "in.jumpers": { "box": [[0, 0, 0], [1, 1, 1]] } }"#);
        assert_eq!(
            one(&found),
            (
                Code::Name,
                "keepout `in.jumpers` contains `.`; names take letters, digits and `_`"
            )
        );
    }

    #[test]
    fn a_keepout_runs_from_its_lowest_corner() {
        let found = part(r#""keepouts": { "k": { "box": [[0, 2, 0], [1, 2, 1]] } }"#);
        assert_eq!(
            one(&found),
            (
                Code::Syntax,
                "keepout `k` runs from y = 2 to y = 2, so it holds no space"
            )
        );
        let found = part(r#""keepouts": { "k": { "box": [[1, 0, 0], [0, 1, 1]] } }"#);
        assert_eq!(
            one(&found),
            (
                Code::Syntax,
                "keepout `k` runs from x = 1 to x = 0, so it holds no space"
            )
        );
    }

    #[test]
    fn fit_is_mesh() {
        let found = part(r#""fit": "boxes""#);
        assert_eq!(
            one(&found),
            (Code::Syntax, "`boxes` is not one of \"mesh\"")
        );
    }

    #[test]
    fn a_mount_has_an_origin_and_a_keepout_a_box() {
        let found = part(r#""mounts": { "h1": { "hole": 3 } }"#);
        assert_eq!(one(&found), (Code::Syntax, "mount `h1` has no `at`"));
        let found = part(r#""mounts": { "h1": { "at": [0, 0] } }"#);
        assert_eq!(one(&found), (Code::Syntax, "`at` is [x, y, z] in mm"));
        let found = part(r#""mounts": { "h1": { "at": [0, 0, 0], "rotate": 90 } }"#);
        assert_eq!(
            one(&found),
            (Code::Syntax, "`rotate` is [rx, ry, rz] in degrees")
        );
        let found = part(r#""mounts": { "h1": { "at": [0, 0, 0], "screw": "M3" } }"#);
        assert_eq!(one(&found), (Code::Syntax, "a mount has no key `screw`"));
        let found = part(r#""keepouts": { "k": {} }"#);
        assert_eq!(one(&found), (Code::Syntax, "keepout `k` has no `box`"));
        let found = part(r#""keepouts": { "k": { "box": [[0, 0, 0]] } }"#);
        assert_eq!(
            one(&found),
            (
                Code::Syntax,
                "`box` is [[x0, y0, z0], [x1, y1, z1]] in mm, its lowest corner first"
            )
        );
    }

    #[test]
    fn a_mount_and_a_joint_take_different_names() {
        let found = part(
            r#""mounts": { "horn": { "at": [0, 0, 0] } },
               "joints": { "horn": { "node": "horn", "turn": [0, 0, 1], "range": { "value": 90, "unit": "deg" } } }"#,
        );
        assert_eq!(
            one(&found),
            (Code::Name, "`horn` names both a mount and a joint")
        );
    }

    #[test]
    fn a_length_or_a_turn_past_the_bound_is_refused() {
        let found = part(r#""mounts": { "h1": { "at": [1e308, 0, 0] } }"#);
        assert_eq!(one(&found), (Code::Syntax, "`at` is 1e308 mm, past 1e6 mm"));
        assert_eq!(
            found[0].hint,
            "1e6 mm is a kilometre, further than a build places a part"
        );
        let found = part(r#""mounts": { "h1": { "at": [0, 0, 0], "rotate": [0, 1e308, 0] } }"#);
        assert_eq!(
            one(&found),
            (Code::Syntax, "`rotate` is 1e308 degrees, past 1e6 degrees")
        );
        assert_eq!(
            found[0].hint,
            "1e6 degrees is further than a placement turns"
        );
        let found = part(r#""keepouts": { "k": { "box": [[0, 0, 0], [1, 1e308, 1]] } }"#);
        assert_eq!(
            one(&found),
            (Code::Syntax, "keepout `k`'s box is 1e308 mm, past 1e6 mm")
        );
        let found =
            part(r#""mate": { "kind": "usb-micro-b", "as": "socket", "at": [1e308, 0, 0] }"#);
        assert_eq!(
            one(&found),
            (Code::Syntax, "`mate.at` is 1e308 mm, past 1e6 mm")
        );
        // The bound is inclusive. A kilometre and a million degrees still read.
        let found = part(
            r#""mounts": { "h1": { "at": [1000000, -1000000, 0], "rotate": [1000000, 0, -1000000] } },
               "keepouts": { "k": { "box": [[-1000000, -1, 0], [1000000, 1, 1]] } }"#,
        );
        assert_eq!(found, Vec::new());
    }
}
