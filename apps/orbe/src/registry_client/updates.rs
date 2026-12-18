//! `orbe outdated`, `orbe update`, `orbe part copy`, and `orbe part` on the project's own copy.
//! Each reads `orbe.jsonc`, which `orbe add` writes: every part it added, at its version, with
//! the hash of the copy as published. A copy whose files no longer hash to that is edited.
//! A board's copy holds the parts it is built from, so its hash covers them, and a board
//! updates as one unit.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use orbe_scene::{Folder, PlugPart, Version};
use serde_json::{Value, json};

use super::{
    Bytes, Catalog, Client, Done, FAILED, Fail, Forest, Opened, Outcome, USAGE, attach_reads,
    card_json, clear_staging, copy_hashes, ended, facts_from, fail, fetch_part, io_at, join_rel,
    jsonc_value, layout, needs_newer, open_project, read_version, record, refuse_large,
    refuse_nesting, refuse_unreadable, remove_path, unknown, write_new,
};
use crate::{diff, part, project_file};

/// `orbe outdated`: each part `orbe.jsonc` lists with a newer version, each copy edited since
/// it was published, and each folder that is gone. It writes nothing.
pub fn outdated(dir: Option<&Path>) -> Outcome {
    let result = (|| {
        let opened = with_project_file(dir)?;
        let project = opened.project.clone().unwrap_or_default();
        let mut client = Client::new();
        let index = client.index()?;
        let catalog = Catalog::new(&index);
        let mut lines = Vec::new();
        let mut rows = Vec::new();
        for (id, entry) in &project.parts {
            let state = state_of(&opened.root, id, entry)?;
            let newest = newer_than(&catalog, id, &entry.version);
            let mut said = Vec::new();
            match state {
                State::Missing => said.push(format!(
                    "missing from parts/; run `orbe update {id}` to write it again, or remove it from orbe.jsonc"
                )),
                State::Edited => said.push("edited since published".to_string()),
                State::Same => {}
            }
            match &newest {
                Some(Newer::Readable(version)) => said.push(format!("{version} is newer")),
                Some(Newer::NeedsOrbe(version)) => {
                    said.push(format!("{version} is newer and needs a newer orbe"));
                }
                None => {}
            }
            if !catalog.rows.contains_key(id.as_str()) {
                said.push("not in the registry".to_string());
            }
            if !said.is_empty() {
                lines.push(format!("{id} {}: {}", entry.version, said.join("; ")));
            }
            rows.push(json!({
                "id": id,
                "version": entry.version,
                "edited": state == State::Edited,
                "missing": state == State::Missing,
                "newest": match &newest {
                    Some(Newer::Readable(version) | Newer::NeedsOrbe(version)) => json!(version),
                    None => Value::Null,
                },
            }));
        }
        if project.parts.is_empty() {
            lines.push(format!("{} lists no parts", project_file::NAME));
        } else if lines.is_empty() {
            lines.push(format!(
                "every part {} lists is the newest, as published",
                project_file::NAME
            ));
        } else if rows.iter().any(|row| row["newest"].is_string()) {
            lines.push(
                "run `orbe update` to replace each copy that has a newer version and no edits"
                    .into(),
            );
        }
        Ok(Done {
            text: ended(lines),
            json: json!({ "ok": true, "data": { "parts": rows } }),
        })
    })();
    outcome(result)
}

/// `orbe update`: replaces each named part, or each part `orbe.jsonc` lists that has a newer
/// version, with its newest version. A copy edited since it was published stops the command
/// and its diff is printed, unless `force`. With `diff`, it prints each change and writes
/// nothing.
pub fn update(dir: Option<&Path>, ids: &[String], force: bool, diff: bool) -> Outcome {
    let result = (|| {
        for id in ids {
            if !orbe_scene::is_id(id) {
                return Err(fail(
                    "usage",
                    format!("`{id}` is not a part id"),
                    "name a part by its id, such as `led-5mm`; `orbe update` writes the newest version",
                    USAGE,
                ));
            }
        }
        let opened = if ids.is_empty() {
            with_project_file(dir)?
        } else {
            open_project(dir)?
        };
        clear_staging(&opened.root)?;
        let project = opened.project.clone().unwrap_or_default();
        let mut client = Client::new();
        let index = client.index()?;
        let catalog = Catalog::new(&index);
        let root = opened.root.clone();

        // Each part to look at, with what `orbe.jsonc` says of it.
        let mut lines = Vec::new();
        let mut targets: Vec<(String, Option<project_file::Entry>, State)> = Vec::new();
        if ids.is_empty() {
            for (id, entry) in &project.parts {
                let state = state_of(&root, id, entry)?;
                if state == State::Missing {
                    lines.push(format!(
                        "skipped {id}: parts/{id} is gone; run `orbe update {id}` to write it again"
                    ));
                    continue;
                }
                if let Some(Newer::Readable(_)) = newer_than(&catalog, id, &entry.version) {
                    targets.push((id.clone(), Some(entry.clone()), state));
                }
            }
        } else {
            for id in ids {
                match project.parts.get(id) {
                    Some(entry) => {
                        let state = state_of(&root, id, entry)?;
                        targets.push((id.clone(), Some(entry.clone()), state));
                    }
                    None if !root.join("parts").join(id).exists() => {
                        return Err(fail(
                            "part_missing",
                            format!("`{id}` is not in this project"),
                            format!("run `orbe add {id}` to add it"),
                            FAILED,
                        ));
                    }
                    None if force => targets.push((id.clone(), None, State::Edited)),
                    None => {
                        return Err(fail(
                            "part_edited",
                            format!(
                                "`{id}` is not in {}, so orbe cannot tell whether parts/{id} was edited since it was published. nothing was written",
                                project_file::NAME
                            ),
                            format!(
                                "look at parts/{id}, then run `orbe update --force {id}` to replace it with the newest version"
                            ),
                            FAILED,
                        ));
                    }
                }
            }
        }

        // The newest row of each, and whether there is anything to write.
        let mut writes: Vec<(String, Option<project_file::Entry>, State, String)> = Vec::new();
        for (id, entry, state) in targets {
            let Some(row) = catalog.best.get(&id).copied() else {
                return Err(needs_newer(catalog.index, &id, ". nothing was written")
                    .unwrap_or_else(|| unknown(&id, &catalog.best, false)));
            };
            if row.kind != orbe_registry::Kind::Part {
                return Err(fail(
                    "usage",
                    format!("`{id}` is a Block, and `orbe update` updates parts"),
                    "",
                    USAGE,
                ));
            }
            let same = entry
                .as_ref()
                .is_some_and(|entry| entry.version == row.version);
            if same && state == State::Same {
                lines.push(format!(
                    "parts/{id} is already {id} {}, the newest",
                    row.version
                ));
                continue;
            }
            writes.push((id, entry, state, row.version.clone()));
        }
        if writes.is_empty() {
            if lines.is_empty() {
                lines.push(format!(
                    "every part {} lists is the newest",
                    project_file::NAME
                ));
            }
            lines.push("nothing was written".into());
            return Ok(Done {
                text: ended(lines),
                json: json!({ "ok": true, "data": { "wrote": [] } }),
            });
        }

        let mut forest = Forest {
            nodes: BTreeMap::new(),
        };
        let mut versions = BTreeMap::new();
        for (id, _, _, _) in &writes {
            let mut room = orbe_scene::MOST_INSIDE + 1;
            let version = fetch_part(
                &mut client,
                &catalog,
                id,
                None,
                &mut Vec::new(),
                &mut room,
                &mut forest,
            )?;
            versions.insert(id.clone(), version);
        }
        let write_ids: Vec<String> = writes.iter().map(|(id, ..)| id.clone()).collect();
        refuse_unreadable(&forest)?;
        refuse_large(
            &client.index_url,
            &forest,
            &versions,
            orbe_registry::budget::Size::default(),
        )?;
        refuse_nesting(
            &client.index_url,
            &root,
            &forest,
            &versions,
            &[],
            &write_ids,
        )?;
        let hashes = copy_hashes(&write_ids, &versions, &forest)?;

        // What each write changes, from the copy as it is to the newest version.
        let mut changes = BTreeMap::new();
        for (id, _, state, version) in &writes {
            let have = if *state == State::Missing {
                BTreeMap::new()
            } else {
                project_file::copy_files(&root.join("parts").join(id))
                    .map_err(|error| io_at(&root.join("parts").join(id), error))?
            };
            let want = as_map(&layout(id, version, &forest)?);
            changes.insert(
                id.clone(),
                diff::folders(&format!("parts/{id}/"), &have, &want, version),
            );
        }
        let edited: Vec<&(String, Option<project_file::Entry>, State, String)> = writes
            .iter()
            .filter(|(_, _, state, _)| *state == State::Edited)
            .collect();
        if !edited.is_empty() && !force && !diff {
            let mut message = Vec::new();
            for (id, entry, _, _) in &edited {
                let since = entry
                    .as_ref()
                    .map(|entry| format!("{id} {} was published", entry.version))
                    .unwrap_or_else(|| "it was published".into());
                message.push(format!("parts/{id} was edited since {since}"));
            }
            let first = format!("{}. nothing was written", message.join("; "));
            let mut text = vec![first];
            for (id, ..) in &edited {
                text.extend(changes[id].iter().cloned());
            }
            let named: Vec<&str> = edited.iter().map(|(id, ..)| id.as_str()).collect();
            return Err(fail(
                "part_edited",
                text.join("\n"),
                format!(
                    "keep the edits in a part of your own with `orbe part copy {} <new-name>`, or lose them with `orbe update --force {}`",
                    named[0],
                    named.join(" ")
                ),
                FAILED,
            ));
        }
        if diff {
            for (id, entry, state, version) in &writes {
                let from = match (state, entry) {
                    (State::Missing, _) => "gone".to_string(),
                    (_, Some(entry)) => entry.version.clone(),
                    (_, None) => "not in orbe.jsonc".to_string(),
                };
                let edited = if *state == State::Edited {
                    ", edited since published,"
                } else {
                    ""
                };
                lines.push(format!("parts/{id}: {from}{edited} to {version}"));
                lines.extend(changes[id].iter().cloned());
            }
            lines.push(format!(
                "nothing was written; run `orbe update{} {}` to write it",
                if edited.is_empty() { "" } else { " --force" },
                write_ids.join(" ")
            ));
            return Ok(Done {
                text: ended(lines),
                json: json!({ "ok": true, "data": { "wrote": [], "would_write": write_ids } }),
            });
        }

        let mut wrote = Vec::new();
        for (id, entry, state, version) in &writes {
            let files = layout(id, version, &forest)?;
            replace(&root, id, &files)?;
            let from = match (state, entry) {
                (State::Missing, _) => format!("wrote parts/{id} {version}"),
                (_, Some(entry)) => {
                    format!("replaced parts/{id} {} with {version}", entry.version)
                }
                (_, None) => format!("replaced parts/{id} with {version}"),
            };
            lines.push(from);
            wrote.push(json!({ "id": id, "version": version, "path": format!("parts/{id}") }));
        }
        let opened = Opened {
            project: Some(project),
            ..opened
        };
        lines.push(record(&opened, &versions, &hashes)?);
        Ok(Done {
            text: ended(lines),
            json: json!({ "ok": true, "data": { "wrote": wrote, "project_file": project_file::NAME } }),
        })
    })();
    outcome(result)
}

/// `orbe part copy`: a part of the project's own at `./<new_name>/`, from the project's copy
/// in `parts/<id>/` when it has one, else from the registry's newest.
pub fn copy(id: &str, new_name: &str) -> Outcome {
    let result = (|| {
        for (what, name) in [("part", id), ("new name", new_name)] {
            if !orbe_scene::is_id(name) {
                return Err(fail(
                    "usage",
                    format!("the {what} `{name}` is not an id"),
                    "an id is kebab case, such as `my-led`",
                    USAGE,
                ));
            }
        }
        let opened = open_project(None)?;
        let root = &opened.root;
        let dest = root.join(new_name);
        if fs::symlink_metadata(&dest).is_ok() {
            return Err(fail(
                "part_exists",
                format!(
                    "{} is already there. nothing was written",
                    shown_at(&opened, new_name)
                ),
                "pick another name",
                FAILED,
            ));
        }
        let own = root.join("parts").join(id);
        let (files, from) = if own.join("part.jsonc").is_file() {
            let files = project_file::copy_files(&own).map_err(|error| io_at(&own, error))?;
            let version = read_version(&own).unwrap_or_default();
            (files, format!("{id} {version} from parts/{id}"))
        } else {
            let mut client = Client::new();
            let index = client.index()?;
            let catalog = Catalog::new(&index);
            let mut forest = Forest {
                nodes: BTreeMap::new(),
            };
            let mut room = orbe_scene::MOST_INSIDE + 1;
            let version = fetch_part(
                &mut client,
                &catalog,
                id,
                None,
                &mut Vec::new(),
                &mut room,
                &mut forest,
            )?;
            refuse_unreadable(&forest)?;
            let files = as_map(&layout(id, &version, &forest)?);
            (files, format!("{id} {version} from the registry"))
        };
        let files = renamed(id, new_name, files);
        let stage = root.join(format!(".add-copy-{new_name}"));
        let _ = remove_path(&stage);
        let written = files
            .iter()
            .try_for_each(|(rel, bytes)| write_new(&join_rel(&stage, rel), bytes));
        if let Err(error) = written {
            let _ = remove_path(&stage);
            return Err(error);
        }
        if let Err(error) = fs::rename(&stage, &dest) {
            let _ = remove_path(&stage);
            return Err(io_at(&dest, error));
        }
        let shown = shown_at(&opened, new_name);
        Ok(Done {
            text: ended(vec![
                format!("wrote {shown}, a copy of {from}"),
                format!(
                    "name it in a scene beside it as \"type\": \"./{new_name}\"; orbe add and orbe update never touch it"
                ),
            ]),
            json: json!({ "ok": true, "data": { "wrote": shown, "from": id, "type": format!("./{new_name}") } }),
        })
    })();
    outcome(result)
}

/// The card of the project's own copy: `./<folder>` or `../<folder>`, a part of the
/// project's own, or `parts/<id>/` in the project when it is there. `Ok(None)` sends `orbe
/// part` to the registry.
pub(super) fn local_card(id: &str, more: part::More) -> Result<Option<Done>, Fail> {
    let cwd = orbe_session::test::cwd().map_err(|error| io_at(Path::new("."), error))?;
    let root = project_file::root_above(&cwd).unwrap_or_else(|| cwd.clone());
    let own = id.starts_with("./") || id.starts_with("../");
    let (folder, shown) = if own {
        (cwd.join(id), id.trim_end_matches('/').to_string())
    } else {
        if !orbe_scene::is_id(id) {
            return Ok(None);
        }
        let folder = root.join("parts").join(id);
        let shown = orbe_session::test::shown(&folder, &cwd);
        (folder, shown.display().to_string())
    };
    if !folder.join("part.jsonc").is_file() {
        return if own {
            Err(fail(
                "part_missing",
                format!("{shown} holds no part.jsonc"),
                "name a folder that holds a part, such as `./my-led`",
                FAILED,
            ))
        } else {
            Ok(None)
        };
    }
    let project = project_file::read(&root).ok().flatten();
    let entry = (!own)
        .then(|| project.as_ref().and_then(|project| project.parts.get(id)))
        .flatten();
    let card_id = if own { own_id(&folder) } else { id.to_string() };
    let folders = local_folders(&root, &folder, &card_id)?;
    let facts = facts_from(&card_id, &folders, "part_unread")?;
    let cards = orbe_scene::cards(&folders).map_err(|detail| {
        fail(
            "part_unread",
            format!("`{card_id}` did not read: {detail}"),
            "",
            FAILED,
        )
    })?;
    let Some(mut card) = cards.into_iter().find(|card| card.name == card_id) else {
        return Ok(None);
    };
    card.values = facts.values.clone();
    // Each plug the line reads: a part inside this one, else the project's own copy.
    let plug = |want: &str| -> Option<PlugPart> {
        if let Some(files) = folders.get(want) {
            return plug_of(want, files);
        }
        plug_of(want, &own_files(&root.join("parts").join(want)).ok()?)
    };
    let breadboard = orbe_scene::breadboard_line(&card.name, &plug);
    let edited = match entry {
        Some(entry) => {
            let hash = project_file::copy_hash(&folder).map_err(|error| io_at(&folder, error))?;
            Some((hash != entry.hash, entry.version.clone()))
        }
        None => None,
    };
    let mut head = Vec::new();
    match (&edited, own) {
        (_, true) => head.push(format!(
            "{shown}: a part of this project's own, named as \"type\": \"{shown}\""
        )),
        (Some((true, version)), _) => head.push(format!(
            "{shown}: edited since published; it differs from {id} {version} as {} records it",
            project_file::NAME
        )),
        (Some((false, _)), _) => head.push(format!("{shown}: as published")),
        (None, _) => head.push(format!(
            "{shown}: not in {}, so orbe cannot tell whether it was edited",
            project_file::NAME
        )),
    }
    let read = facts
        .reads
        .as_ref()
        .map(orbe_session::read_line)
        .unwrap_or_default();
    let mut data = card_json(&card, &facts, breadboard.as_deref(), more);
    if let Some(reads) = facts.reads.as_ref() {
        attach_reads(&mut data, reads);
    }
    data["path"] = json!(shown);
    data["edited"] = match &edited {
        Some((edited, _)) => json!(edited),
        None => Value::Null,
    };
    let text = part::text(
        &card,
        breadboard.as_deref(),
        &read,
        &facts.child_ratings,
        &facts.child_notes,
        more,
    );
    Ok(Some(Done {
        text: format!("{}\n{text}", head.join("\n")),
        json: json!({ "ok": true, "data": data }),
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Its files hash to what `orbe.jsonc` records.
    Same,
    Edited,
    /// `parts/<id>/` is gone.
    Missing,
}

/// The copy of `id` in `root` against what `orbe.jsonc` records of it.
fn state_of(root: &Path, id: &str, entry: &project_file::Entry) -> Result<State, Fail> {
    let folder = root.join("parts").join(id);
    match fs::symlink_metadata(&folder) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(State::Missing),
        Err(error) => return Err(io_at(&folder, error)),
        Ok(meta) if !meta.is_dir() => return Ok(State::Edited),
        Ok(_) => {}
    }
    let hash = project_file::copy_hash(&folder).map_err(|error| io_at(&folder, error))?;
    Ok(if hash == entry.hash {
        State::Same
    } else {
        State::Edited
    })
}

enum Newer {
    Readable(String),
    /// The newest is for a newer orbe than this one.
    NeedsOrbe(String),
}

/// The newest version of `id` past `have`, when there is one.
fn newer_than(catalog: &Catalog, id: &str, have: &str) -> Option<Newer> {
    let have = Version::parse(have)?;
    if let Some(row) = catalog.best.get(id)
        && Version::parse(&row.version).is_some_and(|version| version > have)
    {
        return Some(Newer::Readable(row.version.clone()));
    }
    let newest = catalog
        .rows
        .get(id)?
        .keys()
        .filter_map(|version| Version::parse(version))
        .max()?;
    (newest > have).then(|| Newer::NeedsOrbe(newest.to_string()))
}

/// The project for a command that only reads `orbe.jsonc`, which must be there.
fn with_project_file(dir: Option<&Path>) -> Result<Opened, Fail> {
    let opened = open_project(dir)?;
    if opened.project.is_none() {
        return Err(fail(
            "no_project_file",
            format!(
                "no {} in this folder or above, so orbe knows of no part this project added",
                project_file::NAME
            ),
            "`orbe add <id>` writes it, with each part it adds",
            FAILED,
        ));
    }
    Ok(opened)
}

/// Writes `files` as `parts/<id>/` whole: beside it first, then in its place, so a copy that
/// cannot be written leaves the old one.
fn replace(root: &Path, id: &str, files: &[(String, Bytes)]) -> Result<(), Fail> {
    let parts = root.join("parts");
    let stage = parts.join(format!(".add-{id}"));
    let old = parts.join(format!(".add-old-{id}"));
    let dest = parts.join(id);
    let written = files
        .iter()
        .try_for_each(|(rel, bytes)| write_new(&join_rel(&stage, rel), bytes));
    if let Err(error) = written {
        let _ = remove_path(&stage);
        return Err(error);
    }
    let had = fs::symlink_metadata(&dest).is_ok();
    if had && let Err(error) = fs::rename(&dest, &old) {
        let _ = remove_path(&stage);
        return Err(io_at(&dest, error));
    }
    if let Err(error) = fs::rename(&stage, &dest) {
        if had {
            let _ = fs::rename(&old, &dest);
        }
        let _ = remove_path(&stage);
        return Err(io_at(&dest, error));
    }
    if had {
        remove_path(&old)?;
    }
    Ok(())
}

/// A layout as files by path.
fn as_map(files: &[(String, Bytes)]) -> BTreeMap<String, Vec<u8>> {
    files
        .iter()
        .map(|(rel, bytes)| (rel.clone(), bytes.to_vec()))
        .collect()
}

/// A copy's files with the part named `new_name`: its `part` field, and its model and anchors
/// files, which carry the part's name.
fn renamed(
    id: &str,
    new_name: &str,
    files: BTreeMap<String, Vec<u8>>,
) -> BTreeMap<String, Vec<u8>> {
    files
        .into_iter()
        .map(|(rel, bytes)| {
            let rel = match rel.as_str() {
                name if name == format!("{id}.glb") => format!("{new_name}.glb"),
                name if name == format!("{id}.anchors.json") => {
                    format!("{new_name}.anchors.json")
                }
                _ => rel,
            };
            if rel != "part.jsonc" {
                return (rel, bytes);
            }
            let Ok(text) = String::from_utf8(bytes.clone()) else {
                return (rel, bytes);
            };
            let from = format!("\"part\": \"{id}\"");
            if text.matches(&from).count() == 1 {
                let text = text.replacen(&from, &format!("\"part\": \"{new_name}\""), 1);
                (rel, text.into_bytes())
            } else {
                (rel, bytes)
            }
        })
        .collect()
}

/// `name` in the project's folder, as a command run here names it.
fn shown_at(opened: &Opened, name: &str) -> String {
    match &opened.at {
        Some(at) => format!("{}", at.join(name).display()),
        None => format!("./{name}"),
    }
}

/// The id a part of the project's own carries: its `part` field, else its folder's name.
fn own_id(folder: &Path) -> String {
    let named = orbe_scene::read_file(&folder.join("part.jsonc"))
        .ok()
        .and_then(|bytes| jsonc_value(&bytes))
        .and_then(|value| value.get("part")?.as_str().map(str::to_string));
    named.unwrap_or_else(|| {
        folder
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    })
}

/// A part's own files, without the copies in its `parts/`.
fn own_files(folder: &Path) -> io::Result<Folder> {
    let mut files = project_file::copy_files(folder)?;
    files.retain(|rel, _| !rel.starts_with("parts/"));
    Ok(files)
}

/// The folder of `id`, read from `folder`, and the folder of each part inside it: its own copy
/// in the folder's `parts/`, else the project's `parts/`, as `orbe check` reads them.
fn local_folders(root: &Path, folder: &Path, id: &str) -> Result<BTreeMap<String, Folder>, Fail> {
    let mut folders = BTreeMap::new();
    let mut queue = vec![(id.to_string(), folder.to_path_buf(), 0usize)];
    while let Some((next, at, depth)) = queue.pop() {
        if folders.contains_key(&next) {
            continue;
        }
        if depth > orbe_scene::DEEPEST || folders.len() > orbe_scene::MOST_INSIDE {
            return Err(fail("part_unread", orbe_scene::too_many(id), "", FAILED));
        }
        let files = own_files(&at).map_err(|error| io_at(&at, error))?;
        let mut children = Vec::new();
        if let Some(bytes) = files.get("part.jsonc") {
            children.extend(orbe_scene::catalog_part_ids(&String::from_utf8_lossy(
                bytes,
            )));
            if let Some(uses) = jsonc_value(bytes)
                .as_ref()
                .and_then(|value| value.get("uses"))
                .and_then(Value::as_object)
            {
                children.extend(uses.keys().cloned());
            }
        }
        for child in children {
            let nested = at.join("parts").join(&child);
            let place = if nested.join("part.jsonc").is_file() {
                nested
            } else {
                root.join("parts").join(&child)
            };
            if place.join("part.jsonc").is_file() {
                queue.push((child, place, depth + 1));
            }
        }
        folders.insert(next, files);
    }
    Ok(folders)
}

/// What the breadboard line reads of a part: its part file and its leads' anchors.
fn plug_of(id: &str, folder: &Folder) -> Option<PlugPart> {
    let value = jsonc_value(folder.get("part.jsonc")?)?;
    let anchors = folder
        .get(&format!("{id}.anchors.json"))
        .and_then(|bytes| jsonc_value(bytes))
        .and_then(|value| value.get("anchors").and_then(Value::as_array).cloned())
        .unwrap_or_default();
    Some(PlugPart { value, anchors })
}

fn outcome(result: Result<Done, Fail>) -> Outcome {
    match result {
        Ok(done) => Outcome::Done(done),
        Err(fail) => Outcome::Fail(fail),
    }
}
