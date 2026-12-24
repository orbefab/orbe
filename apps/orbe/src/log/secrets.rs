//! What the log hides: every text of a project that may be a Wi-Fi password.
//!
//! A sketch may give its password any name, so the rule does not rest on names. In a project
//! with a Wi-Fi board, every string of its sources that is as long as a password may be is
//! taken for one, unless its place shows that it is not: an argument of a call that prints,
//! draws or names a topic, an address with its scheme, or a text the scene itself shows. The
//! lists here name only what is safe to show, so a name they miss hides more, not less.
//!
//! In every project, the scene's own password goes, and so does what a name such as `password`
//! or `WIFI_PSK` is given, in a file, in an argument or in an answer.

use std::collections::BTreeSet;

/// What takes a password's place.
pub(super) const HIDDEN: &str = "[hidden]";

/// The least and the most bytes a WPA2 passphrase or key takes.
const LENGTH: std::ops::RangeInclusive<usize> = 8..=64;

/// The password of orbe's own Blocks and its Wi-Fi skill. It is no secret, and it is a word of
/// half the part names, so it goes only where it stands in quotes.
const SAMPLE: &str = "breadboard";

/// What names a Wi-Fi board or its use, in a file's text or in the path of a part's folder.
const RADIO: [&str; 7] = ["esp32", "esp8266", "wifi", "wi-fi", "wlan", "ssid", "wpa"];

/// What names C, C++ and Arduino sources, whose strings have a place in the code.
const CODE: [&str; 17] = [
    "ino", "pde", "c", "cc", "cpp", "cxx", "c++", "h", "hh", "hpp", "hxx", "h++", "inc", "inl",
    "ipp", "tpp", "s",
];

/// The passwords known so far.
#[derive(Clone, Debug, Default)]
pub(super) struct Secrets {
    /// Each hides wherever it stands.
    anywhere: BTreeSet<String>,
    /// Too short for Wi-Fi, or a plain word. Each hides where it stands in quotes.
    quoted: BTreeSet<String>,
}

impl Secrets {
    /// Those of a project's `files`, by name with what each holds.
    pub(super) fn of(files: &[(String, Vec<u8>)]) -> Secrets {
        let mut secrets = Secrets::default();
        let texts: Vec<(&str, std::borrow::Cow<str>)> = (files.iter())
            .map(|(name, bytes)| (name.as_str(), String::from_utf8_lossy(bytes)))
            .collect();
        let own = |name: &str| !name.starts_with("parts/");
        let radio = texts.iter().any(|(name, text)| {
            let has = |text: &str| {
                let text = text.to_ascii_lowercase();
                RADIO.iter().any(|word| text.contains(word))
            };
            has(name) || (own(name) && has(text))
        });
        let (mut shown, mut found) = (BTreeSet::new(), BTreeSet::new());
        for (name, text) in &texts {
            if !own(name) {
                continue;
            }
            let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
            let code = CODE.contains(&kind.to_ascii_lowercase().as_str());
            secrets.named(text, !code);
            secrets.access_points(text);
            if kind == "jsonc" {
                let mut from = 0;
                let mut comment = false;
                for (at, value) in strings(text) {
                    let between = &text[from..at];
                    comment &= !between.contains('\n');
                    comment |=
                        (between.rsplit('\n').next()).is_some_and(|line| line.contains("//"));
                    from = at + value.len() + 2;
                    if comment && may_be(value) {
                        found.insert(value.to_string());
                    } else if !comment {
                        shown.insert(unescaped(value));
                    }
                }
            }
        }
        if radio {
            for (name, text) in &texts {
                let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
                if !own(name) || ["jsonc", "test", "screen", "json", "csv"].contains(&kind) {
                    continue;
                }
                if CODE.contains(&kind.to_ascii_lowercase().as_str()) {
                    in_code(text, &mut found);
                } else {
                    in_settings(text, &mut found);
                }
            }
            for text in found {
                if !shown.contains(&unescaped(&text)) {
                    secrets.add(&text);
                }
            }
        }
        secrets
    }

    /// Adds those `text`, an answer or an argument, tells by a name.
    pub(super) fn learn(&mut self, text: &str) {
        self.named(text, true);
        self.access_points(text);
    }

    /// Adds the word after one that ends in a password's name, as in
    /// `set network.aps.home.password secret`.
    pub(super) fn learn_words(&mut self, words: &[String]) {
        for pair in words.windows(2) {
            let last = pair[0].rsplit(['.', '-']).next().unwrap_or_default();
            if names_password(last) {
                self.add(&pair[1]);
            }
        }
        words.iter().for_each(|word| self.learn(word));
    }

    pub(super) fn join(&mut self, other: Secrets) {
        self.anywhere.extend(other.anywhere);
        self.quoted.extend(other.quoted);
    }

    /// Adds `text`, as a file writes it between its quotes, and what it stands for.
    fn add(&mut self, text: &str) {
        for text in [text.to_string(), unescaped(text)] {
            if text.is_empty() || text == HIDDEN || text.contains(['\n', '\r']) {
                continue;
            }
            if text.len() < *LENGTH.start() || text == SAMPLE {
                self.quoted.insert(text);
            } else {
                self.anywhere.insert(text);
            }
        }
    }

    /// Adds what each password's name in `text` is given, as in `WIFI_PASS = "secret"` or
    /// `"password": "secret"`. `bare` says a value may stand without quotes.
    fn named(&mut self, text: &str, bare: bool) {
        let part = |c: char| c.is_alphanumeric() || c == '_';
        let mut at = 0;
        for word in text.split_inclusive(|c: char| !part(c)) {
            let start = at;
            at += word.len();
            let name = word.trim_end_matches(|c: char| !part(c));
            if !names_password(name) {
                continue;
            }
            let after = &text[start + name.len()..];
            let after = after.split('\n').next().unwrap_or("");
            let before = text[..start].rsplit('\n').next().unwrap_or("");
            // `"password"` closes its own quote. In `"password: secret"` the next one ends both.
            let closed = after.trim_start_matches('\\').strip_prefix(['"', '\'']);
            let inside = closed.is_none() && before.matches('"').count() % 2 == 1;
            let mut rest = closed.unwrap_or(after).trim_start();
            // `pass[]` and `pass[32]`.
            if let Some((_, past)) = rest.strip_prefix('[').and_then(|rest| rest.split_once(']')) {
                rest = past.trim_start();
            }
            let given = rest.trim_start_matches([':', '=']).trim_start();
            let sign = rest.starts_with([':', '=']);
            let open = given.trim_start_matches('\\');
            let slashes = &given[..given.len() - open.len()];
            if let Some(quote) = open.chars().next().filter(|c| ['"', '\''].contains(c)) {
                let ends =
                    |(at, _): &(usize, &str)| !slashes.is_empty() || !escaped_at(&open[1..], *at);
                let end = format!("{slashes}{quote}");
                let end = open[1..].match_indices(&end).find(ends);
                // `to pass '--json' as a value` gives nothing.
                let gives = sign || before.contains("define");
                if let Some((end, _)) = end.filter(|_| gives && !inside) {
                    self.add(&open[1..=end]);
                }
            } else if sign && bare {
                let end = given.find(|c: char| c.is_whitespace() || "\"',;}\\".contains(c));
                let value = &given[..end.unwrap_or(given.len())];
                if LENGTH.contains(&value.len()) {
                    self.add(value);
                }
            }
        }
    }

    /// Adds every string below each `"aps"` but an `ssid`, whatever its key is, so a password
    /// under a key orbe refuses goes too.
    fn access_points(&mut self, text: &str) {
        for below in text.split("\"aps\"").skip(1) {
            let (mut depth, mut from) = (0_i32, 0);
            let mut key = "";
            for (at, value) in strings(below) {
                let between = &below[from..at];
                depth += count(between, '{') - count(between, '}');
                if from > 0 && depth <= 0 {
                    break;
                }
                from = at + value.len() + 2;
                if below[from..].trim_start().starts_with(':') {
                    key = value;
                } else if key != "ssid" {
                    self.add(value);
                }
            }
        }
    }

    /// `text` with each password hidden, as it stands and as JSON or a web address writes it.
    pub(super) fn hide(&self, text: &str) -> String {
        let mut forms = BTreeSet::new();
        for secret in &self.anywhere {
            forms.insert(secret.clone());
            let json = escaped(secret);
            forms.insert(escaped(&json));
            forms.insert(json);
            for space in ["%20", "+"] {
                let web = web(secret, space);
                forms.insert(web.replace('%', "%25"));
                forms.insert(web.to_ascii_lowercase());
                forms.insert(web);
            }
        }
        for secret in &self.quoted {
            for text in [secret.clone(), escaped(secret)] {
                for quote in ["\"", "'", "\\\"", "`"] {
                    forms.insert(format!("{quote}{text}{quote}"));
                }
            }
        }
        // The longest first, since one may hold another.
        let mut forms: Vec<String> = forms.into_iter().collect();
        forms.sort_by_key(|form| std::cmp::Reverse(form.len()));
        let mut out = text.to_string();
        for form in forms {
            if out.contains(&form) {
                let quote = ["\\\"", "\"", "'", "`"]
                    .iter()
                    .find(|quote| form.starts_with(**quote) && !self.anywhere.contains(&form));
                let quote = quote.copied().unwrap_or_default();
                out = out.replace(&form, &format!("{quote}{HIDDEN}{quote}"));
            }
        }
        out
    }
}

fn count(text: &str, c: char) -> i32 {
    i32::try_from(text.matches(c).count()).unwrap_or(i32::MAX)
}

/// Whether the character at `at` stands after an odd number of backslashes.
fn escaped_at(text: &str, at: usize) -> bool {
    let before = &text[..at];
    (before.len() - before.trim_end_matches('\\').len()) % 2 == 1
}

/// Whether `name`, such as `WIFI_PASS`, `wifiPassword` or `psk`, is a password's.
fn names_password(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ["password", "passwd", "passphrase", "passwort", "secret"]
        .iter()
        .any(|word| lower.contains(word))
        || ["pass", "psk", "pwd", "wpa"]
            .iter()
            .any(|word| lower.ends_with(word) || lower.split('_').any(|part| part == *word))
}

/// `text` as JSON writes it between quotes.
fn escaped(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

/// `text` as a web address or a form writes it.
fn web(text: &str, space: &str) -> String {
    (text.bytes())
        .map(|byte| match byte {
            b' ' => space.to_string(),
            byte if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) => {
                char::from(byte).to_string()
            }
            byte => format!("%{byte:02X}"),
        })
        .collect()
}

/// What a C or JSON string `text` stands for, with the escapes a password may need.
fn unescaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(digits @ ('x' | 'u')) => {
                let most = if digits == 'u' { 4 } else { 2 };
                let hex: String = (chars.clone())
                    .take(most)
                    .take_while(char::is_ascii_hexdigit)
                    .collect();
                for _ in hex.chars() {
                    chars.next();
                }
                out.extend(u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32));
            }
            Some(c @ '0'..='7') => {
                let mut code = c.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    let Some(digit) = chars.clone().next().and_then(|c| c.to_digit(8)) else {
                        break;
                    };
                    code = code * 8 + digit;
                    chars.next();
                }
                out.extend(char::from_u32(code));
            }
            Some(c) => out.push(c),
            None => out.push('\\'),
        }
    }
    out
}

/// Each string in double quotes on one line of `text`, by the place of its first quote.
fn strings(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut from = 0;
    std::iter::from_fn(move || {
        loop {
            let open = from + text[from..].find('"')?;
            let end = string_end(text, open + 1);
            match end {
                Some(end) => {
                    from = end + 1;
                    return Some((open, &text[open + 1..end]));
                }
                None => from = open + 1,
            }
        }
    })
}

/// Where the string that begins at `from` ends, `None` when its line ends first.
fn string_end(text: &str, from: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut at = from;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => return Some(at),
            b'\n' => return None,
            // A backslash at the end of a line carries a C string on to the next.
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
    None
}

/// Whether `text` may be a password by itself: as long as one, no address with its scheme, and
/// no line drawn with one sign.
fn may_be(text: &str) -> bool {
    let value = unescaped(text);
    let ruled = |value: &str| {
        let first = value.chars().next().unwrap_or(' ');
        !first.is_alphanumeric() && value.chars().all(|c| c == first)
    };
    LENGTH.contains(&value.len())
        && !value.contains(char::is_control)
        && !(value.split_once("://")).is_some_and(|(scheme, _)| {
            !scheme.is_empty() && scheme.bytes().all(|byte| byte.is_ascii_alphanumeric())
        })
        && !ruled(&value)
}

/// Whether a call of `name` takes only text a person may read: it prints, draws, or names a
/// topic, a header or a time server.
fn shows(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    name.contains("print")
        || name.contains("draw")
        || name.starts_with("esp_log")
        || name.starts_with("log_")
        || [
            "publish",
            "subscribe",
            "addheader",
            "configtime",
            "configtztime",
            "setserver",
            "strftime",
        ]
        .contains(&name.as_str())
}

/// Adds to `found` each string of a build's settings, and the value of each `-DNAME=value`.
fn in_settings(text: &str, found: &mut BTreeSet<String>) {
    for line in text.lines() {
        // `\"` and `'"` stand for a quote inside a flag, so each quote opens or closes a string.
        let parts: Vec<&str> = line.split(['"', '\'']).collect();
        for (at, part) in parts.iter().enumerate().skip(1) {
            let part = part.trim_end_matches('\\');
            let between = at % 2 == 0 && (part.contains('=') || part.starts_with([' ', '-']));
            if at + 1 < parts.len() && !between && may_be(part) {
                found.insert(part.to_string());
            }
        }
        for flag in line.split("-D").skip(1) {
            if let Some((_, value)) = flag.split_once('=') {
                let value = value.split([' ', '\t', ';']).next().unwrap_or("");
                let value = value.trim_matches(['"', '\'', '\\']);
                if may_be(value) && !value.bytes().all(|byte| byte.is_ascii_digit()) {
                    found.insert(value.to_string());
                }
            }
        }
    }
}

/// Adds to `found` each string of the C or C++ `text` that may be a password by its length and
/// its place. Strings side by side are one, and so are characters in a list.
fn in_code(text: &str, found: &mut BTreeSet<String>) {
    let bytes = text.as_bytes();
    // The name before each open bracket, or the bracket itself where no call opens it.
    let mut open: Vec<String> = Vec::new();
    let mut word = String::new();
    let mut joined: Vec<&str> = Vec::new();
    let mut letters: Option<(usize, usize, String)> = None;
    let mut at = 0;
    loop {
        let byte = bytes.get(at).copied();
        // White space and a comment part no two strings.
        match byte {
            Some(b' ' | b'\t' | b'\r' | b'\n') => {
                at += 1;
                continue;
            }
            Some(b'\\') => {
                at += 1;
                continue;
            }
            Some(b'/') if matches!(bytes.get(at + 1), Some(b'/' | b'*')) => {
                let end = if bytes[at + 1] == b'/' {
                    text[at..].find('\n')
                } else {
                    text[at + 2..].find("*/").map(|end| end + 4)
                };
                let end = end.map_or(text.len(), |end| at + end);
                in_comment(&text[at + 2..end.max(at + 2)], found);
                at = end.max(at + 2);
                continue;
            }
            _ => {}
        }
        let string = match byte {
            Some(b'"') if ["R", "LR", "u8R"].contains(&word.as_str()) => raw_string(text, at),
            Some(b'"') => string_end(text, at + 1).map(|end| (&text[at + 1..end], end + 1)),
            _ => None,
        };
        if let Some((string, end)) = string {
            joined.push(string);
            word.clear();
            at = end;
            continue;
        }
        if !joined.is_empty() {
            let whole = joined.concat();
            // Through a bracket that groups and a macro that only stores text, to the call.
            let call = (open.iter().rev())
                .find(|name| !["(", "F", "PSTR", "String"].contains(&name.as_str()));
            let safe = call.is_some_and(|name| name == "[" || shows(name));
            if !safe && may_be(&whole) {
                found.extend(joined.iter().map(ToString::to_string));
                found.insert(whole);
            }
            joined.clear();
        }
        let Some(byte) = byte else { break };
        if byte == b'\''
            && let Some((c, end)) = letter(text, at)
        {
            let (start, _, mut so_far) = letters.take().unwrap_or((at, end, String::new()));
            so_far.push_str(c);
            if may_be(&so_far) {
                found.insert(so_far.clone());
                found.insert(text[start..end].to_string());
            }
            letters = Some((start, end, so_far));
            at = end;
            continue;
        }
        if byte != b',' {
            letters = None;
        }
        if byte.is_ascii_alphanumeric() || byte == b'_' {
            let end = text[at..].find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
            let end = end.map_or(text.len(), |end| at + end);
            word = text[at..end].to_string();
            at = end;
            continue;
        }
        match byte {
            b'#' => {
                // A file's name and a message of the compiler are no password.
                let line = text[at..].lines().next().unwrap_or("");
                let what = line[1..].trim_start();
                if ["include", "error", "warning", "pragma", "line"]
                    .iter()
                    .any(|name| what.starts_with(name))
                {
                    at += line.len();
                    continue;
                }
            }
            b'(' if word.is_empty() => open.push("(".into()),
            b'(' => open.push(word.clone()),
            b'[' | b'{' => open.push(char::from(byte).to_string()),
            b')' | b']' | b'}' => {
                open.pop();
            }
            _ => {}
        }
        word.clear();
        at += 1;
        while !text.is_char_boundary(at) {
            at += 1;
        }
    }
}

/// [`in_code`] on a comment, which may hold code taken out. Its quotes may not pair, so then
/// what stands between any two counts.
fn in_comment(text: &str, found: &mut BTreeSet<String>) {
    for line in text.lines() {
        if line.matches('"').count() % 2 == 0 {
            in_code(&line.replace("//", "  ").replace("/*", "  "), found);
        } else {
            let parts: Vec<&str> = line.split('"').collect();
            let inner = parts.iter().skip(1).take(parts.len().saturating_sub(2));
            found.extend(inner.filter(|part| may_be(part)).map(ToString::to_string));
        }
        // `// the password: secret`.
        let mut named = Secrets::default();
        named.named(line, true);
        found.extend(named.anywhere);
    }
}

/// The text of the raw string at `at`, `"x(text)x"`, and where it ends.
fn raw_string(text: &str, at: usize) -> Option<(&str, usize)> {
    let (mark, rest) = text[at + 1..].split_once('(')?;
    if mark.len() > 16 {
        return None;
    }
    let from = text.len() - rest.len();
    let end = rest.find(&format!("){mark}\""))?;
    Some((&rest[..end], from + end + mark.len() + 2))
}

/// The character in quotes at `at`, as written, and where it ends.
fn letter(text: &str, at: usize) -> Option<(&str, usize)> {
    let rest = &text[at + 1..];
    let end = if rest.starts_with('\\') {
        2 + rest.get(2..)?.find('\'')?
    } else {
        rest.chars().next()?.len_utf8()
    };
    (end <= 5 && rest.as_bytes().get(end) == Some(&b'\'')).then(|| (&rest[..end], at + end + 2))
}

#[cfg(test)]
mod tests {
    use super::{HIDDEN, Secrets};

    /// `file` with what a project of it alone, on an ESP32 board, hides.
    fn hidden(name: &str, text: &str) -> String {
        let scene = r#"{ "parts": { "mcu": { "type": "esp32s3-devkitc-1" } } }"#;
        let files = [
            ("scene.jsonc".to_string(), scene.into()),
            (name.to_string(), text.into()),
        ];
        Secrets::of(&files).hide(text)
    }

    /// Each way a sketch may hold a password, whatever its name.
    #[test]
    fn a_password_in_a_sketch_goes_whatever_its_name() {
        for (name, text) in [
            ("a.ino", r#"WiFi.begin("home-net", "tiger-lily-9");"#),
            ("a.ino", "WiFi.begin(\"home-net\",\n  \"tiger-lily-9\");"),
            ("a.ino", r#"#define WIFI_PASS "tiger-lily-9""#),
            ("secrets.h", r#"#define K2 "tiger-lily-9""#),
            ("secrets.h", r#"const char* banana = "tiger-lily-9";"#),
            (
                "a.ino",
                r#"char x[] = "tiger-" "lily-9"; WiFi.begin(s, x);"#,
            ),
            ("a.ino", r#"// WiFi.begin("home-net", "tiger-lily-9");"#),
            ("a.ino", "// old password: tiger-lily-9"),
            ("a.ino", r#"it's; /* x = "tiger-lily-9" */"#),
            ("a.cpp", r#"wifi.addAP(F("home-net"), F("tiger-lily-9"));"#),
            ("a.cpp", r#"auto p = R"(tiger-lily-9)";"#),
            (
                "a.cpp",
                r#"struct { const char *a, *b; } n[] = {{"x", "tiger-lily-9"}};"#,
            ),
            (
                "a.ino",
                "char p[] = {'t','i','g','e','r','-','l','i','l','y','-','9',0};",
            ),
            ("platformio.ini", r#"build_flags = -DWP='"tiger-lily-9"'"#),
            ("platformio.ini", "build_flags = -DWP=tiger-lily-9"),
            (".env", "WIFI_PASSWORD=tiger-lily-9"),
        ] {
            let hidden = hidden(name, text);
            assert!(!hidden.contains("lily"), "{text}\n{hidden}");
            assert!(!hidden.contains("'l','i'"), "{text}\n{hidden}");
            assert!(hidden.contains(HIDDEN), "{text}\n{hidden}");
        }
    }

    #[test]
    fn a_text_a_sketch_prints_stays() {
        let text = r#"
            #include "Adafruit_BME280.h"
            Serial.println("Connecting to Wi-Fi");
            Serial.printf("temperature %d\n", t);
            client.publish("home/kitchen/temp", x);
            http.begin("http://example.com/post");
        "#;
        assert_eq!(hidden("a.ino", text), text);
    }

    /// With no Wi-Fi in the project only a password's own name hides a text.
    #[test]
    fn a_project_with_no_wi_fi_keeps_its_strings() {
        let text = r#"lcd.text = "Hello, world"; const char* pass = "tiger-lily-9";"#;
        let files = [("a.ino".to_string(), text.into())];
        let hidden = Secrets::of(&files).hide(text);
        assert_eq!(
            hidden,
            r#"lcd.text = "Hello, world"; const char* pass = "[hidden]";"#
        );
    }

    #[test]
    fn a_password_goes_from_the_scene_an_argument_and_an_answer() {
        let scene = r#"{ "network": { "aps": { "home": { "ssid": "home-net", "password": "tiger \\ \"lily" } } } }"#;
        let mut secrets = Secrets::of(&[("scene.jsonc".into(), scene.into())]);
        let hidden = secrets.hide(scene);
        assert!(
            hidden.contains("home-net") && !hidden.contains("lily"),
            "{hidden}"
        );
        // As the board prints it, in JSON, and in a form.
        for text in [
            r#"tiger \ "lily"#,
            r#"{"p":"tiger \\ \"lily"}"#,
            "p=tiger+%5C+%22lily",
        ] {
            assert!(!secrets.hide(text).contains("lily"), "{text}");
        }
        secrets.learn(r#"body {"wifi_password": "green-door-7"}"#);
        secrets.learn_words(&[
            "set".into(),
            "aps.home.password".into(),
            "blue-door-7".into(),
        ]);
        assert_eq!(
            secrets.hide("green-door-7 blue-door-7"),
            "[hidden] [hidden]"
        );
    }

    #[test]
    fn a_word_of_orbe_that_says_pass_hides_nothing() {
        let mut secrets = Secrets::default();
        let text = "tip: to pass '--bad' as a value, use '-- --bad'\nPASS tests/a.test: 3 steps";
        secrets.learn(text);
        assert_eq!(secrets.hide(text), text);
    }

    /// orbe's own sample password is a word of half the parts.
    #[test]
    fn the_sample_password_goes_only_within_quotes() {
        let scene = r#"{ "network": { "aps": { "home": { "password": "breadboard" } } } }"#;
        let secrets = Secrets::of(&[("scene.jsonc".into(), scene.into())]);
        assert_eq!(
            secrets.hide(r#"breadboard-400 "breadboard""#),
            r#"breadboard-400 "[hidden]""#
        );
    }

    /// No text a project may hold stops the command that reads it.
    #[test]
    fn any_text_is_read_to_its_end() {
        const PIECES: [&str; 24] = [
            "\"",
            "'",
            "\\",
            "/",
            "*",
            "//",
            "/*",
            "\n",
            "(",
            ")",
            "[",
            "]",
            "{",
            "}",
            "R\"(",
            ")\"",
            "#",
            "é",
            "pass",
            "=",
            ":",
            "\"aps\"",
            "-D",
            "tiger-lily",
        ];
        let mut state = 1_u32;
        for _ in 0..20_000 {
            let mut text = String::new();
            for _ in 0..12 {
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                text.push_str(PIECES[(state >> 16) as usize % PIECES.len()]);
            }
            for name in ["wifi.ino", "wifi.ini", "wifi.jsonc"] {
                let mut secrets = Secrets::of(&[(name.to_string(), text.clone().into_bytes())]);
                secrets.learn(&text);
                secrets.hide(&text);
            }
        }
    }
}
