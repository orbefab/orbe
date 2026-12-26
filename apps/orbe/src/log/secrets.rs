//! What the log hides: the Wi-Fi passwords of a project. Three places tell one:
//!
//! - a value given to a name such as `password`, `WIFI_PASS` or `psk`, as in the scene's
//!   `network`, in a file, an argument or an answer
//! - the password argument of a Wi-Fi call, such as `WiFi.begin(ssid, KEY)`
//! - the text of the constant or `#define` that such an argument names
//!
//! It reads no more C than that. `docs/log.md` says what it misses.

use std::collections::BTreeSet;

use super::Found;

/// What takes a password's place.
pub(super) const HIDDEN: &str = "[hidden]";

/// The fewest bytes of a WPA2 passphrase. A shorter text, a web form's say, may be a word of
/// anything, so it goes only where it stands in quotes.
const LEAST: usize = 8;

/// The password of orbe's own Blocks and its Wi-Fi skill. It is no secret, and it is a word of
/// half the part names, so it too goes only where it stands in quotes.
const SAMPLE: &str = "breadboard";

/// The passwords known so far.
#[derive(Default)]
pub(super) struct Secrets(BTreeSet<String>);

impl Secrets {
    /// Those of a project's files, but for its parts.
    pub(super) fn of(files: &[Found]) -> Secrets {
        let mut secrets = Secrets::default();
        let texts = files
            .iter()
            .filter_map(|(name, _, text)| Some((name, text.as_ref()?)));
        let files: Vec<_> = texts
            .filter(|(name, _)| !name.starts_with("parts/"))
            .collect();
        for (name, text) in &files {
            let kind = name.rsplit_once('.').map_or("", |(_, kind)| kind);
            let quotes = ["ino", "h", "hpp", "c", "cpp", "jsonc"].contains(&kind);
            secrets.named(text, !quotes);
            for given in given(text) {
                // The last name in `cfg.pass.c_str()` that is no call.
                let mut names = names(given).map(|(_, name)| name);
                let name = names.rfind(|name| *name != "c_str");
                if let Some(string) = string(given) {
                    secrets.add(string);
                } else if let Some(name) = name {
                    let set = files.iter().flat_map(|(_, text)| constants(text, name));
                    set.for_each(|value| secrets.add(value));
                }
            }
        }
        secrets
    }

    /// Adds `text`, as a file writes it between its quotes, and what it stands for.
    fn add(&mut self, text: &str) {
        let plain = text.replace("\\\"", "\"").replace("\\\\", "\\");
        for text in [text.to_string(), plain] {
            if !text.is_empty() && text != HIDDEN {
                self.0.insert(text);
            }
        }
    }

    /// Adds what each password's name in `text` is given on its line, as in `WIFI_PASS = "x"`,
    /// `"password": "x"` or `#define PSK "x"`. `bare` says a value may stand without quotes.
    pub(super) fn named(&mut self, text: &str, bare: bool) {
        for (start, name) in names(text) {
            // `pass2` is a password's name only where C sets it, since a print may count passes.
            let numbered = !names_password(name);
            if !names_password(name.trim_end_matches(|c: char| c.is_ascii_digit())) {
                continue;
            }
            let line = text[start + name.len()..].split('\n').next().unwrap_or("");
            let before = text[..start].rsplit('\n').next().unwrap_or("");
            // `"password"` closes its own quote. In `"password: x"` the next one ends both.
            let closed = line.trim_start_matches('\\').strip_prefix(['"', '\'']);
            let inside = closed.is_none() && before.matches('"').count() % 2 == 1;
            let rest = past_size(closed.unwrap_or(line));
            let defined = before.contains("define");
            let sets = rest.starts_with('=') && !rest.starts_with("==");
            if numbered && (closed.is_some() || !(defined || sets)) {
                continue;
            }
            // orbe's own `set network.aps.home.password x` has no sign.
            let setting = bare && before.ends_with('.');
            if !rest.starts_with([':', '=', '(', '{']) && !defined && !setting {
                continue;
            }
            let value = rest.trim_start_matches([':', '=', '(', '{', ' ', '\t']);
            let open = value.trim_start_matches('\\');
            if let Some(quote) = open.chars().next().filter(|c| ['"', '\''].contains(c)) {
                let end = format!("{}{quote}", &value[..value.len() - open.len()]);
                let text = until(&open[1..], &end).filter(|_| !inside);
                text.into_iter().for_each(|text| self.add(text));
            } else if bare && !numbered {
                let ends = |c: char| c.is_whitespace() || "\"',;&}\\".contains(c);
                let value = value.split(ends).next().unwrap_or("");
                if value.len() >= LEAST {
                    self.add(value);
                }
            }
        }
    }

    /// `text` with each password hidden, as it stands and as JSON writes it.
    pub(super) fn hide(&self, text: &str) -> String {
        let mut forms = BTreeSet::new();
        for secret in &self.0 {
            let json = secret.replace('\\', "\\\\").replace('"', "\\\"");
            let word = secret.len() < LEAST || secret == SAMPLE;
            let quotes = if word {
                &["\"", "'", "\\\"", "`"][..]
            } else {
                &[""]
            };
            for quote in quotes {
                let form = |text: &str| (format!("{quote}{text}{quote}"), *quote);
                forms.extend([form(secret), form(&json)]);
            }
        }
        // The longest first, since one may hold another.
        let mut forms: Vec<_> = forms.into_iter().collect();
        forms.sort_by_key(|(form, _)| std::cmp::Reverse(form.len()));
        forms.iter().fold(text.to_string(), |text, (form, quote)| {
            text.replace(form, &format!("{quote}{HIDDEN}{quote}"))
        })
    }
}

/// Each name or number in `text`, with where it starts.
fn names(text: &str) -> impl DoubleEndedIterator<Item = (usize, &str)> {
    let words = text.split(|c: char| !(c.is_alphanumeric() || c == '_'));
    let at = |word: &str| word.as_ptr() as usize - text.as_ptr() as usize;
    (words.filter(|word| !word.is_empty())).map(move |word| (at(word), word))
}

/// Whether `name`, such as `WIFI_PASS`, `wifiPassword` or `psk`, is a password's.
fn names_password(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    let long = ["password", "passwd", "passphrase", "passwort", "secret"];
    let short = ["pass", "psk", "pwd"];
    long.iter().any(|word| lower.contains(word))
        || lower.split('_').any(|part| short.contains(&part))
        || (short.iter().any(|word| lower.ends_with(word)) && !lower.ends_with("compass"))
}

/// What each Wi-Fi call in `text` is given as its password, and what a `.password` is set to.
fn given(text: &str) -> Vec<&str> {
    let mut found = Vec::new();
    for call in ["begin", "softAP", "addAP", "autoConnect"] {
        for (at, _) in text.match_indices(call) {
            let object = names(&text[..at]).next_back().map_or("", |(_, name)| name);
            let of_wifi = call != "begin" || object.to_ascii_lowercase().contains("wifi");
            let arguments = text[at + call.len()..].trim_start().strip_prefix('(');
            found.extend(arguments.filter(|_| of_wifi).and_then(second));
        }
    }
    // `cfg.sta.password = KEY;`, and `strcpy(cfg.sta.password, KEY);`.
    for (at, name) in text.match_indices(".password") {
        let rest = text[at + name.len()..].trim_start_matches([' ', ')', ',', '=']);
        found.extend(rest.split([';', ',', ')', '}', '\n']).next());
    }
    found
}

/// The second of the arguments that `text` begins with.
fn second(text: &str) -> Option<&str> {
    let (mut depth, mut quoted, mut from) = (0, false, None);
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' if quoted => drop(chars.next()),
            '"' => quoted = !quoted,
            _ if quoted => {}
            '(' => depth += 1,
            ',' | ')' if depth == 0 => match from {
                Some(from) => return Some(&text[from..at]),
                None if c == ',' => from = Some(at + 1),
                None => return None,
            },
            ')' => depth -= 1,
            _ => {}
        }
    }
    None
}

/// `text`, what follows a name, from past the `[]` or `[32]` and the `PROGMEM` that may stand
/// there.
fn past_size(text: &str) -> &str {
    let text = text.trim_start();
    let sized = text.strip_prefix('[').and_then(|text| text.split_once(']'));
    let text = sized.map_or(text, |(_, past)| past.trim_start());
    let stored = (text.strip_prefix("PROGMEM")).map(str::trim_start);
    stored.filter(|past| past.starts_with('=')).unwrap_or(text)
}

/// The text each constant or `#define` called `name` in `text` holds.
fn constants<'a>(text: &'a str, name: &str) -> impl Iterator<Item = &'a str> {
    let named = names(text).filter(move |(_, word)| *word == name);
    named.filter_map(|(at, word)| {
        let after = past_size(&text[at + word.len()..]);
        let (between, _) = after.split_once('"')?;
        // A type and a macro that only hold text may stand there, as in `= String(F("x"))`.
        let mut words = between.split(|c: char| c.is_whitespace() || "=({".contains(c));
        let sets = words.all(|word| ["", "String", "F", "PSTR", "PROGMEM"].contains(&word));
        string(after).filter(|_| sets)
    })
}

/// The first string in double quotes in `text`.
fn string(text: &str) -> Option<&str> {
    until(text.split_once('"')?.1, "\"")
}

/// `text` up to the first `end` that no backslash stands before.
fn until<'a>(text: &'a str, end: &str) -> Option<&'a str> {
    let escaped = |at: usize| {
        let before = &text[..at];
        (at - before.trim_end_matches('\\').len()) % 2 == 1
    };
    let mut ends = text.match_indices(end).map(|(at, _)| at);
    ends.find(|at| !escaped(*at)).map(|at| &text[..at])
}

#[cfg(test)]
mod tests {
    use super::{HIDDEN, Secrets};

    fn of(files: &[(&str, &str)]) -> Secrets {
        let found = |(name, text): &(&str, &str)| (name.to_string(), 0, Some(text.to_string()));
        Secrets::of(&files.iter().map(found).collect::<Vec<_>>())
    }

    /// Each way a sketch gives Wi-Fi its password, a file on each line.
    #[test]
    fn a_password_in_a_sketch_goes() {
        let cases = r#"
a.ino WiFi.begin("home-net", "tiger-lily-9");
a.ino WiFi . begin( F("home, net"), F("tiger-lily-9"));
a.ino // WiFi.begin("home-net", "tiger-lily-9");
a.ino wifiMulti.addAP("home-net", "tiger-lily-9");
a.ino if (!wm.autoConnect("Setup", "tiger-lily-9")) {}
a.ino WiFi.softAP("lamp", "tiger-lily-9", 6);
a.ino const char k[33] = "tiger-lily-9"; WiFi.begin(SSID, k);
a.ino String k = String("tiger-lily-9"); WiFi.begin(s.c_str(), k.c_str());
a.c char* key = "tiger-lily-9"; x = { .sta = { .password = key } };
a.c char* key = "tiger-lily-9"; strcpy((char*)c.sta.password, key);
a.h #define WIFI_PASS "tiger-lily-9"
a.h const char wifiPassword[] = "tiger-lily-9";
a.h String psk("tiger-lily-9");
a.h const char *pass PROGMEM = "tiger-lily-9";
a.h const char pass[] PROGMEM = "tiger-lily-9";
a.h char pass2[] = "tiger-lily-9";
a.h #define WIFI_PASS2 "tiger-lily-9"
a.ino post("{\"password\":\"tiger-lily-9\",\"a\":1}");
platformio.ini -DWIFI_PWD=\"tiger-lily-9\"
sdkconfig.defaults WIFI_PASSWORD=tiger-lily-9"#;
        for case in cases.trim().lines() {
            let hidden = of(&[case.split_once(' ').unwrap()]).hide(case);
            assert!(!hidden.contains("lily"), "{case}\n{hidden}");
            assert!(hidden.contains(HIDDEN), "{case}\n{hidden}");
        }
        let files = [
            ("k.h", "#define K2 \"lily-9-9\""),
            ("a.ino", "WiFi.begin(S, K2);"),
        ];
        assert_eq!(of(&files).hide(files[0].1), "#define K2 \"[hidden]\"");
    }

    /// What tells what a sketch does stays, in a project with Wi-Fi too.
    #[test]
    fn a_harmless_text_stays() {
        let text = r#"
            #include "secrets.h"
            const char* password = WIFI_KEY; // the secret is in secrets.h
            WiFi.begin("home-net", password);
            Serial.println("Connected! password: ok");
            if (!password) client.publish("home/kitchen/temp", x);
            http.begin(client, "http://example.com/post");
            "compass": { "type": "qmc5883l" }
            int pass2 = 0; // "the second"
            pass2("the second");
            if (pass2 == "the second") {}
            Serial.println("pass2: the second");
        "#;
        assert_eq!(of(&[("a.ino", text)]).hide(text), text);
        let mut secrets = Secrets::default();
        let text = "tip: to pass '--bad' as a value, use '-- --bad'\nPASS tests/a.test: 3 steps\npass2: complete, pass2=complete";
        secrets.named(text, true);
        assert_eq!(secrets.hide(text), text);
    }

    #[test]
    fn a_password_goes_from_the_scene_an_argument_and_an_answer() {
        let scene = r#"{ "aps": { "ssid": "home-net", "password": "tiger \\ \"lily" } }"#;
        let mut secrets = of(&[("scene.jsonc", scene)]);
        // As a file has it, as the board prints it, and in JSON.
        let json = r#"{"p":"tiger \\ \"lily"}"#;
        for text in [scene, r#"tiger \ "lily"#, json] {
            assert!(!secrets.hide(text).contains("lily"), "{text}");
        }
        assert!(secrets.hide(scene).contains("home-net"));
        secrets.named(
            r#"body {"wifi_password": "green-door-7"} pass=black-door-7&a=1"#,
            true,
        );
        secrets.named("set network.aps.home.password blue-door-7", true);
        let hidden = secrets.hide("green-door-7 blue-door-7 black-door-7");
        assert!(!hidden.contains("door"), "{hidden}");
    }

    /// orbe's own sample password is a word of half the parts, and a short one is any word.
    #[test]
    fn a_plain_word_goes_only_within_quotes() {
        let scene = r#"{ "password": "breadboard", "psk": "lamp" }"#;
        let secrets = of(&[("scene.jsonc", scene)]);
        let hidden = secrets.hide(r#"breadboard-400 "breadboard" lamp 'lamp'"#);
        assert_eq!(hidden, r#"breadboard-400 "[hidden]" lamp '[hidden]'"#);
    }
}
