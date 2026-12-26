//! Builds a registry from a folder of `registry.jsonc`, `parts/` and `blocks/`.
//!
//! `registry [[--stored <dir>] --version <X.Y.Z>] <src> <out>`
//!
//! It writes into the empty folder `<out>` an index, one record per item version, and each file
//! once by its SHA-256, and warns of what parts and Blocks lack and of hidden or large files they
//! publish.
//!
//! With `--version`, it writes the registry that release serves, as `scripts/registry.sh` asks.
//! `--stored` is the registry the site already stores, the `catalog.tar.gz` of the newest
//! published release unpacked. Without it the catalog starts again from the source. The run fails
//! when the source changes an item the site stores without raising that item's version.

use std::env;
use std::path::Path;
use std::process::ExitCode;

use orbe_registry::{
    Error, Registry, build, notices, out_exists, publish, read_built, shown, unbumped,
};

const USAGE: &str = "usage: registry [[--stored <dir>] --version <X.Y.Z>] <src> <out>";

fn main() -> ExitCode {
    let mut stored = None;
    let mut version = None;
    let mut rest = Vec::new();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--stored" => stored = args.next(),
            "--version" => version = args.next(),
            _ => rest.push(arg),
        }
    }
    let Ok([src, out]) = <[String; 2]>::try_from(rest) else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let wrote = write(
        Path::new(&src),
        Path::new(&out),
        version.as_deref(),
        stored.as_deref(),
    );
    match wrote {
        Ok(wrote) => {
            println!("wrote {out}: {wrote}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            for line in error.to_string().lines() {
                eprintln!("registry: {}", shown(line));
            }
            if !error.hint().is_empty() {
                eprintln!("  hint: {}", error.hint());
            }
            ExitCode::FAILURE
        }
    }
}

/// Writes the registry and says what it wrote.
fn write(
    src: &Path,
    out: &Path,
    version: Option<&str>,
    stored: Option<&str>,
) -> Result<String, Error> {
    out_exists(out)?;
    let tree = build(src)?;
    let Some(version) = version else {
        for warning in tree.report.warnings() {
            eprintln!("warning: {}", shown(&warning));
        }
        tree.write(out)?;
        return Ok(tree.report.to_string());
    };
    let stored = stored.map(|dir| read_built(Path::new(dir))).transpose()?;
    if let Some(stored) = &stored {
        let stale = unbumped(stored, &tree);
        if !stale.is_empty() {
            return Err(Error::Invalid(format!(
                "{}\n{} items changed without a new version, so `orbe add` would keep installing the published bytes",
                stale.join("\n"),
                stale.len()
            )));
        }
    }
    let output = publish(stored.as_ref(), &tree, version, &notices(src)?)?;
    let served =
        |path: &&String| (stored.as_ref()).is_some_and(|stored| stored.output.contains_key(*path));
    let added = output.keys().filter(|path| !served(path)).count();
    let registry = Registry {
        items: Vec::new(),
        output,
        report: tree.report,
    };
    registry.write(out)?;
    Ok(format!("{version}, {added} files new to the store"))
}
