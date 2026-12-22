//! Builds the registry a release serves. `scripts/registry.sh` runs this.
//!
//! `publish [--stored <dir>] --version <X.Y.Z> --source <dir> <tree> <out>`
//!
//! `<tree>` is the folder `orbe registry build` wrote from the release's source, and
//! `--version` is the release it becomes. `--source` is that source, whose `registry.jsonc` gives
//! the notices on versions already served. `--stored` is the registry the site already stores,
//! the `catalog.tar.gz` of the newest published release unpacked. Without it the catalog
//! starts again from the tree. The run fails when the tree changes an item the site stores
//! without raising that item's version.

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;

use orbe_registry::{Registry, notices, publish, read_built, unbumped};

const USAGE: &str = "usage: publish [--stored <dir>] --version <X.Y.Z> --source <dir> <tree> <out>";

fn main() -> ExitCode {
    let mut stored_dir = None;
    let mut version = None;
    let mut source = None;
    let mut rest = Vec::new();
    let mut args = env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--stored" => stored_dir = args.next(),
            "--version" => version = args.next(),
            "--source" => source = args.next(),
            _ => rest.push(arg),
        }
    }
    let (Some(version), Some(source), Ok([tree_dir, out])) =
        (version, source, <[String; 2]>::try_from(rest))
    else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let notices = match notices(PathBuf::from(source).as_path()) {
        Ok(notices) => notices,
        Err(error) => {
            eprintln!("publish: {error}");
            return ExitCode::from(1);
        }
    };
    let read = |dir: &str| {
        read_built(PathBuf::from(dir).as_path()).map_err(|error| {
            eprintln!("publish: {dir}: {error}");
            ExitCode::from(1)
        })
    };
    let tree = match read(&tree_dir) {
        Ok(tree) => tree,
        Err(code) => return code,
    };
    let stored = match stored_dir.as_deref().map(read).transpose() {
        Ok(stored) => stored,
        Err(code) => return code,
    };
    if let Some(stored) = &stored {
        let stale = unbumped(stored, &tree);
        if !stale.is_empty() {
            for line in &stale {
                eprintln!("publish: {line}");
            }
            eprintln!(
                "publish: {} items changed without a new version, so `orbe add` would keep installing the published bytes",
                stale.len()
            );
            return ExitCode::from(1);
        }
    }
    let output = match publish(stored.as_ref(), &tree, &version, &notices) {
        Ok(output) => output,
        Err(error) => {
            eprintln!("publish: {error}");
            return ExitCode::from(1);
        }
    };
    let added = output.len()
        - stored.as_ref().map_or(0, |stored| {
            stored
                .output
                .keys()
                .filter(|k| output.contains_key(*k))
                .count()
        });
    let registry = Registry {
        items: Vec::new(),
        output,
        report: tree.report,
    };
    if let Err(error) = registry.write(PathBuf::from(&out).as_path()) {
        eprintln!("publish: {error}");
        return ExitCode::from(1);
    }
    println!("wrote {out} as {version}, {added} files new to the store");
    ExitCode::SUCCESS
}
