//! The text form of a STEP file, ISO 10303-21: numbered records that point at each other.

use std::collections::BTreeMap;

use crate::Error;

/// A record's place in [`File`], not its number in the text.
pub type Id = u32;

/// What a reference to a record the file does not hold reads as.
const MISSING: Id = u32::MAX;
/// How deep lists may nest.
const MAX_DEPTH: u32 = 64;

/// One parameter of a record.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val {
    /// `$`
    Null,
    /// `*`
    Derived,
    Num(f64),
    /// The bytes between the quotes.
    Str(u32, u32),
    /// The name between the dots.
    Enum(u32, u32),
    Ref(Id),
    /// A range of [`File`]'s values.
    List(u32, u32),
    /// A name with its values, such as `LENGTH_MEASURE(2.)`.
    Typed(u32, u32, u32),
}

#[derive(Clone, Copy, Debug)]
struct Part {
    name: u32,
    start: u32,
    end: u32,
}

#[derive(Clone, Copy, Debug)]
struct Record {
    number: u64,
    start: u32,
    end: u32,
}

/// A parsed file.
#[derive(Debug)]
pub struct File<'a> {
    src: &'a [u8],
    vals: Vec<Val>,
    parts: Vec<Part>,
    records: Vec<Record>,
    names: Vec<String>,
}

struct Reader<'a> {
    src: &'a [u8],
    at: usize,
    vals: Vec<Val>,
    /// Numbers of the references, which `Val::Ref` counts into until they are resolved.
    refs: Vec<u64>,
    name_ids: BTreeMap<&'a [u8], u32>,
    names: Vec<String>,
    max_vals: usize,
}

impl<'a> Reader<'a> {
    fn fail<T>(&self, what: &str) -> Result<T, Error> {
        let upto = &self.src[..self.at.min(self.src.len())];
        let line = upto.iter().filter(|b| **b == b'\n').count() + 1;
        Err(Error::Syntax {
            line,
            what: what.into(),
        })
    }

    /// Skips white space and comments.
    fn space(&mut self) {
        while let Some(&b) = self.src.get(self.at) {
            if b.is_ascii_whitespace() || b == 0 {
                self.at += 1;
            } else if b == b'/' && self.src.get(self.at + 1) == Some(&b'*') {
                let rest = &self.src[self.at + 2..];
                let end = rest.windows(2).position(|w| w == b"*/");
                self.at = end.map_or(self.src.len(), |e| self.at + e + 4);
            } else {
                break;
            }
        }
    }

    fn peek(&mut self) -> u8 {
        self.space();
        self.src.get(self.at).copied().unwrap_or(0)
    }

    fn eat(&mut self, b: u8) -> bool {
        let yes = self.peek() == b;
        if yes {
            self.at += 1;
        }
        yes
    }

    fn word(&mut self) -> &'a [u8] {
        self.space();
        let from = self.at;
        while self
            .src
            .get(self.at)
            .is_some_and(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'!'))
        {
            self.at += 1;
        }
        &self.src[from..self.at]
    }

    fn name(&mut self, word: &'a [u8]) -> u32 {
        if let Some(id) = self.name_ids.get(word) {
            return *id;
        }
        let id = self.names.len() as u32;
        self.names
            .push(String::from_utf8_lossy(word).to_ascii_uppercase());
        self.name_ids.insert(word, id);
        id
    }

    fn number(&mut self) -> Option<u64> {
        let from = self.at;
        while self.src.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        std::str::from_utf8(&self.src[from..self.at])
            .ok()?
            .parse()
            .ok()
    }

    /// Skips a string's body up to its closing quote. A doubled quote stays inside.
    fn string(&mut self) -> Result<Val, Error> {
        self.at += 1;
        let from = self.at;
        loop {
            match self.src[self.at..].iter().position(|b| *b == b'\'') {
                None => return self.fail("a text has no closing quote"),
                Some(n) => self.at += n + 1,
            }
            if self.src.get(self.at) != Some(&b'\'') {
                return Ok(Val::Str(from as u32, self.at as u32 - 1));
            }
            self.at += 1;
        }
    }

    /// Reads `( ... )` onto the end of the values and gives their range.
    fn list(&mut self, depth: u32) -> Result<(u32, u32), Error> {
        if !self.eat(b'(') {
            return self.fail("expected `(`");
        }
        if depth > MAX_DEPTH {
            return self.fail("lists nest too deep");
        }
        let mut own = Vec::new();
        while !self.eat(b')') {
            own.push(self.value(depth)?);
            if !self.eat(b',') && self.peek() != b')' {
                return self.fail("expected `,` or `)`");
            }
        }
        if self.vals.len() + own.len() > self.max_vals {
            return Err(Error::TooBig("the file holds too many values".into()));
        }
        let start = self.vals.len() as u32;
        self.vals.append(&mut own);
        Ok((start, self.vals.len() as u32))
    }

    fn value(&mut self, depth: u32) -> Result<Val, Error> {
        match self.peek() {
            b'$' => {
                self.at += 1;
                Ok(Val::Null)
            }
            b'*' => {
                self.at += 1;
                Ok(Val::Derived)
            }
            b'\'' => self.string(),
            b'"' => {
                self.at += 1;
                match self.src[self.at..].iter().position(|b| *b == b'"') {
                    None => self.fail("a binary value has no closing quote"),
                    Some(n) => {
                        self.at += n + 1;
                        Ok(Val::Null)
                    }
                }
            }
            b'#' => {
                self.at += 1;
                match self.number() {
                    None => self.fail("a reference has no number"),
                    Some(n) => {
                        self.refs.push(n);
                        Ok(Val::Ref(self.refs.len() as u32 - 1))
                    }
                }
            }
            b'(' => {
                let (a, b) = self.list(depth + 1)?;
                Ok(Val::List(a, b))
            }
            b'.' if !self.src.get(self.at + 1).is_some_and(u8::is_ascii_digit) => {
                self.at += 1;
                let from = self.at as u32;
                self.word();
                let to = self.at as u32;
                if !self.eat(b'.') {
                    return self.fail("a choice has no closing dot");
                }
                Ok(Val::Enum(from, to))
            }
            b'0'..=b'9' | b'+' | b'-' | b'.' => {
                let from = self.at;
                while self.src.get(self.at).is_some_and(|b| {
                    b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.' | b'e' | b'E')
                }) {
                    self.at += 1;
                }
                let text = std::str::from_utf8(&self.src[from..self.at]).unwrap_or("");
                match text.parse::<f64>() {
                    Ok(n) if n.is_finite() => Ok(Val::Num(n)),
                    _ => self.fail("a number does not read"),
                }
            }
            b if b.is_ascii_alphabetic() || b == b'!' => {
                let word = self.word();
                let name = self.name(word);
                let (a, b) = self.list(depth + 1)?;
                Ok(Val::Typed(name, a, b))
            }
            _ => self.fail("expected a value"),
        }
    }
}

/// Parses a file's DATA sections.
pub fn parse<'a>(src: &'a [u8], max_vals: usize) -> Result<File<'a>, Error> {
    let start = src.len().min(1024);
    let head = &src[..start];
    if !head.windows(12).any(|w| w == b"ISO-10303-21") {
        return Err(Error::NotStep);
    }
    if src.len() >= u32::MAX as usize {
        return Err(Error::TooBig("the file is over 4 GB".into()));
    }
    let mut r = Reader {
        src,
        at: 0,
        vals: Vec::new(),
        refs: Vec::new(),
        name_ids: BTreeMap::new(),
        names: Vec::new(),
        max_vals,
    };
    let mut parts: Vec<Part> = Vec::new();
    let mut records: Vec<Record> = Vec::new();
    // Outside the DATA sections a statement is skipped, up to its semicolon.
    let mut data = false;
    loop {
        match r.peek() {
            0 if r.at >= src.len() => break,
            b'#' if data => {
                r.at += 1;
                let Some(number) = r.number() else {
                    return r.fail("a record has no number");
                };
                if !r.eat(b'=') {
                    return r.fail("expected `=` after a record's number");
                }
                // A scope before the record, from the standard's first edition.
                let first = parts.len() as u32;
                if r.eat(b'(') {
                    while !r.eat(b')') {
                        let word = r.word();
                        if word.is_empty() {
                            return r.fail("expected a record's name");
                        }
                        let name = r.name(word);
                        let (start, end) = r.list(0)?;
                        parts.push(Part { name, start, end });
                    }
                } else {
                    let word = r.word();
                    if word.is_empty() {
                        return r.fail("expected a record's name");
                    }
                    let name = r.name(word);
                    let (start, end) = r.list(0)?;
                    parts.push(Part { name, start, end });
                }
                if !r.eat(b';') {
                    return r.fail("expected `;` after a record");
                }
                records.push(Record {
                    number,
                    start: first,
                    end: parts.len() as u32,
                });
            }
            _ => {
                let word = r.word();
                if word == b"ENDSEC" {
                    data = false;
                } else if word == b"DATA" {
                    data = true;
                }
                loop {
                    match r.peek() {
                        b';' => {
                            r.at += 1;
                            break;
                        }
                        b'\'' => {
                            r.string()?;
                        }
                        0 if r.at >= src.len() => break,
                        _ => r.at += 1,
                    }
                }
            }
        }
    }
    if records.is_empty() {
        return Err(Error::Syntax {
            line: 1,
            what: "the file holds no records, so it may be cut short".into(),
        });
    }
    records.sort_by_key(|r| r.number);
    let Reader {
        mut vals,
        refs,
        names,
        ..
    } = r;
    let find = |number: u64| {
        records
            .binary_search_by_key(&number, |r| r.number)
            .map_or(MISSING, |i| i as u32)
    };
    for v in &mut vals {
        if let Val::Ref(n) = v {
            *v = Val::Ref(find(refs[*n as usize]));
        }
    }
    Ok(File {
        src,
        vals,
        parts,
        records,
        names,
    })
}

impl File<'_> {
    /// Every record, by its number in the file.
    pub fn ids(&self) -> impl Iterator<Item = Id> + use<> {
        0..self.records.len() as u32
    }

    /// The number a record has in the text.
    pub fn number(&self, id: Id) -> u64 {
        self.records.get(id as usize).map_or(0, |r| r.number)
    }

    fn parts(&self, id: Id) -> &[Part] {
        self.records
            .get(id as usize)
            .map_or(&[], |r| &self.parts[r.start as usize..r.end as usize])
    }

    /// A record's name, or an empty text when it is made of several.
    pub fn kind(&self, id: Id) -> &str {
        match self.parts(id) {
            [one] => &self.names[one.name as usize],
            _ => "",
        }
    }

    /// The values of a record written under one name.
    pub fn args(&self, id: Id) -> &[Val] {
        match self.parts(id) {
            [one] => &self.vals[one.start as usize..one.end as usize],
            _ => &[],
        }
    }

    /// The values of the record's part with this name.
    pub fn part(&self, id: Id, name: &str) -> Option<&[Val]> {
        self.parts(id)
            .iter()
            .find(|p| self.names[p.name as usize] == name)
            .map(|p| &self.vals[p.start as usize..p.end as usize])
    }

    /// The names a record is made of.
    pub fn part_names(&self, id: Id) -> impl Iterator<Item = &str> {
        self.parts(id)
            .iter()
            .map(|p| self.names[p.name as usize].as_str())
    }

    pub fn list(&self, v: Val) -> &[Val] {
        match v {
            Val::List(a, b) | Val::Typed(_, a, b) => &self.vals[a as usize..b as usize],
            _ => &[],
        }
    }

    /// A list's records. Whatever else the list holds is left out.
    pub fn ids_of(&self, v: Val) -> impl Iterator<Item = Id> {
        self.list(v).iter().filter_map(|v| self.id(*v))
    }

    pub fn id(&self, v: Val) -> Option<Id> {
        match v {
            Val::Ref(id) if id != MISSING => Some(id),
            _ => None,
        }
    }

    /// A number, also one inside a measure.
    pub fn num(&self, v: Val) -> Option<f64> {
        match v {
            Val::Num(n) => Some(n),
            Val::Typed(_, a, b) if b == a + 1 => match self.vals[a as usize] {
                Val::Num(n) => Some(n),
                _ => None,
            },
            _ => None,
        }
    }

    pub fn nums(&self, v: Val) -> Vec<f64> {
        self.list(v).iter().filter_map(|v| self.num(*v)).collect()
    }

    /// A choice's name without its dots, such as `T`.
    pub fn choice(&self, v: Val) -> &str {
        match v {
            Val::Enum(a, b) => std::str::from_utf8(&self.src[a as usize..b as usize]).unwrap_or(""),
            _ => "",
        }
    }

    /// Whether a flag is true. A missing one is.
    pub fn flag(&self, v: Val) -> bool {
        !matches!(self.choice(v), "F" | "f" | "FALSE")
    }

    pub fn text(&self, v: Val) -> String {
        match v {
            Val::Str(a, b) => decode(&self.src[a as usize..b as usize]),
            _ => String::new(),
        }
    }
}

fn hex(bytes: &[u8]) -> Option<u32> {
    u32::from_str_radix(std::str::from_utf8(bytes).ok()?, 16).ok()
}

/// Decodes a text's escapes. Bytes outside ASCII read as UTF-8 where they are, else as Latin-1.
fn decode(raw: &[u8]) -> String {
    let mut out: Vec<u8> = Vec::with_capacity(raw.len());
    let push = |out: &mut Vec<u8>, c: char| {
        out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
    };
    let mut i = 0;
    while i < raw.len() {
        let rest = &raw[i..];
        if rest.starts_with(b"''") {
            out.push(b'\'');
            i += 2;
        } else if rest.starts_with(b"\\\\") {
            out.push(b'\\');
            i += 2;
        } else if rest.starts_with(b"\\X2\\") || rest.starts_with(b"\\X4\\") {
            let wide = if rest[2] == b'2' { 4 } else { 8 };
            i += 4;
            let mut units: Vec<u16> = Vec::new();
            while let Some(code) = raw.get(i..i + wide).and_then(hex) {
                if wide == 4 {
                    units.push(code as u16);
                } else {
                    push(&mut out, char::from_u32(code).unwrap_or('\u{fffd}'));
                }
                i += wide;
            }
            for c in char::decode_utf16(units) {
                push(&mut out, c.unwrap_or('\u{fffd}'));
            }
            if raw[i..].starts_with(b"\\X0\\") {
                i += 4;
            }
        } else if let (true, Some(code)) =
            (rest.starts_with(b"\\X\\"), rest.get(3..5).and_then(hex))
        {
            push(&mut out, char::from_u32(code).unwrap_or('\u{fffd}'));
            i += 5;
        } else if rest.starts_with(b"\\S\\") && rest.len() > 3 {
            push(&mut out, char::from(rest[3] | 0x80));
            i += 4;
        } else if rest.starts_with(b"\\P") && rest.get(3) == Some(&b'\\') {
            i += 4;
        } else {
            // A long text may be broken over lines, and the break is no part of it.
            if !matches!(raw[i], b'\n' | b'\r') {
                out.push(raw[i]);
            }
            i += 1;
        }
    }
    String::from_utf8(out)
        .unwrap_or_else(|e| e.into_bytes().iter().map(|b| char::from(*b)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(data: &str) -> String {
        format!(
            "ISO-10303-21;\nHEADER;\nFILE_NAME('a;b');\nENDSEC;\nDATA;\n{data}\nENDSEC;\nEND-ISO-10303-21;\n"
        )
    }

    #[test]
    fn reads_every_kind_of_value() {
        let text = file(
            "#7=A('it''s',$,*,.T.,1,-2.5E-1,(#9,#8),LEN(3.));/* a ; comment */\n#8 = (B(1)\nC());",
        );
        let f = parse(text.as_bytes(), 1000).unwrap();
        let a = f.args(0);
        assert_eq!(f.kind(0), "A");
        assert_eq!(f.text(a[0]), "it's");
        assert_eq!((a[1], a[2]), (Val::Null, Val::Derived));
        assert!(f.flag(a[3]));
        assert_eq!(f.num(a[5]), Some(-0.25));
        assert_eq!(f.ids_of(a[6]).collect::<Vec<_>>(), [1]);
        assert_eq!(f.num(a[7]), Some(3.0));
        assert_eq!(f.part(1, "B").unwrap(), [Val::Num(1.0)]);
        assert_eq!(f.kind(1), "");
        assert_eq!(f.number(1), 8);
    }

    #[test]
    fn decodes_text_escapes() {
        assert_eq!(decode(b"a\\X2\\00E90142\\X0\\b"), "a\u{e9}\u{142}b");
        assert_eq!(decode(b"\\X\\E9 \\S\\i \\\\"), "\u{e9} \u{e9} \\");
        assert_eq!(decode(b"\xe9"), "\u{e9}");
        assert_eq!(decode("\u{e9}".as_bytes()), "\u{e9}");
    }

    #[test]
    fn a_broken_file_says_where() {
        for bad in [
            "#1=A(1",
            "#1=A((1);",
            "#1=;",
            "#=A();",
            "#1=A('x);",
            "#1=A(1..2);",
        ] {
            let e = parse(file(bad).as_bytes(), 1000).unwrap_err();
            assert!(
                matches!(e, Error::Syntax { line, .. } if line >= 6),
                "{bad}: {e}"
            );
        }
        assert!(matches!(parse(b"solid x", 10), Err(Error::NotStep)));
        let deep = file(&format!("#1=A({}{});", "(".repeat(5000), ")".repeat(5000)));
        assert!(parse(deep.as_bytes(), 1 << 20).is_err());
    }
}
