//! The FAT32 file system of an SD card: [`format`] makes the card's first bytes from a project's
//! files, and [`Volume`] reads the files of a card a run wrote on. The layout is Microsoft's FAT
//! specification, version 1.03. The same files give the same bytes on every machine, so every
//! date on the card is the first one FAT has, 1980-01-01.

use std::collections::BTreeSet;
use std::fmt;
use std::sync::Arc;

/// The bytes of a block, and of a FAT sector.
pub const BLOCK: usize = 512;
/// The block the partition starts at.
const PARTITION: u32 = 64;
const RESERVED: u32 = 32;
const FATS: u32 = 2;
/// The fewest clusters a volume has here. Under 65525 it is FAT16, and some drivers draw the
/// line a little above it.
const LEAST_CLUSTERS: u32 = 65536;
/// A cluster an SD card comes with, 32 KB, in sectors.
const MOST_PER_CLUSTER: u32 = 64;
const ROOT: u32 = 2;
/// The fewest blocks that hold a volume, a whole number of the card's 512 KB steps.
pub const LEAST_BLOCKS: u32 = 66 * 1024;

const ENTRY: usize = 32;
const DIRECTORY: u8 = 0x10;
const ARCHIVE: u8 = 0x20;
const VOLUME: u8 = 0x08;
const LONG: u8 = 0x0F;
/// 1980-01-01.
const DATE: u16 = 1 << 5 | 1;
const END: u32 = 0x0FFF_FFFF;
/// The most bytes [`Volume::bytes`] reads of one file.
pub const MOST_FILE_BYTES: u32 = 256 * 1024 * 1024;
/// The most files and folders [`Volume::files`] lists, and how deep it goes.
const MOST_ENTRIES: usize = 100_000;
const DEEPEST: usize = 64;

/// A file or a folder to put on a card.
#[derive(Clone, Debug)]
pub struct Item {
    pub name: String,
    pub node: Node,
}

#[derive(Clone, Debug)]
pub enum Node {
    File(Vec<u8>),
    Folder(Vec<Item>),
}

/// Why files do not go on a card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unfit {
    /// FAT cannot hold the name of the file at `path`, and why.
    Name { path: String, why: String },
    /// Two names in one folder that differ only in case.
    Same { path: String, other: String },
    /// The files need this many bytes, and the card holds that many.
    Full { need: u64, holds: u64 },
    /// The card has too few blocks for FAT32.
    Small,
}

struct Layout {
    per_cluster: u32,
    fat_sectors: u32,
    clusters: u32,
}

impl Layout {
    fn of(blocks: u32) -> Option<Layout> {
        let volume = blocks.checked_sub(PARTITION + RESERVED)?;
        let mut per_cluster = MOST_PER_CLUSTER;
        while per_cluster > 0 {
            // The specification's own sum, which may give a FAT a sector more than it needs.
            let fat_sectors = volume.div_ceil((256 * per_cluster + FATS) / 2);
            let clusters = volume.saturating_sub(FATS * fat_sectors) / per_cluster;
            if clusters >= LEAST_CLUSTERS {
                return Some(Layout {
                    per_cluster,
                    fat_sectors,
                    clusters,
                });
            }
            per_cluster /= 2;
        }
        None
    }

    fn cluster_bytes(&self) -> usize {
        self.per_cluster as usize * BLOCK
    }

    fn data(&self) -> u32 {
        PARTITION + RESERVED + FATS * self.fat_sectors
    }
}

/// Why FAT cannot hold `name`, if it cannot.
fn refused(name: &str) -> Option<String> {
    if let Some(bad) = name
        .chars()
        .find(|c| *c < ' ' || "\"*/:<>?\\|".contains(*c))
    {
        return Some(format!("FAT takes no `{}` in a name", bad.escape_default()));
    }
    if name.ends_with(['.', ' ']) {
        return Some("FAT takes no name that ends in a dot or a space".into());
    }
    (name.encode_utf16().count() > 255).then(|| "FAT takes at most 255 characters in a name".into())
}

/// `name` as 8 and 3 characters padded with spaces, when it is one with no long name beside it.
fn short(name: &str) -> Option<[u8; 11]> {
    let (base, ext) = match name.rsplit_once('.') {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (name, ""),
    };
    let fits = |text: &str, most: usize| text.len() <= most && text.bytes().all(in_short);
    if base.is_empty() || !fits(base, 8) || !fits(ext, 3) {
        return None;
    }
    let mut out = [b' '; 11];
    out[..base.len()].copy_from_slice(base.as_bytes());
    out[8..8 + ext.len()].copy_from_slice(ext.as_bytes());
    Some(out)
}

fn in_short(byte: u8) -> bool {
    byte.is_ascii_uppercase() || byte.is_ascii_digit() || b"$%'-_@~`!(){}^#&".contains(&byte)
}

/// The short name FAT gives a name that is not one itself: its first characters, `~` and a
/// number no other name in `taken` has.
fn alias(name: &str, taken: &BTreeSet<[u8; 11]>) -> [u8; 11] {
    let clean = |text: &str, most: usize| -> Vec<u8> {
        (text.chars().filter(|c| !matches!(c, ' ' | '.')))
            .map(|c| c.to_ascii_uppercase())
            .map(|c| {
                u8::try_from(c)
                    .ok()
                    .filter(|b| in_short(*b))
                    .unwrap_or(b'_')
            })
            .take(most)
            .collect()
    };
    let inner = name.trim_start_matches('.');
    let (base, ext) = inner.rsplit_once('.').unwrap_or((inner, ""));
    let (base, ext) = (clean(base, 8), clean(ext, 3));
    let padded = |base: &[u8]| {
        let mut out = [b' '; 11];
        out[..base.len()].copy_from_slice(base);
        out[8..8 + ext.len()].copy_from_slice(&ext);
        out
    };
    (1u32..)
        .map(|number| {
            let tail = format!("~{number}");
            let keep = base.len().min(8 - tail.len());
            padded(&[&base[..keep], tail.as_bytes()].concat())
        })
        .find(|name| !taken.contains(name))
        .expect("a folder holds fewer files than there are numbers")
}

fn checksum(short: &[u8; 11]) -> u8 {
    short
        .iter()
        .fold(0u8, |sum, &byte| sum.rotate_right(1).wrapping_add(byte))
}

fn put16(at: &mut [u8], value: u16) {
    at[..2].copy_from_slice(&value.to_le_bytes());
}

fn put32(at: &mut [u8], value: u32) {
    at[..4].copy_from_slice(&value.to_le_bytes());
}

fn entry(short: &[u8; 11], attributes: u8, cluster: u32, size: u32) -> [u8; ENTRY] {
    let mut out = [0; ENTRY];
    out[..11].copy_from_slice(short);
    out[11] = attributes;
    for at in [16, 18, 24] {
        put16(&mut out[at..], DATE);
    }
    put16(&mut out[20..], (cluster >> 16) as u16);
    put16(&mut out[26..], cluster as u16);
    put32(&mut out[28..], size);
    out
}

/// Where the 13 UTF-16 units of a long name sit in one of its entries.
const LONG_UNITS: [usize; 13] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];

/// The entries that hold `name`'s long form, ahead of the entry of `short`.
fn long(name: &str, short: &[u8; 11]) -> Vec<u8> {
    let mut units: Vec<u16> = name.encode_utf16().collect();
    if !units.len().is_multiple_of(LONG_UNITS.len()) {
        units.push(0);
        units.resize(units.len().next_multiple_of(LONG_UNITS.len()), 0xFFFF);
    }
    let count = units.len() / LONG_UNITS.len();
    let mut out = Vec::with_capacity(count * ENTRY);
    for (k, part) in units.chunks(LONG_UNITS.len()).enumerate().rev() {
        let mut row = [0; ENTRY];
        row[0] = (k + 1) as u8 | if k + 1 == count { 0x40 } else { 0 };
        row[11] = LONG;
        row[13] = checksum(short);
        for (&at, &unit) in LONG_UNITS.iter().zip(part) {
            put16(&mut row[at..], unit);
        }
        out.extend(row);
    }
    out
}

/// The clusters in use, from [`ROOT`] on: what follows each in its file, and its bytes.
struct Clusters {
    bytes: usize,
    next: Vec<u32>,
    data: Vec<u8>,
}

impl Clusters {
    /// Takes the clusters `len` bytes need, in a row, and gives the first. 0 for no bytes.
    fn take(&mut self, len: usize) -> u32 {
        let count = len.div_ceil(self.bytes);
        if count == 0 {
            return 0;
        }
        let first = self.next.len() as u32 + ROOT;
        self.next.extend((1..count as u32).map(|k| first + k));
        self.next.push(END);
        self.data.resize(self.next.len() * self.bytes, 0);
        first
    }

    fn write(&mut self, first: u32, bytes: &[u8]) {
        if first != 0 {
            let at = (first - ROOT) as usize * self.bytes;
            self.data[at..at + bytes.len()].copy_from_slice(bytes);
        }
    }

    /// Writes the folder `items`, which `parent` holds, and gives its first cluster. The root
    /// has no `parent`.
    fn folder(&mut self, items: &[Item], parent: Option<u32>) -> u32 {
        let names = names(items);
        let dots = if parent.is_some() { 2 * ENTRY } else { 0 };
        let len = dots
            + names
                .iter()
                .map(|(_, long)| long.len() + ENTRY)
                .sum::<usize>();
        let own = self.take(len.max(1));
        let mut rows = Vec::with_capacity(len);
        if let Some(parent) = parent {
            // FAT writes the root as cluster 0 there.
            let parent = if parent == ROOT { 0 } else { parent };
            rows.extend(entry(b".          ", DIRECTORY, own, 0));
            rows.extend(entry(b"..         ", DIRECTORY, parent, 0));
        }
        for (item, (short, long)) in items.iter().zip(&names) {
            rows.extend(long);
            rows.extend(match &item.node {
                Node::File(bytes) => {
                    let first = self.take(bytes.len());
                    self.write(first, bytes);
                    entry(short, ARCHIVE, first, bytes.len() as u32)
                }
                Node::Folder(items) => entry(short, DIRECTORY, self.folder(items, Some(own)), 0),
            });
        }
        self.write(own, &rows);
        own
    }
}

/// The short name of each of `items`, and the entries of its long name when it needs one.
fn names(items: &[Item]) -> Vec<([u8; 11], Vec<u8>)> {
    let own = |item: &Item| short(&item.name.to_ascii_uppercase());
    let mut taken: BTreeSet<[u8; 11]> = items.iter().filter_map(own).collect();
    (items.iter())
        .map(|item| {
            let short = own(item).unwrap_or_else(|| {
                let made = alias(&item.name, &taken);
                taken.insert(made);
                made
            });
            let plain = own(item).is_some() && item.name == item.name.to_ascii_uppercase();
            let long = if plain {
                Vec::new()
            } else {
                long(&item.name, &short)
            };
            (short, long)
        })
        .collect()
}

/// Checks the names in the folder at `path`, and gives the clusters it and what it holds need.
fn need(items: &[Item], path: &str, root: bool, cluster: usize) -> Result<u64, Unfit> {
    let mut seen: Vec<(String, &str)> = Vec::new();
    let mut clusters = 0;
    for item in items {
        let at = format!("{path}{}", item.name);
        if let Some(why) = refused(&item.name) {
            return Err(Unfit::Name { path: at, why });
        }
        seen.push((item.name.to_uppercase(), &item.name));
        clusters += match &item.node {
            Node::File(bytes) => bytes.len().div_ceil(cluster) as u64,
            Node::Folder(items) => need(items, &format!("{at}/"), false, cluster)?,
        };
    }
    seen.sort();
    if let Some(pair) = seen.windows(2).find(|pair| pair[0].0 == pair[1].0) {
        return Err(Unfit::Same {
            path: format!("{path}{}", pair[0].1),
            other: format!("{path}{}", pair[1].1),
        });
    }
    let rows = names(items)
        .iter()
        .map(|(_, long)| long.len() + ENTRY)
        .sum::<usize>();
    let rows = rows + if root { 0 } else { 2 * ENTRY };
    Ok(clusters + rows.max(1).div_ceil(cluster) as u64)
}

/// The first bytes of a card of `blocks` blocks that holds `items`, up to the last one in use.
/// Every byte past them is 0. A folder's items go on in the order they come.
pub fn format(blocks: u32, items: &[Item]) -> Result<Vec<u8>, Unfit> {
    let layout = Layout::of(blocks).ok_or(Unfit::Small)?;
    let cluster = layout.cluster_bytes();
    let need = need(items, "", true, cluster)?;
    if need > u64::from(layout.clusters) {
        return Err(Unfit::Full {
            need: need * cluster as u64,
            holds: u64::from(layout.clusters) * cluster as u64,
        });
    }
    let mut used = Clusters {
        bytes: cluster,
        next: Vec::new(),
        data: Vec::new(),
    };
    used.folder(items, None);

    let mut out = vec![0; layout.data() as usize * BLOCK];
    let volume = blocks - PARTITION;
    // The partition table: one partition of type 0Ch, FAT32 with block addresses.
    let row = &mut out[446..462];
    row[1..8].copy_from_slice(&[0xFE, 0xFF, 0xFF, 0x0C, 0xFE, 0xFF, 0xFF]);
    put32(&mut row[8..], PARTITION);
    put32(&mut row[12..], volume);
    out[510..512].copy_from_slice(&[0x55, 0xAA]);

    let mut boot = [0; BLOCK];
    boot[..11].copy_from_slice(b"\xEB\x58\x90MSWIN4.1");
    put16(&mut boot[11..], BLOCK as u16);
    boot[13] = layout.per_cluster as u8;
    put16(&mut boot[14..], RESERVED as u16);
    boot[16] = FATS as u8;
    boot[21] = 0xF8;
    put16(&mut boot[24..], 63);
    put16(&mut boot[26..], 255);
    put32(&mut boot[28..], PARTITION);
    put32(&mut boot[32..], volume);
    put32(&mut boot[36..], layout.fat_sectors);
    put32(&mut boot[44..], ROOT);
    put16(&mut boot[48..], 1);
    put16(&mut boot[50..], 6);
    boot[64] = 0x80;
    boot[66] = 0x29;
    boot[67..90].copy_from_slice(b"EBRONO NAME    FAT32   ");
    boot[510..].copy_from_slice(&[0x55, 0xAA]);

    let mut info = [0; BLOCK];
    info[..4].copy_from_slice(b"RRaA");
    info[484..488].copy_from_slice(b"rrAa");
    put32(&mut info[488..], layout.clusters - used.next.len() as u32);
    put32(&mut info[492..], ROOT + used.next.len() as u32 - 1);
    info[510..].copy_from_slice(&[0x55, 0xAA]);
    // Each, and its spare copy.
    for (at, sector) in [(0, &boot), (1, &info), (6, &boot), (7, &info)] {
        let at = (PARTITION + at) as usize * BLOCK;
        out[at..at + BLOCK].copy_from_slice(sector);
    }

    let mut fat = Vec::with_capacity((used.next.len() + 2) * 4);
    for next in [0x0FFF_FFF8, END].iter().chain(&used.next) {
        fat.extend(next.to_le_bytes());
    }
    for copy in 0..FATS {
        let at = (PARTITION + RESERVED + copy * layout.fat_sectors) as usize * BLOCK;
        out[at..at + fat.len()].copy_from_slice(&fat);
    }
    out.append(&mut used.data);
    Ok(out)
}

/// Why a card's files do not read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unread {
    /// No FAT32 volume is on the card.
    NoVolume,
    /// The clusters of the file or folder at this path do not follow each other to its end.
    Broken(String),
    /// The file at this path is over [`MOST_FILE_BYTES`].
    Large(String),
}

impl fmt::Display for Unread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let shown = |path: &str| {
            if path.is_empty() {
                "the card's top folder".to_string()
            } else {
                format!("`{path}`")
            }
        };
        match self {
            Unread::NoVolume => f.write_str("the card holds no FAT32 file system"),
            Unread::Broken(path) => write!(
                f,
                "the file system is damaged at {}, as after a write that was cut off",
                shown(path)
            ),
            Unread::Large(path) => write!(
                f,
                "{} is over {} MB",
                shown(path),
                MOST_FILE_BYTES / 1024 / 1024
            ),
        }
    }
}

/// A file or a folder on a card. `path` is from its top folder, with `/` between names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    pub path: String,
    pub folder: bool,
    pub size: u32,
    first: u32,
}

/// The FAT32 volume on a card, whose blocks `read` gives.
pub struct Volume<R> {
    read: R,
    fat: u32,
    data: u32,
    per_cluster: u32,
    clusters: u32,
    root: u32,
}

fn get16(bytes: &[u8], at: usize) -> u32 {
    u32::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}

fn get32(bytes: &[u8], at: usize) -> u32 {
    get16(bytes, at) | get16(bytes, at + 2) << 16
}

impl<R: Fn(u32) -> Arc<[u8; BLOCK]>> Volume<R> {
    /// The volume of a card of `blocks` blocks: its first partition's, or one with no partition
    /// table around it.
    pub fn open(blocks: u32, read: R) -> Result<Volume<R>, Unread> {
        let first = read(0);
        let table = get32(&first[..], 446 + 8);
        for start in [0, table] {
            if start >= blocks || (start == 0 && !matches!(first[0], 0xEB | 0xE9)) {
                continue;
            }
            let boot = read(start);
            let per_cluster = u32::from(boot[13]);
            let (reserved, fats) = (get16(&boot[..], 14), u32::from(boot[16]));
            let (size, fat_sectors) = (get32(&boot[..], 32), get32(&boot[..], 36));
            let fat32 = boot[510..] == [0x55, 0xAA]
                && get16(&boot[..], 11) == BLOCK as u32
                && per_cluster.is_power_of_two()
                && fat_sectors != 0
                && get16(&boot[..], 22) == 0
                && size <= blocks - start;
            let before =
                (fats.checked_mul(fat_sectors)).and_then(|fats| fats.checked_add(reserved));
            if let (true, Some(before)) = (fat32, before)
                && before < size
            {
                return Ok(Volume {
                    read,
                    fat: start + reserved,
                    data: start + before,
                    per_cluster,
                    clusters: ((size - before) / per_cluster).min(fat_sectors.saturating_mul(128)),
                    root: get32(&boot[..], 44),
                });
            }
        }
        Err(Unread::NoVolume)
    }

    /// The cluster after `cluster` in its file, `Ok(None)` past the last, and `Err` where the
    /// table names none.
    fn next(&self, cluster: u32) -> Result<Option<u32>, ()> {
        let sector = (self.read)(self.fat + cluster / 128);
        let next = get32(&sector[..], cluster as usize % 128 * 4) & END;
        if next >= 0x0FFF_FFF8 {
            return Ok(None);
        }
        self.check(next).map(Some)
    }

    fn check(&self, cluster: u32) -> Result<u32, ()> {
        let known = (ROOT..self.clusters.saturating_add(ROOT)).contains(&cluster);
        if known { Ok(cluster) } else { Err(()) }
    }

    fn cluster(&self, cluster: u32, out: &mut Vec<u8>) {
        let first = self.data + (cluster - ROOT) * self.per_cluster;
        for block in first..first + self.per_cluster {
            out.extend(&(self.read)(block)[..]);
        }
    }

    /// The bytes of the file `found`.
    pub fn bytes(&self, found: &Found) -> Result<Vec<u8>, Unread> {
        if found.size > MOST_FILE_BYTES {
            return Err(Unread::Large(found.path.clone()));
        }
        let broken = |()| Unread::Broken(found.path.clone());
        let size = found.size as usize;
        let mut out = Vec::new();
        let mut at = Some(found.first);
        while out.len() < size {
            let cluster = self.check(at.unwrap_or(0)).map_err(broken)?;
            self.cluster(cluster, &mut out);
            at = if out.len() < size {
                self.next(cluster).map_err(broken)?
            } else {
                None
            };
        }
        out.truncate(size);
        Ok(out)
    }

    /// Every file and folder, each folder ahead of what it holds, in the order the card lists
    /// them.
    pub fn files(&self) -> Result<Vec<Found>, Unread> {
        let mut found = Vec::new();
        self.list(self.root, "", &mut vec![self.root], &mut found)?;
        Ok(found)
    }

    fn list(
        &self,
        first: u32,
        path: &str,
        around: &mut Vec<u32>,
        found: &mut Vec<Found>,
    ) -> Result<(), Unread> {
        let broken = |()| Unread::Broken(path.trim_end_matches('/').to_string());
        let mut rows = Vec::new();
        let mut at = Some(self.check(first).map_err(broken)?);
        while let Some(cluster) = at {
            self.cluster(cluster, &mut rows);
            // FAT takes 65536 entries in a folder, so a chain past them runs in a ring.
            if rows.len() > 65536 * ENTRY + self.per_cluster as usize * BLOCK {
                return Err(broken(()));
            }
            at = self.next(cluster).map_err(broken)?;
        }
        let mut long = Long::default();
        for row in rows.chunks_exact(ENTRY) {
            match row[0] {
                0 => break,
                0xE5 => {
                    long = Long::default();
                    continue;
                }
                _ => {}
            }
            if row[11] & 0x3F == LONG {
                long.take(row);
                continue;
            }
            let name = std::mem::take(&mut long).name(row);
            if row[11] & VOLUME != 0 || row[0] == b'.' {
                continue;
            }
            let at = format!("{path}{name}");
            if found.len() == MOST_ENTRIES {
                return Err(Unread::Broken(at));
            }
            let folder = row[11] & DIRECTORY != 0;
            let first = get16(row, 26) | get16(row, 20) << 16;
            found.push(Found {
                path: at.clone(),
                folder,
                size: if folder { 0 } else { get32(row, 28) },
                first,
            });
            if folder {
                if around.contains(&first) || around.len() == DEEPEST {
                    return Err(Unread::Broken(at));
                }
                around.push(first);
                self.list(first, &format!("{at}/"), around, found)?;
                around.pop();
            }
        }
        Ok(())
    }
}

/// The long name under way ahead of a short entry.
#[derive(Default)]
struct Long {
    units: Vec<u16>,
    sum: u8,
}

impl Long {
    /// Takes one of its entries. They come last first.
    fn take(&mut self, row: &[u8]) {
        if row[0] & 0x40 != 0 {
            self.units.clear();
            self.sum = row[13];
        }
        let mut units: Vec<u16> = LONG_UNITS.iter().map(|&at| get16(row, at) as u16).collect();
        units.append(&mut self.units);
        self.units = units;
    }

    /// The name of the short entry `row`: this one when it is of that entry, or else its own,
    /// with the case bits Windows NT added.
    fn name(self, row: &[u8]) -> String {
        let short: &[u8; 11] = row[..11].try_into().expect("a short name");
        if !self.units.is_empty() && self.sum == checksum(short) {
            let end = (self.units.iter().position(|&unit| unit == 0)).unwrap_or(self.units.len());
            return String::from_utf16_lossy(&self.units[..end]);
        }
        let part = |bytes: &[u8], lower: bool| -> String {
            (bytes.iter().enumerate())
                // The first byte E5h marks an erased entry, so FAT writes that character as 05h.
                .map(|(k, &byte)| if k == 0 && byte == 0x05 { 0xE5 } else { byte })
                .map(char::from)
                .map(|c| if lower { c.to_ascii_lowercase() } else { c })
                .collect::<String>()
                .trim_end()
                .to_string()
        };
        let base = part(&short[..8], row[12] & 0x08 != 0);
        let ext = part(&short[8..], row[12] & 0x10 != 0);
        if ext.is_empty() {
            base
        } else {
            format!("{base}.{ext}")
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD: u32 = 15160 * 1024;

    fn file(name: &str, bytes: &[u8]) -> Item {
        Item {
            name: name.into(),
            node: Node::File(bytes.to_vec()),
        }
    }

    fn folder(name: &str, items: Vec<Item>) -> Item {
        Item {
            name: name.into(),
            node: Node::Folder(items),
        }
    }

    fn block(image: &[u8], block: u32) -> Arc<[u8; BLOCK]> {
        let mut out = [0; BLOCK];
        let rest = image.get(block as usize * BLOCK..).unwrap_or(&[]);
        let held = rest.len().min(BLOCK);
        out[..held].copy_from_slice(&rest[..held]);
        Arc::new(out)
    }

    fn read_back(blocks: u32, image: &[u8]) -> Vec<(String, Option<Vec<u8>>)> {
        let volume = Volume::open(blocks, |at| block(image, at)).unwrap();
        let found = volume.files().unwrap();
        (found.iter())
            .map(|f| {
                (
                    f.path.clone(),
                    (!f.folder).then(|| volume.bytes(f).unwrap()),
                )
            })
            .collect()
    }

    #[test]
    fn what_goes_on_a_card_reads_back() {
        let big: Vec<u8> = (0..100_000u32).map(|k| (k % 251) as u8).collect();
        let items = [
            file("LOG.CSV", b"1,2\n"),
            file("log 2026.csv", b"long"),
            file("log 2027.csv", b"longer"),
            file("empty.txt", b""),
            folder(
                "web",
                vec![file("index.html", &big), folder("a", Vec::new())],
            ),
            file("a name of 26 letters, just", b"26"),
            file("Überprüfung.txt", "ü".as_bytes()),
            file(".hidden", b"dot"),
        ];
        for blocks in [LEAST_BLOCKS, CARD, 1 << 26] {
            let image = format(blocks, &items).unwrap();
            assert_eq!(image, format(blocks, &items).unwrap());
            let read = read_back(blocks, &image);
            let expected: Vec<(String, Option<Vec<u8>>)> = [
                ("LOG.CSV", Some(&b"1,2\n"[..])),
                ("log 2026.csv", Some(b"long")),
                ("log 2027.csv", Some(b"longer")),
                ("empty.txt", Some(b"")),
                ("web", None),
                ("web/index.html", Some(&big)),
                ("web/a", None),
                ("a name of 26 letters, just", Some(b"26")),
                ("Überprüfung.txt", Some("ü".as_bytes())),
                (".hidden", Some(b"dot")),
            ]
            .map(|(name, bytes)| (name.to_string(), bytes.map(<[u8]>::to_vec)))
            .to_vec();
            assert_eq!(read, expected, "{blocks}");
        }
        assert!(read_back(CARD, &format(CARD, &[]).unwrap()).is_empty());
    }

    #[test]
    fn a_name_that_is_no_short_one_gets_a_short_one_of_its_own() {
        let items = [
            file("log 2026.csv", b""),
            file("log.2027.csv", b""),
            file("LOG202~1.CSV", b""),
            file("log.csv", b""),
        ];
        let shorts: Vec<_> = (names(&items).iter())
            .map(|(short, _)| String::from_utf8(short.to_vec()).unwrap())
            .collect();
        assert_eq!(
            shorts,
            ["LOG202~2CSV", "LOG202~3CSV", "LOG202~1CSV", "LOG     CSV"]
        );
    }

    #[test]
    fn what_a_card_cannot_hold_is_refused() {
        let name = |name: &str| format(CARD, &[folder("a", vec![file(name, b"")])]).unwrap_err();
        for bad in ["a:b", "what?", "tab\t", "dot.", "space ", &"x".repeat(256)] {
            let Unfit::Name { path, .. } = name(bad) else {
                panic!("{bad}");
            };
            assert_eq!(path, format!("a/{bad}"));
        }
        let same = format(CARD, &[file("log.csv", b""), file("LOG.csv", b"")]).unwrap_err();
        let (path, other) = ("LOG.csv".to_string(), "log.csv".to_string());
        assert_eq!(same, Unfit::Same { path, other });
        let full = format(LEAST_BLOCKS, &[file("a", &vec![0; 34 << 20])]).unwrap_err();
        assert!(
            matches!(full, Unfit::Full { need, holds } if need > holds),
            "{full:?}"
        );
        assert_eq!(format(1024, &[]).unwrap_err(), Unfit::Small);
        assert_eq!(format(LEAST_BLOCKS - 1024, &[]).unwrap_err(), Unfit::Small);
    }

    /// A card a run was cut off on, or one a sketch wrote anything on, gives an error and ends.
    #[test]
    fn a_damaged_card_is_an_error() {
        let items = [folder("a", vec![file("b", &[1; 70_000])])];
        let good = format(CARD, &items).unwrap();
        let layout = Layout::of(CARD).unwrap();
        let fat = (PARTITION + RESERVED) as usize * BLOCK;
        let read = |image: &[u8]| -> Result<Vec<Vec<u8>>, Unread> {
            let volume = Volume::open(CARD, |at| block(image, at))?;
            let found = volume.files()?;
            (found.iter().filter(|f| !f.folder))
                .map(|f| volume.bytes(f))
                .collect()
        };
        assert_eq!(read(&good).unwrap()[0].len(), 70_000);
        assert_eq!(read(&[]), Err(Unread::NoVolume));
        let mut damaged = |cluster: usize, next: u32| {
            let mut image = good.clone();
            put32(&mut image[fat + cluster * 4..], next);
            read(&image)
        };
        // The folder `a` is cluster 3 and the file starts at 4. A ring in a folder, a file that
        // stops short and a cluster past the last one.
        assert_eq!(damaged(3, 3), Err(Unread::Broken("a".into())));
        assert_eq!(damaged(4, END), Err(Unread::Broken("a/b".into())));
        assert_eq!(
            damaged(4, layout.clusters + 2),
            Err(Unread::Broken("a/b".into()))
        );
        // `a` lists itself.
        let mut image = good.clone();
        let row = layout.data() as usize * BLOCK + layout.cluster_bytes() + 2 * ENTRY;
        let short = *b"A          ";
        image[row..row + ENTRY].copy_from_slice(&entry(&short, DIRECTORY, 3, 0));
        assert_eq!(read(&image), Err(Unread::Broken("a/A".into())));
    }
}
