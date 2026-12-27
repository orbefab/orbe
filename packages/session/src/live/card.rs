//! The files on an SD card, as `get`, `--out` and `expect ... file` read them, and the card pulled
//! and put back.

use std::borrow::Cow;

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

/// The engine name of the one SD card `part` is or holds.
pub(crate) fn engine(part: &MapPart) -> Option<&str> {
    let mut cards = part.engine.iter().filter(|body| body.kind == "sd_card");
    let card = cards.next()?;
    cards.next().is_none().then_some(card.name.as_str())
}

fn volume(card: &Card) -> Result<Volume<impl Fn(u32) -> std::sync::Arc<[u8; 512]> + '_>, Unread> {
    Volume::open(card.blocks(), |block| card.read(block))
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

    /// The card `r` names, itself or a module that holds one: its label and its engine name.
    pub(super) fn card_target(&self, r: &Ref) -> Result<(String, String), Error> {
        if let Target::Part(path) = self.resolve(r)?
            && let Some(engine) = engine(&self.refs.parts[&path])
        {
            return Ok((path, engine.to_string()));
        }
        Err(Error::new(
            Code::NoReading,
            format!("{r} is not an SD card"),
            "name the card, such as `@sd.card` of the module `sd`",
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
        let card = self.card(engine);
        let files = volume(&card).and_then(|volume| volume.files());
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

    /// Reads the bytes of each file of `card`, for `--out`.
    pub(super) fn fill_card(&self, label: &str, card: &mut CardFiles) -> Result<(), Error> {
        let unread = |why: String| Error::new(Code::NoReading, format!("{label}: {why}"), "");
        if let Some(trouble) = &card.trouble {
            return Err(unread(trouble.clone()));
        }
        let (_, engine) = self.card_target(&Ref::parse(&format!("@{label}")).map_err(unread)?)?;
        let held = self.card(&engine);
        let volume = volume(&held).map_err(|why| unread(why.to_string()))?;
        let files = volume.files().map_err(|why| unread(why.to_string()))?;
        for (file, found) in card.files.iter_mut().zip(&files) {
            if !found.folder {
                let bytes = volume.bytes(found).map_err(|why| unread(why.to_string()))?;
                file.hex = Some(hex(&bytes));
            }
        }
        Ok(())
    }

    /// The bytes of `file` on the card `engine`, with its path as the card writes it.
    fn card_bytes(&self, engine: &str, file: &str) -> Result<(String, Vec<u8>), String> {
        let card = self.card(engine);
        let volume = volume(&card).map_err(|why| why.to_string())?;
        let files = volume.files().map_err(|why| why.to_string())?;
        let found = find(&files, file).ok_or_else(|| format!("no {file}; {}", listed(&files)))?;
        let bytes = volume.bytes(found).map_err(|why| why.to_string())?;
        Ok((found.path.clone(), bytes))
    }

    pub(super) fn get_file(&self, r: &Ref, file: &str) -> Result<Data, Error> {
        let (target, engine) = self.card_target(r)?;
        let (path, bytes) = (self.card_bytes(&engine, file))
            .map_err(|why| Error::new(Code::NoReading, format!("{target}: {why}"), ""))?;
        let file = CardFile {
            path,
            folder: false,
            size: bytes.len() as u32,
            hex: Some(hex(&bytes)),
        };
        Ok(Data::File { target, file })
    }

    /// Whether `file` holds `needle`, and what it holds.
    pub(super) fn card_file_contains(
        &self,
        label: &str,
        engine: &str,
        file: &str,
        needle: &str,
    ) -> (bool, String) {
        let (path, bytes) = match self.card_bytes(engine, file) {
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
