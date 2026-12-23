//! Investigation 4's name rule, and "did you mean".

/// Words the engine's ref grammar uses after a dot, and `net`, which it reserves as a part name.
const RESERVED: &[&str] = &[
    "i", "v", "p", "ib", "ic", "id", "iin", "iout", "rpm", "pin", "logic", "usart", "net",
];

/// The words a session gives a meaning of its own on any part, such as `@left.serial` for what
/// a board prints. The session reads each by its name here, so a word it reads is a word no part
/// takes.
pub mod word {
    /// What a part's serial ports sent, `@left.serial`.
    pub const SERIAL: &str = "serial";
    /// The scene's network, `network.http.count`.
    pub const NETWORK: &str = "network";
    /// A quantity around the scene, `@world.light`.
    pub const WORLD: &str = "world";
    /// A board's Wi-Fi link, `@board.wifi`.
    pub const WIFI: &str = "wifi";
    /// Kept for a board's Bluetooth link.
    pub const BLUETOOTH: &str = "bluetooth";
    /// The digit a display shows, `@disp.digit`, from the reading a part file gives that name.
    pub const DIGIT: &str = "digit";
}

/// Every word in [`word`]. No part, no part or engine part inside one, no pin and no param takes
/// one. A reading takes `digit` alone, which is how a part states it.
pub const SESSION_WORDS: &[&str] = &[
    word::SERIAL,
    word::NETWORK,
    word::WORLD,
    word::WIFI,
    word::BLUETOOTH,
    word::DIGIT,
];

/// Keys an instance or a part file uses, or keeps for later, so no param takes one.
pub(crate) const PARAM_RESERVED: &[&str] = &["label", "note", "name", "id", "mount", "orbe"];

/// A pin name or label may start with a digit, such as `5V`, because a ref segment is not an
/// engine name. A pin may also be `+` or `-`, as a buzzer's sheet marks its pins. Every other
/// name starts with a letter. A name a ref reaches through a part leaves [`SESSION_WORDS`]
/// alone.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameKind {
    /// A name no ref reaches through a part, such as a net's or a mount's.
    Apart,
    /// A part, an engine part or a param.
    Below,
    Pin,
    Reading,
}

/// Why `name` breaks the rule, or `None` when it keeps it.
pub(crate) fn problem(name: &str, kind: NameKind) -> Option<String> {
    let Some(first) = name.chars().next() else {
        return Some("is empty".into());
    };
    if kind == NameKind::Pin && matches!(name, "+" | "-") {
        return None;
    }
    if kind != NameKind::Pin && !first.is_ascii_alphabetic() {
        return Some("does not start with a letter".into());
    }
    if !first.is_ascii_alphanumeric() {
        return Some("does not start with a letter or digit".into());
    }
    if let Some(bad) = name
        .chars()
        .find(|c| !c.is_ascii_alphanumeric() && *c != '_')
    {
        return Some(format!(
            "contains `{bad}`; names take letters, digits and `_`"
        ));
    }
    if name.contains("__") {
        return Some("contains `__`, which joins flat engine names".into());
    }
    if name.ends_with('_') {
        return Some("ends in `_`".into());
    }
    if RESERVED.contains(&name) {
        return Some(format!(
            "is reserved, because a ref such as `@led1.{name}` uses it"
        ));
    }
    let kept = match kind {
        NameKind::Apart => false,
        NameKind::Below | NameKind::Pin => SESSION_WORDS.contains(&name),
        NameKind::Reading => SESSION_WORDS.contains(&name) && name != word::DIGIT,
    };
    if kept {
        return Some(format!(
            "is reserved, because `{name}` is a word of its own in a test"
        ));
    }
    None
}

/// The candidate closest to `word`, when one is close enough to be a likely typo.
pub(crate) fn closest<'a>(
    word: &str,
    candidates: impl IntoIterator<Item = &'a str>,
) -> Option<&'a str> {
    candidates
        .into_iter()
        .map(|c| (strsim::jaro_winkler(word, c), c))
        .filter(|(score, _)| *score >= 0.8)
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, c)| c)
}

/// What to write instead of `name`, for the reason `problem` gave.
pub(crate) fn hint(name: &str, reason: &str) -> String {
    if reason.contains("__") {
        "use a single underscore, because `__` joins flat names".into()
    } else if reason.contains("reserved") {
        format!("write another name, such as `{name}1`")
    } else if reason.starts_with("contains `") {
        "use letters, digits and underscores".into()
    } else if reason.contains("empty") {
        "give it a name".into()
    } else if reason.contains("start") {
        "start the name with a letter".into()
    } else if reason.contains("ends in") {
        "drop the trailing underscore".into()
    } else {
        "rename it to fit the name rule".into()
    }
}

/// "a", "a and b", or "a, b and c".
pub(crate) fn and_list(names: &[&str]) -> String {
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.join(""),
    }
}

/// "did you mean `x`? " when one is close, else "".
pub fn did_you_mean<'a>(
    word: &str,
    candidates: impl IntoIterator<Item = &'a str>,
    prefix: &str,
) -> String {
    closest(word, candidates)
        .map(|c| format!("did you mean `{prefix}{c}`? "))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::and_list;

    #[test]
    fn and_list_joins_like_a_sentence() {
        assert_eq!(and_list(&[]), "");
        assert_eq!(and_list(&["a"]), "a");
        assert_eq!(and_list(&["a", "b"]), "a and b");
        assert_eq!(and_list(&["a", "b", "c"]), "a, b and c");
    }
}
