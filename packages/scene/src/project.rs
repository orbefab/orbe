//! Finding and reading every part file a scene uses. The project root is the nearest folder
//! above the scene that holds `orbe.jsonc`, or the scene's own folder when none does. A project
//! reads `parts/<id>/` in its root for an id the scene names. A child is read from `<that part's folder>/parts/<id>/` when that file is
//! there, and otherwise from the project's `parts/<id>/`. A Block, a folder that holds
//! `block.jsonc`, reads every id from the part folders handed in with the files, or from the
//! `parts/` beside `blocks/` when it sits in a registry's folder.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::Version;
use crate::diagnostic::{Code, Diagnostic, Findings};
use crate::files::{Files, Kind, utf8};
use crate::model::{Comp, ParamKind, Part, Scene, TypeRef, decode_part, decode_scene};
use crate::source::{FileId, Sources, Span, display};
use crate::syntax::{self, Node};

/// The name of the official registry, the one this repo's `parts/` publishes to. A client maps
/// the name to a URL when it fetches.
pub const REGISTRY: &str = "@orbefab";

/// The file that makes a folder a Block.
pub const BLOCK: &str = "block.jsonc";

/// The file that makes a folder a registry's source, the folder that holds `parts/` and
/// `blocks/`.
const REGISTRY_FILE: &str = "registry.jsonc";

/// Where a project reads the catalog ids its files name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Store {
    /// The copies in `parts/<id>/`, as the project left them. A child is read from the folder
    /// of the part that names it.
    Copies,
    /// A Block. Ids are read flat from the part folders handed in, or from the `parts/`
    /// beside `blocks/` when none were handed in and the Block sits in a registry's folder.
    Catalog,
}

impl Store {
    /// A Block when `root` holds `block.jsonc`, found inside `root` as a part file is.
    pub(crate) fn of(files: &Files, root: &Path) -> Store {
        if files.kind_inside(&root.join(BLOCK), root) == Some(Kind::File) {
            Store::Catalog
        } else {
            Store::Copies
        }
    }

    pub(crate) fn has(self, files: &Files, root: &Path, id: &str, rel: &str) -> bool {
        self.read(files, root, id, rel).is_some()
    }

    /// The file `rel` of part `id`, read inside [`Store::home`].
    pub(crate) fn read(self, files: &Files, root: &Path, id: &str, rel: &str) -> Option<Vec<u8>> {
        if self == Store::Catalog
            && let Some(bytes) = files.catalog().file(id, rel)
        {
            return Some(bytes.to_vec());
        }
        let home = self.home(files, root)?;
        let folder = match self {
            Store::Copies => root.join("parts"),
            Store::Catalog => home.clone(),
        };
        files
            .read_inside(&folder.join(id).join(rel), &home)
            .ok()
            .flatten()
    }

    /// The folder every part file read by id is read inside, as [`Files::read_inside`] reads:
    /// a project's own folder, or the `parts/` beside `blocks/` a Block reads. `None` for a
    /// Block that is not in a registry's folder.
    pub(crate) fn home(self, files: &Files, root: &Path) -> Option<PathBuf> {
        match self {
            Store::Copies => Some(root.to_path_buf()),
            Store::Catalog => block_parts(files, root),
        }
    }
}

/// The `parts/` a Block reads, the folder beside `blocks/`, when the Block's folder is in
/// `blocks/` and the folder above that holds `registry.jsonc`, as a registry's source does.
/// A `parts` there that is a link out of that folder is not read. A Block anywhere else, such
/// as one downloaded on its own, reads no `parts/`, so it reads nothing above its folder.
fn block_parts(files: &Files, root: &Path) -> Option<PathBuf> {
    let blocks = root.parent()?;
    if blocks.file_name()? != "blocks" {
        return None;
    }
    let registry = blocks.parent()?;
    let parts = registry.join("parts");
    let source = files.kind_inside(&registry.join(REGISTRY_FILE), registry) == Some(Kind::File);
    (source && !matches!(files.reach_inside(&parts, registry), Ok(None))).then_some(parts)
}

/// The file that marks a project's root. `orbe add` writes it in the folder it runs in when
/// no folder above holds one.
pub const PROJECT_FILE: &str = "orbe.jsonc";

/// The command that installs the newest orbe, which a refusal of a newer project gives.
pub const UPDATE: &str = "curl -fsSL https://orbefab.com/orbe/install.sh | sh";

/// The version of this orbe.
pub fn this_orbe() -> Version {
    Version::parse(env!("CARGO_PKG_VERSION")).expect("the package version is three numbers")
}

/// Why no command goes on with the project whose `orbe.jsonc` reads as `file`, with where and
/// how to fix it. Its `orbe`, the oldest orbe that reads the project, comes before any other
/// key, since a newer orbe may have written the rest. `None` when this orbe will do.
fn project_refusal(file: &Node) -> Option<(Code, Span, String, &'static str)> {
    let value = |key: &str| file.get(key);
    if let Some(node) = value("orbe")
        && let Some(need) = node.str().and_then(Version::parse)
        && need > this_orbe()
    {
        let message = format!(
            "this project needs orbe {need} or newer, and this is orbe {}",
            this_orbe()
        );
        return Some((Code::Format, node.span, message, UPDATE));
    }
    let catalogs = file.props()?.iter().find(|prop| prop.key == "catalogs")?;
    Some((
        Code::Syntax,
        catalogs.key_span,
        format!("{PROJECT_FILE} has the key `catalogs`, which orbe does not read"),
        "remove `catalogs` and its value from orbe.jsonc, and keep the rest",
    ))
}

/// [`project_refusal`] for the text of `orbe.jsonc`, its message and its hint. `None` too for a
/// text that does not parse, which its reader says.
pub fn project_file_refusal(text: &str) -> Option<(String, &'static str)> {
    let mut sources = Sources::new(Path::new(""));
    let file = sources.add(Path::new(PROJECT_FILE), text.to_string());
    let node = syntax::parse(&sources, file, &mut Findings::default())?;
    project_refusal(&node).map(|(_, _, message, hint)| (message, hint))
}

/// The project root above `dir`: the nearest folder, `dir` first, that holds `orbe.jsonc`.
/// `None` when no folder above holds one. The folders above a project are trusted as named,
/// as [`Files`] says, so the lookup follows them as the system does.
pub fn project_root(files: &Files, dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|above| files.is_file(&above.join(PROJECT_FILE)))
        .map(Path::to_path_buf)
}

/// The project root of a scene in the folder `dir`: `dir` for a Block, a folder that holds
/// `block.jsonc`, which is its own project. Otherwise the nearest folder above that holds
/// `orbe.jsonc`, or `dir` itself when none does.
pub fn scene_root(files: &Files, dir: &Path) -> PathBuf {
    if files.is_file(&dir.join(BLOCK)) {
        return dir.to_path_buf();
    }
    project_root(files, dir).unwrap_or_else(|| dir.to_path_buf())
}

/// The file `rel` of part `id` as the project in `root` reads it. A project reads
/// `parts/<id>/<rel>`, and a path such as `parts/<board>/parts/<child>/<file>` is `id` of the
/// first folder with the rest as `rel`. A Block reads the `parts/` beside `blocks/`, or the
/// part folders handed in with the files.
pub fn part_file(files: &Files, root: &Path, id: &str, rel: &str) -> Option<Vec<u8>> {
    Store::of(files, root).read(files, root, id, rel)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Owner {
    Scene,
    Part(usize),
}

pub(crate) struct Project<'f> {
    pub(crate) files: &'f Files,
    pub(crate) store: Store,
    pub(crate) sources: Sources,
    pub(crate) scene: Scene,
    pub(crate) parts: Vec<Part>,
    /// The part each instance's `type` names, by its owner and its index in `parts`.
    pub(crate) types: BTreeMap<(Owner, usize), usize>,
}

impl Project<'_> {
    pub(crate) fn comp(&self, owner: Owner) -> &Comp {
        match owner {
            Owner::Scene => &self.scene.comp,
            Owner::Part(id) => &self.parts[id].comp,
        }
    }

    /// The folder a file param written in a file in `dir` reads inside: the project root, or,
    /// for a part file the project reaches outside that folder, a Block's part beside
    /// `blocks/`, the folder of that part file.
    pub(crate) fn home(&self, dir: &Path) -> PathBuf {
        home(self.sources.root(), dir)
    }

    pub(crate) fn file(&self, owner: Owner) -> FileId {
        match owner {
            Owner::Scene => self.scene.file,
            Owner::Part(id) => self.parts[id].file,
        }
    }
}

/// [`Project::home`], for the project root `root`.
fn home(root: &Path, dir: &Path) -> PathBuf {
    if dir.starts_with(root) {
        root.to_path_buf()
    } else {
        dir.to_path_buf()
    }
}

/// Where a part file on disk is read from: the path `at`, read only inside the folder `home`,
/// and named `shown` in a finding when it leaves it.
struct Inside {
    home: PathBuf,
    at: PathBuf,
    shown: String,
}

/// How to fix a part path that leaves the project's folder.
const PART_OUTSIDE_HINT: &str =
    "copy the part into the project's folder, and write its path from the file that names it";

struct Loader<'a> {
    files: &'a Files,
    store: Store,
    out: &'a mut Findings,
    sources: Sources,
    scene_path: PathBuf,
    parts: Vec<Part>,
    /// `None` for a file that did not read, so it is reported once.
    loaded: BTreeMap<PathBuf, Option<usize>>,
    stack: Vec<PathBuf>,
    types: BTreeMap<(Owner, usize), usize>,
    missing: Vec<Gap>,
    /// `orbe add`, run from where the scene was named, as hints print it.
    add: String,
    /// The project folder as the user named it, when that is not the current folder.
    /// Printed commands are relative to where `orbe` ran, and `chmod` has no `-C`.
    hint_at: Option<PathBuf>,
    /// `parts/` is a directory this process cannot list. Catalog ids are not reported
    /// missing: the folder is there, and a missing-part hint would not be the repair.
    parts_unreadable: bool,
}

/// Parses `file` and reads it as a part. This is the part-file reader `orbe check` runs.
pub(crate) fn parse_part(
    sources: &Sources,
    file: FileId,
    label: String,
    out: &mut Findings,
    add: &str,
) -> Option<Part> {
    syntax::parse(sources, file, out)
        .and_then(|tree| decode_part(sources, file, label, &tree, out, add))
}

/// Parses `file` and reads it as a scene. This is the scene reader `orbe check` runs.
pub(crate) fn parse_scene(sources: &Sources, file: FileId, out: &mut Findings) -> Option<Scene> {
    syntax::parse(sources, file, out).and_then(|tree| decode_scene(sources, file, &tree, out))
}

/// Findings [`parse_part`] reports for the text of `parts/<id>/part.jsonc`.
pub(crate) fn part_diagnostics(id: &str, text: &str) -> Vec<Diagnostic> {
    part_file_diagnostics(&format!("parts/{id}/part.jsonc"), id, text)
}

/// Findings [`parse_part`] reports for the text of the part file at `rel`, the part `id`.
pub(crate) fn part_file_diagnostics(rel: &str, id: &str, text: &str) -> Vec<Diagnostic> {
    reader_diagnostics(rel, text, |sources, file, out| {
        parse_part(sources, file, id.to_string(), out, "orbe add");
    })
}

/// Findings [`parse_part`] reports for the text of `blocks/<block>/<folder>/part.jsonc`, read
/// as the scene reads the part it names as `./<folder>`.
pub(crate) fn block_part_diagnostics(block: &str, folder: &str, text: &str) -> Vec<Diagnostic> {
    reader_diagnostics(
        &format!("blocks/{block}/{folder}/part.jsonc"),
        text,
        |sources, file, out| {
            parse_part(
                sources,
                file,
                format!("{folder}/part.jsonc"),
                out,
                "orbe add",
            );
        },
    )
}

/// Findings [`parse_scene`] reports for the text of the scene at `rel`.
pub(crate) fn scene_diagnostics(rel: &str, text: &str) -> Vec<Diagnostic> {
    reader_diagnostics(rel, text, |sources, file, out| {
        parse_scene(sources, file, out);
    })
}

fn reader_diagnostics(
    rel: &str,
    text: &str,
    decode: impl FnOnce(&Sources, FileId, &mut Findings),
) -> Vec<Diagnostic> {
    let root = Path::new("registry");
    let mut sources = Sources::new(root);
    let file = sources.add(&root.join(rel), text.to_string());
    let mut out = Findings::default();
    decode(&sources, file, &mut out);
    out.into_diagnostics(&sources)
}

/// Reads the scene and everything it uses. When the scene itself does not read, the files
/// read so far, so its findings can be placed.
pub(crate) fn load<'f>(
    files: &'f Files,
    scene_path: &Path,
    out: &mut Findings,
) -> Result<Project<'f>, Sources> {
    let mut loader = Loader::new(files, scene_path, out);
    let scene_path = loader.scene_path.clone();
    let root = loader.sources.root().to_path_buf();
    let store = loader.store;
    if store == Store::Copies && loader.refuse_project_file(&root) {
        return Err(loader.sources);
    }
    let scene = loader
        .read_scene(&scene_path)
        .and_then(|file| parse_scene(&loader.sources, file, loader.out));
    let Some(scene) = scene else {
        return Err(loader.sources);
    };
    match store {
        Store::Copies => loader.note_parts_dir(&root),
        Store::Catalog => loader.no_copies(&root, scene.file),
    }
    let types: Vec<_> = scene.comp.parts.iter().map(|i| i.ty.clone()).collect();
    loader.resolve(Owner::Scene, &scene_path, false, types);
    loader.report_missing();
    let places: Vec<Span> = scene.comp.parts.iter().map(|i| i.name_span).collect();
    if loader.refuse_nesting(&places) {
        return Err(loader.sources);
    }
    Ok(Project {
        files,
        store,
        sources: loader.sources,
        scene,
        parts: loader.parts,
        types: loader.types,
    })
}

/// Why the project around `scene_path`, with each id in `also` placed by its scene as well,
/// does not nest as parts may, read the way [`load`] reads it: one part reaches itself, one
/// holds too many parts or nests too deep, or the scene holds too many. A scene that is not
/// there or does not read places only `also`. `orbe add` runs this on the project as it will
/// be once written, so it refuses what `orbe check` would, and walks every way a scene or a
/// part names a part: an id, a `./` path, a copy in the placing part's own `parts/`, and the
/// project's `parts/`. `orbe add` writes copies, so the project is read as one that reads its
/// copies even when the folder holds `block.jsonc`.
pub fn nesting(files: &Files, scene_path: &Path, also: &[String]) -> Option<String> {
    let mut out = Findings::default();
    let mut loader = Loader::new(files, scene_path, &mut out);
    loader.store = Store::Copies;
    let scene_path = loader.scene_path.clone();
    let scene = if files.is_file(&scene_path) {
        loader
            .read_scene(&scene_path)
            .and_then(|file| parse_scene(&loader.sources, file, loader.out))
    } else {
        None
    };
    let file = match &scene {
        Some(scene) => scene.file,
        None => loader.sources.add(&scene_path, String::new()),
    };
    let mut types = Vec::new();
    let mut places = Vec::new();
    if let Some(scene) = &scene {
        for instance in &scene.comp.parts {
            types.push(instance.ty.clone());
            places.push(instance.name_span);
        }
    }
    for id in also {
        types.push(Some((TypeRef::Id(id.clone()), Span::start_of(file))));
        places.push(Span::start_of(file));
    }
    let mark = loader.out.len();
    loader.resolve(Owner::Scene, &scene_path, false, types);
    loader.refuse_nesting(&places);
    out.messages_since(mark, Code::Cycle).into_iter().next()
}

impl<'a> Loader<'a> {
    fn new(files: &'a Files, scene_path: &Path, out: &'a mut Findings) -> Loader<'a> {
        let hint_at = hint_dir(scene_path);
        let add = add_command(hint_at.as_deref());
        let scene_path = in_real_folder(files, scene_path);
        let root = scene_root(files, scene_path.parent().unwrap_or(Path::new(".")));
        let mut sources = Sources::new(&root);
        sources.test_kinds = files.test_kinds();
        Loader {
            files,
            store: Store::of(files, &root),
            out,
            sources,
            scene_path: scene_path.clone(),
            parts: Vec::new(),
            loaded: BTreeMap::new(),
            stack: vec![scene_path],
            types: BTreeMap::new(),
            missing: Vec::new(),
            add,
            hint_at,
            parts_unreadable: false,
        }
    }

    /// Refuses the project when [`project_refusal`] does, before the scene is read, so no other
    /// finding tells its maker to take out what this orbe does not know. The list of parts in
    /// that file is not read here, and neither is a file that does not parse.
    fn refuse_project_file(&mut self, root: &Path) -> bool {
        let path = root.join(PROJECT_FILE);
        let Ok(Some(bytes)) = self.files.read_inside(&path, root) else {
            return false;
        };
        let file = self
            .sources
            .add(&path, String::from_utf8_lossy(&bytes).into_owned());
        let node = syntax::parse(&self.sources, file, &mut Findings::default());
        let Some((code, span, message, hint)) = node.as_ref().and_then(project_refusal) else {
            return false;
        };
        self.out.push(code, span, message, hint.into());
        true
    }

    /// The scene, read inside the project's folder. A scene that is a link out of it does not
    /// read.
    fn read_scene(&mut self, path: &Path) -> Option<FileId> {
        let text = match self.files.read_inside(path, self.sources.root()) {
            Ok(Some(bytes)) => utf8(bytes),
            Ok(None) => {
                let file = self.sources.add(path, String::new());
                let shown = display(self.sources.root(), path);
                self.out.push(
                    Code::Io,
                    Span::start_of(file),
                    crate::params::outside_message(&shown),
                    format!(
                        "`{shown}` is a link that leads out of the folder; copy the scene it leads to in its place"
                    ),
                );
                return None;
            }
            Err(error) => Err(error),
        };
        self.add_read(path, text)
    }

    /// The part file at `path`, read from `inside.at` only inside `inside.home` the way
    /// [`Files::read_inside`] reads. A file found inside that leaves `home` by the time it is
    /// read, or a path to it through a link that leaves, is refused as one outside.
    fn read_inside(&mut self, path: &Path, inside: &Inside, span: Span) -> Option<FileId> {
        let Inside { home, at, shown } = inside;
        let text = match self.files.read_inside(at, home) {
            Ok(Some(bytes)) => utf8(bytes),
            Ok(None) => {
                self.out.push(
                    Code::Type,
                    span,
                    crate::params::outside_message(shown),
                    PART_OUTSIDE_HINT.into(),
                );
                return None;
            }
            Err(error) => Err(error),
        };
        self.add_read(path, text)
    }

    /// The file at `path` as read, or a finding for the error.
    fn add_read(&mut self, path: &Path, text: io::Result<String>) -> Option<FileId> {
        match text {
            Ok(text) => Some(self.sources.add(path, text)),
            Err(error) => {
                let file = self.sources.add(path, String::new());
                let shown = display(self.sources.root(), path);
                let hint = if error.kind() == io::ErrorKind::PermissionDenied {
                    chmod_hint(self.hint_at.as_deref(), Path::new(&shown), false)
                } else if error.kind() == io::ErrorKind::FileTooLarge {
                    "the files of a real project come to a few MB; remove what is larger".into()
                } else {
                    "check that the path exists and is readable".into()
                };
                self.out.push(
                    Code::Io,
                    Span::start_of(file),
                    format!("cannot read {shown}: {error}"),
                    hint,
                );
                None
            }
        }
    }

    /// `parts/` is a folder inside the project and cannot be listed. One finding names that
    /// directory. A later catalog id is not `part_missing`: the copy may be there, and
    /// `orbe add` cannot see it.
    fn note_parts_dir(&mut self, root: &Path) {
        let parts = root.join("parts");
        if self.files.kind_inside(&parts, root) != Some(Kind::Dir) {
            return;
        }
        if let Err(error) = self.files.list_inside(&parts, root) {
            self.parts_unreadable = true;
            self.note_unreadable(&parts, &error);
        }
    }

    /// A directory that could not be listed. A directory needs search permission as well as
    /// read, so the hint is `chmod u+rx`.
    fn note_unreadable(&mut self, path: &Path, error: &io::Error) {
        let file = self.sources.add(path, String::new());
        let shown = display(self.sources.root(), path);
        let hint = if error.kind() == io::ErrorKind::PermissionDenied {
            chmod_hint(self.hint_at.as_deref(), Path::new(&shown), true)
        } else {
            "check that the path exists and is readable".into()
        };
        self.out.push(
            Code::Io,
            Span::start_of(file),
            format!("cannot read {shown}: {error}"),
            hint,
        );
    }

    /// A Block reads every id from the catalog, so a `parts/` folder beside it would not be read.
    fn no_copies(&mut self, root: &Path, scene: FileId) {
        if self.files.link_kind(&root.join("parts")).is_some() {
            self.out.push(
                Code::Role,
                Span::start_of(scene),
                format!(
                    "this folder holds {BLOCK}, so it is a Block, which reads the parts/ beside blocks/, and it also holds `parts`"
                ),
                format!(
                    "remove `parts`, or remove {BLOCK} to make the folder a project that reads its own copies"
                ),
            );
        }
    }

    /// A Block's catalog part, placed at the path its copy would have in a project.
    fn read_catalog(&mut self, path: &Path, id: &str) -> Option<FileId> {
        let bytes = self.files.catalog().file(id, "part.jsonc")?;
        let text = String::from_utf8_lossy(bytes).into_owned();
        Some(self.sources.add(path, text))
    }

    /// Resolves each `type` in a file's `parts`, reading every part file it reaches.
    fn resolve(
        &mut self,
        owner: Owner,
        owner_path: &Path,
        catalog_owner: bool,
        types: Vec<Option<(TypeRef, Span)>>,
    ) {
        let root = self.sources.root().to_path_buf();
        for (index, ty) in types.into_iter().enumerate() {
            let Some((ty, span)) = ty else { continue };
            let found = match ty {
                TypeRef::Id(id) => {
                    if self.store == Store::Copies
                        && self.parts_unreadable
                        && matches!(owner, Owner::Scene)
                    {
                        continue;
                    }
                    let given = self.store == Store::Catalog && !self.files.catalog().is_empty();
                    if given {
                        let path = root.join("parts").join(&id).join("part.jsonc");
                        if self.files.catalog().file(&id, "part.jsonc").is_none() {
                            self.missing.push(Gap::new(
                                id.clone(),
                                span,
                                format!("parts/{id}"),
                                GapKind::Absent,
                            ));
                            continue;
                        }
                        self.load_part_from(&path, None, id.clone(), true, span)
                    } else {
                        let Some(home) = self.store.home(self.files, &root) else {
                            self.missing.push(Gap::new(
                                id.clone(),
                                span,
                                format!("parts/{id}"),
                                GapKind::Absent,
                            ));
                            continue;
                        };
                        let mut opened = None;
                        let mut gap = None;
                        for folder in self.id_folders(owner, owner_path, &id) {
                            if self.files.kind_inside(&folder, &home) == Some(Kind::Dir)
                                && let Err(error) = self.files.list_inside(&folder, &home)
                            {
                                self.note_unreadable(&folder, &error);
                                opened = None;
                                gap = None;
                                break;
                            }
                            let path = folder.join("part.jsonc");
                            match self.files.reach_inside(&path, &home) {
                                Ok(Some((Kind::File, real))) => {
                                    opened = Some((real, path));
                                    break;
                                }
                                // A part file reached through a link that leaves `home` is
                                // refused as one outside, whatever is there, so nothing
                                // outside is looked at.
                                Ok(None) => {
                                    opened = Some((path.clone(), path));
                                    break;
                                }
                                _ => {}
                            }
                            if gap.is_none() {
                                let shown = display(&root, &folder);
                                gap =
                                    Some(Gap::new(id.clone(), span, shown, self.gap_kind(&folder)));
                            }
                        }
                        let Some((path, at)) = opened else {
                            if let Some(gap) = gap {
                                self.missing.push(gap);
                            }
                            continue;
                        };
                        let inside = Inside {
                            home,
                            shown: display(&root, &at),
                            at,
                        };
                        self.load_part_from(&path, Some(inside), id.clone(), false, span)
                    }
                }
                TypeRef::Path(rel) => {
                    if catalog_owner {
                        self.out.push(
                            Code::Type,
                            span,
                            format!(
                                "a catalog part names its children by id, not by the path `{rel}`"
                            ),
                            "name the child by its catalog id, as \"type\": \"led-5mm\"".into(),
                        );
                        continue;
                    }
                    let Some((path, home)) = self.part_path(owner_path, &rel, span) else {
                        continue;
                    };
                    let label = display(&root, &path);
                    let inside = Inside {
                        home,
                        at: path.clone(),
                        shown: label.clone(),
                    };
                    self.load_part_from(&path, Some(inside), label, false, span)
                }
            };
            if let Some(part) = found {
                self.types.insert((owner, index), part);
            }
        }
    }

    /// The part file `rel` names, written in the file at `owner_path`, and the folder it is
    /// read inside, [`Project::home`], where a file param written there reads. The path is
    /// the one that check passed, so a `..` after a link cannot step out, and
    /// [`Loader::load_part_from`] reads it without leaving that folder.
    fn part_path(
        &mut self,
        owner_path: &Path,
        rel: &str,
        span: Span,
    ) -> Option<(PathBuf, PathBuf)> {
        let dir = owner_path.parent().unwrap_or(Path::new("."));
        let home = home(self.sources.root(), dir);
        let reach = |path: &Path| self.files.reach_inside(path, &home);
        let mut path = dir.join(rel);
        let mut written = rel.to_string();
        if matches!(reach(&path), Ok(Some((Kind::Dir, _)))) {
            path = path.join("part.jsonc");
            written = format!("{}/part.jsonc", rel.trim_end_matches('/'));
        }
        // The path as written, with each `..` applied by name, stays inside `home`, and names
        // the file the path reaches through its links.
        let checked = crate::params::written_in_home(&home, dir, &written);
        let reached = match (&checked, reach(&path)) {
            (Some(checked), Ok(Some((Kind::File, real)))) => {
                let same = reach(checked)
                    .ok()
                    .flatten()
                    .is_some_and(|(_, r)| r == real);
                same.then_some(Ok(real))
            }
            (Some(_), Ok(None)) | (None, _) => None,
            (Some(_), _) => Some(Err(())),
        };
        let Some(reached) = reached else {
            self.out.push(
                Code::Type,
                span,
                crate::params::outside_message(rel),
                PART_OUTSIDE_HINT.into(),
            );
            return None;
        };
        let is_json = path
            .extension()
            .is_some_and(|e| e == "jsonc" || e == "json");
        let (Ok(path), true) = (reached, is_json) else {
            self.out.push(
                Code::Type,
                span,
                format!("`{rel}` is not a part file or a folder holding part.jsonc"),
                "a path is relative to the file that names it".into(),
            );
            return None;
        };
        if path == self.scene_path {
            self.out.push(
                Code::Role,
                span,
                format!("`{rel}` is the scene; a scene is not a part and cannot be a `type`"),
                "point `type` at a part file".into(),
            );
            return None;
        }
        // `parts/<id>/` is the project's copy of that part. A scene names it by id.
        let parts = self.sources.root().join("parts");
        if let Ok(rest) = path.strip_prefix(&parts)
            && let Some(std::path::Component::Normal(name)) = rest.components().next()
        {
            let id = name.to_string_lossy();
            // `parts/@<registry>/<id>/` is where a part of that registry was kept, which this
            // orbe refuses as it refuses `@<registry>/<id>`.
            if id.starts_with('@') && self.files.is_dir(&parts.join(name)) {
                let mut named = id.to_string();
                if let Some(std::path::Component::Normal(next)) = rest.components().nth(1) {
                    named = format!("{named}/{}", next.to_string_lossy());
                }
                crate::model::refuse_registry_type(&named, span, self.out);
                return None;
            }
            let folder = parts.join(name);
            if self.files.is_dir(&folder) || self.files.is_file(&folder.join("part.jsonc")) {
                self.out.push(
                    Code::Type,
                    span,
                    format!("`{rel}` is inside the part `{id}`"),
                    format!("name it by its id, as \"type\": \"{id}\""),
                );
                return None;
            }
        }
        Some((path, home))
    }

    /// Reads the part file at `path`, its real path, and the parts it places. `inside` says
    /// where it is read from and the folder it is read inside: every part file on disk is read
    /// that way. A `catalog` part is one handed in with the files.
    fn load_part_from(
        &mut self,
        path: &Path,
        inside: Option<Inside>,
        label: String,
        catalog: bool,
        span: Span,
    ) -> Option<usize> {
        if self.stack.iter().any(|p| p == path) {
            let chain: Vec<String> = self
                .stack
                .iter()
                .chain([&path.to_path_buf()])
                .map(|p| display(self.sources.root(), p))
                .collect();
            self.out.push(
                Code::Cycle,
                span,
                format!("this part reaches itself: {}", chain.join(" -> ")),
                "a part's type cannot reach its own file".into(),
            );
            return None;
        }
        if let Some(loaded) = self.loaded.get(path) {
            return *loaded;
        }
        let file = match inside {
            _ if catalog => self.read_catalog(path, &label),
            Some(inside) => self.read_inside(path, &inside, span),
            None => None,
        };
        let part = file.and_then(|file| {
            let before = self.out.len();
            let mut part = parse_part(&self.sources, file, label, self.out, &self.add);
            if let Some(part) = &mut part {
                part.reported = self.out.since(before);
            }
            part
        });
        let Some(part) = part else {
            self.loaded.insert(path.to_path_buf(), None);
            return None;
        };
        let types: Vec<_> = part.comp.parts.iter().map(|i| i.ty.clone()).collect();
        self.parts.push(part);
        let id = self.parts.len() - 1;
        self.loaded.insert(path.to_path_buf(), Some(id));
        // `stack` holds the scene and each part above this one. A part more than [`DEEPEST`]
        // levels below the scene is read, so the walk in [`Loader::refuse_nesting`] finds the
        // chain too deep, and the parts it places are not, so a chain of any length on disk
        // reads in as many steps as the limit.
        if self.stack.len() <= crate::DEEPEST + 1 {
            self.stack.push(path.to_path_buf());
            self.resolve(Owner::Part(id), path, catalog, types);
            self.stack.pop();
        }
        self.check_child_joints(id);
        Some(id)
    }

    /// Whether the parts the scene places do not nest as parts may, by
    /// [`crate::nesting::scene_problem`], with a finding at the first place that reaches the
    /// problem, or at the first place when the scene as a whole holds too many. `places` holds
    /// the span of each of the scene's places, by its index. Every part file is read once,
    /// however many parts place it, but the circuit holds a part once per place, so a part
    /// placing two parts that each place two, and so on, or a scene placing one large part
    /// many times, would hold millions. Loops never reach here, since
    /// [`Loader::load_part_from`] drops the place that closes one.
    fn refuse_nesting(&mut self, places: &[Span]) -> bool {
        let children = |part: &usize| -> Vec<usize> {
            (0..self.parts[*part].comp.parts.len())
                .filter_map(|index| self.types.get(&(Owner::Part(*part), index)).copied())
                .collect()
        };
        let placed: Vec<(usize, Span)> = places
            .iter()
            .enumerate()
            .filter_map(|(index, span)| {
                self.types
                    .get(&(Owner::Scene, index))
                    .map(|&part| (part, *span))
            })
            .collect();
        let found =
            crate::nesting::scene_problem(placed.iter().map(|(part, _)| *part), children, |part| {
                self.parts[*part].label.clone()
            });
        let Err((root, problem)) = found else {
            return false;
        };
        let span = placed
            .iter()
            .find(|(part, _)| root.is_none_or(|root| root == *part))
            .map(|(_, span)| *span);
        let Some(span) = span else {
            return false;
        };
        self.out.push(
            Code::Cycle,
            span,
            problem,
            format!(
                "a part nests at most {} levels and holds at most {} parts, and a scene holds at most {}; remove this part, or the part file that places too many",
                crate::DEEPEST,
                crate::MOST_INSIDE,
                crate::MOST_PLACED
            ),
        );
        true
    }

    /// Each joint that follows a child's param follows a number with both bounds, or any number
    /// for a continuous joint, as one that follows the part's own param does.
    fn check_child_joints(&mut self, id: usize) {
        let part = &self.parts[id];
        let mut found = Vec::new();
        for joint in &part.child_joints {
            let Some(index) = part.comp.parts.iter().position(|i| i.name == joint.child) else {
                continue;
            };
            let Some(&child) = self.types.get(&(Owner::Part(id), index)) else {
                continue;
            };
            let child = &self.parts[child];
            let (message, hint) = match child.param(&joint.param) {
                None => (
                    format!(
                        "joint `{}` follows `{}.{}`, and `{}` is a {} with no param `{}`",
                        joint.joint,
                        joint.child,
                        joint.param,
                        joint.child,
                        child.label,
                        joint.param
                    ),
                    "name a param the child declares".to_string(),
                ),
                Some(decl)
                    if matches!(
                        decl.kind,
                        ParamKind::Number { range, .. }
                            if joint.continuous || (range.has_lower() && range.has_upper())
                    ) =>
                {
                    continue;
                }
                Some(_) => (
                    format!(
                        "joint `{}` follows `{}.{}`, which is not a bounded number",
                        joint.joint, joint.child, joint.param
                    ),
                    "follow a child's param with both bounds, or remove `by`".to_string(),
                ),
            };
            found.push((joint.span, message, hint));
        }
        for (span, message, hint) in found {
            self.out.push(Code::Param, span, message, hint);
        }
    }

    /// Where an id is read, first choice first. A scene's ids are `parts/<id>/`. A part's
    /// child is `<that part's folder>/parts/<id>/` when the part file is `part.jsonc`, and
    /// the project's `parts/<id>/` when that copy is not there. A loose part file has no
    /// folder of its own, so its children are read from the project. A Block reads one flat
    /// `parts/` beside `blocks/`.
    fn id_folders(&self, owner: Owner, owner_path: &Path, id: &str) -> Vec<PathBuf> {
        let root = self.sources.root();
        if self.store == Store::Catalog {
            return block_parts(self.files, root)
                .map(|parts| parts.join(id))
                .into_iter()
                .collect();
        }
        let project = root.join("parts").join(id);
        if matches!(owner, Owner::Scene) {
            return vec![project];
        }
        let nested = owner_path
            .file_name()
            .is_some_and(|name| name == "part.jsonc")
            .then(|| {
                owner_path
                    .parent()
                    .unwrap_or(Path::new("."))
                    .join("parts")
                    .join(id)
            });
        match nested {
            Some(folder) if folder != project => vec![folder, project],
            _ => vec![project],
        }
    }

    fn gap_kind(&self, folder: &Path) -> GapKind {
        match self.files.link_kind(folder) {
            Some(Kind::Link) => GapKind::Link,
            Some(Kind::Dir) => GapKind::NoFile,
            Some(_) => GapKind::File,
            None => GapKind::Absent,
        }
    }

    /// One finding per missing id. A scene-level id that is simply absent shares one
    /// `orbe add`. A folder with no `part.jsonc`, a file or a link in its place, and a child
    /// that is not inside its parent, each name the top part folder to remove.
    fn report_missing(&mut self) {
        let root = self.sources.root().to_path_buf();
        let mut found: Vec<Gap> = Vec::new();
        for gap in &self.missing {
            if found
                .iter()
                .any(|seen| seen.id == gap.id && seen.place == gap.place)
            {
                continue;
            }
            found.push(gap.clone());
        }
        let mut absent: Vec<String> = found
            .iter()
            .filter(|gap| gap.kind == GapKind::Absent && gap.scene_level())
            .map(|gap| gap.id.clone())
            .collect();
        absent.sort();
        absent.dedup();
        let command = add_writing(&self.add, &absent);
        let parts = root.join("parts");
        let parts_kind = self.files.link_kind(&parts);
        let blocked = self.store == Store::Copies
            && parts_kind.is_some()
            && self.files.kind_inside(&parts, &root) != Some(Kind::Dir);
        let catalog = match self.store {
            Store::Copies => Catalog::No,
            Store::Catalog
                if self.files.catalog().is_empty()
                    && self.store.home(self.files, &root).is_none() =>
            {
                Catalog::Outside
            }
            Store::Catalog => Catalog::Reads,
        };
        for gap in &found {
            let (message, hint) = gap_text(
                gap,
                command.as_deref(),
                blocked,
                parts_kind == Some(Kind::File),
                catalog,
                &self.add,
            );
            self.out.push(Code::PartMissing, gap.span, message, hint);
        }
    }
}

#[derive(Clone)]
struct Gap {
    id: String,
    span: Span,
    /// The folder that should hold the part, with `/` between names, from the project.
    place: String,
    kind: GapKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GapKind {
    Absent,
    NoFile,
    File,
    Link,
}

impl Gap {
    fn new(id: String, span: Span, place: String, kind: GapKind) -> Gap {
        Gap {
            id,
            span,
            place,
            kind,
        }
    }

    /// A scene names this id at `parts/<id>/`, rather than a child nested further down.
    fn scene_level(&self) -> bool {
        self.place == format!("parts/{}", self.id)
    }
}

/// The catalog a missing id was looked for in.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Catalog {
    /// None, since a project reads its own copies.
    No,
    /// The one a Block reads.
    Reads,
    /// None, since the Block is not in a registry's folder.
    Outside,
}

fn gap_text(
    gap: &Gap,
    command: Option<&str>,
    blocked: bool,
    parts_file: bool,
    catalog: Catalog,
    add: &str,
) -> (String, String) {
    match catalog {
        Catalog::No => {}
        Catalog::Reads => {
            return (
                format!("part `{}` is not in the catalog this Block reads", gap.id),
                format!("the catalog has no part named `{}`", gap.id),
            );
        }
        Catalog::Outside => {
            return (
                format!("part `{}` is not in the catalog this Block reads", gap.id),
                format!(
                    "this folder holds {BLOCK}, and a Block reads the parts/ beside blocks/ only in the folder that holds {REGISTRY_FILE}; remove {BLOCK} to make the folder a project that reads its own copies"
                ),
            );
        }
    }
    if blocked && gap.scene_level() {
        let what = if parts_file {
            "is a file, not a folder"
        } else {
            "is not a folder"
        };
        return (
            format!("part `{}` cannot be read, because `parts` {what}", gap.id),
            "move `parts` out of the way, since part folders go in a folder named `parts`. then check again for the command that adds them".into(),
        );
    }
    let top = gap
        .place
        .strip_prefix("parts/")
        .and_then(|rest| rest.split('/').next())
        .unwrap_or(gap.id.as_str());
    let again = add_writing(add, &[top.to_string()]).unwrap_or_else(|| format!("{add} {top}"));
    match gap.kind {
        GapKind::NoFile => (
            format!("{} has no part.jsonc", gap.place),
            format!("remove parts/{top} and run `{again}`"),
        ),
        GapKind::File => (
            format!(
                "part `{}` is {}, which is a file, not a folder",
                gap.id, gap.place
            ),
            format!("remove parts/{top} and run `{again}`"),
        ),
        GapKind::Link => (
            format!(
                "part `{}` is {}, which is a link, not a folder",
                gap.id, gap.place
            ),
            format!("remove parts/{top} and run `{again}`"),
        ),
        GapKind::Absent if !gap.scene_level() => {
            let message = match gap.place.rfind("/parts/") {
                Some(at) => {
                    let parent = &gap.place[..at];
                    let child = &gap.place[at + "/parts/".len()..];
                    format!("{parent} has no parts/{child}")
                }
                None => format!("part `{}` is not in parts/", gap.id),
            };
            (message, format!("remove parts/{top} and run `{again}`"))
        }
        GapKind::Absent => (
            format!("part `{}` is not in parts/", gap.id),
            run_hint(match command {
                Some(command) => command,
                None => again.as_str(),
            }),
        ),
    }
}

/// `run \`orbe add …\``. When that command names another folder, say why: a scene
/// reads `parts/` only from its project's folder.
fn run_hint(command: &str) -> String {
    let run = format!("run `{command}`");
    if command.contains(" -C ") {
        format!("{run}. a scene finds parts/ only in its project's folder")
    } else {
        run
    }
}

/// A registry's name: `@` and an id, such as `@orbefab`.
pub fn is_registry_name(text: &str) -> bool {
    text.strip_prefix('@').is_some_and(crate::model::is_id)
}

pub fn hash_files<'a>(files: impl Iterator<Item = (&'a str, &'a [u8])>) -> String {
    let mut lines: Vec<String> = files
        .map(|(path, bytes)| format!("{}  {path}\n", hex(&Sha256::digest(bytes))))
        .collect();
    lines.sort_by(|a, b| a[66..].cmp(&b[66..]));
    format!("sha256:{}", hex(&Sha256::digest(lines.concat().as_bytes())))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The `orbe add` command that writes `specs`. Each spec is an id. `None` when `specs` is
/// empty, so a hint never prints `orbe add` with no part id. Check and add both build that
/// command here, from the ids the add would write.
pub(crate) fn add_writing(add: &str, specs: &[String]) -> Option<String> {
    format_add(add, specs)
}

/// A printed `orbe add`. `add` is already `orbe add` or `orbe add -C <folder>`. Each id is
/// one shell word.
pub(crate) fn format_add(add: &str, ids: &[String]) -> Option<String> {
    let ids: Vec<&str> = ids
        .iter()
        .map(String::as_str)
        .filter(|id| !id.is_empty())
        .collect();
    if ids.is_empty() {
        return None;
    }
    let mut command = add.to_string();
    for id in ids {
        command.push(' ');
        command.push_str(&shell_word(id));
    }
    Some(command)
}

/// `orbe add` as a hint prints it, with `-C <dir>` when a folder is named. A folder that starts
/// with `-` gets `./` first, so the argument parser reads it as the folder.
pub(crate) fn add_command(dir: Option<&Path>) -> String {
    match dir {
        Some(dir) if !dir.as_os_str().is_empty() => {
            let shown = dir.display().to_string();
            let shown = if shown.starts_with('-') {
                format!("./{shown}")
            } else {
                shown
            };
            format!("orbe add -C {}", shell_word(&shown))
        }
        _ => "orbe add".into(),
    }
}

/// The folder `orbe add` must name for the scene `orbe check` read, run from where check ran:
/// the scene's folder, as the scene path named it. `None` when that is the current folder and
/// the scene is `scene.jsonc`, which `orbe add` finds there by itself.
fn hint_dir(scene: &Path) -> Option<PathBuf> {
    let dir = scene
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let found = scene.file_name() == Some("scene.jsonc".as_ref());
    (!found || dir != Path::new(".")).then(|| dir.to_path_buf())
}

/// `scene` in its folder with every link in that folder's path resolved. The scene's own name
/// is kept, so a scene that is a link is read inside the folder it is in, as every other file
/// of the project is.
fn in_real_folder(files: &Files, scene: &Path) -> PathBuf {
    let dir = scene
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    match (files.real(dir), scene.file_name()) {
        (Ok(dir), Some(name)) => dir.join(name),
        _ => scene.to_path_buf(),
    }
}

/// The `chmod` hint for `rel`, a path from the project root. `dir` is the project folder as
/// the user named it from where `orbe` ran, or `None` when that folder is the current one.
/// The command has to work from that directory: `chmod` has no `-C`.
pub(crate) fn chmod_hint(dir: Option<&Path>, rel: &Path, directory: bool) -> String {
    // A directory needs search permission to open what it holds. `u+r` lists nothing
    // the next command can open, so a directory's hint is `u+rx`.
    let mode = if directory { "u+rx" } else { "u+r" };
    let path = chmod_path(dir, rel);
    format!(
        "make it readable, such as `chmod {mode} {}`",
        quote_path(&path)
    )
}

/// `rel` joined onto the project folder, from where `orbe` ran. A path that starts with `-`
/// gets `./` first, so `chmod` does not read it as an option.
pub(crate) fn chmod_path(dir: Option<&Path>, rel: &Path) -> PathBuf {
    let dir = dir.filter(|dir| !dir.as_os_str().is_empty() && *dir != Path::new("."));
    let path = match dir {
        Some(dir) => dir.join(rel),
        None => rel.to_path_buf(),
    };
    if path.to_string_lossy().starts_with('-') {
        Path::new(".").join(path)
    } else {
        path
    }
}

pub(crate) fn quote_path(path: &Path) -> String {
    #[cfg(unix)]
    {
        shell_path(path.as_os_str())
    }
    #[cfg(not(unix))]
    {
        shell_word(&path.to_string_lossy())
    }
}

/// A word a POSIX shell reads back unchanged.
pub fn shell_word(word: &str) -> String {
    let plain = !word.is_empty()
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "/._-+:@%=,".contains(c));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

/// A path as one word a POSIX shell reads back as that path. A path that is not UTF-8, or holds
/// a control character, is written `"$(printf '...')"` with those bytes as octal escapes. A
/// command substitution drops trailing newlines, so those follow it inside single quotes.
#[cfg(unix)]
pub(crate) fn shell_path(path: &std::ffi::OsStr) -> String {
    use std::os::unix::ffi::OsStrExt;
    if let Some(word) = path.to_str()
        && !word.chars().any(char::is_control)
    {
        return shell_word(word);
    }
    let bytes = path.as_bytes();
    let newlines = bytes
        .iter()
        .rev()
        .take_while(|byte| **byte == b'\n')
        .count();
    let body = &bytes[..bytes.len() - newlines];
    let mut format = String::new();
    for chunk in body.utf8_chunks() {
        for c in chunk.valid().chars() {
            match c {
                '\\' => format.push_str("\\\\"),
                '%' => format.push_str("%%"),
                '\'' => format.push_str("'\\''"),
                c if c.is_control() => {
                    let mut utf8 = [0; 4];
                    for byte in c.encode_utf8(&mut utf8).bytes() {
                        format.push_str(&format!("\\{byte:03o}"));
                    }
                }
                c => format.push(c),
            }
        }
        for byte in chunk.invalid() {
            format.push_str(&format!("\\{byte:03o}"));
        }
    }
    let mut word = format!("\"$(printf '{format}')\"");
    if newlines > 0 {
        word.push_str(&format!("'{}'", "\n".repeat(newlines)));
    }
    word
}

#[cfg(test)]
mod example {
    use super::part_diagnostics;
    use crate::diagnostic::Code;

    fn lamp(params: &str, model: &str) -> String {
        format!(
            r#"{{
  "format": 1,
  "part": "lamp",
  "version": "0.1.0",
  "title": "Lamp",
  "license": "MIT",
  "pins": {{ "a": [1], "b": [2] }},
  "params": {{ {params} }},
  "model": {model}
}}
"#
        )
    }

    const RESISTOR: &str = r#"{ "kind": "resistor", "ratings": { "power": null } }"#;

    #[test]
    fn an_example_of_zero_on_a_resistance_above_zero_is_out_of_range() {
        let text = lamp(
            r#""resistance": { "unit": "ohm", "required": true, "min_exclusive": 0, "example": 0, "sets": "/resistance" }"#,
            RESISTOR,
        );
        let found = part_diagnostics("lamp", &text);
        assert!(
            found.iter().any(|d| {
                d.code == Code::Param
                    && d.message.contains("param `resistance` example:")
                    && d.message.contains("out of range")
            }),
            "{found:?}"
        );
    }

    #[test]
    fn an_example_beside_a_default_is_a_syntax_error_and_not_also_checked() {
        let text = lamp(
            r#""resistance": { "unit": "ohm", "default": "220", "example": 0, "min_exclusive": 0, "sets": "/resistance" }"#,
            RESISTOR,
        );
        let found = part_diagnostics("lamp", &text);
        assert!(
            found
                .iter()
                .any(|d| d.code == Code::Syntax && d.message.contains("has no `example`")),
            "{found:?}"
        );
        assert!(
            found
                .iter()
                .all(|d| !d.message.contains("param `resistance` example:")),
            "{found:?}"
        );
    }

    #[test]
    fn an_example_file_outside_the_folder_is_refused() {
        let text = lamp(
            r#""memo": { "file": "txt", "as": "text", "required": true, "example": "../x", "sets": "/note" }"#,
            r#"{ "kind": "resistor", "ratings": { "power": null }, "note": "" }"#,
        );
        let found = part_diagnostics("lamp", &text);
        assert!(
            found.iter().any(|d| {
                d.code == Code::Param && d.message.contains("`../x` is outside this part's folder")
            }),
            "{found:?}"
        );
    }

    #[test]
    fn a_through_param_does_not_read_an_example() {
        let text = lamp(r#""firmware": { "example": "example.hex" }"#, RESISTOR);
        let found = part_diagnostics("lamp", &text);
        assert!(
            found.iter().any(|d| {
                d.code == Code::Syntax && d.message.contains("does not read `example`")
            }),
            "{found:?}"
        );
    }

    #[test]
    fn a_string_example_on_a_number_param_is_refused() {
        let text = lamp(
            r#""resistance": { "unit": "ohm", "required": true, "example": "220", "sets": "/resistance" }"#,
            RESISTOR,
        );
        let found = part_diagnostics("lamp", &text);
        assert!(
            found.iter().any(|d| {
                d.code == Code::Param
                    && d.message
                        == "param `resistance` example: expected a JSON number, found a string"
                    && d.hint == "write a JSON number, in this param's unit"
            }),
            "{found:?}"
        );
    }

    #[test]
    fn an_example_a_scene_could_set_is_not_a_finding() {
        let text = lamp(
            r#""resistance": { "unit": "ohm", "required": true, "min_exclusive": 0, "example": 220, "sets": "/resistance" }"#,
            RESISTOR,
        );
        let found = part_diagnostics("lamp", &text);
        assert!(found.is_empty(), "{found:?}");
    }
}
