//! `orbe update`, `orbe part copy`, and `orbe part` on the project's own copy.
//! Each reads `orbe.jsonc`, which `orbe add` writes: every part it added, at its version, with
//! the hash of the copy as published. A copy whose files no longer hash to that is edited.
//! A board's copy holds the parts it is built from, so its hash covers them, and a board
//! updates as one unit.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use orbe_scene::{Folder, PlugPart, Version};
use serde_json::{Value, json};

use super::{
    Bytes, Catalog, Client, Done, FAILED, Fail, Forest, Notice, Opened, Outcome, UPDATE, USAGE,
    attach_reads, card_json, clear_staging, copy_hashes, ended, facts_from, fail, fetch_part,
    inner_fetched, io_at, join_rel, jsonc_value, layout, needs_newer, open_project, read_project,
    read_version, record, refuse_large, refuse_nesting, refuse_unreadable, remove_path, unknown,
    with_notices, write_new,
};
use crate::count::{self, Cmd};
use crate::{diff, part, project_file};

/// `orbe update --diff` with no part named: each part `orbe.jsonc` lists with a newer version, each copy edited since
/// it was published, and each folder that is gone. It writes nothing.
fn outdated(dir: Option<&Path>) -> Outcome {
    let result = (|| {
        let opened = with_project_file(dir)?;
        let project = opened.project.clone().unwrap_or_default();
        let mut client = Client::new();
        let index = client.index_with(|catalog| {
            (project.parts.iter())
                .all(|(id, entry)| newer_than(catalog, id, &entry.version).is_some())
        })?;
        let catalog = Catalog::new(&index);
        let mut lines = Vec::new();
        let mut rows = Vec::new();
        let mut notices = Vec::new();
        // Whether `orbe update` with no ids would replace a copy, and whether a newer orbe
        // reads a version this one does not.
        let (mut replaceable, mut needs_orbe) = (false, false);
        for (id, entry) in &project.parts {
            let state = state_of(&opened.root, id, entry)?;
            let newest = newer_than(&catalog, id, &entry.version);
            let mut said = Vec::new();
            match state {
                State::Missing => said.push(format!(
                    "missing from parts/; run `orbe update {id}` to write it again, or remove it from orbe.jsonc"
                )),
                State::Edited => said.push("edited since published".to_string()),
                State::NotFolder => said.push(format!("parts/{id} is a file, not a folder")),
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
            let copy = opened.root.join("parts").join(id);
            let on = catalog.notices_on_copy(id, &entry.version, &copy);
            lines.extend(on.iter().map(Notice::line));
            notices.extend(on);
            rows.push(json!({
                "id": id,
                "version": entry.version,
                "edited": matches!(state, State::Edited | State::NotFolder),
                "missing": state == State::Missing,
                "newest": match &newest {
                    Some(Newer::Readable(version) | Newer::NeedsOrbe(version)) => json!(version),
                    None => Value::Null,
                },
                "needs_newer_orbe": matches!(newest, Some(Newer::NeedsOrbe(_))),
            }));
            match (&newest, state) {
                (Some(Newer::Readable(_)), State::Same) => replaceable = true,
                (Some(Newer::NeedsOrbe(_)), _) => needs_orbe = true,
                _ => {}
            }
        }
        if project.parts.is_empty() {
            lines.push(format!("{} lists no parts", project_file::NAME));
        } else if lines.is_empty() {
            lines.push(format!(
                "every part {} lists is the newest, as published",
                project_file::NAME
            ));
        } else {
            if replaceable {
                lines.push(
                    "run `orbe update` to replace each copy that has a newer version and no edits"
                        .into(),
                );
            }
            if needs_orbe {
                lines.push(format!(
                    "a version that needs a newer orbe installs once orbe is updated: `{UPDATE}`"
                ));
            }
        }
        Ok(Done {
            text: ended(lines, &notices),
            json: json!({ "ok": true, "data": with_notices(json!({ "parts": rows }), &notices) }),
        })
    })();
    outcome(result)
}

/// `orbe update`: replaces each named part, or each part `orbe.jsonc` lists that has a newer
/// version, with its newest version. A copy edited since it was published stops the command
/// and its diff is printed, unless `force`. With `diff`, it prints each change of the parts
/// named, or [`outdated`]'s list when none is, and writes nothing.
pub fn update(dir: Option<&Path>, ids: &[String], force: bool, diff: bool) -> Outcome {
    if diff && ids.is_empty() {
        return outdated(dir);
    }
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
        // A kept index is enough only when it holds a newer version of each part to look at.
        let index = client.index_with(|catalog| {
            let newer = |id: &String| match project.parts.get(id) {
                Some(entry) => newer_than(catalog, id, &entry.version).is_some(),
                None => catalog.best.contains_key(id),
            };
            if ids.is_empty() {
                project.parts.keys().all(newer)
            } else {
                ids.iter().all(newer)
            }
        })?;
        let catalog = Catalog::new(&index);
        let root = opened.root.clone();

        // Each part to look at, with what `orbe.jsonc` says of it.
        let mut lines = Vec::new();
        let mut skipped = Vec::new();
        let mut targets: Vec<(String, Option<project_file::Entry>, State)> = Vec::new();
        // What is wrong with a copy as it is comes first, since it is why to replace it.
        let mut notices = Vec::new();
        for (id, entry) in &project.parts {
            if ids.is_empty() || ids.contains(id) {
                let copy = root.join("parts").join(id);
                notices.extend(catalog.notices_on_copy(id, &entry.version, &copy));
            }
        }
        lines.extend(notices.iter().map(Notice::line));
        if ids.is_empty() {
            for (id, entry) in &project.parts {
                let state = state_of(&root, id, entry)?;
                let newer = newer_than(&catalog, id, &entry.version);
                let newest = match &newer {
                    Some(Newer::Readable(version) | Newer::NeedsOrbe(version)) => json!(version),
                    None => Value::Null,
                };
                let mut skip = |reason: &str, line: String| {
                    lines.push(line);
                    skipped.push(json!({
                        "id": id,
                        "version": entry.version,
                        "newest": newest,
                        "reason": reason,
                    }));
                };
                if state == State::Missing {
                    skip(
                        "missing",
                        format!(
                            "skipped {id}: parts/{id} is gone; run `orbe update {id}` to write it again"
                        ),
                    );
                    continue;
                }
                match &newer {
                    // With no ids an edited copy is named and left as it is, and every other
                    // copy is still replaced. Naming it shows the diff.
                    Some(Newer::Readable(version)) if state != State::Same && !force => {
                        let (reason, what, shows) = if state == State::NotFolder {
                            (
                                "not_folder",
                                format!("parts/{id} is a file, not a folder"),
                                format!("orbe update --diff {id}"),
                            )
                        } else {
                            (
                                "edited",
                                "edited since published".to_string(),
                                format!("orbe update {id}"),
                            )
                        };
                        skip(
                            reason,
                            format!(
                                "skipped {id} {}: {what}; `{shows}` shows what {version} changes, and `orbe update --force {id}` replaces it",
                                entry.version
                            ),
                        );
                    }
                    Some(Newer::Readable(_)) => {
                        targets.push((id.clone(), Some(entry.clone()), state));
                    }
                    Some(Newer::NeedsOrbe(version)) => skip(
                        "needs_newer_orbe",
                        format!(
                            "skipped {id} {}: {version} is newer and needs a newer orbe; `{UPDATE}` installs it",
                            entry.version
                        ),
                    ),
                    None => {}
                }
            }
        } else {
            for id in ids {
                match project.parts.get(id) {
                    Some(entry) => {
                        let state = state_of(&root, id, entry)?;
                        targets.push((id.clone(), Some(entry.clone()), state));
                    }
                    None => {
                        match reach(&root, &root.join("parts").join(id), &format!("parts/{id}"))? {
                            At::Missing => {
                                return Err(fail(
                                    "part_missing",
                                    format!("`{id}` is not in this project"),
                                    format!("run `orbe add {id}` to add it"),
                                    FAILED,
                                ));
                            }
                            At::NotFolder => targets.push((id.clone(), None, State::NotFolder)),
                            At::Folder(_) => targets.push((id.clone(), None, State::Edited)),
                        }
                    }
                }
            }
        }
        // A copy `orbe.jsonc` does not list may have been edited, so only `--force` or
        // `--diff` goes on with it.
        if !force
            && !diff
            && let Some((id, ..)) = targets
                .iter()
                .find(|(_, entry, state)| entry.is_none() && *state == State::Edited)
        {
            return Err(fail(
                "part_edited",
                format!(
                    "`{id}` is not in {}, so orbe cannot tell whether parts/{id} was edited since it was published. nothing was written",
                    project_file::NAME
                ),
                format!(
                    "`orbe add {id}` records it when its files are a published version's. otherwise run `orbe update --diff {id}`, then `orbe update --force {id}` to replace it with the newest version"
                ),
                FAILED,
            ));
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
                let newest = match newer_than(&catalog, &id, &row.version) {
                    Some(Newer::NeedsOrbe(version)) => format!(
                        "the newest this orbe reads; {version} needs a newer orbe, which `{UPDATE}` installs"
                    ),
                    _ => "the newest".to_string(),
                };
                lines.push(format!(
                    "parts/{id} is already {id} {}, {newest}",
                    row.version
                ));
                continue;
            }
            writes.push((id, entry, state, row.version.clone()));
        }
        if writes.is_empty() {
            if lines.len() == notices.len() {
                lines.push(format!(
                    "every part {} lists is the newest",
                    project_file::NAME
                ));
            }
            lines.push("nothing was written".into());
            let data = with_notices(json!({ "wrote": [], "skipped": skipped }), &notices);
            return Ok(Done {
                text: ended(lines, &notices),
                json: json!({ "ok": true, "data": data }),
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
        for (id, _, _, version) in &writes {
            let have = copy_of(&root, id)?;
            let want = as_map(&layout(id, version, &forest)?);
            changes.insert(
                id.clone(),
                diff::folders(&format!("parts/{id}/"), &have, &want, version),
            );
        }
        // A file where the copy's folder belongs is in the way, and only `--force` replaces it.
        if !force
            && !diff
            && let Some((id, ..)) = writes
                .iter()
                .find(|(_, _, state, _)| *state == State::NotFolder)
        {
            return Err(fail(
                "file_exists",
                format!("parts/{id} is a file, not a folder. nothing was written"),
                format!(
                    "move parts/{id} out of the way and run `orbe update {id}`, or replace it with `orbe update --force {id}`"
                ),
                FAILED,
            ));
        }
        let edited: Vec<&(String, Option<project_file::Entry>, State, String)> = writes
            .iter()
            .filter(|(_, _, state, _)| matches!(state, State::Edited | State::NotFolder))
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
        // A notice the old copy and the new one share is no reason to replace it. It still holds
        // after, so it prints once, beside the version written.
        let kept: Vec<Notice> = (writes.iter())
            .flat_map(|(id, _, _, version)| {
                catalog.notices(id, version, &inner_fetched(id, version, &forest))
            })
            .collect();
        notices.retain(|notice| !kept.contains(notice));
        lines.retain(|line| !kept.iter().any(|notice| notice.line() == *line));
        // What is wrong with each version to write, said beside it.
        let mut written = |id: &str, version: &str, lines: &mut Vec<String>| {
            let on = catalog.notices(id, version, &inner_fetched(id, version, &forest));
            lines.extend(on.iter().map(Notice::line));
            notices.extend(on);
        };
        if diff {
            for (id, entry, state, version) in &writes {
                let from = match (state, entry) {
                    (State::Missing, _) => "gone".to_string(),
                    (_, Some(entry)) => entry.version.clone(),
                    (_, None) => "not in orbe.jsonc,".to_string(),
                };
                let edited = match (state, entry) {
                    (State::NotFolder, _) => " a file, not a folder,",
                    (State::Edited, Some(_)) => ", edited since published,",
                    _ => "",
                };
                lines.push(format!("parts/{id}: {from}{edited} to {version}"));
                lines.extend(changes[id].iter().cloned());
                written(id, version, &mut lines);
            }
            // With no ids an edited copy was skipped above, as `orbe update` skips it, and only
            // its own line names the `--force` that would add it.
            lines.push(format!(
                "nothing was written; run `orbe update{} {}` to write it",
                if edited.is_empty() { "" } else { " --force" },
                write_ids.join(" ")
            ));
            let data = with_notices(
                json!({ "wrote": [], "would_write": write_ids, "skipped": skipped }),
                &notices,
            );
            return Ok(Done {
                text: ended(lines, &notices),
                json: json!({ "ok": true, "data": data }),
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
            written(id, version, &mut lines);
            wrote.push(json!({ "id": id, "version": version, "path": format!("parts/{id}") }));
        }
        let opened = Opened {
            project: Some(project),
            ..opened
        };
        lines.push(record(&catalog, &opened, None, &versions, &hashes)?);
        let data = with_notices(
            json!({ "wrote": wrote, "skipped": skipped, "project_file": project_file::NAME }),
            &notices,
        );
        Ok(Done {
            text: ended(lines, &notices),
            json: json!({ "ok": true, "data": data }),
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
        let own = match reach(root, &root.join("parts").join(id), &format!("parts/{id}"))? {
            At::Folder(real) => {
                // A copy holds files only. A link in it, at any depth, is refused before
                // anything past it is read, so it is never written as a file.
                if let Some(rel) = first_link(&real, "").map_err(|error| io_at(&real, error))? {
                    return Err(fail(
                        "symlink",
                        format!(
                            "parts/{id}/{rel} is a link, and `orbe part copy` copies only files. nothing was written"
                        ),
                        format!(
                            "put a copy of what it leads to in its place, then run `orbe part copy {id} {new_name}` again"
                        ),
                        FAILED,
                    ));
                }
                fs::symlink_metadata(real.join("part.jsonc"))
                    .is_ok_and(|meta| meta.is_file())
                    .then_some(real)
            }
            At::Missing | At::NotFolder => None,
        };
        let (files, from) = if let Some(own) = own {
            let files = project_file::copy_files(&own).map_err(|error| io_at(&own, error))?;
            let version = read_version(&own).unwrap_or_default();
            (files, format!("{id} {version} from parts/{id}"))
        } else {
            let mut client = Client::new();
            let index = client.index_with(|catalog| catalog.best.contains_key(id))?;
            let catalog = Catalog::new(&index);
            match catalog.best.get(id) {
                None => {
                    return Err(needs_newer(catalog.index, id, ". nothing was written")
                        .unwrap_or_else(|| unknown(id, &catalog.best, false)));
                }
                Some(row) if row.kind != orbe_registry::Kind::Part => {
                    return Err(fail(
                        "usage",
                        format!("`{id}` is a Block, and `orbe part copy` copies a part"),
                        "name a part, such as `orbe part copy led-5mm my-led`",
                        USAGE,
                    ));
                }
                Some(_) => {}
            }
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
        let still = files
            .get("part.jsonc")
            .map(|part| still_names(part))
            .unwrap_or_default();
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
        let mut lines = vec![
            format!("wrote {shown}, a copy of {from}"),
            format!(
                "name it in a scene beside it as \"type\": \"./{new_name}\"; orbe add and orbe update never touch it"
            ),
        ];
        if !still.is_empty() {
            let named: Vec<&str> = still.iter().map(String::as_str).collect();
            lines.push(format!(
                "for another part, change what in {} still describes {id}: {}",
                join_rel(Path::new(&shown), "part.jsonc").display(),
                orbe_session::verdict::listed(&named, "and")
            ));
        }
        Ok(Done {
            text: ended(lines, &[]),
            json: json!({ "ok": true, "data": {
                "wrote": shown,
                "from": id,
                "type": format!("./{new_name}"),
                "still_describes": still,
            } }),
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
    // The project reads only inside its own folder, so a path or a link that leads out of
    // it is refused, never read.
    let folder = match reach(&root, &folder, &shown)? {
        At::Folder(real) => real,
        At::Missing | At::NotFolder => folder,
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
    let project = read_project(&root)?;
    let entry = project.as_ref().and_then(|project| project.parts.get(id));
    let card_id = if own { own_id(&folder) } else { id.to_string() };
    let folders = local_folders(&root, &folder, &card_id)?;
    // The reader is given each part as `parts/<id>/`, and a part of the project's own is at the
    // path the command names.
    let at_its_path = |mut failed: Fail| {
        if own {
            let (read_as, at) = (format!("parts/{card_id}/"), format!("{shown}/"));
            failed.message = (failed.message.split('\n'))
                .map(|line| match line.strip_prefix(&read_as) {
                    Some(rest) => format!("{at}{rest}"),
                    None => line.to_string(),
                })
                .collect::<Vec<_>>()
                .join("\n");
        }
        failed
    };
    let facts = facts_from(&card_id, &folders, "part_unread").map_err(at_its_path)?;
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
        let At::Folder(real) = reach(&root, &root.join("parts").join(want), want).ok()? else {
            return None;
        };
        plug_of(want, &own_files(&real).ok()?)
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
    let bytes = folders
        .get(&card_id)
        .and_then(|files| files.get(&format!("{card_id}.glb")));
    let (model, model_json) = part::model(&card_id, Ok(bytes.map(|bytes| &bytes[..])));
    let mut data = card_json(&card, &facts, breadboard.as_deref(), more);
    data["model"] = model_json;
    if let Some(reads) = facts.reads.as_ref() {
        attach_reads(&mut data, reads);
    }
    data["path"] = json!(shown);
    data["edited"] = match &edited {
        Some((edited, _)) => json!(edited),
        None => Value::Null,
    };
    // Only the registry's index says what is wrong with a published version, so a copy of one
    // reads it too, one `orbe.jsonc` does not list by the version its part file gives. A copy
    // still reads with no registry to ask, and says so.
    let version = match entry {
        Some(entry) => Some(entry.version.clone()),
        None if own => None,
        None => read_version(&folder),
    };
    let mut notices = Vec::new();
    if let Some(version) = version {
        count::command(Cmd::Part);
        match Client::new().index() {
            Ok(index) => {
                notices = Catalog::new(&index).notices_on_copy(id, &version, &folder);
                head.extend(notices.iter().map(Notice::line));
            }
            Err(_) => head.push(format!(
                "the registry did not answer, so a notice on {id} {version} would not show here"
            )),
        }
        data = with_notices(data, &notices);
    }
    let mut text = ended(head, &notices);
    text.push_str(&part::text(
        &card,
        &model,
        breadboard.as_deref(),
        &read,
        &facts.child_ratings,
        &facts.child_notes,
        more,
    ));
    Ok(Some(Done {
        text,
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
    /// `parts/<id>` is a file, not a folder.
    NotFolder,
}

/// The copy of `id` in `root` against what `orbe.jsonc` records of it.
fn state_of(root: &Path, id: &str, entry: &project_file::Entry) -> Result<State, Fail> {
    let folder = match reach(root, &root.join("parts").join(id), &format!("parts/{id}"))? {
        At::Missing => return Ok(State::Missing),
        At::NotFolder => return Ok(State::NotFolder),
        At::Folder(real) => real,
    };
    let hash = project_file::copy_hash(&folder).map_err(|error| io_at(&folder, error))?;
    Ok(if hash == entry.hash {
        State::Same
    } else {
        State::Edited
    })
}

/// What is at `path` in the project at `root`.
enum At {
    Missing,
    /// A folder, at its path with every link inside the project resolved.
    Folder(PathBuf),
    NotFolder,
}

/// What is at `path`, read as the project reads its files: only inside `root`, the project's
/// folder. A link that stays inside is followed. A link or a `..` that leads out is refused,
/// with `shown` naming the path, and nothing past it is read.
fn reach(root: &Path, path: &Path, shown: &str) -> Result<At, Fail> {
    match orbe_scene::Files::disk().reach_inside(path, root) {
        Ok(Some((orbe_scene::Kind::Dir, real))) => Ok(At::Folder(real)),
        Ok(Some(_)) => Ok(At::NotFolder),
        Ok(None) => Err(fail(
            "outside_project",
            format!(
                "{shown} leads out of the project's folder, and a project reads only inside its own folder. nothing was read through it"
            ),
            "copy what it leads to into the project in its place",
            FAILED,
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(At::Missing),
        Err(error) => Err(io_at(path, error)),
    }
}

/// The files of the copy at `parts/<id>/`, none when no folder is there.
fn copy_of(root: &Path, id: &str) -> Result<BTreeMap<String, Vec<u8>>, Fail> {
    match reach(root, &root.join("parts").join(id), &format!("parts/{id}"))? {
        At::Folder(real) => project_file::copy_files(&real).map_err(|error| io_at(&real, error)),
        At::Missing | At::NotFolder => Ok(BTreeMap::new()),
    }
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

/// The first link below `dir`, by its `/` path from `dir`, never followed.
fn first_link(dir: &Path, prefix: &str) -> io::Result<Option<String>> {
    let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let rel = format!("{prefix}{}", entry.file_name().to_string_lossy());
        let kind = entry.file_type()?;
        if kind.is_symlink() {
            return Ok(Some(rel));
        }
        if kind.is_dir()
            && let Some(found) = first_link(&entry.path(), &format!("{rel}/"))?
        {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// A layout as files by path.
fn as_map(files: &[(String, Bytes)]) -> BTreeMap<String, Vec<u8>> {
    files
        .iter()
        .map(|(rel, bytes)| (rel.clone(), bytes.to_vec()))
        .collect()
}

/// A copy's files with the part named `new_name`: its `part` field, and its model and anchors
/// files, which carry the part's name. Its `buy` links, which sell the old part, are left out.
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
            let text = match part_field(&text, id) {
                Some(range) => format!(
                    "{}\"{new_name}\"{}",
                    &text[..range.start],
                    &text[range.end..]
                ),
                None => text,
            };
            let text = match buy_field(&text) {
                Some(range) => format!("{}{}", &text[..range.start], &text[range.end..]),
                None => text,
            };
            (rel, text.into_bytes())
        })
        .collect()
}

/// The top-level keys of a copied part file that still say what the part it was copied from
/// is, in the file's order. A `source` inside a value is one more, said on its own.
fn still_names(part: &[u8]) -> Vec<String> {
    const WHAT_IT_IS: [&str; 5] = ["title", "summary", "docs", "real", "not_simulated"];
    let value = jsonc_value(part).unwrap_or_default();
    let mut keys: Vec<String> = (WHAT_IT_IS.iter())
        .filter(|key| value.get(key).is_some())
        .map(|key| format!("`{key}`"))
        .collect();
    if has_source(&value) {
        keys.push("the `source` of each value".into());
    }
    keys
}

fn has_source(value: &Value) -> bool {
    match value {
        Value::Object(fields) => fields.contains_key("source") || fields.values().any(has_source),
        Value::Array(items) => items.iter().any(has_source),
        _ => false,
    }
}

/// Where the top-level `"buy"` field of a part file sits, with the comma after it and the line
/// it stands on. Its links sell the part that was copied.
fn buy_field(text: &str) -> Option<std::ops::Range<usize>> {
    let parsed = jsonc_parser::parse_to_ast(
        text,
        &jsonc_parser::CollectOptions::default(),
        &jsonc_parser::ParseOptions::default(),
    )
    .ok()?;
    let jsonc_parser::ast::Value::Object(top) = parsed.value? else {
        return None;
    };
    let buy = (top.properties.iter()).find(|prop| prop.name.as_str() == "buy")?;
    let mut range = buy.range.start..buy.range.end;
    let after = &text[range.end..];
    if let Some(rest) = after.trim_start().strip_prefix(',') {
        range.end = text.len() - rest.len();
    }
    let line = text[..range.start].rfind('\n').map_or(0, |at| at + 1);
    let alone = text[line..range.start].trim().is_empty();
    if alone && let Some(rest) = text[range.end..].strip_prefix('\n') {
        range = line..text.len() - rest.len();
    }
    Some(range)
}

/// Where the string of the top-level `"part"` field sits in a part file's text, quotes
/// included, when it is `id`. Spacing and comments around it do not matter.
fn part_field(text: &str, id: &str) -> Option<std::ops::Range<usize>> {
    let parsed = jsonc_parser::parse_to_ast(
        text,
        &jsonc_parser::CollectOptions::default(),
        &jsonc_parser::ParseOptions::default(),
    )
    .ok()?;
    let jsonc_parser::ast::Value::Object(top) = parsed.value? else {
        return None;
    };
    let prop = top
        .properties
        .iter()
        .find(|prop| prop.name.as_str() == "part")?;
    let jsonc_parser::ast::Value::StringLit(value) = &prop.value else {
        return None;
    };
    (value.value == id).then_some(value.range.start..value.range.end)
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
            let shown = format!("parts/{child}");
            let place = match reach(root, &nested, &shown)? {
                At::Folder(real) if real.join("part.jsonc").is_file() => Some(real),
                _ => match reach(root, &root.join("parts").join(&child), &shown)? {
                    At::Folder(real) if real.join("part.jsonc").is_file() => Some(real),
                    _ => None,
                },
            };
            if let Some(place) = place {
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
