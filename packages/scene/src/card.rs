//! A project's folder as the files of an SD card, for a file param `"as": "fat32"`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::diagnostic::Code;
use crate::fat32::{self, Item, Node, Unfit};
use crate::files::{Files, Kind};
use crate::params::{OUTSIDE_HINT, fail, outside_message, written_in_home};

type Refused = (Code, String, String);

/// What the folder `rel`, written in a file in `dir`, holds, in the order of the names. It is
/// read inside `home` alone, as every file of a project is.
pub(crate) fn items(
    files: &Files,
    home: &Path,
    dir: &Path,
    rel: &str,
) -> Result<Vec<Item>, Refused> {
    let outside = || fail(outside_message(rel), OUTSIDE_HINT);
    let path = written_in_home(home, dir, rel).ok_or_else(outside)?;
    match files.reach_inside(&path, home) {
        Ok(Some((Kind::Dir, real))) => {
            let shown = rel.trim_end_matches('/');
            let mut walk = Walk {
                files,
                home,
                seen: BTreeMap::from([(real, shown.to_string())]),
            };
            walk.folder(&path, shown)
        }
        Ok(Some(_)) => Err(fail(
            format!("`{rel}` is a file, and a card takes a folder"),
            "write the path of the folder that holds the card's files",
        )),
        Ok(None) => Err(outside()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Err(fail(
            format!("no folder at `{rel}`"),
            "make it, or fix the path; it is relative to the file that sets it. For an empty card, leave this param out",
        )),
        Err(error) => Err(unread(rel, &error)),
    }
}

fn unread(shown: &str, error: &std::io::Error) -> Refused {
    let hint = "a card's files come from the project's folder, 256 MB of them at most";
    (
        Code::Io,
        format!("cannot read `{shown}`: {error}"),
        hint.into(),
    )
}

struct Walk<'a> {
    files: &'a Files,
    home: &'a Path,
    /// Each folder so far, every link resolved, and where on the card it is. A folder goes on
    /// once, so links between folders make no endless card and no needless copies.
    seen: BTreeMap<PathBuf, String>,
}

impl Walk<'_> {
    fn folder(&mut self, path: &Path, shown: &str) -> Result<Vec<Item>, Refused> {
        let listed = self.files.list_inside(path, self.home);
        let mut paths = listed
            .map_err(|error| unread(shown, &error))?
            .unwrap_or_default();
        paths.sort();
        paths.iter().map(|path| self.item(path, shown)).collect()
    }

    fn item(&mut self, path: &Path, folder: &str) -> Result<Item, Refused> {
        let name = path.file_name().unwrap_or_default();
        let shown = format!("{folder}/{}", name.to_string_lossy());
        let Some(name) = name.to_str() else {
            return Err(refused(&shown, "it is not UTF-8"));
        };
        let reached = self.files.reach_inside(path, self.home);
        let node = match reached.map_err(|error| unread(&shown, &error))? {
            Some((Kind::File, _)) => {
                let bytes = self.files.read_inside(path, self.home);
                let bytes = bytes.map_err(|error| unread(&shown, &error))?;
                Node::File(bytes.ok_or_else(|| fail(outside_message(&shown), OUTSIDE_HINT))?)
            }
            Some((Kind::Dir, real)) => {
                if let Some(first) = self.seen.insert(real, shown.clone()) {
                    return Err(fail(
                        format!("`{first}` and `{shown}` are one folder, and a card takes it once"),
                        "take out the link to it, or put a copy of the folder there",
                    ));
                }
                Node::Folder(self.folder(path, &shown)?)
            }
            Some(_) => {
                return Err(fail(
                    format!("`{shown}` is neither a file nor a folder a card can hold"),
                    "take it out of the card's folder",
                ));
            }
            None => return Err(fail(outside_message(&shown), OUTSIDE_HINT)),
        };
        Ok(Item {
            name: name.to_string(),
            node,
        })
    }
}

fn refused(shown: &str, why: &str) -> Refused {
    fail(
        format!("`{shown}` does not go on a card: {why}"),
        "rename it",
    )
}

/// The first bytes of a card of `blocks` blocks with `items` on it, from the folder `rel`.
pub(crate) fn image(blocks: Option<u32>, rel: &str, items: &[Item]) -> Result<Vec<u8>, Refused> {
    let megabytes = |bytes: u64| bytes.div_ceil(1024 * 1024);
    let rel = rel.trim_end_matches('/');
    fat32::format(blocks.unwrap_or(0), items).map_err(|unfit| match unfit {
        Unfit::Name { path, why } => refused(&format!("{rel}/{path}"), &why),
        Unfit::Same { path, other } => fail(
            format!("`{rel}/{path}` and `{rel}/{other}` are one name on a card, where case does not tell names apart"),
            "rename one of them",
        ),
        Unfit::Full { need, holds } => fail(
            format!(
                "the files in `{rel}` need {} MB, and the card holds {} MB",
                megabytes(need),
                holds / (1024 * 1024)
            ),
            "take files out of the folder",
        ),
        Unfit::Small => fail(
            format!("a FAT32 card needs `blocks` of at least {}", fat32::LEAST_BLOCKS),
            format!("write \"blocks\": {} or more in the part's `model`", fat32::LEAST_BLOCKS),
        ),
    })
}
