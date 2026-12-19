//! What `orbe check` runs on a part or Block after a project installs it.
//!
//! The part-file reader and the scene reader have already accepted these folders. This places
//! each part in a scene, and reads each Block's scene, through the reader `orbe check` uses. The
//! parts are the folders being built, so a board's children and a Block's parts resolve from this
//! source. A Block's project is those part folders and the Block's own files.
//!
//! A part has no scene of its own. The build places it alone and sets each required param to
//! its example. A required param with none is a finding at the key of the param that declares
//! it, unless it takes a file: a file only an example uses is not part of the part, so such a
//! param, a chip's firmware, names a file that is not there, and the chip is read as `orbe
//! check` reads one whose firmware is not built yet. An example that names a file names the
//! copy already in the nested part folder.
//! When the part names no ground, and no part inside it does, the scene adds a voltage source
//! and names one of its pins as ground. When a part in that tree names a ground, those grounds
//! must agree. A Block's scene sets what it uses, so it is read as the Block wrote it.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use orbe_scene::{Card, Code, Diagnostic, FilePath, Files, Folder, Literal};
use serde_json::{Map, Value, json};

use crate::budget::Size;

/// Each part placed, and each Block scene, as `orbe check` reads it after an install. A file
/// param that names a path outside its part's or its Block's folder is
/// [`Refusal::Outside`], since an install does not copy it. Otherwise the findings `orbe check`
/// would print, with file paths that name the source folder.
pub(crate) enum Refusal {
    Outside(Vec<String>),
    Check(Vec<Diagnostic>),
    /// Placed with the parts it nests, it holds more than [`crate::budget`] lets one command
    /// lay out, or two of its paths laid out are one name.
    Layout(String),
}

pub(crate) fn refusal(
    parts: &BTreeMap<String, Folder>,
    blocks: &BTreeMap<String, Folder>,
    cards: &[Card],
) -> Option<Refusal> {
    let mut read = Vec::new();
    let mut gaps = Vec::new();
    for card in cards.iter().filter(|card| parts.contains_key(&card.name)) {
        let missing = example_gaps(parts, card);
        let covered: Vec<String> = missing.iter().map(|gap| gap.name.clone()).collect();
        gaps.extend(missing.into_iter().map(|gap| gap.diagnostic));
        let files = match place_part(parts, cards, card) {
            Ok(files) => files,
            Err(problem) => return Some(Refusal::Layout(format!("`{}` {problem}", card.name))),
        };
        let placed = orbe_scene::read_paths(&files, Path::new(SCENE));
        read.push((Item::Part(covered), placed));
    }
    for (id, folder) in blocks {
        let files = match block_project(parts, cards, folder) {
            Ok(files) => files,
            Err(problem) => return Some(Refusal::Layout(format!("`{id}` {problem}"))),
        };
        let placed = orbe_scene::read_paths(&files, Path::new(SCENE));
        read.push((Item::Block(id), placed));
    }

    let mut away: Vec<String> = read
        .iter()
        .flat_map(|(item, placed)| {
            placed
                .file_paths
                .iter()
                .filter_map(|path| outside(path, item))
        })
        .collect();
    if !away.is_empty() {
        away.sort();
        away.dedup();
        return Some(Refusal::Outside(away));
    }

    let mut found = Vec::new();
    for (item, placed) in read {
        match item {
            Item::Part(covered) => found.extend(
                placed
                    .findings
                    .into_iter()
                    .filter(|diagnostic| !example_covered(diagnostic, &covered))
                    .filter(|diagnostic| !unbuilt(diagnostic)),
            ),
            Item::Block(id) => found.extend(name_block(id, placed.findings)),
        }
    }
    found.extend(gaps);
    found.sort_by(|a, b| {
        (&a.file, a.line, a.column, a.code, &a.message)
            .cmp(&(&b.file, b.line, b.column, b.code, &b.message))
    });
    found.dedup();
    (!found.is_empty()).then_some(Refusal::Check(found))
}

const SCENE: &str = "scene.jsonc";

/// A required param with no example, named as the scene would ask for it, and the finding at
/// the key of the param that declares it.
struct Gap {
    name: String,
    diagnostic: Diagnostic,
}

/// Each required param of `card` that has no example, when the key of the param that declares
/// it can be read. A param that only passes its value on is reported on the part that gives it
/// a unit, choices or file.
fn example_gaps(parts: &BTreeMap<String, Folder>, card: &Card) -> Vec<Gap> {
    card.params
        .iter()
        .filter(|param| param.required && param.example.is_none() && param.file.is_none())
        .filter_map(|param| example_gap(parts, &card.name, &param.name))
        .collect()
}

fn example_gap(parts: &BTreeMap<String, Folder>, root: &str, param: &str) -> Option<Gap> {
    let (id, name) = declaring(parts, root, param)?;
    let text = part_text(parts.get(&id)?)?;
    let (line, column) = orbe_scene::param_key_at(&text, &name)?;
    Some(Gap {
        name: param.to_string(),
        diagnostic: Diagnostic {
            code: Code::Param,
            file: format!("parts/{id}/part.jsonc"),
            line,
            column,
            message: format!("required param `{name}` has no `example`"),
            hint: "add \"example\" with a value a scene could set".into(),
            refs: Vec::new(),
        },
    })
}

/// The part that declares `param`, and that param's name there. A param that only passes its
/// value on is followed until a part gives it a unit, choices or file. The walk stops at 16 steps.
fn declaring(
    parts: &BTreeMap<String, Folder>,
    root: &str,
    param: &str,
) -> Option<(String, String)> {
    let mut id = root.to_string();
    let mut name = param.to_string();
    for _ in 0..16 {
        let text = part_text(parts.get(&id)?)?;
        if orbe_scene::declares_param(&text, &name) {
            return Some((id, name));
        }
        let (child, child_param) = orbe_scene::passed_to(&text, &name)?;
        id = child;
        name = child_param;
    }
    None
}

fn part_text(folder: &Folder) -> Option<String> {
    let text = String::from_utf8_lossy(folder.get("part.jsonc")?);
    Some(text.strip_prefix('\u{feff}').unwrap_or(&text).to_string())
}

/// The in-memory scene's `` `r1` needs param `` line for a param whose missing example was
/// reported on the part file. Other findings stay, including one the scene still reports when
/// the key could not be read.
fn example_covered(diagnostic: &Diagnostic, names: &[String]) -> bool {
    diagnostic.file == SCENE
        && names
            .iter()
            .any(|name| diagnostic.message == format!("`r1` needs param `{name}`"))
}

/// The generated scene's `no file` finding for a required file param with no example, which
/// [`scene_params`] points at a file that is not there.
fn unbuilt(diagnostic: &Diagnostic) -> bool {
    diagnostic.file == SCENE && diagnostic.code == Code::FirmwareMissing
}

/// The path the generated scene gives a required file param with no example. No file is there.
pub const UNBUILT_DIR: &str = "unbuilt";

/// The project with a scene that places the part and sets each required param to its example.
/// A required file param with no example names a file under [`UNBUILT_DIR`], which is not there.
/// The part's own files are `parts/<id>/`, and each part it uses is nested one folder further
/// down. When the part and the parts inside it name no ground, the scene adds a voltage source.
/// Each part's bytes are held once, however many copies nest it. The error says the copies
/// hold more than [`crate::budget`] lets one command lay out, checked before any is made.
pub fn place_part(
    parts: &BTreeMap<String, Folder>,
    cards: &[Card],
    card: &Card,
) -> Result<Files, String> {
    place_part_with(parts, cards, card, Vec::new())
}

/// [`place_part`], with `built` added to the project: files a test hands the part, such as an
/// app at `unbuilt/app.bin` for a chip's `app`.
pub fn place_part_with(
    parts: &BTreeMap<String, Folder>,
    cards: &[Card],
    card: &Card,
    built: Vec<(PathBuf, Vec<u8>)>,
) -> Result<Files, String> {
    let mut files = Layout::new(parts, cards, [card.name.as_str()])?;
    for (path, bytes) in built {
        files.insert(path, bytes);
    }
    let mut laid = Vec::new();
    layout_paths(parts, cards, &card.name, "", &mut laid);
    if let Some(clash) = crate::case_clash(laid.iter().map(String::as_str)) {
        return Err(format!(
            "would lay out {}",
            clash.describe(&format!("parts/{}/", card.name))
        ));
    }
    files.nest(PathBuf::from("parts").join(&card.name), &card.name);
    let mut instance = Map::new();
    instance.insert("type".into(), json!(card.name));
    for (name, value) in scene_params(parts, card) {
        instance.insert(name, value);
    }
    let mut placed = Map::new();
    placed.insert("r1".into(), Value::Object(instance));
    let mut scene = Map::new();
    scene.insert("format".into(), json!(current_format()));
    if !tree_names_ground(parts, &card.name, &mut Vec::new()) {
        files.insert(PathBuf::from("probe-ground.jsonc"), probe_ground());
        placed.insert("g".into(), json!({ "type": "./probe-ground.jsonc" }));
        scene.insert("ground".into(), json!("g.neg"));
    }
    scene.insert("parts".into(), Value::Object(placed));
    let mut text = serde_json::to_string_pretty(&Value::Object(scene)).unwrap();
    text.push('\n');
    files.insert(PathBuf::from(SCENE), text.into_bytes());
    Ok(Files::shared(files.files))
}

/// Each required param's example, as the scene sets it. A file example is the path of the copy
/// in the nested folder of the part that declares the param.
fn scene_params(parts: &BTreeMap<String, Folder>, card: &Card) -> Map<String, Value> {
    let mut params = Map::new();
    for param in card.params.iter().filter(|param| param.required) {
        let Some(example) = &param.example else {
            if let Some(file) = &param.file {
                let name = format!("{UNBUILT_DIR}/{}.{file}", param.name);
                params.insert(param.name.clone(), Value::String(name));
            }
            continue;
        };
        let value = match example {
            Literal::Number(raw) => {
                serde_json::from_str(raw).unwrap_or_else(|_| Value::String(raw.clone()))
            }
            Literal::Name(name) if param.file.is_some() => {
                Value::String(nested_example(parts, &card.name, &param.name, name))
            }
            Literal::Name(name) => Value::String(name.clone()),
            Literal::Bool(value) => Value::Bool(*value),
        };
        params.insert(param.name.clone(), value);
    }
    params
}

/// `parts/<id>/…/<file>`, walking a param that only passes its value on until the part that
/// declares it. The walk stops at 16 steps.
fn nested_example(parts: &BTreeMap<String, Folder>, root: &str, param: &str, file: &str) -> String {
    let mut id = root.to_string();
    let mut name = param.to_string();
    let mut prefix = format!("parts/{root}");
    for _ in 0..16 {
        let Some(text) = parts.get(&id).and_then(part_text) else {
            break;
        };
        if orbe_scene::owns_param(&text, &name) {
            return format!("{prefix}/{file}");
        }
        let Some((child, child_param)) = orbe_scene::passed_to(&text, &name) else {
            break;
        };
        prefix = format!("{prefix}/parts/{child}");
        id = child;
        name = child_param;
    }
    format!("{prefix}/{file}")
}

/// Whether `id` or a part inside it names a ground. A scene ground would hide those.
fn tree_names_ground(parts: &BTreeMap<String, Folder>, id: &str, stack: &mut Vec<String>) -> bool {
    if stack.iter().any(|seen| seen == id) {
        return false;
    }
    let Some(text) = parts.get(id).and_then(part_text) else {
        return false;
    };
    if orbe_scene::names_ground(&text) {
        return true;
    }
    stack.push(id.to_string());
    let named = orbe_scene::catalog_part_ids(&text)
        .iter()
        .any(|child| tree_names_ground(parts, child, stack));
    stack.pop();
    named
}

/// A voltage source the scene names as ground when the part names none. It is not a catalog part.
fn probe_ground() -> Vec<u8> {
    let value = json!({
        "format": orbe_scene::PART_FORMATS.iter().copied().max().unwrap_or(1),
        "pins": { "pos": [1], "neg": [2] },
        "model": {
            "kind": "voltage_source",
            "voltage": { "value": 0, "unit": "V", "source": "user" },
            "pins": { "p": "pos", "n": "neg" }
        }
    });
    let mut text = serde_json::to_string_pretty(&value).unwrap();
    text.push('\n');
    text.into_bytes()
}

/// The project an install of the Block makes: each part the scene names at `parts/<id>/`,
/// with that part's own uses nested inside it, and the Block's files except `block.jsonc`.
fn block_project(
    parts: &BTreeMap<String, Folder>,
    cards: &[Card],
    folder: &Folder,
) -> Result<Files, String> {
    let ids = folder
        .get("scene.jsonc")
        .map(|scene| orbe_scene::catalog_part_ids(&String::from_utf8_lossy(scene)))
        .unwrap_or_default();
    let mut files = Layout::new(parts, cards, ids.iter().map(String::as_str))?;
    for (rel, bytes) in folder {
        if rel == "block.jsonc" || rel.starts_with("parts/") {
            continue;
        }
        files.insert(PathBuf::from(rel), bytes.clone());
    }
    for id in &ids {
        files.nest(PathBuf::from("parts").join(id), id);
    }
    Ok(Files::shared(files.files))
}

/// A part's files, by their paths in its folder, as bytes every copy shares.
type Shared = Vec<(String, Arc<[u8]>)>;

/// The files of a project being laid out, each part's bytes shared by every copy of it.
struct Layout<'a> {
    parts: &'a BTreeMap<String, Folder>,
    cards: &'a [Card],
    files: BTreeMap<PathBuf, Arc<[u8]>>,
    /// Each part's files, read once into shared bytes.
    shared: BTreeMap<String, Shared>,
}

impl<'a> Layout<'a> {
    /// An empty layout, when `tops` nest as parts may and, laid out with the parts they nest,
    /// fit in [`crate::budget`].
    fn new<'t>(
        parts: &'a BTreeMap<String, Folder>,
        cards: &'a [Card],
        tops: impl IntoIterator<Item = &'t str>,
    ) -> Result<Self, String> {
        let size = crate::budget::laid_out(
            tops.into_iter().map(str::to_string),
            |id| {
                parts.get(id).map_or_else(Size::default, |folder| {
                    Size::of_folder(
                        folder
                            .iter()
                            .map(|(path, bytes)| (path.as_str(), bytes.len() as u64)),
                    )
                })
            },
            |id| nested(id, parts, cards),
            String::clone,
        )?;
        if let Some(problem) = size.problem("placed with the parts it nests would lay out") {
            return Err(problem);
        }
        Ok(Layout {
            parts,
            cards,
            files: BTreeMap::new(),
            shared: BTreeMap::new(),
        })
    }

    fn insert(&mut self, path: PathBuf, bytes: Vec<u8>) {
        self.files.insert(path, bytes.into());
    }

    /// Part `id`'s files at `dest`, and a copy of each part it nests in `dest/parts/`. `id` is
    /// one of the parts [`Layout::new`] found nest as parts may.
    fn nest(&mut self, dest: PathBuf, id: &str) {
        let Some(folder) = self.parts.get(id) else {
            return;
        };
        let own = self.shared.entry(id.to_string()).or_insert_with(|| {
            folder
                .iter()
                .map(|(rel, bytes)| (rel.clone(), Arc::from(bytes.as_slice())))
                .collect()
        });
        for (rel, bytes) in own.iter() {
            self.files.insert(dest.join(rel), bytes.clone());
        }
        for dep in nested(id, self.parts, self.cards) {
            self.nest(dest.join("parts").join(&dep), &dep);
        }
    }
}

/// Each path of part `id` laid out after `prefix`, as [`Layout::nest`] lays it out: its own
/// files, and a copy of each part it nests in `parts/<dep>/`, laid out the same way. That
/// holds every copy `orbe add` nests, one for each part `id` uses. `id` is one of the parts
/// [`Layout::new`] found nest as parts may.
fn layout_paths(
    parts: &BTreeMap<String, Folder>,
    cards: &[Card],
    id: &str,
    prefix: &str,
    out: &mut Vec<String>,
) {
    if let Some(folder) = parts.get(id) {
        out.extend(folder.keys().map(|rel| format!("{prefix}{rel}")));
    }
    for dep in nested(id, parts, cards) {
        layout_paths(parts, cards, &dep, &format!("{prefix}parts/{dep}/"), out);
    }
}

/// The parts `id`'s folder holds a copy of: each it uses, then each other one it places.
fn nested(id: &str, parts: &BTreeMap<String, Folder>, cards: &[Card]) -> Vec<String> {
    let mut deps: Vec<String> = cards
        .iter()
        .find(|card| card.name == id)
        .map(|card| card.uses.keys().cloned().collect())
        .unwrap_or_default();
    let children = parts
        .get(id)
        .and_then(part_text)
        .map(|text| orbe_scene::catalog_part_ids(&text))
        .unwrap_or_default();
    for child in children {
        if !deps.iter().any(|seen| seen == &child) {
            deps.push(child);
        }
    }
    deps
}

fn current_format() -> u32 {
    orbe_scene::SCENE_FORMATS.iter().copied().max().unwrap_or(1)
}

enum Item<'a> {
    /// Required params of this part whose missing example was reported on a part file.
    Part(Vec<String>),
    Block(&'a str),
}

/// A sentence for a file param path read from outside the folder of the item that wrote it. A
/// path written in `parts/<id>/` must stay in that folder, and a Block's must stay in the
/// Block's. An absolute path never does.
fn outside(path: &FilePath, item: &Item) -> Option<String> {
    let mut written = path.file.split('/');
    let (home, at, site, what) = match (written.next(), written.next()) {
        (Some("parts"), Some(id)) => {
            let site = match item {
                // `r1` is the generated scene's, not a name the author wrote.
                Item::Part(_) => path.site.strip_prefix("r1.").unwrap_or(&path.site),
                Item::Block(_) => &path.site,
            };
            (
                PathBuf::from("parts").join(id),
                path.file.clone(),
                site,
                "a part's files must ship in its folder",
            )
        }
        _ => {
            let Item::Block(id) = item else {
                return None;
            };
            (
                PathBuf::new(),
                format!("blocks/{id}/{}", path.file),
                path.site.as_str(),
                "a Block's files must ship in its folder",
            )
        }
    };
    let folder = Path::new(&path.file).parent().unwrap_or(Path::new(""));
    if within(&folder.join(&path.path), &home) {
        return None;
    }
    Some(format!(
        "{at}:{}:{}: `{site}` names `{}`, outside the folder an install copies; {what}",
        path.line, path.column, path.path
    ))
}

/// `path` stays inside `home` once each `.` and `..` is taken in order.
fn within(path: &Path, home: &Path) -> bool {
    let mut stack: Vec<&std::ffi::OsStr> = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::Normal(name) => stack.push(name),
            Component::ParentDir => {
                if stack.pop().is_none() {
                    return false;
                }
            }
            Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    stack.iter().collect::<PathBuf>().starts_with(home)
}

fn name_block(id: &str, found: Vec<Diagnostic>) -> Vec<Diagnostic> {
    found
        .into_iter()
        .map(|mut diagnostic| {
            if diagnostic.file == SCENE {
                diagnostic.file = format!("blocks/{id}/{SCENE}");
            }
            diagnostic
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{SCENE, place_part, within};
    use std::path::{Path, PathBuf};

    /// The catalog's ESP32-S3 parts, read as the build reads them. They ship no ROM, which
    /// orbe carries, and no app: `app` and `partitions` name files under `unbuilt/`, which are
    /// not there, and that is the only finding.
    #[test]
    fn the_esp32s3_parts_read_with_no_app() {
        let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
        let parts = crate::folders(&repo, "parts").unwrap();
        let cards = orbe_scene::cards(&parts).unwrap();
        for id in [
            "esp32s3-qfn56",
            "esp32s3-wroom-1-n16r8",
            "esp32s3-devkitc-1",
        ] {
            let card = cards.iter().find(|card| card.name == id).unwrap();
            let placed = orbe_scene::read_paths(
                &place_part(&parts, &cards, card).unwrap(),
                Path::new(SCENE),
            );
            assert!(
                placed.findings.iter().all(super::unbuilt),
                "{id}: {:?}",
                placed.findings
            );
            let read: Vec<(String, String, String)> = placed
                .file_paths
                .iter()
                .map(|p| (p.file.clone(), p.site.clone(), p.path.clone()))
                .collect();
            let expect = [
                (
                    "scene.jsonc".to_string(),
                    "r1.app".to_string(),
                    "unbuilt/app.bin".to_string(),
                ),
                (
                    "scene.jsonc".to_string(),
                    "r1.partitions".to_string(),
                    "unbuilt/partitions.bin".to_string(),
                ),
            ];
            assert_eq!(read, expect, "{id}");
        }
    }

    #[test]
    fn a_path_stays_within_its_folder_only_while_every_walk_does() {
        let lamp = Path::new("parts/lamp");
        assert!(within(Path::new("parts/lamp/fw.hex"), lamp));
        assert!(within(Path::new("parts/lamp/./sub/../fw.hex"), lamp));
        assert!(!within(Path::new("parts/lamp/../other/fw.hex"), lamp));
        assert!(!within(Path::new("parts/lamp/../../fw.hex"), lamp));
        assert!(!within(Path::new("/home/fw.hex"), lamp));
        assert!(within(Path::new("fw.hex"), Path::new("")));
        assert!(!within(Path::new("../fw.hex"), Path::new("")));
        assert!(!within(Path::new("sketch/../../fw.hex"), Path::new("")));
    }
}
