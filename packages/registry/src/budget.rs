//! What one command may hold or write of a registry's parts. A registry can list one file at
//! many paths, nest a part's copies inside every part that uses it, or list thousands of
//! empty files, so a few small records could fill the memory, the disk or its inodes. Every
//! command that lays parts out, `orbe add` writing them and `orbe part` placing one in a scene
//! it reads, counts the layout here before it makes any of it.

use std::collections::{BTreeMap, BTreeSet};

/// The most bytes one command fetches or reads from the cache, the most its folders hold path
/// by path, and the most one layout of parts holds, counted once per copy. The largest catalog
/// install, the Block `devkitc-wifi-mqtt-relay`, writes 3.5 MB, so this leaves room for Blocks
/// about seventy times larger.
pub const MOST_BYTES: u64 = 256 * 1024 * 1024;

/// The most files and folders one command's folders hold path by path, and one layout of parts
/// holds, counted once per copy. The largest catalog install, `devkitc-wifi-mqtt-relay`, writes
/// 110 files in 36 folders, so this is about seventy times that, the room [`MOST_BYTES`] gives.
pub const MOST_FILES: u64 = 10_000;

/// Bytes, and files and folders.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    pub files: u64,
}

impl Size {
    /// One folder holding files of these paths and sizes: the folder, each file, and each
    /// folder a path names.
    pub fn of_folder<'a>(files: impl IntoIterator<Item = (&'a str, u64)>) -> Size {
        let mut size = Size { bytes: 0, files: 1 };
        let mut folders = BTreeSet::new();
        for (path, bytes) in files {
            size.bytes = size.bytes.saturating_add(bytes);
            size.files = size.files.saturating_add(1);
            for (at, _) in path.match_indices('/') {
                folders.insert(&path[..at]);
            }
        }
        size.files = size.files.saturating_add(folders.len() as u64);
        size
    }

    pub fn plus(self, other: Size) -> Size {
        Size {
            bytes: self.bytes.saturating_add(other.bytes),
            files: self.files.saturating_add(other.files),
        }
    }

    /// Why this is more than one command may hold, ending in what it would do, such as
    /// "this install would write": `None` when it fits.
    pub fn problem(&self, doing: &str) -> Option<String> {
        if self.bytes > MOST_BYTES {
            return Some(format!(
                "{doing} {} bytes, and one command lays out at most {} MiB",
                self.bytes,
                MOST_BYTES / 1024 / 1024
            ));
        }
        if self.files > MOST_FILES {
            return Some(format!(
                "{doing} {} files and folders, and one command lays out at most {MOST_FILES}",
                self.files
            ));
        }
        None
    }
}

/// The size of each of `roots` laid out as an install lays it out: its own folder, `own`, with
/// a copy of each part `nested` names inside it, in its `parts/` folder, counted once per copy.
/// Each part is sized once, however many parts nest it. A part that nests itself, or one more
/// than [`orbe_scene::DEEPEST`] levels down, adds nothing, since the walk that refuses those
/// runs too.
pub fn laid_out<K: Ord + Clone>(
    roots: impl IntoIterator<Item = K>,
    own: impl Fn(&K) -> Size,
    nested: impl Fn(&K) -> Vec<K>,
) -> Size {
    fn size<K: Ord + Clone>(
        part: &K,
        own: &dyn Fn(&K) -> Size,
        nested: &dyn Fn(&K) -> Vec<K>,
        sizes: &mut BTreeMap<K, Size>,
        stack: &mut Vec<K>,
    ) -> Size {
        if let Some(&size) = sizes.get(part) {
            return size;
        }
        if stack.contains(part) || stack.len() > orbe_scene::DEEPEST {
            return Size::default();
        }
        stack.push(part.clone());
        let children = nested(part);
        let mut total = own(part);
        if !children.is_empty() {
            // The `parts/` folder the copies are in.
            total = total.plus(Size { bytes: 0, files: 1 });
        }
        for child in &children {
            total = total.plus(size(child, own, nested, sizes, stack));
        }
        stack.pop();
        sizes.insert(part.clone(), total);
        total
    }
    let mut sizes = BTreeMap::new();
    roots.into_iter().fold(Size::default(), |sum, root| {
        sum.plus(size(&root, &own, &nested, &mut sizes, &mut Vec::new()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_counts_its_files_and_the_folders_they_name() {
        let size = Size::of_folder([("part.jsonc", 10), ("a/b/c.txt", 5), ("a/d.txt", 1)]);
        assert_eq!(
            size,
            Size {
                bytes: 16,
                files: 6
            }
        );
    }

    #[test]
    fn a_part_nested_many_times_is_counted_once_per_copy() {
        // top nests 100 middles, and each nests the one leaf of 3 MiB.
        let leaf = Size::of_folder([("big.txt", 3 << 20)]);
        let size = laid_out(
            [0usize],
            |&part| {
                if part == 101 {
                    leaf
                } else {
                    Size::of_folder([("part.jsonc", 1)])
                }
            },
            |&part| match part {
                0 => (1..=100).collect(),
                101 => Vec::new(),
                _ => vec![101],
            },
        );
        assert_eq!(size.bytes, 100 * (3 << 20) + 101);
        assert!(size.problem("this would write").is_some());
    }
}
