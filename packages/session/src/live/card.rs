//! The files on an SD card, as `get`, `--out` and `expect ... file` read them, and the card pulled
//! and put back.

use std::borrow::Cow;
use std::sync::Arc;

use orbe_engine::Card;
use orbe_scene::MapPart;
use orbe_scene::fat32::{Found, Unread, Volume};

use super::{Open, engine_name};
use crate::command::ParamSet;
use crate::reply::{CardFile, CardFiles, Code, Data, Error};
use crate::target::{Ref, Target};

/// The live input that says whether the card is in its socket.
const INSERTED: &str = "inserted";
/// How much of a file's end an `expect` that fails shows.
const SHOWN: usize = 200;
/// The largest file `get` prints. A larger one takes `--out`.
const PRINTED: u32 = 512 * 1024;

/// The engine name of the one SD card `part` is or holds.
pub(crate) fn engine(part: &MapPart) -> Option<&str> {
    let mut cards = part.engine.iter().filter(|body| body.kind == "sd_card");
    let card = cards.next()?;
    cards.next().is_none().then_some(card.name.as_str())
}

/// The file system on a card as it was at one moment.
type Blocks = Volume<Box<dyn Fn(u32) -> Arc<[u8; 512]>>>;

fn volume(card: Card) -> Result<Blocks, Unread> {
    Volume::open(card.blocks(), Box::new(move |block| card.read(block)))
}

/// Files of an SD card for `get --out`, which reads each a piece at a time as it writes it.
pub struct Taken {
    /// The card, such as `sd.card`.
    pub target: String,
    pub card: Blocks,
    /// Each folder ahead of what it holds.
    pub files: Vec<Found>,
    /// The command named the one file it holds.
    pub one: bool,
}

/// The file at `path`, as FAT looks one up: whatever the case, from the top folder.
fn find<'a>(files: &'a [Found], path: &str) -> Option<&'a Found> {
    let wanted = path.trim_start_matches('/').to_uppercase();
    (files.iter()).find(|found| !found.folder && found.path.to_uppercase() == wanted)
}

fn listed(files: &[Found]) -> String {
    let mut names: Vec<&str> = (files.iter())
        .filter(|found| !found.folder)
        .map(|found| found.path.as_str())
        .collect();
    if names.is_empty() {
        return "it holds no file".to_string();
    }
    let more = names.len().saturating_sub(10);
    names.truncate(10);
    let more = if more == 0 {
        String::new()
    } else {
        format!(" and {more} more")
    };
    format!("it holds {}{more}", names.join(", "))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    (bytes.iter())
        .flat_map(|byte| [byte >> 4, byte & 15])
        .map(|digit| char::from(DIGITS[usize::from(digit)]))
        .collect()
}

impl Open {
    fn card(&self, engine: &str) -> Card {
        let card = self.engine.card(&engine_name(engine));
        card.expect("a card of the scene is one of the run")
    }

    /// The card `r` names: its label and its engine name.
    pub(super) fn card_target(&self, r: &Ref) -> Result<(String, String), Error> {
        let mut hint = "name the card, such as `@sd.card` of the module `sd`".to_string();
        if let Target::Part(path) = self.resolve(r)? {
            if let Some(engine) = engine(&self.refs.parts[&path]) {
                return Ok((path, engine.to_string()));
            }
            if let Some(card) = crate::target::inner_cards(&self.refs, &path).first() {
                hint = format!("name the card inside `{path}`, such as `@{path}.{card}`");
            }
        }
        Err(Error::new(
            Code::NoReading,
            format!("{r} is not an SD card"),
            hint,
        ))
    }

    /// `set @sd.card out` and `in`, as the live param of the card they move. Any other `set`
    /// stays as it is.
    pub(super) fn card_moved<'a>(&self, set: &'a ParamSet) -> Cow<'a, ParamSet> {
        let inserted = match set.text.as_str() {
            "in" => "true",
            "out" => "false",
            _ => return Cow::Borrowed(set),
        };
        let param = || {
            let (path, engine) = self.card_target(&set.target).ok()?;
            let (name, _) = (self.refs.parts[&path].params.iter()).find(|(_, param)| {
                param.live
                    && param.field.as_deref() == Some(INSERTED)
                    && param.engine.as_ref().is_none_or(|e| *e == engine)
            })?;
            Ref::parse(&format!("@{path}.{name}")).ok()
        };
        param().map_or(Cow::Borrowed(set), |target| {
            Cow::Owned(ParamSet {
                target,
                text: inserted.to_string(),
            })
        })
    }

    pub(super) fn card_files(&self, engine: &str) -> CardFiles {
        let level = self.engine.part_level(&engine_name(engine), INSERTED);
        let inserted =
            level.is_none_or(|level| level.schedule.before(self.engine.now()).si.get() != 0.0);
        let files = volume(self.card(engine)).and_then(|volume| volume.files());
        let trouble = files.as_ref().err().map(ToString::to_string);
        let files = files.unwrap_or_default().into_iter().map(|found| CardFile {
            path: found.path,
            folder: found.folder,
            size: found.size,
            hex: None,
        });
        CardFiles {
            inserted,
            files: files.collect(),
            trouble,
        }
    }

    /// `file` on the card `engine`.
    fn card_file(&self, engine: &str, file: &str) -> Result<(Blocks, Found), String> {
        let volume = volume(self.card(engine)).map_err(|why| why.to_string())?;
        let files = volume.files().map_err(|why| why.to_string())?;
        let found = find(&files, file).ok_or_else(|| format!("no {file}; {}", listed(&files)))?;
        Ok((volume, found.clone()))
    }

    pub(super) fn get_file(&self, r: &Ref, file: &str) -> Result<Data, Error> {
        let (target, engine) = self.card_target(r)?;
        let unread = |why: String| Error::new(Code::NoReading, format!("{target}: {why}"), "");
        let (volume, found) = self.card_file(&engine, file).map_err(unread)?;
        let hex = if found.size > PRINTED {
            None
        } else {
            let bytes = volume.bytes(&found);
            Some(hex(&bytes.map_err(|why| unread(why.to_string()))?))
        };
        let file = CardFile {
            path: found.path,
            folder: false,
            size: found.size,
            hex,
        };
        Ok(Data::File { target, file })
    }

    /// The files of the card `label`, or the one at `file`, to write elsewhere.
    pub(super) fn taken(&self, label: &str, file: Option<&str>) -> Result<Taken, Error> {
        let unread = |why: String| Error::new(Code::NoReading, format!("{label}: {why}"), "");
        let (_, engine) = self.card_target(&Ref::parse(&format!("@{label}")).map_err(unread)?)?;
        let (card, files) = if let Some(file) = file {
            let (card, found) = self.card_file(&engine, file).map_err(unread)?;
            (card, vec![found])
        } else {
            let card = volume(self.card(&engine)).map_err(|why| unread(why.to_string()))?;
            let files = card.files().map_err(|why| unread(why.to_string()))?;
            (card, files)
        };
        (card.check_files(&files)).map_err(|why| {
            let others = "no file was written; `get` with a file's name takes that one out";
            let hint = if file.is_none() { others } else { "" };
            Error::new(Code::NoReading, format!("{label}: {why}"), hint)
        })?;
        Ok(Taken {
            target: label.to_string(),
            card,
            files,
            one: file.is_some(),
        })
    }

    /// Whether `file` holds `needle`, and what it holds.
    pub(super) fn card_file_contains(
        &self,
        label: &str,
        engine: &str,
        file: &str,
        needle: &str,
    ) -> (bool, String) {
        let read = self.card_file(engine, file).and_then(|(card, found)| {
            let bytes = card.bytes(&found).map_err(|why| why.to_string())?;
            Ok((found.path, bytes))
        });
        let (path, bytes) = match read {
            Ok(read) => read,
            Err(why) => return (false, format!("{label}: {why}")),
        };
        let found = bytes
            .windows(needle.len())
            .any(|at| at == needle.as_bytes());
        let end = &bytes[bytes.len().saturating_sub(SHOWN)..];
        let end = String::from_utf8_lossy(end);
        let what = if bytes.len() > SHOWN {
            format!("{} bytes, and ends in {end:?}", bytes.len())
        } else {
            format!("{end:?}")
        };
        (found, format!("{label} {path} is {what}"))
    }
}
