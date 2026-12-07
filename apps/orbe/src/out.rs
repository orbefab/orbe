//! Where everything orbe prints leaves it. The crate's `print!`, `println!`, `eprint!` and
//! `eprintln!` are the macros in `main.rs`, which call these, so every command, a new one
//! too, prints text from a scene, a part file, a test file, a firmware's serial or a registry
//! with each control, format or separator character written as its escape. None of that text
//! can move the cursor, recolour the terminal or reorder a line.

use serde_json::Value;

/// `text` on standard output, each [`orbe_registry::is_control`] character but a newline and a
/// tab written as its escape, such as `\u{1b}`.
pub(crate) fn stdout(text: &str) {
    std::print!("{}", orbe_registry::shown(text));
}

/// [`stdout`], on standard error.
pub(crate) fn stderr(text: &str) {
    std::eprint!("{}", orbe_registry::shown(text));
}

/// `value` as one line of JSON. Each control, format or separator character in a string, by
/// [`orbe_registry::is_control`], is written as its `\u` escape, which a JSON reader reads back
/// as the same character, so the line drives no terminal it is printed on. serde_json leaves
/// DEL, the C1 controls and the format characters as they are.
pub(crate) fn json(value: &Value) {
    let text = serde_json::to_string(value).expect("a JSON value");
    let mut line = String::with_capacity(text.len() + 1);
    for c in text.chars() {
        if orbe_registry::is_control(c) {
            for unit in c.encode_utf16(&mut [0; 2]) {
                line.push_str(&format!("\\u{unit:04x}"));
            }
        } else {
            line.push(c);
        }
    }
    line.push('\n');
    stdout(&line);
}
