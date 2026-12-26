//! Reads a `scene.jsonc` and the part files it uses into the engine's netlist v1, or into
//! the findings that stop it.
//!
//! A project's root is the nearest folder above the scene that holds `orbe.jsonc`, or the
//! scene's own folder when none does. An id such as `led-5mm` reads `parts/led-5mm/` there, as
//! the project left it. A child reads `<that part's folder>/parts/<id>/`. In a Block, a
//! folder that holds `block.jsonc`, an id reads the `parts/` beside `blocks/`, or the part
//! folders handed in with the files. A `./` or `../` path reads a part of the user's own,
//! relative to the file that names it.
//!
//! [`Files`] says where those files are read from.

mod breadboard;
mod built_in;
mod buy;
mod catalog;
mod circuit;
mod diagnostic;
mod facts;
mod files;
mod glb;
mod holes;
mod listed;
mod mechanics;
mod model;
mod name;
mod nesting;
mod network;
mod outline;
mod params;
mod preview;
mod project;
mod project_file;
mod published;
mod reuse;
mod shape;
mod sheet;
mod source;
mod summary;
mod syntax;
mod text;
mod units;
mod wiring;

use std::path::Path;

pub use breadboard::{PlugPart, breadboard_line};
pub use built_in::{
    BUILT_IN, BuiltIn, give as give_built_in, has as has_built_in, needed as built_ins_needed,
};
pub use catalog::Version;
pub use circuit::{
    Amount, Controls, EnginePart, FilePath, Full, Hand, Instance, Joint, JointBy, Layout,
    LayoutJoint, LayoutKeepout, LayoutMount, LayoutPart, MadeUp, MapAccept, MapParam, MapPart,
    Model, MountedOn, Netlist, PartData, PinWhy, Placement, Pose, Press, Reading, Readings, RefMap,
    View, Wire,
};
pub use diagnostic::{Code, Diagnostic, Lint};
pub use facts::{
    Bands, Board, Face, FactWire, Facts, Leg, Load, Look, Net, PartRow, PinMark, Program, Rail,
    Shop, Sits, SupplyFact, Tab, Touch, Use, Way, WireSide, facts, jumper_colour,
};
pub use files::{Files, Kind, MOST_COMMAND_BYTES, MOST_FILE_BYTES, as_command, read_file};
pub use glb::{glb_chunks, glb_root};
pub use holes::{holes_text, strip_text};
pub use listed::{ScenePart, WrittenValue, scene_parts};
pub use model::{
    Margin, PART_FORMATS, REGISTRY_ONLY, SCENE_FORMATS, STOP_PS, formats_doc, is_id, registry_ref,
};
pub use name::{SESSION_WORDS, did_you_mean, word};
pub use nesting::{
    DEEPEST, MOST_INSIDE, MOST_PLACED, nesting_problem, scene_too_many, too_deep, too_many,
};
pub use network::{MapAccessPoint, NetworkMap};
pub use outline::{
    catalog_part_ids, declares_param, names_ground, owns_param, param_key_at, part_children,
    passed_to,
};
pub use params::on_step;
pub use preview::OPEN as PREVIEW;
pub use project::{
    BLOCK, REGISTRY, hash_files, hex, is_registry_name, nesting, part_file, project_root,
    scene_root, shell_word,
};
pub use project_file::{
    PROJECT_FILE, PROJECT_FORMAT, ProjectFile, ProjectFileUnread, ProjectPart, UPDATE,
    project_file, this_orbe,
};
pub use published::is_published;
pub use shape::NEWER_MAY_READ;
pub use sheet::{
    BenchNote, BenchPart, Feed, Jumpers, Keeps, Kept, Place, Placed, Sheet, SheetFile, SheetPart,
    SheetWire, Supply, sheet,
};
pub use syntax::read_value;
pub use text::{Found, Rank, Text};
pub use wiring::{WIRE_ALLOWANCES, WireAllowance, wire_allowance};
/// The SI value of `text` in `unit`, using the grammar a scene param uses: `220`, `10k`,
/// `10kohm`, `4.7 kΩ`, `3.3V`. `unit` is the part file's unit, such as `V`, `ohm` or `1`.
/// A non-zero number an f64 cannot hold, such as `1e-400` or `1e400`, is an error.
pub fn parse_quantity(text: &str, unit: &str) -> Result<f64, String> {
    let Some(unit) = units::Unit::parse(unit) else {
        return Err(format!("`{unit}` is not a unit"));
    };
    units::parse(text, unit, 0)
}

/// An example of [`parse_quantity`]'s grammar for `unit`, for an error message.
pub fn quantity_example(unit: &str) -> &'static str {
    units::Unit::parse(unit)
        .map(units::Unit::example)
        .unwrap_or("0.5")
}

pub use summary::{
    BlockCard, Buy, Card, CardFile, CardValue, Choice, Doc, Folder, Holes, Literal, Missing,
    NotSimulated, Param, Pin, Rating, Real, Threshold, block_card, card, cards, catalog_cards,
    folders_in, is_estimate, missing_fields, param_sentence, rating_note, rating_sources,
    si_amount, source_text,
};

/// Findings the part-file reader reports for `parts/<id>/part.jsonc` in `files`. [`read`] uses
/// that reader on a part a project installed. Empty when the file is missing or not UTF-8.
pub fn part_findings(id: &str, files: &Folder) -> Vec<Diagnostic> {
    let Some(text) = utf8_file(files, "part.jsonc") else {
        return Vec::new();
    };
    project::part_diagnostics(id, &text)
}

/// Findings the part-file reader reports for `bytes`, a `part.jsonc` a project will hold at
/// `rel`, such as `parts/host/parts/m/part.jsonc`, a part's own copy of `m`. The folder that
/// holds the file is the part's id. Empty when the bytes are not UTF-8.
pub fn part_file_findings(rel: &str, bytes: &[u8]) -> Vec<Diagnostic> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    let id = rel
        .strip_suffix("/part.jsonc")
        .and_then(|folder| folder.rsplit('/').next())
        .unwrap_or(rel);
    project::part_file_diagnostics(rel, id, &files::strip_bom(text.to_string()))
}

/// Findings the scene reader reports for `bytes`, a scene a project will hold at `rel`, such
/// as the `scene.jsonc` a Block writes. Empty when the bytes are not UTF-8.
pub fn scene_file_findings(rel: &str, bytes: &[u8]) -> Vec<Diagnostic> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    project::scene_diagnostics(rel, &files::strip_bom(text.to_string()))
}

/// Findings the part-file reader reports for `blocks/<block>/<folder>/part.jsonc`, the part a
/// Block's scene names by its path, `./<folder>`, with `text` that file's text.
pub fn block_part_findings(block: &str, folder: &str, text: &str) -> Vec<Diagnostic> {
    project::block_part_diagnostics(block, folder, &files::strip_bom(text.to_string()))
}

/// Findings the scene reader reports for `blocks/<id>/scene.jsonc` in `files`. [`read`] uses
/// that reader on a scene. Empty when the file is missing or not UTF-8.
pub fn block_findings(id: &str, files: &Folder) -> Vec<Diagnostic> {
    let Some(text) = utf8_file(files, "scene.jsonc") else {
        return Vec::new();
    };
    project::scene_diagnostics(&format!("blocks/{id}/scene.jsonc"), &text)
}

fn utf8_file(files: &Folder, rel: &str) -> Option<String> {
    let text = std::str::from_utf8(files.get(rel)?).ok()?;
    Some(files::strip_bom(text.to_string()))
}

/// Type-checks a scene and every part file it reaches. On success, the netlist the engine
/// opens, with its warnings, such as `scene.no_supply`, in [`Netlist::warnings`]. Otherwise
/// every error, sorted by file, line and column. Only this reader refuses a scene for
/// `scene.two_supplies`, as the others run nothing.
pub fn read(files: &Files, scene: &Path) -> Result<Netlist, Vec<Diagnostic>> {
    let (netlist, _) = compile(files, scene, false, None)?;
    if netlist.two_supplies.is_empty() {
        Ok(netlist)
    } else {
        Err(netlist.two_supplies)
    }
}

/// What a viewer draws of a scene, read only as far as its instances, their params and its
/// layout: no param, firmware or ground check and no netlist. A page draws one part this way,
/// on its own. A file that does not parse, or a part the scene names that is missing, is the
/// error.
pub fn view(files: &Files, scene: &Path) -> Result<View, Vec<Diagnostic>> {
    let mut findings = diagnostic::Findings::default();
    let project = match project::load(files, scene, &mut findings) {
        Ok(project) => project,
        Err(sources) => return Err(findings.into_diagnostics(&sources)),
    };
    if !findings.is_empty() {
        return Err(findings.into_diagnostics(&project.sources));
    }
    Ok(circuit::view_only(&project))
}

/// [`read`], then on a scene that reads, its warnings and the lint rules' warnings, sorted by
/// file, line and column. Otherwise `read`'s errors.
pub fn lint(files: &Files, scene: &Path) -> Result<Vec<Diagnostic>, Vec<Diagnostic>> {
    compile(files, scene, true, None).map(|(_, warnings)| warnings)
}

/// What a scene gives when the only thing that stops it is firmware not built yet: the wiring
/// reads, with each chip whose firmware is missing left out.
pub struct Unbuilt {
    /// The `firmware_missing` errors.
    pub errors: Vec<Diagnostic>,
    /// The netlist, with each such chip left out.
    pub netlist: Netlist,
    /// The lint warnings of every rule but [`Unbuilt::skipped`]'s.
    pub warnings: Vec<Diagnostic>,
    /// The codes of the lint rules that read the chips, which wait for the firmware.
    pub skipped: &'static [&'static str],
}

/// [`lint`], except that a scene whose only errors are `firmware_missing` still lints, as
/// [`Unbuilt`] says. Any other error is `Err`, as `lint` gives it.
pub fn lint_unbuilt(
    files: &Files,
    scene: &Path,
) -> Result<Result<Vec<Diagnostic>, Unbuilt>, Vec<Diagnostic>> {
    match compile(files, scene, true, None) {
        Ok((_, warnings)) => Ok(Ok(warnings)),
        Err(errors) if only_firmware(&errors) => past_firmware(files, scene, true)
            .map(Err)
            .map_err(|_| errors),
        Err(errors) => Err(errors),
    }
}

/// [`read`], except that a scene whose only errors are `firmware_missing` still gives its
/// netlist, as [`Unbuilt`] says.
pub fn read_unbuilt(
    files: &Files,
    scene: &Path,
) -> Result<Result<Netlist, Unbuilt>, Vec<Diagnostic>> {
    match compile(files, scene, false, None) {
        Ok((netlist, _)) => Ok(Ok(netlist)),
        Err(errors) if only_firmware(&errors) => past_firmware(files, scene, false)
            .map(Err)
            .map_err(|_| errors),
        Err(errors) => Err(errors),
    }
}

fn only_firmware(errors: &[Diagnostic]) -> bool {
    !errors.is_empty() && errors.iter().all(|e| e.code == Code::FirmwareMissing)
}

/// The scene read again with each missing firmware's chip left out.
fn past_firmware(files: &Files, scene: &Path, lint: bool) -> Result<Unbuilt, ()> {
    let mut findings = diagnostic::Findings::default();
    let project = project::load(files, scene, &mut findings).map_err(|_| ())?;
    let mut warnings = diagnostic::Findings::default();
    let mut lints = diagnostic::Findings::default();
    let netlist = circuit::compile(
        &project,
        &mut findings,
        &mut warnings,
        lint.then_some(&mut lints),
        None,
        true,
    )
    .ok_or(())?;
    lints.extend_from(&warnings.copied_since(0));
    Ok(Unbuilt {
        errors: findings.into_diagnostics(&project.sources),
        netlist,
        warnings: lints.into_diagnostics(&project.sources),
        skipped: &circuit::NEED_FIRMWARE,
    })
}

/// What [`layout`] refuses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// The scene does not read: [`read`]'s errors.
    Scene(Vec<Diagnostic>),
    /// A joint the pose names that the scene does not have, or a value that is not a number.
    Pose { message: String, hint: String },
    /// A part's computed place is not a finite length, so the report cannot write it.
    Place { message: String, hint: String },
}

/// Where each part of a scene that reads sits, with its mounts, keepouts and joints, each joint
/// posed as `pose` says. A place that is not a finite length is refused.
pub fn layout(files: &Files, scene: &Path, pose: &Pose) -> Result<Layout, LayoutError> {
    let mut findings = diagnostic::Findings::default();
    let project = match project::load(files, scene, &mut findings) {
        Ok(project) => project,
        Err(sources) => return Err(LayoutError::Scene(findings.into_diagnostics(&sources))),
    };
    match circuit::layout(&project, &mut findings, pose) {
        Some(Ok(layout)) => Ok(layout),
        Some(Err(circuit::LayoutFail::Pose { message, hint })) => {
            Err(LayoutError::Pose { message, hint })
        }
        Some(Err(circuit::LayoutFail::Place { message, hint })) => {
            Err(LayoutError::Place { message, hint })
        }
        None => Err(LayoutError::Scene(
            findings.into_diagnostics(&project.sources),
        )),
    }
}

/// How `orbe check` and `orbe open` name the two counts: the parts the scene lists, and the
/// engine parts those expand to. A breadboard is a scene part and adds no engine part.
pub fn part_counts(scene: usize, engine: usize) -> String {
    let noun = |n: usize| if n == 1 { "part" } else { "parts" };
    format!(
        "{scene} scene {}, expanding to {engine} engine {}",
        noun(scene),
        noun(engine)
    )
}

#[cfg(test)]
mod tests {
    use super::part_counts;

    #[test]
    fn part_counts_names_the_scene_parts_and_the_engine_parts_they_expand_to() {
        assert_eq!(
            part_counts(5, 19),
            "5 scene parts, expanding to 19 engine parts"
        );
        assert_eq!(
            part_counts(1, 1),
            "1 scene part, expanding to 1 engine part"
        );
    }
}

/// The bytes of `rel`, a path from the folder `root`, read only inside that folder the way a
/// file param reads: not absolute, with no `..` that steps out of it, and no link that leads
/// out of it, checked on the file the bytes come from. `Err` holds the message and the hint
/// the scene reader gives for a path that leaves the folder, and `Ok` the read itself.
pub fn read_project_file(
    files: &Files,
    root: &Path,
    rel: &str,
) -> Result<std::io::Result<Vec<u8>>, (String, &'static str)> {
    params::read_in_home(files, root, root, rel)
        .ok_or_else(|| (params::outside_message(rel), params::OUTSIDE_HINT))
}

/// `rel` as [`read_project_file`] reads it, with no `.`, `..` or second `/`, so each file has one
/// spelling. `None` when it leaves the folder.
pub fn project_path(rel: &str) -> Option<String> {
    params::catalog_rel(rel)
}

/// What [`read_paths`] gives: the findings, and each path a file param takes.
#[derive(Clone, Debug, Default)]
pub struct ReadPaths {
    /// Every finding, sorted as [`read`] sorts them. Empty when the scene reads.
    pub findings: Vec<Diagnostic>,
    /// Each path a file param takes in the scene and the part files it reaches, the way
    /// [`read`] resolves them: the value an instance gets, or else its part's default. Empty when
    /// the scene does not load.
    pub file_paths: Vec<FilePath>,
}

/// [`read`], with the file paths it reads.
pub fn read_paths(files: &Files, scene: &Path) -> ReadPaths {
    let mut file_paths = Vec::new();
    let findings = match compile(files, scene, false, Some(&mut file_paths)) {
        Ok(_) => Vec::new(),
        Err(found) => found,
    };
    ReadPaths {
        findings,
        file_paths,
    }
}

fn compile(
    files: &Files,
    scene: &Path,
    lint: bool,
    paths: Option<&mut Vec<FilePath>>,
) -> Result<(Netlist, Vec<Diagnostic>), Vec<Diagnostic>> {
    let mut findings = diagnostic::Findings::default();
    let project = match project::load(files, scene, &mut findings) {
        Ok(project) => project,
        Err(sources) => return Err(findings.into_diagnostics(&sources)),
    };
    let mut warnings = diagnostic::Findings::default();
    let mut lints = diagnostic::Findings::default();
    let netlist = circuit::compile(
        &project,
        &mut findings,
        &mut warnings,
        lint.then_some(&mut lints),
        paths,
        false,
    );
    match netlist {
        Some(mut netlist) if findings.is_empty() => {
            lints.extend_from(&warnings.copied_since(0));
            netlist.warnings = warnings.into_diagnostics(&project.sources);
            Ok((netlist, lints.into_diagnostics(&project.sources)))
        }
        _ => Err(findings.into_diagnostics(&project.sources)),
    }
}

#[cfg(test)]
mod parse_once {
    use std::collections::BTreeMap;
    use std::path::Path;

    use crate::files::Files;

    #[test]
    fn a_read_parses_each_file_once() {
        let scene = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../blocks/nano-light-comparator/scene.jsonc");
        crate::syntax::take_parses();
        let read = crate::read(&Files::disk(), &scene);
        assert!(read.is_ok(), "the comparator scene reads");
        let mut counts = BTreeMap::<String, usize>::new();
        for path in crate::syntax::take_parses() {
            *counts.entry(path).or_default() += 1;
        }
        let repeated: Vec<_> = counts.iter().filter(|(_, n)| **n > 1).collect();
        assert!(
            !counts.is_empty(),
            "a read parsed nothing, so the count did not see the parse"
        );
        assert!(
            repeated.is_empty(),
            "a read parsed a file more than once: {repeated:?}"
        );
    }

    #[test]
    fn a_cached_parse_still_reports_its_findings() {
        let root = Path::new("proj");
        let path = Path::new("proj/dup.jsonc");
        let text = "{\n  \"color\": \"red\",\n  \"color\": \"blue\"\n}\n";
        let mut sources = crate::source::Sources::new(root);
        let file = sources.add(path, text.to_string());

        crate::syntax::take_parses();
        let mut quiet = crate::diagnostic::Findings::default();
        let first = crate::syntax::parse(&sources, file, &mut quiet);
        assert!(first.is_some(), "a duplicate key still parses");

        let mut reported = crate::diagnostic::Findings::default();
        let second = crate::syntax::parse(&sources, file, &mut reported);
        assert!(second.is_some(), "the cached parse returns the tree");

        let parses = crate::syntax::take_parses();
        assert_eq!(
            parses,
            vec!["dup.jsonc".to_string()],
            "the second call is a cache hit"
        );

        let got = reported.into_diagnostics(&sources);
        assert_eq!(
            got,
            quiet.into_diagnostics(&sources),
            "a cache hit reports the same findings as the first parse"
        );
        assert!(
            got.iter().any(|d| {
                d.code == crate::Code::Duplicate && d.message == "`color` is listed twice"
            }),
            "the hit reports the duplicate key, got {got:?}"
        );
    }
}
