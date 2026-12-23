//! Text a command prints, which knows where its warnings and errors are.

use std::fmt;
use std::ops::Range;

use orbe_engine::diagnostic::Group;
use serde::{Deserialize, Serialize};

/// Text that knows which of it is a warning or an error, so whatever cuts a long one can keep
/// them all. The code that writes a finding makes its text with [`Text::finding`]. All else in
/// it is plain, whatever words it holds, so text a sketch sends never passes for a warning.
///
/// It has no `Display`, and neither has a finding, since a `String` they were formatted into
/// would not say where they are.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Text {
    text: String,
    /// In order, and none inside another.
    found: Vec<Found>,
}

/// A warning or an error in a [`Text`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    /// The bytes of the text it is.
    pub at: Range<usize>,
    pub rank: Rank,
    /// It in few words, its code and the part or pin it names, for where the whole has no room.
    pub brief: String,
    /// How many findings it says. A warning on several copies of a part is one text.
    pub count: usize,
}

/// How much a finding matters, the most first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Rank {
    Error,
    /// A build problem, which fails a test.
    Problem,
    /// A reading outside the part's guarantee, to check on the bench.
    Margin,
    /// Something orbe does not check.
    Limit,
    Lint,
    /// A warning the scene or a part accepts, or a test expects.
    Accepted,
}

impl Rank {
    /// The rank of a finding nothing accepts, by its severity and its code's group.
    pub fn of(severity: &str, group: Option<Group>) -> Rank {
        match group {
            _ if severity == "error" => Rank::Error,
            Some(Group::Margin) => Rank::Margin,
            Some(Group::OrbeLimit) => Rank::Limit,
            Some(Group::Lint) => Rank::Lint,
            _ => Rank::Problem,
        }
    }
}

impl Text {
    /// `text`, all of it one warning or error, which `brief` says in few words.
    pub fn finding(rank: Rank, brief: impl Into<String>, text: impl Into<String>) -> Text {
        let text = text.into();
        let found = Found {
            at: 0..text.len(),
            rank,
            brief: brief.into(),
            count: 1,
        };
        Text {
            text,
            found: vec![found],
        }
    }

    /// This finding as one text that says `count` of them.
    pub fn said(mut self, count: usize) -> Text {
        if let [found] = self.found.as_mut_slice() {
            found.count = count;
        }
        self
    }

    /// The text alone, for a reader that takes all of it.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// The warnings and errors in it, in order.
    pub fn found(&self) -> &[Found] {
        &self.found
    }

    pub fn push_str(&mut self, plain: &str) {
        self.text.push_str(plain);
    }

    pub fn push(&mut self, more: &Text) {
        let start = self.text.len();
        self.text.push_str(&more.text);
        self.found.extend(more.found.iter().map(|found| Found {
            at: start + found.at.start..start + found.at.end,
            ..found.clone()
        }));
    }

    /// Puts `plain` in at byte `at`, which is in no finding.
    pub fn insert_str(&mut self, at: usize, plain: &str) {
        self.text.insert_str(at, plain);
        for found in self.found.iter_mut().filter(|found| found.at.start >= at) {
            found.at = found.at.start + plain.len()..found.at.end + plain.len();
        }
    }

    /// Drops all of it past its first `len` bytes.
    pub fn truncate(&mut self, len: usize) {
        self.text.truncate(len);
        self.found.retain(|found| found.at.start < len);
        if let Some(last) = self.found.last_mut() {
            last.at.end = last.at.end.min(len);
        }
    }

    /// It with `change` made to each stretch of plain text and to each finding.
    pub fn map(&self, change: impl Fn(&str) -> String) -> Text {
        let mut out = Text::default();
        let mut end = 0;
        for found in &self.found {
            out.push_str(&change(&self.text[end..found.at.start]));
            let start = out.text.len();
            out.push_str(&change(&self.text[found.at.clone()]));
            out.found.push(Found {
                at: start..out.text.len(),
                brief: change(&found.brief),
                ..*found
            });
            end = found.at.end;
        }
        out.push_str(&change(&self.text[end..]));
        out
    }
}

impl From<String> for Text {
    fn from(text: String) -> Text {
        Text {
            text,
            found: Vec::new(),
        }
    }
}

impl fmt::Write for Text {
    fn write_str(&mut self, plain: &str) -> fmt::Result {
        self.push_str(plain);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{Rank, Text};

    fn text() -> Text {
        let mut text = Text::from("serial \"warning[fake]\"\n".to_string());
        text.push(&Text::finding(Rank::Margin, "one", "warning[a] one\n  fix"));
        text.push_str("\nled on\n");
        text.push(&Text::finding(Rank::Error, "two", "error[b]: two"));
        text
    }

    fn said(text: &Text) -> Vec<&str> {
        let found = text.found().iter();
        found.map(|f| &text.as_str()[f.at.clone()]).collect()
    }

    #[test]
    fn only_a_finding_is_one_and_it_stays_one_through_each_change() {
        let mut text = text();
        assert_eq!(said(&text), ["warning[a] one\n  fix", "error[b]: two"]);
        text.insert_str(0, "head\n");
        assert_eq!(said(&text), ["warning[a] one\n  fix", "error[b]: two"]);
        let deeper = text.map(|part| part.replace('\n', "\n  "));
        assert_eq!(said(&deeper), ["warning[a] one\n    fix", "error[b]: two"]);
        text.truncate(text.as_str().find("\n  fix").unwrap());
        assert_eq!(said(&text), ["warning[a] one"]);
    }
}
