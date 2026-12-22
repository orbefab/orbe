//! `orbe pack`: one HTML file from a page, with the style and the pictures it names inside, so
//! it opens with no network and can be sent. What would still need a network or a second file
//! stops it. `--start` writes a first page and its style to edit.

use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use orbe_session::viewer::base64;
use serde_json::json;

/// What the packed page may load: the pictures and the style inside it, and nothing else. It
/// runs no script, so what the reader of the page below misses cannot ask a network either.
const POLICY: &str = "<meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; \
    img-src data:; font-src data:; style-src 'unsafe-inline'; base-uri 'none'; form-action 'none'\">";

const PAGE: &str = include_str!("../instructions/page.html");
const STYLE: &str = include_str!("../instructions/style.css");

#[derive(clap::Args, Debug)]
pub(crate) struct Pack {
    /// The page, an HTML file. Its style and pictures are found beside it.
    #[arg(required_unless_present = "start", requires = "out")]
    page: Option<PathBuf>,
    /// The file to write.
    #[arg(long, value_name = "FILE", requires = "page")]
    out: Option<PathBuf>,
    /// Write a first `page.html` and `style.css` into this folder instead, over no file there.
    #[arg(long, value_name = "FOLDER", conflicts_with_all = ["page", "out"])]
    start: Option<PathBuf>,
    /// Print one JSON envelope instead of text.
    #[arg(long)]
    json: bool,
}

pub(crate) fn pack(ask: &Pack) -> ExitCode {
    let done = match (&ask.start, &ask.page, &ask.out) {
        (Some(folder), _, _) => start(folder),
        (None, Some(page), Some(out)) => pack_page(page, out),
        _ => unreachable!("clap asks for a page and its --out, or for --start"),
    };
    match done {
        Ok((text, data)) => {
            if ask.json {
                crate::print_json(&json!({ "ok": true, "data": data }));
            } else {
                print!("{text}");
            }
            ExitCode::SUCCESS
        }
        Err(message) => crate::io_exit(&message, ask.json),
    }
}

type Said = (String, serde_json::Value);

fn start(folder: &Path) -> Result<Said, String> {
    let files = [("page.html", PAGE), ("style.css", STYLE)].map(|(name, text)| {
        let path = folder.join(name);
        (path, text)
    });
    // Both or neither, so a page never pairs with the style of another.
    for (path, _) in &files {
        if path.symlink_metadata().is_ok() {
            return Err(format!(
                "`{}` is already there, and --start writes over no file",
                path.display()
            ));
        }
    }
    let cannot = |path: &Path, e| format!("cannot write `{}`: {e}", path.display());
    fs::create_dir_all(folder).map_err(|e| cannot(folder, e))?;
    let mut text = String::new();
    for (path, content) in &files {
        fs::write(path, content).map_err(|e| cannot(path, e))?;
        let _ = writeln!(text, "wrote {}", path.display());
    }
    let paths: Vec<String> = files.iter().map(|(p, _)| p.display().to_string()).collect();
    Ok((text, json!({ "wrote": paths })))
}

fn pack_page(page: &Path, out: &Path) -> Result<Said, String> {
    let text =
        fs::read_to_string(page).map_err(|e| format!("cannot read `{}`: {e}", page.display()))?;
    if let (Ok(from), Ok(to)) = (page.canonicalize(), out.canonicalize())
        && from == to
    {
        return Err(format!(
            "--out is the page itself, `{}`. Name another file",
            page.display()
        ));
    }
    let folder = match page.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => folder,
        _ => Path::new("."),
    };
    let mut packer = Packer {
        folder: folder
            .canonicalize()
            .map_err(|e| format!("cannot read `{}`: {e}", folder.display()))?,
        pictures: 0,
        styles: 0,
        links: Vec::new(),
    };
    let packed = with_policy(&packer.html(&text)?);
    fs::write(out, &packed).map_err(|e| format!("cannot write `{}`: {e}", out.display()))?;
    let mut said = format!(
        "{}: {} KB, with {} and {} inside. It opens with no network.\n",
        out.display(),
        packed.len().div_ceil(1024),
        crate::counted(packer.pictures, "picture"),
        crate::counted(packer.styles, "style file"),
    );
    for link in &packer.links {
        let _ = writeln!(
            said,
            "The page links to `{link}`, which is not inside and stays behind when you send it."
        );
    }
    let data = json!({
        "out": out.display().to_string(),
        "bytes": packed.len(),
        "pictures": packer.pictures,
        "style_files": packer.styles,
        "links_left_behind": packer.links,
    });
    Ok((said, data))
}

/// `page` with [`POLICY`] before all but its doctype, since it holds only what follows it.
fn with_policy(page: &str) -> String {
    let start = page.trim_start_matches('\u{feff}').trim_start();
    let at = if starts_with_word(start, "<!doctype") {
        page.len() - start.len() + start.find('>').map_or(start.len(), |end| end + 1)
    } else {
        0
    };
    format!("{}{POLICY}{}", &page[..at], &page[at..])
}

struct Packer {
    /// The page's folder, with every link followed.
    folder: PathBuf,
    pictures: usize,
    styles: usize,
    /// Links to other files beside the page.
    links: Vec<String>,
}

/// An attribute of a tag, with the bytes its value takes in the tag, quotes included.
struct Attribute {
    name: String,
    value: String,
    span: (usize, usize),
}

/// The length of the tag `text` starts with, past its `>`, and its attributes.
fn tag(text: &str) -> (usize, Vec<Attribute>) {
    let bytes = text.as_bytes();
    let end = bytes.len();
    let is_space = |at: usize| bytes[at].is_ascii_whitespace();
    let mut at = 1;
    while at < end && !is_space(at) && !matches!(bytes[at], b'>' | b'/') {
        at += 1;
    }
    let mut found = Vec::new();
    loop {
        while at < end && (is_space(at) || bytes[at] == b'/') {
            at += 1;
        }
        if at >= end || bytes[at] == b'>' {
            return ((at + 1).min(end), found);
        }
        let name = at;
        while at < end && !is_space(at) && !matches!(bytes[at], b'=' | b'>' | b'/') {
            at += 1;
        }
        // A lone `=` is a name in HTML. Step over it, so the walk always moves on.
        at = at.max(name + 1);
        let name = text[name..at].to_ascii_lowercase();
        let mut next = at;
        while next < end && is_space(next) {
            next += 1;
        }
        if next >= end || bytes[next] != b'=' {
            continue;
        }
        at = next + 1;
        while at < end && is_space(at) {
            at += 1;
        }
        let from = at;
        let value = match bytes.get(at) {
            Some(quote @ (b'"' | b'\'')) => {
                let close = text[at + 1..].find(char::from(*quote));
                let close = close.map_or(end, |close| at + 1 + close);
                let value = &text[at + 1..close];
                at = (close + 1).min(end);
                value
            }
            _ => {
                while at < end && !is_space(at) && bytes[at] != b'>' {
                    at += 1;
                }
                &text[from..at]
            }
        };
        found.push(Attribute {
            name,
            value: value.replace("&amp;", "&"),
            span: (from, at),
        });
    }
}

fn starts_with_word(text: &str, word: &str) -> bool {
    text.get(..word.len())
        .is_some_and(|start| start.eq_ignore_ascii_case(word))
}

fn find_word(text: &str, word: &str) -> Option<usize> {
    (0..text.len()).find(|&at| text.is_char_boundary(at) && starts_with_word(&text[at..], word))
}

/// An address on a network, or one that is no file, such as `mailto:`.
fn scheme(address: &str) -> Option<&str> {
    if address.starts_with("//") {
        return Some("//");
    }
    let (scheme, _) = address.split_once(':')?;
    let ok = |c: char| c.is_ascii_alphanumeric() || "+-.".contains(c);
    // One letter is a Windows drive.
    (scheme.len() > 1 && scheme.chars().all(ok)).then_some(scheme)
}

/// The path of a local address, with no query or fragment and each `%20` as its byte.
fn local_path(address: &str) -> String {
    let path = address.split(['?', '#']).next().unwrap_or(address);
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = (bytes[at] == b'%')
            .then(|| path.get(at + 1..at + 3))
            .flatten()
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(hex.unwrap_or(bytes[at]));
        at += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The media type of a picture or a font, from its first bytes.
fn kind(bytes: &[u8]) -> Option<&'static str> {
    let at = |from: usize, word: &[u8]| bytes.get(from..).is_some_and(|b| b.starts_with(word));
    let known = [
        (at(0, b"\x89PNG\r\n\x1a\n"), "image/png"),
        (at(0, b"\xff\xd8\xff"), "image/jpeg"),
        (at(0, b"GIF8"), "image/gif"),
        (at(0, b"RIFF") && at(8, b"WEBP"), "image/webp"),
        (at(4, b"ftypavif"), "image/avif"),
        (at(0, b"wOF2"), "font/woff2"),
        (at(0, b"wOFF"), "font/woff"),
    ];
    if let Some((_, kind)) = known.iter().find(|(is, _)| *is) {
        return Some(kind);
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let text = text.trim_start_matches('\u{feff}').trim_start();
    let svg = text.starts_with("<svg")
        || ((text.starts_with("<?xml") || text.starts_with("<!")) && text.contains("<svg"));
    svg.then_some("image/svg+xml")
}

impl Packer {
    /// The file at `address`, as the page or a style file in the folder `from` names it.
    fn read(&self, address: &str, from: &Path) -> Result<Vec<u8>, String> {
        let path = local_path(address);
        let cannot = |e| {
            format!(
                "cannot read `{path}`, which the page names: {e}. Draw it, or drop it from the page"
            )
        };
        let file = self.folder.join(from).join(&path);
        let file = file.canonicalize().map_err(cannot)?;
        if !file.starts_with(&self.folder) {
            return Err(format!(
                "`{path}` is outside the page's folder. Copy it beside the page and name it there"
            ));
        }
        fs::read(file).map_err(cannot)
    }

    /// `address` as a `data:` address that holds the file. One that needs no file stays.
    fn inside(&mut self, address: &str, from: &Path) -> Result<String, String> {
        let address = address.trim();
        match scheme(address) {
            Some("data") => return Ok(address.to_string()),
            Some(_) => {
                return Err(format!(
                    "`{address}` is on a network, so the page would need one. Save the file beside the page and name it there"
                ));
            }
            None if address.is_empty() || address.starts_with('#') => {
                return Ok(address.to_string());
            }
            None => {}
        }
        let bytes = self.read(address, from)?;
        let Some(kind) = kind(&bytes) else {
            return Err(format!(
                "`{address}` is no picture orbe knows. It takes PNG, JPEG, GIF, WebP, AVIF and SVG"
            ));
        };
        if kind.starts_with("image/") {
            self.pictures += 1;
        }
        Ok(format!("data:{kind};base64,{}", base64(&bytes)))
    }

    /// `css` with each file a `url()` names inside it, read from the folder `from`, as a browser
    /// reads it.
    fn css(&mut self, css: &str, from: &Path) -> Result<String, String> {
        // Inside an <svg> a browser reads the tags in a <style>, and this one could reload.
        if find_word(css, "<meta").is_some() {
            return Err("the style holds a `<meta`, which is no style".into());
        }
        let mut out = String::new();
        let mut rest = css;
        loop {
            let comment = rest.find("/*");
            let url = find_word(rest, "url(");
            let import = find_word(rest, "@import");
            let Some(next) = [comment, url, import].into_iter().flatten().min() else {
                break;
            };
            if comment == Some(next) {
                let end = rest[next..].find("*/").map_or(rest.len(), |e| next + e + 2);
                out.push_str(&rest[..end]);
                rest = &rest[end..];
                continue;
            }
            if import == Some(next) {
                return Err(
                    "the style has an `@import`. Put that style in the page's own style file"
                        .into(),
                );
            }
            let open = next + "url(".len();
            out.push_str(&rest[..open]);
            rest = &rest[open..];
            let inner = rest.trim_start();
            let (address, after) = match inner.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    let end = inner[1..].find(quote).map_or(inner.len(), |e| e + 1);
                    (&inner[1..end], inner.get(end + 1..).unwrap_or(""))
                }
                _ => {
                    let end = inner.find(')').unwrap_or(inner.len());
                    (inner[..end].trim_end(), &inner[end..])
                }
            };
            let _ = write!(out, "\"{}\"", self.inside(address, from)?);
            rest = after;
        }
        out.push_str(rest);
        // The style sits inside a <style>, which these letters would end.
        Ok(out.replace("</", "<\\/"))
    }

    fn html(&mut self, text: &str) -> Result<String, String> {
        let mut out = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find('<') {
            out.push_str(&rest[..at]);
            rest = &rest[at..];
            if rest.starts_with("<!--") {
                // A comment is a note to whoever wrote the page.
                let end = rest.find("-->").map_or(rest.len(), |end| end + 3);
                rest = &rest[end..];
                continue;
            }
            let name: String = (rest[1..].chars())
                .take_while(char::is_ascii_alphanumeric)
                .map(|c| c.to_ascii_lowercase())
                .collect();
            if name.is_empty() {
                out.push('<');
                rest = &rest[1..];
                continue;
            }
            let (end, attributes) = tag(rest);
            let written = &rest[..end];
            rest = &rest[end..];
            out.push_str(&self.tag(&name, written, &attributes)?);
            if name == "style" {
                let close = find_word(rest, "</style").unwrap_or(rest.len());
                out.push_str(&self.css(&rest[..close], Path::new(""))?);
                rest = &rest[close..];
            }
        }
        out.push_str(rest);
        Ok(out)
    }

    /// The tag `written` with what it names inside the page.
    fn tag(
        &mut self,
        name: &str,
        written: &str,
        attributes: &[Attribute],
    ) -> Result<String, String> {
        let get = |want: &str| {
            let found = attributes.iter().find(|a| a.name == want);
            found.map(|a| a.value.trim())
        };
        if name == "script" {
            return Err("the page has a `<script>`, and a packed page runs none. Drop it".into());
        }
        if let ("base", Some(href)) = (name, get("href")) {
            return Err(format!(
                "a <base> has `href=\"{href}\"`, which moves every link of the page, and a packed page takes none. Drop it, and write the full address in each link"
            ));
        }
        if name == "link" {
            let rel = get("rel").unwrap_or("").to_ascii_lowercase();
            let href = get("href").unwrap_or("");
            if rel.split_whitespace().any(|word| word == "stylesheet") {
                return self.style(href, get("media"));
            }
        }
        let mut out = String::new();
        let mut done = 0;
        for attribute in attributes {
            let value = &attribute.value;
            if attribute.name.starts_with("on") {
                return Err(format!(
                    "a <{name}> has `{}`, which runs a script, and a packed page runs none. Drop it",
                    attribute.name
                ));
            }
            // `refresh` loads another page, and its letters may be written in other ways, so only
            // two that load nothing pass.
            let harmless = ["content-type", "x-ua-compatible"];
            if attribute.name == "http-equiv"
                && !harmless.iter().any(|word| value.eq_ignore_ascii_case(word))
            {
                return Err(format!(
                    "a <{name}> has `http-equiv=\"{value}\"`, which may load another page. Drop it"
                ));
            }
            let new = match (name, attribute.name.as_str()) {
                (_, "style") => {
                    let css = self.css(value, Path::new(""))?;
                    if css == *value {
                        continue;
                    }
                    css.replace('"', "'")
                }
                (_, "srcset") => {
                    return Err(format!(
                        "a <{name}> has `srcset`, which names several files. Name one picture in `src`"
                    ));
                }
                ("img" | "input", "src") | ("link" | "image" | "use", "href" | "xlink:href") => {
                    self.inside(value, Path::new(""))?
                }
                (_, "src" | "poster") | ("object", "data") => {
                    if scheme(value) == Some("data") {
                        continue;
                    }
                    return Err(format!(
                        "a <{name}> names `{value}`. orbe pack puts pictures and style inside, and nothing else"
                    ));
                }
                ("a", "href") => {
                    let local = scheme(value).is_none() && !value.starts_with('#');
                    if local && !value.is_empty() && !self.links.contains(value) {
                        self.links.push(value.clone());
                    }
                    continue;
                }
                _ => continue,
            };
            let (from, to) = attribute.span;
            out.push_str(&written[done..from]);
            let _ = write!(out, "\"{new}\"");
            done = to;
        }
        out.push_str(&written[done..]);
        Ok(out)
    }

    fn style(&mut self, href: &str, media: Option<&str>) -> Result<String, String> {
        if scheme(href).is_some() {
            return Err(format!(
                "`{href}` is on a network, so the page would need one. Save the file beside the page and name it there"
            ));
        }
        if !local_path(href).to_ascii_lowercase().ends_with(".css") {
            return Err(format!("the style `{href}` is no .css file"));
        }
        let bytes = self.read(href, Path::new(""))?;
        let css = String::from_utf8(bytes).map_err(|_| format!("`{href}` is not UTF-8 text"))?;
        self.styles += 1;
        let media = media
            .map(|media| format!(" media=\"{media}\""))
            .unwrap_or_default();
        let path = local_path(href);
        let folder = Path::new(&path).parent().unwrap_or(Path::new(""));
        let css = self.css(&css, folder)?;
        Ok(format!("<style{media}>\n{css}</style>"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG: &[u8] = b"\x89PNG\r\n\x1a\nrest";

    fn packed(html: &str) -> Result<(String, Packer), String> {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("a b.png"), PNG).unwrap();
        fs::write(folder.path().join("a.png"), PNG).unwrap();
        fs::write(folder.path().join("notes.txt"), "text").unwrap();
        fs::write(
            folder.path().join("style.css"),
            "/* url(gone.png) */ body { background: url( 'a.png' ) } .x::after { content: \"</style>\" }",
        )
        .unwrap();
        let mut packer = Packer {
            folder: folder.path().to_path_buf(),
            pictures: 0,
            styles: 0,
            links: Vec::new(),
        };
        packer.html(html).map(|out| (out, packer))
    }

    #[test]
    fn a_picture_goes_inside_however_its_tag_is_written() {
        let data = format!("data:image/png;base64,{}", base64(PNG));
        for tag in [
            "<img src=\"a.png\" alt=\"5 > 3\">",
            "<IMG alt='x' SRC='a%20b.png'/>",
            "<img alt=x src=a.png>",
            "<img\n  src = \"a.png?v=2\"\n>",
        ] {
            let (out, packer) = packed(&format!("<p>{tag}</p>")).unwrap();
            assert!(out.contains(&data), "{tag}: {out}");
            assert!(out.starts_with("<p>") && out.ends_with("</p>"), "{out}");
            assert_eq!(packer.pictures, 1);
        }
        let (out, _) = packed("<img src=\"a.png\" alt=\"5 > 3\">").unwrap();
        assert!(out.ends_with(" alt=\"5 > 3\">"), "{out}");
    }

    #[test]
    fn a_style_goes_inside_with_its_pictures_and_cannot_end_itself() {
        let link = "<link href=\"style.css\" media=print rel=\"stylesheet\">";
        let (out, packer) = packed(link).unwrap();
        assert!(out.starts_with("<style media=\"print\">"), "{out}");
        assert!(out.contains("url(\"data:image/png;base64,"), "{out}");
        assert!(out.contains("/* url(gone.png) */"), "{out}");
        assert_eq!(out.matches("</style>").count(), 1, "{out}");
        assert_eq!((packer.pictures, packer.styles), (1, 1));
    }

    #[test]
    fn a_style_attribute_is_read_as_a_style_file_is() {
        for url in ["url(a.png)", "URL(a.png)", "Url( 'a.png' )"] {
            let (out, packer) = packed(&format!("<p style=\"background: {url}\">x</p>")).unwrap();
            assert!(out.contains("('data:image/png;base64,"), "{url}: {out}");
            assert_eq!(packer.pictures, 1);
        }
        for (url, says) in [
            ("URL(https://example.com/a.png)", "on a network"),
            ("URL(../a.png)", "`../a.png`"),
        ] {
            let error = packed(&format!("<p style=\"background: {url}\">x</p>"));
            let error = error.map(|(out, _)| out).unwrap_err();
            assert!(error.contains(says), "{url}: {error}");
        }
        let plain = "<p style='font-family: \"A B\", serif'>x</p>";
        assert_eq!(packed(plain).unwrap().0, plain);
    }

    /// As a browser reads it. The page's folder is still the limit.
    #[test]
    fn a_style_file_names_its_pictures_from_its_own_folder() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("page");
        fs::create_dir_all(folder.join("css/img")).unwrap();
        for picture in ["page/top.png", "page/css/img/own.png", "out.png"] {
            fs::write(dir.path().join(picture), PNG).unwrap();
        }
        let page = folder.join("page.html");
        fs::write(&page, "<link rel=stylesheet href=\"css/style.css\">").unwrap();
        let pack = |url: &str| {
            let css = format!("p {{ background: url({url}) }}");
            fs::write(folder.join("css/style.css"), css).unwrap();
            pack_page(&page, &dir.path().join("one.html"))
        };
        for url in ["img/own.png", "../top.png"] {
            pack(url).unwrap_or_else(|error| panic!("{url}: {error}"));
        }
        let error = pack("top.png").unwrap_err();
        assert!(error.contains("cannot read `top.png`"), "{error}");
        let error = pack("../../out.png").unwrap_err();
        assert!(error.contains("outside the page's folder"), "{error}");
    }

    #[test]
    fn what_needs_no_file_stays_as_written() {
        let page = "<!doctype html>\
            <a href=\"https://example.com\">x</a> 1 < 2 <a href=\"#top\">y</a><br/>";
        let (out, packer) = packed(page).unwrap();
        assert_eq!(out, page);
        assert!(packer.links.is_empty());
        let (out, packer) =
            packed("<!-- <img src=gone.png> --><a href=\"wires.html\">w</a>").unwrap();
        assert_eq!(out, "<a href=\"wires.html\">w</a>");
        assert_eq!(packer.links, ["wires.html"]);
    }

    #[test]
    fn what_would_need_a_network_or_a_second_file_stops() {
        for (page, says) in [
            ("<img src=\"https://example.com/a.png\">", "on a network"),
            ("<img src=//example.com/a.png>", "on a network"),
            (
                "<link rel=stylesheet href=\"https://example.com/a.css\">",
                "on a network",
            ),
            ("<style>@import \"b.css\";</style>", "@import"),
            (
                "<style>p { background: url(http://x/a.png) }</style>",
                "on a network",
            ),
            ("<script src=\"app.js\"></script>", "`<script>`"),
            ("<iframe src=\"b.html\"></iframe>", "nothing else"),
            ("<img srcset=\"a.png 2x\">", "srcset"),
            ("<img src=\"gone.png\">", "cannot read `gone.png`"),
            ("<img src=\"notes.txt\">", "no picture"),
            ("<link rel=stylesheet href=\"notes.txt\">", "no .css file"),
        ] {
            let error = packed(page).map(|(out, _)| out).unwrap_err();
            assert!(error.contains(says), "{page}: {error}");
        }
    }

    /// Beside the page's folder lie a picture and a style it must not take.
    #[test]
    fn a_file_outside_the_pages_folder_stops() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("page");
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("a.png"), PNG).unwrap();
        fs::write(dir.path().join("out.png"), PNG).unwrap();
        fs::write(dir.path().join("out.css"), "p { color: red }").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join("out.png"), folder.join("link.png")).unwrap();
        let pack = |html: &str| {
            fs::write(folder.join("page.html"), html).unwrap();
            pack_page(&folder.join("page.html"), &dir.path().join("one.html"))
        };
        let absolute = dir.path().join("out.png").display().to_string();
        for (page, names) in [
            ("<img src=\"../out.png\">".to_string(), "../out.png"),
            ("<img src=\"%2e%2e/out.png\">".to_string(), "../out.png"),
            (format!("<img src=\"{absolute}\">"), absolute.as_str()),
            (
                "<link rel=stylesheet href=\"../out.css\">".to_string(),
                "../out.css",
            ),
            (
                "<style>p { background: url(../out.png) }</style>".to_string(),
                "../out.png",
            ),
            #[cfg(unix)]
            ("<img src=\"link.png\">".to_string(), "link.png"),
        ] {
            let error = pack(&page).unwrap_err();
            let says = format!("`{names}` is outside the page's folder. Copy it beside the page");
            assert!(error.contains(&says), "{page}: {error}");
        }
        assert!(!dir.path().join("one.html").exists());
        pack("<img src=\"../page/a.png\">").unwrap();
    }

    #[test]
    fn what_would_run_or_reload_stops_however_it_is_written() {
        for (page, says) in [
            (
                "<script>fetch('https://example.com')</script>",
                "`<script>`",
            ),
            ("<svg><SCRIPT/x>1</script></svg>", "`<script>`"),
            (
                "<meta http-equiv=\"refresh\" content=\"0;url=https://example.com\">",
                "http-equiv",
            ),
            ("<META/HTTP-EQUIV=Refresh content=0>", "http-equiv"),
            ("<meta http-equiv=\"&#114;efresh\" content=0>", "http-equiv"),
            (
                "<svg><style><meta http-equiv=refresh content=0></style>",
                "<meta",
            ),
            (
                "<BASE target=_blank href=\"https://example.com/docs/\">",
                "a <base> has `href=\"https://example.com/docs/\"`",
            ),
            (
                "<img src=\"a.png\" onerror=\"fetch('https://example.com')\">",
                "`onerror`",
            ),
        ] {
            let error = packed(page).map(|(out, _)| out).unwrap_err();
            assert!(error.contains(says), "{page}: {error}");
        }
        assert!(packed("<meta charset=utf-8><meta name=viewport content=x>").is_ok());
        assert!(packed("<base target=_blank>").is_ok());
    }

    /// The policy comes first of all, since a browser holds only what follows it to it.
    #[test]
    fn the_policy_goes_before_everything_but_the_doctype() {
        assert_eq!(
            with_policy("<!DOCTYPE html>\n<html lang=en>"),
            format!("<!DOCTYPE html>{POLICY}\n<html lang=en>")
        );
        assert_eq!(with_policy("<p>x"), format!("{POLICY}<p>x"));
    }

    #[test]
    fn a_page_cut_short_packs_without_a_panic() {
        for page in [
            "<",
            "<img",
            "<img src",
            "<img src=",
            "<img src=\"a.png",
            "<style>p {",
            "<!--",
            "<a =>",
            "<p é='",
        ] {
            let _ = packed(page);
        }
        let _ = packed("<style>a { b: url(");
        let _ = packed("<style>a { b: url('é");
    }
}
