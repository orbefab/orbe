//! How parts may be built from other parts. A part from someone's registry can place itself,
//! nest without end, or place a part that places two, each placing two, until one part holds
//! millions. Every walk over parts, from a card's ratings to the folders `orbe add` writes,
//! takes as many steps as the parts it passes, so the parts are checked here first.

use std::collections::BTreeMap;

/// The most levels of parts inside a part. The catalog nests three, a board's module's chip.
pub const DEEPEST: usize = 16;

/// The most parts one part holds at any depth, each counted once per place it is used. The
/// largest catalog part holds about fifty.
pub const MOST_INSIDE: usize = 1_000;

/// Why the parts reached from `roots` do not nest as parts may: one reaches itself, one holds
/// parts more than [`DEEPEST`] levels down, or one holds more than [`MOST_INSIDE`] parts.
/// `children` lists the parts one holds, once per place it is used. `name` names one in a
/// message. Each part is walked once, however many parts use it.
pub fn nesting_problem<K: Ord + Clone>(
    roots: impl IntoIterator<Item = K>,
    children: impl Fn(&K) -> Vec<K>,
    name: impl Fn(&K) -> String,
) -> Result<(), String> {
    nesting_problem_at(roots, children, name).map_err(|(_, problem)| problem)
}

/// [`nesting_problem`], with the root whose walk found the problem.
pub(crate) fn nesting_problem_at<K: Ord + Clone>(
    roots: impl IntoIterator<Item = K>,
    children: impl Fn(&K) -> Vec<K>,
    name: impl Fn(&K) -> String,
) -> Result<(), (K, String)> {
    let mut walk = Walk {
        children: &children,
        name: &name,
        held: BTreeMap::new(),
        stack: Vec::new(),
    };
    for root in roots {
        walk.inside(&root).map_err(|problem| (root, problem))?;
    }
    Ok(())
}

struct Walk<'a, K> {
    children: &'a dyn Fn(&K) -> Vec<K>,
    name: &'a dyn Fn(&K) -> String,
    /// Each part walked so far: the parts it holds and how many levels down they go.
    held: BTreeMap<K, (usize, usize)>,
    /// The parts the walk is inside now, outermost first.
    stack: Vec<K>,
}

impl<K: Ord + Clone> Walk<'_, K> {
    fn inside(&mut self, part: &K) -> Result<(usize, usize), String> {
        if let Some(&held) = self.held.get(part) {
            return Ok(held);
        }
        if let Some(at) = self.stack.iter().position(|outer| outer == part) {
            let chain: Vec<String> = self.stack[at..]
                .iter()
                .chain([part])
                .map(|key| format!("`{}`", (self.name)(key)))
                .collect();
            return Err(format!(
                "{} is built from itself: {}",
                chain[0],
                chain.join(" places ")
            ));
        }
        if self.stack.len() > DEEPEST {
            return Err(too_deep(&(self.name)(&self.stack[0])));
        }
        self.stack.push(part.clone());
        let mut count = 0usize;
        let mut levels = 0usize;
        for child in (self.children)(part) {
            let (inner, inner_levels) = self.inside(&child)?;
            count = count.saturating_add(inner).saturating_add(1);
            levels = levels.max(inner_levels + 1);
        }
        self.stack.pop();
        if levels > DEEPEST {
            let outer = self.stack.first().unwrap_or(part);
            return Err(too_deep(&(self.name)(outer)));
        }
        if count > MOST_INSIDE {
            return Err(format!(
                "`{}` holds {count} parts at any depth, and a part holds at most {MOST_INSIDE}",
                (self.name)(part)
            ));
        }
        self.held.insert(part.clone(), (count, levels));
        Ok((count, levels))
    }
}

/// Why `outer` does not nest as a part may: it holds more than [`MOST_INSIDE`] parts, found
/// before they were all counted.
pub fn too_many(outer: &str) -> String {
    format!(
        "`{outer}` holds more than {MOST_INSIDE} parts at any depth, and a part holds at most {MOST_INSIDE}"
    )
}

/// Why `outer` does not nest as a part may: its parts go more than [`DEEPEST`] levels down.
/// A walk that goes down one level at a time stops there with this.
pub fn too_deep(outer: &str) -> String {
    format!(
        "`{outer}` holds parts more than {DEEPEST} levels down, and a part nests at most {DEEPEST}"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(edges: &[(&str, &[&str])]) -> Result<(), String> {
        let map: BTreeMap<&str, Vec<&str>> = edges
            .iter()
            .map(|(id, kids)| (*id, kids.to_vec()))
            .collect();
        nesting_problem(
            map.keys().copied(),
            |id| map.get(id).cloned().unwrap_or_default(),
            |id| id.to_string(),
        )
    }

    #[test]
    fn a_part_that_reaches_itself_names_the_loop() {
        assert_eq!(
            problem(&[("aa", &["aa"])]).unwrap_err(),
            "`aa` is built from itself: `aa` places `aa`"
        );
        assert_eq!(
            problem(&[("aa", &["bb"]), ("bb", &["cc"]), ("cc", &["aa"])]).unwrap_err(),
            "`aa` is built from itself: `aa` places `bb` places `cc` places `aa`"
        );
    }

    #[expect(clippy::disallowed_methods, reason = "the clock is the measurement")]
    #[test]
    fn shared_parts_are_walked_once_and_counted_per_place() {
        // p0 places two p1, each placing two p2, and so on: 2^20 parts at any depth.
        let names: Vec<String> = (0..=20).map(|i| format!("p{i}")).collect();
        let started = std::time::Instant::now();
        let found = nesting_problem(
            [0usize],
            |&i| {
                if i < 20 {
                    vec![i + 1, i + 1]
                } else {
                    Vec::new()
                }
            },
            |&i| names[i].clone(),
        );
        assert!(started.elapsed().as_secs() < 1);
        assert_eq!(
            found.unwrap_err(),
            "`p0` holds parts more than 16 levels down, and a part nests at most 16"
        );
        let found = nesting_problem(
            [0usize],
            |&i| {
                if i < 9 {
                    vec![i + 1, i + 1]
                } else {
                    Vec::new()
                }
            },
            |&i| names[i].clone(),
        );
        assert_eq!(
            found.unwrap_err(),
            "`p0` holds 1022 parts at any depth, and a part holds at most 1000"
        );
        let found = nesting_problem(
            [0usize],
            |&i| {
                if i < 8 {
                    vec![i + 1, i + 1]
                } else {
                    Vec::new()
                }
            },
            |&i| names[i].clone(),
        );
        assert_eq!(found, Ok(()));
    }

    #[test]
    fn a_chain_deeper_than_the_limit_stops_at_it() {
        let found = nesting_problem(
            [0usize],
            |&i| if i < 100_000 { vec![i + 1] } else { Vec::new() },
            |&i| format!("p{i}"),
        );
        assert_eq!(
            found.unwrap_err(),
            "`p0` holds parts more than 16 levels down, and a part nests at most 16"
        );
        let found = nesting_problem(
            [0usize],
            |&i| if i < 16 { vec![i + 1] } else { Vec::new() },
            |&i| format!("p{i}"),
        );
        assert_eq!(found, Ok(()));
    }
}
