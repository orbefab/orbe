//! `orbe`, the CLI. `orbe check` type-checks a scene, and `orbe lint` checks it, then warns of
//! what is likely wrong or unclear. `orbe nets` prints each net and the pins on it. `orbe facts`
//! prints what a person needs to build the circuit, `orbe draw` one picture aimed at what it
//! names, and `orbe pack` puts a page and its pictures in one file. `orbe sheet`
//! prints a build sheet from the scene. `orbe add`
//! downloads a part or a Block from the registry and writes it into the project. `orbe part`
//! prints one part or one Block, `orbe search` finds either, and `orbe blocks` lists the Blocks.
//! `orbe registry build` turns a folder of parts and
//! Blocks into a registry.
//! `orbe test` runs each test file's live commands in a fresh in-process session. The live
//! commands, such as `orbe open` and `orbe step`, drive a session that a background process
//! holds between commands. `orbe skills` prints the skills that tell an agent how to use it.

// Every line orbe prints leaves through `out`. These take the place of the standard macros in
// the whole crate, so no command prints text a scene, a part, a test or a registry wrote with
// a raw control, format or separator character, and a new command cannot forget to escape it.
// They take no warning or error: one is a `Text`, which has no `Display` and prints through
// `out::line`, so a long output cannot hide it.
macro_rules! print {
    ($($arg:tt)*) => { $crate::out::stdout(&format!($($arg)*)) };
}
macro_rules! println {
    () => { $crate::out::stdout("\n") };
    ($($arg:tt)*) => { $crate::out::stdout(&format!("{}\n", format_args!($($arg)*))) };
}
macro_rules! eprint {
    ($($arg:tt)*) => { $crate::out::stderr(&format!($($arg)*)) };
}
macro_rules! eprintln {
    () => { $crate::out::stderr("\n") };
    ($($arg:tt)*) => { $crate::out::stderr(&format!("{}\n", format_args!($($arg)*))) };
}

mod count;
mod diff;
mod draw;
mod facts;
#[cfg(unix)]
mod live;
#[cfg(unix)]
mod log;
#[cfg(not(unix))]
#[path = "log/off_unix.rs"]
mod log;
mod out;
mod pack;
mod part;
mod picture;
mod png;
mod project_file;
mod registry_client;
mod render;
mod screens;
mod sheet;
mod side_by_side;
mod skills;
mod sources;
mod stall;
mod tested;
mod verdict;

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Arg, ArgAction, CommandFactory, FromArgMatches, Parser, Subcommand};
use orbe_scene::{Diagnostic, Files, Rank, Text};
use orbe_session::test::{self, Report, StepPhase};
use render::{Render as RenderAsk, RenderLabels, RenderPieces, RenderView};
use serde_json::{Value, json};
use side_by_side::Ran;

/// What `orbe --version` prints after `orbe`. A build with the preview gate open says so, and
/// `scripts/release-build.sh` refuses to ship it.
const VERSION: &str = if orbe_scene::PREVIEW {
    concat!(env!("CARGO_PKG_VERSION"), " (preview)")
} else {
    env!("CARGO_PKG_VERSION")
};

#[derive(Parser)]
#[command(
    name = "orbe",
    version = VERSION,
    about = "A hardware simulator for agents",
    after_help = "An agent new to orbe runs `orbe skills get core` first."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Type-checks a scene and every part file it uses, and prints each finding.
    #[command(display_order = 1)]
    Check {
        /// The scene file, such as scene.jsonc. scene.jsonc when omitted.
        scene: Option<PathBuf>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Runs `check`, then on a scene that checks prints each warning of what is likely wrong
    /// or unclear. Warnings never fail it.
    #[command(display_order = 2)]
    Lint {
        /// The scene file, such as scene.jsonc. scene.jsonc when omitted.
        scene: Option<PathBuf>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Prints each net with its scene pins, and a breadboard strip as a range. A net with no DC
    /// path to ground is floating, except a board net lint leaves quiet, and a pin on no net is
    /// not connected. `orbe nets <net>` prints one net, named or by a pin on it.
    #[command(display_order = 3)]
    Nets {
        /// The scene file, such as scene.jsonc, and a net or a pin on it, such as `nano.D13`.
        /// scene.jsonc when no scene is named.
        #[arg(num_args = 0..=2)]
        words: Vec<String>,
        /// Add the pins inside boards and modules, and the nets only they share.
        #[arg(long)]
        all: bool,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Prints what a hand needs to build the scene: the hole of each leg and how to tell the
    /// legs apart, each wire with both ends and its colour, the rails, the power, and how to
    /// load the program. `orbe skills get instructions` says how to write a page from it.
    #[command(display_order = 4)]
    Facts {
        /// The scene file, such as scene.jsonc. scene.jsonc when omitted.
        scene: Option<PathBuf>,
        /// Write the whole text to this file, however long, and print its path.
        #[arg(long, value_name = "FILE", conflicts_with = "json")]
        out: Option<PathBuf>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Draws one picture of the scene at rest, aimed at the parts, wires and holes you name, for
    /// a page someone builds from. It prints the joints it drew, what it left out, and each wire
    /// something else hides. The names are those `orbe facts` prints.
    #[command(display_order = 4)]
    Draw(draw::Aim),
    /// Puts an HTML page's style and pictures inside it, so one file opens with no network,
    /// prints, and can be sent. `--start <folder>` writes a first page and its style to edit.
    #[command(display_order = 4)]
    Pack(pack::Pack),
    /// Prints a Markdown build sheet from the scene: the parts list with buy links, the wiring,
    /// the power and the bench checklist. `orbe facts` is what to write build instructions from.
    #[command(display_order = 4)]
    Sheet {
        /// The scene file, such as scene.jsonc. scene.jsonc when omitted.
        scene: Option<PathBuf>,
        /// Print one section only: parts, wiring, power or bench.
        #[arg(long, value_name = "SECTION", value_parser = sheet::section)]
        only: Option<sheet::Section>,
        /// Draw the layout and the wiring as PNG pictures into this folder, and link them.
        #[arg(long, value_name = "FOLDER")]
        pictures: Option<PathBuf>,
        /// Write the whole sheet to this file, however long, and print its path.
        #[arg(long, value_name = "FILE", conflicts_with = "json")]
        out: Option<PathBuf>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Downloads a part or a Block from the registry and writes it into the project, and
    /// records each part in orbe.jsonc with its version and hash. The project owns the copy.
    /// A part's dependencies are written inside its folder. A part already there at the
    /// version asked for is reported, and nothing is written for it.
    #[command(display_order = 4)]
    Add {
        /// Part ids, each with `@<version>` to pin one, such as `led-5mm@0.3.4`, or one Block
        /// id. The newest version is installed when none is pinned.
        ids: Vec<String>,
        /// The project folder. The nearest folder with orbe.jsonc at or above the current one,
        /// else the current one, by default. orbe.jsonc is written there when it has none.
        #[arg(short = 'C', value_name = "DIR", allow_hyphen_values = true)]
        dir: Option<PathBuf>,
        /// Print the files it would write, and write nothing.
        #[arg(long)]
        diff: bool,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Lists each part in orbe.jsonc with a newer version in the registry, each copy edited
    /// since it was published, and each folder that is gone. Writes nothing.
    #[command(display_order = 8)]
    Outdated {
        /// The project folder. The nearest folder with orbe.jsonc by default.
        #[arg(short = 'C', value_name = "DIR", allow_hyphen_values = true)]
        dir: Option<PathBuf>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Replaces each named part, or each part in orbe.jsonc with a newer version, with its
    /// newest version. A board and the parts inside it update as one unit. A copy edited since
    /// it was published stops the command, which prints what differs.
    #[command(display_order = 9)]
    Update {
        /// Part ids. Every part orbe.jsonc lists when none is named. A folder that is gone is
        /// written again only when named.
        ids: Vec<String>,
        /// The project folder. The nearest folder with orbe.jsonc by default.
        #[arg(short = 'C', value_name = "DIR", allow_hyphen_values = true)]
        dir: Option<PathBuf>,
        /// Replace a copy edited since it was published, and lose those edits.
        #[arg(long)]
        force: bool,
        /// Print what each replacement changes, and write nothing.
        #[arg(long)]
        diff: bool,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Prints one part, or one Block. The project's own copy in parts/<id>/, or a part of the
    /// project's own named as `./<folder>`, is read first, and the card says when that copy
    /// was edited since it was published. Otherwise the registry's newest.
    #[command(
        display_order = 5,
        args_conflicts_with_subcommands = true,
        arg_required_else_help = true
    )]
    Part {
        #[command(subcommand)]
        command: Option<PartCommand>,
        /// An id, such as `led-5mm`, a Block id, such as `nano-led-fade`, or `./<folder>`. A
        /// whole word of exactly one id, such as `1n4007`, names it.
        id: Option<String>,
        /// Add what each value and rating rests on: the sheet, page and basis, or the estimate.
        #[arg(long)]
        sources: bool,
        /// Print each note of the parts inside a board whole, not only its title.
        #[arg(long)]
        notes: bool,
        /// Print a Block's scene, sketch, tests and README, and add nothing to the project.
        #[arg(long, conflicts_with_all = ["sources", "notes"])]
        files: bool,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Finds parts and Blocks in the registry whose id, title, summary or tags hold every word.
    /// A part also matches its maker and number. A part the registry's `unlisted` names is left out.
    /// With no words, lists every offered part, grouped by its first category, then the Blocks.
    #[command(display_order = 6)]
    Search {
        /// Words to match. Every word must appear. With no words, lists every offered part and the Blocks.
        words: Vec<String>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Lists the Blocks in the registry.
    #[command(display_order = 7)]
    Blocks {
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Runs each test file, a transcript of live commands, in a fresh session, and stops a file
    /// at its first failed line.
    #[command(display_order = 22)]
    Test {
        /// Test files, or project folders whose tests/*.test run. The current folder by default.
        paths: Vec<PathBuf>,
        /// Print every command with its reply.
        #[arg(short, long)]
        verbose: bool,
        /// Wall-time limit for each `step` line, such as `300s`. 120s by default.
        #[arg(long, value_name = "DURATION")]
        step_timeout: Option<String>,
        /// Files run at once: up to 4, on half the processor's threads. A smaller <N> runs fewer,
        /// and 1 runs them one by one. The results are the same.
        #[arg(long, value_name = "N")]
        jobs: Option<NonZeroUsize>,
        /// Save the new screen a test shows as this file, such as `tests/hello.screen`, after a
        /// look at its picture. Takes several.
        #[arg(long, value_name = "SCREEN", num_args = 1..)]
        accept: Vec<String>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Opens a viewer on a running session: a page the session's process serves on 127.0.0.1,
    /// in the default browser. Prints the page's URL.
    #[command(display_order = 21, after_help = SHOW_HELP)]
    Show {
        /// The project's session, instead of ORBE_SESSION or its default name.
        #[arg(long, value_name = "NAME")]
        session: Option<String>,
        /// Print the URL, and open no browser. For a script or a remote shell.
        #[arg(long)]
        no_browser: bool,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Draws a PNG picture of a running session's layout, as the viewer shows it now: each
    /// part, its lit LEDs and screens, and the wires. Prints the file it wrote.
    #[command(display_order = 21, after_help = RENDER_HELP)]
    Render {
        /// Which way the camera looks: the viewer's 3D view, straight down, or level from the
        /// front.
        #[arg(long, value_enum, default_value = "iso")]
        view: RenderView,
        /// Frame one part, such as `@led1`, and what sits on it.
        #[arg(long, value_name = "REF")]
        focus: Option<String>,
        /// What the labels name: each part, the hole or pin each wire end goes into, the pins
        /// each wire end reaches, or nothing.
        #[arg(long, value_enum, default_value = "parts")]
        labels: RenderLabels,
        /// How a printed part such as a case draws: see-through, solid, hidden, or solid and
        /// cut level halfway up.
        #[arg(long, value_enum, default_value = "see")]
        pieces: RenderPieces,
        /// The PNG file to write.
        #[arg(long, value_name = "FILE", default_value = "render.png")]
        out: PathBuf,
        /// The picture's size in pixels.
        #[arg(long, value_name = "WxH", default_value = "1280x960", value_parser = picture_size)]
        size: (usize, usize),
        /// A catalog card: a clear background, no floor, framed tight on the 3D view.
        #[arg(long, hide = true)]
        card: bool,
        /// The project's session, instead of ORBE_SESSION or its default name.
        #[arg(long, value_name = "NAME")]
        session: Option<String>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Builds registries of parts and Blocks.
    #[command(display_order = 24)]
    Registry {
        #[command(subcommand)]
        command: RegistryCommand,
    },
    /// Prints the skills that tell an agent how to use orbe.
    #[command(display_order = 23)]
    Skills {
        #[command(subcommand)]
        command: SkillsCommand,
    },
    /// Prints what orbe did in this project while its log was on, the newest entries that fit:
    /// each command with its answer, what a person did on the page, and how the scene and the
    /// sketch changed. The log stays on this computer.
    #[command(display_order = 25, after_help = LOG_HELP)]
    Log {
        /// `on` or `off` for this project, `all` for every entry, or a number for one, whole.
        what: Option<String>,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// The session's background process, which `orbe open` starts.
    #[command(hide = true)]
    Daemon {
        #[arg(long)]
        session: String,
    },
}

#[derive(Subcommand)]
enum PartCommand {
    /// Copies a part into `./<new-name>/`, a part of the project's own a scene names as
    /// `"type": "./<new-name>"`, to change it there. The project's copy in parts/<id>/ is
    /// copied when it has one, else the registry's newest.
    Copy {
        /// The part to copy, such as `led-5mm`.
        id: String,
        /// The new folder's name, such as `my-led`.
        new_name: String,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum RegistryCommand {
    /// Writes the registry `<SRC>/registry.jsonc` names, of the parts in `<SRC>/parts/` and the
    /// Blocks in `<SRC>/blocks/`, into the empty folder `<OUT>`: an index, one record per item
    /// version, and each file once by its SHA-256. Prints the file count, and warns of what
    /// parts and Blocks lack and of hidden or large files they publish.
    Build {
        /// The folder that holds `registry.jsonc`, `parts/` and `blocks/`, such as this repo's root.
        src: PathBuf,
        /// The folder to write. It must be missing or empty.
        out: PathBuf,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
}

#[derive(Subcommand)]
enum SkillsCommand {
    /// Lists the skills with what each covers.
    List {
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Prints one skill, such as `core`.
    Get {
        name: String,
        /// Print one JSON envelope instead of text.
        #[arg(long)]
        json: bool,
    },
}

/// The live commands parse their own words, from the table in `orbe-session`. Clap only
/// describes them, so `orbe --help` and `orbe <command> --help` list them.
fn cli() -> clap::Command {
    let live = orbe_session::COMMANDS
        .iter()
        .zip(10..)
        .map(|(spec, order)| live_help(spec).display_order(order));
    Cli::command().subcommands(live)
}

const LIVE_HELP: &str = "Refs: @btn1, @nano.D13, @led1.i, @led1.brightness. Conditions: @led1 lit, @led1 dim, @nano.D13 high, @led1.brightness '>' 2mA, serial contains \"text\", no diagnostics. Durations: 100ms, 1.5ms, 20us, 2m. `orbe skills get core` explains each.";

const RENDER_HELP: &str = "The picture shows the session at its present time, as a viewer that joins now sees it: lit LEDs glow and screens show their pixels. Labels move aside so none covers another. A relative --out is from the current folder. --json adds where the camera stood.";
const LOG_HELP: &str = "The log is off until `orbe log on`. ORBE_LOG=1 in the environment keeps one in every project. It lies in the project's .orbe/log folder, which git ignores, and deleting that folder deletes it. Wi-Fi passwords are hidden in it, but read it before you share it.";
const SHOW_HELP: &str = "The URL holds a token that only this session's process accepts. Give the address to the user of this machine, and do not share it beyond this machine. Several viewers may watch one session. Closing the page leaves the session running, and `orbe close` ends the viewers too. A person can press buttons in the page, and `play` and `pause` there are the CLI's own. ORBE_VIEWER_DIR serves a built page's folder in place of the one built into orbe. An orbe built without the page says how to build it.";

const SWITCH_HELP: &str = "The input lands at the session's time t, and reads show it after t. A switch bounces for its `bounce` after an input, and the next input lands after that. The reply gives the time.";

fn live_help(spec: &orbe_session::Spec) -> clap::Command {
    let usage: Vec<String> = spec
        .usage
        .split(" | ")
        .map(|form| format!("orbe {form} [OPTIONS]"))
        .collect();
    let mut command = clap::Command::new(spec.name)
        .about(spec.about.trim_end_matches('.'))
        .override_usage(usage.join("\n       "))
        .arg(
            Arg::new("session")
                .long("session")
                .value_name("NAME")
                .help("The project's session, instead of ORBE_SESSION or its default name"),
        )
        .arg(
            Arg::new("json")
                .long("json")
                .action(ArgAction::SetTrue)
                .help("Print one JSON envelope instead of text"),
        );
    if ["press", "release"].contains(&spec.name) {
        command = command.after_help(SWITCH_HELP);
    } else if ["<ref>", "<condition>", "<duration>"]
        .iter()
        .any(|word| spec.usage.contains(word))
    {
        command = command.after_help(LIVE_HELP);
    }
    if spec.name == "open" {
        command = command
            .after_help("Give the address to the user of this machine, and do not share it beyond this machine.")
            .arg(
                Arg::new("headed")
                    .long("headed")
                    .action(ArgAction::SetTrue)
                    .help("Then run `orbe show`, which opens a viewer on the session. When `show` fails, the session stays open"),
            )
            .arg(
                Arg::new("no-browser")
                    .long("no-browser")
                    .action(ArgAction::SetTrue)
                    .help("With --headed, print the viewer's URL and open no browser. For a script or a remote shell"),
            );
    }
    if spec.name == "close" {
        command = command.arg(
            Arg::new("all")
                .long("all")
                .action(ArgAction::SetTrue)
                .help("Close every session of this project, and name those of other projects"),
        );
    }
    command
}

use orbe_session::{EXIT_FAILED as FAILED, EXIT_IO as IO, EXIT_USAGE as USAGE};

fn main() -> ExitCode {
    let whole = || {
        let code = run();
        out::flush();
        code
    };
    let code = match std::panic::catch_unwind(whole) {
        Ok(code) => code,
        Err(panic) => {
            log::end(CRASHED);
            std::panic::resume_unwind(panic);
        }
    };
    // An `ExitCode` does not give its number.
    let number = (0..=u8::MAX).find(|number| ExitCode::from(*number) == code);
    ExitCode::from(log::end(number.unwrap_or(FAILED)))
}

/// The exit code of a program that panics.
const CRASHED: u8 = 101;

/// Holds the text a command prints, so a long one goes to a file. `skills get` prints whole,
/// and so does the session's own process, which prints nothing a person reads.
fn hold_output(args: &[OsString]) {
    let words: Vec<&str> = args.iter().skip(1).filter_map(|a| a.to_str()).collect();
    let command = words
        .iter()
        .find(|w| !w.starts_with('-'))
        .copied()
        .unwrap_or("orbe");
    let skill = command == "skills" && words.contains(&"get");
    // `test` prints each file's result as it ends, so it is not held.
    if !skill
        && !["daemon", "test"].contains(&command)
        && command.chars().all(|c| c.is_ascii_lowercase())
    {
        out::hold(command);
    }
}

fn run() -> ExitCode {
    install_panic_hook();
    let mut args: Vec<OsString> = std::env::args_os().collect();
    log::begin(&args);
    if args.iter().skip(1).any(|arg| arg.to_str().is_none()) {
        eprintln!("error[usage]: orbe takes UTF-8 arguments");
        return ExitCode::from(USAGE);
    }
    if let Some(words) = flag_before_command(&args[1..]) {
        args.truncate(1);
        args.extend(words);
    }
    hold_output(&args);
    if args.get(1).is_some_and(|a| a == "help") {
        let words = args.len();
        args.retain(|a| a != "--help" && a != "-h");
        if args.len() == 2 && words > 2 {
            args.push("help".into());
        }
    }
    if let Some(spec) = args
        .get(1)
        .and_then(|n| n.to_str())
        .and_then(orbe_session::spec)
    {
        let args: Result<Vec<String>, _> = args
            .iter()
            .skip(2)
            .map(|a| a.clone().into_string())
            .collect();
        let Ok(args) = args else {
            eprintln!("error[usage]: `orbe {}` takes UTF-8 arguments", spec.name);
            return ExitCode::from(USAGE);
        };
        if flag_words(spec.name, &args).any(|arg| arg == "--help" || arg == "-h") {
            let help = cli().try_get_matches_from(["orbe", spec.name, "--help"]);
            return usage(help.expect_err("--help stops the parse"));
        }
        return live_command(spec, &args);
    }
    let parsed = cli()
        .try_get_matches_from(args)
        .and_then(|matches| Cli::from_arg_matches(&matches));
    match parsed {
        Ok(cli) => match cli.command {
            Command::Check { scene, json } => check(&scene_or_default(scene), json),
            Command::Lint { scene, json } => lint(&scene_or_default(scene), json),
            Command::Nets { words, all, json } => {
                let (scene, net) = scene_and_net(words);
                nets(&scene_or_default(scene), net.as_deref(), all, json)
            }
            Command::Facts { scene, out, json } => {
                facts::facts(&scene_or_default(scene), out.as_deref(), json)
            }
            Command::Draw(aim) => draw::draw(&scene_or_default(aim.scene.clone()), &aim),
            Command::Pack(pack) => pack::pack(&pack),
            Command::Sheet {
                scene,
                only,
                pictures,
                out,
                json,
            } => sheet::sheet(
                &scene_or_default(scene),
                only,
                json,
                pictures.as_deref(),
                out.as_deref(),
            ),
            Command::Add {
                ids,
                dir,
                diff,
                json,
            } => finish(registry_client::add(dir.as_deref(), &ids, diff), json),
            Command::Outdated { dir, json } => {
                finish(registry_client::updates::outdated(dir.as_deref()), json)
            }
            Command::Update {
                ids,
                dir,
                force,
                diff,
                json,
            } => finish(
                registry_client::updates::update(dir.as_deref(), &ids, force, diff),
                json,
            ),
            Command::Part {
                command: Some(PartCommand::Copy { id, new_name, json }),
                ..
            } => finish(registry_client::updates::copy(&id, &new_name), json),
            Command::Part {
                command: None,
                id: Some(id),
                files: true,
                json,
                ..
            } => finish(registry_client::block_files(&id), json),
            Command::Part {
                command: None,
                id: Some(id),
                sources,
                notes,
                json,
                ..
            } => show_part(&id, part::More { sources, notes }, json),
            Command::Part { json, .. } => finish(
                registry_client::Outcome::Fail(registry_client::Fail {
                    code: "usage",
                    message: "name a part or a Block".into(),
                    hint: "orbe part led-5mm".into(),
                    exit: USAGE,
                }),
                json,
            ),
            Command::Search { words, json } => search_parts(&words, json),
            Command::Blocks { json } => list_blocks(json),
            Command::Test {
                paths,
                verbose,
                step_timeout,
                jobs,
                accept,
                json,
            } => {
                let limit = step_timeout.as_deref();
                run_tests(&paths, verbose, limit, jobs, &accept, json)
            }
            Command::Skills { command } => print_skill(command),
            Command::Registry {
                command: RegistryCommand::Build { src, out, json },
            } => build_registry(&src, &out, json),
            Command::Show {
                session,
                no_browser,
                json,
            } => show(session.as_deref(), json, !no_browser),
            Command::Render {
                view,
                focus,
                labels,
                pieces,
                out,
                size: (width, height),
                card,
                session,
                json,
            } => render(
                session.as_deref(),
                RenderAsk {
                    shown: out.display().to_string(),
                    out,
                    view,
                    focus,
                    labels,
                    pieces,
                    width,
                    height,
                    card,
                },
                json,
            ),
            Command::Log { what, json } => log::log(what.as_deref(), json),
            Command::Daemon { session } => daemon(&session),
        },
        Err(err) => usage(err),
    }
}

/// What one word of a live command is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    /// A flag, a word that starts with `-` where the command reads no text.
    Flag,
    /// The value of the flag before it, as the name after `--session`.
    Value,
    /// A lone `--`, which ends the flags.
    End,
    /// One of the command's own words.
    Operand,
}

/// Reads a live command's words, `args` after its name, with one rule. A word that starts with
/// `-` is a flag, wherever it stands, except where the command reads text. That is the word
/// right after `contains`, an LCD line's text, an MQTT topic and payload, and a `set` value,
/// which [`orbe_session::takes_text`] names. There a word is the command's own, so
/// `orbe expect serial contains --json` looks for the text `--json`. A lone `--` outside text
/// ends the flags, and every word after it is the command's own. `step` reads `--until` as its
/// first word and takes `--timeout` with a value.
pub(crate) fn live_words(name: &str, args: &[String]) -> Vec<Word> {
    let mut words = Vec::with_capacity(args.len());
    let mut operands: Vec<&str> = Vec::new();
    let mut ended = false;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let word = if ended
            || orbe_session::takes_text(name, &operands)
            || !arg.starts_with('-')
            || arg == "-"
            || name == "step" && arg == "--until" && operands.is_empty()
        {
            Word::Operand
        } else if arg == "--" {
            Word::End
        } else {
            Word::Flag
        };
        words.push(word);
        match word {
            Word::Operand => operands.push(arg),
            Word::End => ended = true,
            Word::Flag
                if (arg == "--session"
                    || name == "step" && arg == "--timeout"
                    || name == "get" && arg == "--out")
                    && args.next().is_some() =>
            {
                words.push(Word::Value);
            }
            _ => {}
        }
    }
    words
}

/// The flags a live command shares with every other, each with its value.
#[cfg(any(unix, test))]
pub(crate) type Flags<'a> = Vec<(&'a str, Option<&'a str>)>;

/// A live command's words, and its [`Flags`], as [`live_words`] reads them. `open` and `step`
/// keep a `--` that ends the flags, since their parsers read words that start with `-`. So
/// `step` never reads `--until` or `--timeout` after it as its own. A flag the command does not
/// share stays among its words, where its parser names it. `step` reads its `--timeout` last, so
/// the flag moves after the condition.
#[cfg(any(unix, test))]
pub(crate) fn split_live<'a>(name: &str, args: &'a [String]) -> (Vec<String>, Flags<'a>) {
    let shared = |flag: &str| match flag {
        "--json" | "--session" => true,
        "--all" => name == "close",
        "--headed" | "--no-browser" => name == "open",
        "--edges" => name == "step" || name == "pause",
        "--art" | "--out" => name == "get",
        _ => {
            flag.starts_with("--session=")
                || (name == "step" || name == "pause") && flag.starts_with("--edges=")
                || name == "get" && flag.starts_with("--out=")
        }
    };
    let (mut words, mut flags, mut last) = (Vec::new(), Vec::new(), Vec::new());
    let mut args = args.iter().zip(live_words(name, args)).peekable();
    while let Some((arg, word)) = args.next() {
        let value = args
            .next_if(|(_, word)| *word == Word::Value)
            .map(|(value, _)| value.as_str());
        match word {
            Word::Operand => words.push(arg.clone()),
            Word::End if name == "open" || name == "step" => words.push(arg.clone()),
            Word::End | Word::Value => {}
            Word::Flag if shared(arg) => flags.push((arg.as_str(), value)),
            Word::Flag
                if name == "step" && (arg == "--timeout" || arg.starts_with("--timeout=")) =>
            {
                last.push(arg.clone());
                last.extend(value.map(String::from));
            }
            Word::Flag => words.push(arg.clone()),
        }
    }
    words.extend(last);
    (words, flags)
}

/// A live command's flags, as [`live_words`] reads them.
pub(crate) fn flag_words<'a>(name: &str, args: &'a [String]) -> impl Iterator<Item = &'a String> {
    args.iter()
        .zip(live_words(name, args))
        .filter(|(_, word)| *word == Word::Flag)
        .map(|(arg, _)| arg)
}

/// The flags that take the next word as their value, so that word is never the command name.
const VALUED: [&str; 8] = [
    "--session",
    "-C",
    "--timeout",
    "--until",
    "--step-timeout",
    "--jobs",
    "--out",
    "--only",
];

/// A flag before the command name, as in `orbe --json open`, moves next to that name.
/// Only a word that starts with `-` is skipped on the way to the command, plus the word
/// after a flag in [`VALUED`]. Any other word stays where it was, and clap reports it. A repeat of
/// a flag a clap command takes once is left out.
/// The flags land before a `--` on a clap command, and right after a live command's name, before
/// any word it reads as text. `--help` and `--version`, and their short forms, stay in front.
/// `None` when the words already start with the command, hold no command after those flags,
/// or are not UTF-8.
fn flag_before_command(args: &[OsString]) -> Option<Vec<OsString>> {
    let words: Vec<&str> = args.iter().map(|a| a.to_str()).collect::<Option<_>>()?;
    let first = words.first()?;
    if !first.starts_with('-') || ["-h", "--help", "-V", "--version"].contains(first) {
        return None;
    }
    let commands = cli();
    let mut at = 0;
    loop {
        let word = words.get(at)?;
        if commands.find_subcommand(word).is_some() {
            break;
        }
        if !word.starts_with('-') {
            return None;
        }
        at += if VALUED.contains(word) { 2 } else { 1 };
    }
    let mut command = commands.find_subcommand(words[at])?;
    for word in &words[at + 1..] {
        match command.find_subcommand(word) {
            Some(sub) => command = sub,
            None => break,
        }
    }
    let live = orbe_session::spec(words[at]).is_some();
    let takes_once = |flag: &str| {
        !live
            && command.get_arguments().any(|arg| {
                names(arg, flag)
                    && matches!(
                        arg.get_action(),
                        ArgAction::Set | ArgAction::SetTrue | ArgAction::SetFalse
                    )
            })
    };
    let mut line: Vec<&str> = words[at..].to_vec();
    let mut insert = if live {
        1
    } else {
        line.iter()
            .position(|word| *word == "--")
            .unwrap_or(line.len())
    };
    let mut before = words[..at].iter().copied();
    while let Some(flag) = before.next() {
        let unit: Vec<&str> = if VALUED.contains(&flag) {
            [flag].into_iter().chain(before.next()).collect()
        } else {
            vec![flag]
        };
        if takes_once(flag) && line.windows(unit.len()).any(|w| w == unit) {
            continue;
        }
        line.splice(insert..insert, unit.iter().copied());
        insert += unit.len();
    }
    Some(line.into_iter().map(OsString::from).collect())
}

/// Whether `flag`, such as `--json`, `--session=x` or `-Cdir`, is `arg`.
fn names(arg: &Arg, flag: &str) -> bool {
    match flag.strip_prefix("--") {
        Some(long) => arg.get_long() == long.split('=').next(),
        None => flag
            .chars()
            .nth(1)
            .is_some_and(|c| arg.get_short() == Some(c)),
    }
}

/// A usage error with `--json` is one envelope on stdout. Help and version stay clap's. A
/// message that quotes an argument holding a control, format or separator character prints
/// through [`out`], without clap's colours, so the argument cannot drive the terminal.
fn usage(err: clap::Error) -> ExitCode {
    let json = std::env::args_os()
        .any(|arg| arg == "--json" || arg.as_encoded_bytes().starts_with(b"--json="));
    let text = err.to_string();
    if json && err.exit_code() == i32::from(USAGE) {
        print_json(&json!({
            "ok": false,
            "error": { "code": "usage", "message": text.trim().to_string() }
        }));
        return ExitCode::from(USAGE);
    }
    if orbe_registry::control_char(&text).is_some() {
        if err.use_stderr() {
            out::stderr(&text);
        } else {
            out::stdout(&text);
        }
        return ExitCode::from(u8::try_from(err.exit_code()).unwrap_or(USAGE));
    }
    log::said(err.use_stderr(), &text);
    log::end(u8::try_from(err.exit_code()).unwrap_or(USAGE));
    err.exit();
}

#[cfg(unix)]
fn live_command(spec: &orbe_session::Spec, args: &[String]) -> ExitCode {
    live::main(spec, args)
}

#[cfg(unix)]
fn daemon(session: &str) -> ExitCode {
    live::daemon(session)
}

#[cfg(unix)]
fn show(session: Option<&str>, json: bool, browser: bool) -> ExitCode {
    live::show(session, json, browser)
}

#[cfg(unix)]
fn render(session: Option<&str>, ask: RenderAsk, json: bool) -> ExitCode {
    live::render(session, ask, json)
}

#[cfg(not(unix))]
fn render(_session: Option<&str>, _ask: RenderAsk, _json: bool) -> ExitCode {
    eprintln!("error[usage]: `orbe render` needs Unix for now");
    ExitCode::from(USAGE)
}

/// `--size`'s `WxH`, each side 1 to [`orbe_render::MAX_SIDE`] pixels.
fn picture_size(text: &str) -> Result<(usize, usize), String> {
    let (w, h) = text
        .split_once('x')
        .ok_or_else(|| format!("`{text}` is not a size such as 1280x960"))?;
    let side = |s: &str| {
        s.parse::<usize>()
            .ok()
            .filter(|n| (1..=orbe_render::MAX_SIDE).contains(n))
            .ok_or_else(|| {
                format!(
                    "each side of `{text}` is 1 to {} pixels",
                    orbe_render::MAX_SIDE
                )
            })
    };
    Ok((side(w)?, side(h)?))
}

#[cfg(not(unix))]
fn live_command(spec: &orbe_session::Spec, args: &[String]) -> ExitCode {
    let message = format!("`orbe {}` needs Unix for now", spec.name);
    let hint = format!(
        "write `{}` in a tests/<name>.test file and run `orbe test`",
        spec.usage
    );
    if flag_words(spec.name, args).any(|arg| arg == "--json") {
        print_json(&json!({
            "ok": false,
            "error": { "code": "usage", "message": message, "hint": hint }
        }));
    } else {
        eprintln!("error[usage]: {message}\n  hint: {hint}");
    }
    ExitCode::from(USAGE)
}

#[cfg(not(unix))]
fn daemon(_session: &str) -> ExitCode {
    eprintln!("error[usage]: the session process needs Unix for now");
    ExitCode::from(USAGE)
}

/// A write to a closed pipe exits 0. Any other panic keeps the default report and exit 101.
fn install_panic_hook() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let text = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");
        let broken = text.contains("Broken pipe")
            || text.contains("os error 32")
            || info
                .payload()
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::BrokenPipe);
        if broken {
            log::end(0);
            std::process::exit(0);
        }
        // A panic message can quote text a project wrote. One that holds a control character
        // prints through `out`, as every other line does.
        let shown = info.to_string();
        if orbe_registry::control_char(&shown).is_some() {
            out::stderr(&format!("{shown}\n"));
            return;
        }
        log::said(true, &format!("{shown}\n"));
        default(info);
    }));
}

#[cfg(not(unix))]
fn show(_session: Option<&str>, _json: bool, _browser: bool) -> ExitCode {
    eprintln!("error[usage]: `orbe show` needs Unix for now");
    ExitCode::from(USAGE)
}

/// Whether `path` ends in a separator or in `/.`, which the names of a path drop.
fn names_a_folder(path: &Path) -> bool {
    let bytes = path.as_os_str().as_encoded_bytes();
    let sep = |byte: &u8| std::path::is_separator(char::from(*byte));
    match bytes {
        [.., last] if sep(last) => true,
        [.., before, b'.'] => sep(before),
        _ => false,
    }
}

/// Every test file the paths name, with its project folder: a file itself, or a folder's
/// tests/*.test, sorted. A named path is followed only as [`test::reach`] follows it, inside
/// its project, and a folder's tests/ is listed only inside that project.
fn test_files(paths: &[PathBuf]) -> Result<Vec<test::Located>, (u8, String, String)> {
    let paths = if paths.is_empty() {
        vec![PathBuf::from(".")]
    } else {
        paths.to_vec()
    };
    let cwd = test::cwd().map_err(|error| {
        (
            IO,
            format!("cannot read the working folder: {error}"),
            "run `orbe test` from a folder that exists".to_string(),
        )
    })?;
    let missing = |path: &Path| {
        (
            IO,
            format!("no test file or folder at {}", path.display()),
            "name a .test file or a project folder".to_string(),
        )
    };
    let usage = |(message, hint): (String, String)| (USAGE, message, hint);
    let disk = Files::disk();
    let mut files = Vec::new();
    for path in &paths {
        let full = cwd.join(path);
        let (kind, real, home) = match test::reach(&full) {
            test::Reached::NoProject => return Err(usage(test::in_no_project(path, &full))),
            test::Reached::Missing => return Err(missing(path)),
            test::Reached::Out => return Err(usage(test::leads_out(path))),
            // A path that ends in a separator, or in `/.`, names a folder, as the system
            // reads one, so a file named that way is not there.
            test::Reached::At { kind, .. }
                if kind != orbe_scene::Kind::Dir && names_a_folder(path) =>
            {
                return Err(missing(path));
            }
            test::Reached::At {
                kind,
                path: real,
                project,
            } => (kind, real, project),
        };
        match kind {
            orbe_scene::Kind::File => {
                let named = test::shown(&full, &cwd);
                files.push(test::locate(&named, &real, &home, &cwd).map_err(usage)?);
                continue;
            }
            orbe_scene::Kind::Dir => {}
            orbe_scene::Kind::Link | orbe_scene::Kind::Other => return Err(missing(path)),
        }
        let tests = real.join("tests");
        let shown = test::shown(&tests, &cwd);
        let unreadable = |error: std::io::Error| {
            (
                IO,
                format!("cannot read {}: {error}", shown.display()),
                "make the folder readable".to_string(),
            )
        };
        let entries = match disk.list_inside(&tests, &home) {
            Ok(Some(entries)) => entries,
            Ok(None) => {
                return Err((
                    USAGE,
                    format!(
                        "{} is a link that leads out of the project's folder, and orbe runs only the project's own tests",
                        shown.display()
                    ),
                    "copy the tests into the project's tests/ folder".to_string(),
                ));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(error) => return Err(unreadable(error)),
        };
        // A directory may be named `name.test`. It is not a test file. A link that leads out
        // of the folder is kept, so reading it refuses it by name.
        let mut found: Vec<(PathBuf, PathBuf)> = entries
            .into_iter()
            .filter(|path| path.extension().is_some_and(|ext| ext == "test"))
            .filter(|path| {
                matches!(
                    disk.reach_inside(path, &home),
                    Ok(Some((orbe_scene::Kind::File, _)) | None)
                )
            })
            .map(|path| (test::shown(&path, &cwd), path))
            .collect();
        if found.is_empty() {
            return Err((
                USAGE,
                format!("no tests in {}", shown.display()),
                format!(
                    "its real path is {}; write a tests/<name>.test file of live commands with `expect` lines",
                    tests.display()
                ),
            ));
        }
        found.sort();
        for (named, file) in found {
            files.push(test::locate(&named, &file, &home, &cwd).map_err(usage)?);
        }
    }
    Ok(files)
}

/// Wall time after which a running `orbe test` step prints a progress line to stderr, and then
/// again each [`STEP_PROGRESS_EVERY`], so the time it shows moves.
const STEP_PROGRESS_AFTER: std::time::Duration = std::time::Duration::from_secs(3);

/// How often a long `orbe test` step prints its progress again after the first line.
const STEP_PROGRESS_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

/// How long past its wall-time limit a `step` may go on before `orbe test` stops the run as
/// stuck. A step checks its limit after each 1 ms slice, so only one whose slice never ends
/// gets this far.
const STEP_STUCK_GRACE: std::time::Duration = std::time::Duration::from_secs(2);

/// How much longer than its limit and [`STEP_STUCK_GRACE`] `orbe test` waits on a step the
/// machine starved, for it to work as much processor time as it would have had by then on an
/// idle machine. In a debug build, `ORBE_TEST_STALL` sets it.
const STEP_STARVED: std::time::Duration = std::time::Duration::from_secs(20);

fn step_starved() -> std::time::Duration {
    #[cfg(debug_assertions)]
    {
        stall::test_duration("ORBE_TEST_STALL")
            .map(stall::wall)
            .filter(|wait| !wait.is_zero())
            .unwrap_or(STEP_STARVED)
    }
    #[cfg(not(debug_assertions))]
    {
        STEP_STARVED
    }
}

/// Watches each test `step` from another thread, so a step whose engine never finishes a slice,
/// and so never reads its wall-time limit, still ends. One that runs `budget` and
/// [`STEP_STUCK_GRACE`], with no slice in that grace, is stuck, unless the machine starved it,
/// as [`stall`] says. A starved
/// one is stuck once it works the processor time it would have had by then on an idle machine,
/// and past `starved` more orbe cannot tell. Each calls `ended`, since the step never gives its
/// thread back.
fn watch_test_steps(
    budget: std::time::Duration,
    starved: std::time::Duration,
    json: bool,
    ended: impl FnOnce(Stuck) + Send + 'static,
) -> stall::Watch {
    let limit = budget + STEP_STUCK_GRACE;
    stall::Watch::start(
        move |stalled| {
            // A step that just finished a slice reads its limit next, so it is due only once
            // its slice is quiet for the grace too. By then, on an idle machine, the slice would
            // have worked as long as it was quiet.
            let due = stalled.running >= limit && stalled.quiet >= STEP_STUCK_GRACE;
            let work = limit
                .saturating_sub(stalled.running.saturating_sub(stalled.quiet))
                .max(STEP_STUCK_GRACE);
            match stalled.judge(due, work) {
                stall::Look::Starved if stalled.running >= limit + starved => {
                    stall::Look::End(stall::Why::Unsure)
                }
                look => look,
            }
        },
        move |stalled| {
            if !json {
                eprintln!(
                    "{}: at t={} the step {}, so orbe waits up to {} s more for it to work that long before it calls the step stuck",
                    stalled.what,
                    stalled.at(),
                    stalled.starved_text(),
                    starved.as_secs(),
                );
            }
        },
        move |stalled, why| {
            let limit = orbe_session::Duration::from_ps(
                u64::try_from(budget.as_nanos())
                    .unwrap_or(u64::MAX)
                    .saturating_mul(1000),
            );
            let (message, hint) = if why == stall::Why::Unsure {
                (
                    format!(
                        "step stopped at t={} after the {limit} wall-time limit. It {}, so orbe cannot tell a stuck engine from a starved one",
                        stalled.at(),
                        stalled.starved_text(),
                    ),
                    "the machine is busy with other work; run the test again when it is not, or run `orbe test --step-timeout <duration>` for a longer limit",
                )
            } else {
                (
                    format!(
                        "step stopped responding at t={} after the {limit} wall-time limit. It {}, so the run ends here",
                        stalled.at(),
                        stalled.stuck_text(),
                    ),
                    "the engine is stuck inside this step, which is an orbe bug; report it with the scene, its firmware and this test",
                )
            };
            ended(Stuck {
                at: stalled.what,
                message,
                hint,
            });
        },
    )
}

/// A step the watch gave up on: its line, and what to say of it.
struct Stuck {
    at: String,
    message: String,
    hint: &'static str,
}

impl Stuck {
    /// Prints the `TIMEOUT` line that ends the whole run.
    fn print(&self, json: bool) {
        let Stuck { at, message, hint } = self;
        if json {
            print_json(&json!({
                "ok": false,
                "error": { "code": "step_timeout", "message": message, "hint": hint, "at": at },
            }));
        } else {
            println!("TIMEOUT {at}\n  error[step_timeout]: {message}\n    hint: {hint}");
        }
    }
}

/// When a long test step first prints its progress, and how often it prints it again. In a
/// debug build, `ORBE_TEST_STEP_PROGRESS` sets both.
fn step_progress() -> (std::time::Duration, std::time::Duration) {
    #[cfg(debug_assertions)]
    {
        std::env::var("ORBE_TEST_STEP_PROGRESS")
            .ok()
            .and_then(|value| orbe_session::Duration::parse(&value).ok())
            .map(|duration| std::time::Duration::from_nanos(duration.as_ps() / 1000))
            .filter(|duration| !duration.is_zero())
            .map_or((STEP_PROGRESS_AFTER, STEP_PROGRESS_EVERY), |every| {
                (every, every)
            })
    }
    #[cfg(not(debug_assertions))]
    {
        (STEP_PROGRESS_AFTER, STEP_PROGRESS_EVERY)
    }
}

fn resolve_step_budget(flag: Option<&str>) -> Result<std::time::Duration, (String, String)> {
    if let Some(text) = flag {
        let parsed = orbe_session::Duration::parse(text).map_err(|reason| {
            (
                format!("`--step-timeout {text}` is not a duration: {reason}"),
                "write a duration such as `--step-timeout 300s`".to_string(),
            )
        })?;
        let nanos = parsed.as_ps() / 1000;
        if nanos == 0 {
            return Err((
                "`--step-timeout` must be greater than 0".to_string(),
                "write a duration such as `--step-timeout 300s`".to_string(),
            ));
        }
        return Ok(std::time::Duration::from_nanos(nanos));
    }
    #[cfg(debug_assertions)]
    let env = std::env::var("ORBE_TEST_STEP_BUDGET").ok();
    #[cfg(not(debug_assertions))]
    let env: Option<String> = None;
    Ok(orbe_session::test_step_budget(
        env.as_deref(),
        orbe_session::TEST_STEP_BUDGET,
    ))
}

fn run_tests(
    paths: &[PathBuf],
    verbose: bool,
    step_timeout: Option<&str>,
    jobs: Option<NonZeroUsize>,
    accept: &[String],
    json: bool,
) -> ExitCode {
    let step_budget = match resolve_step_budget(step_timeout) {
        Ok(budget) => budget,
        Err((message, hint)) => {
            if json {
                print_json(&json!({
                    "ok": false,
                    "error": { "code": "usage", "message": message, "hint": hint }
                }));
            } else {
                eprintln!("error[usage]: {message}\n  hint: {hint}");
            }
            return ExitCode::from(USAGE);
        }
    };
    let files = match test_files(paths) {
        Ok(files) => files,
        Err((code, message, hint)) => {
            let name = if code == IO { "io_error" } else { "usage" };
            if json {
                print_json(&json!({
                    "ok": false,
                    "error": { "code": name, "message": message, "hint": hint }
                }));
            } else {
                eprintln!("error[{name}]: {message}\n  hint: {hint}");
            }
            return ExitCode::from(code);
        }
    };
    // Read before any runs, so none runs past one that cannot be read.
    let mut tests = Vec::new();
    let mut unread = None;
    for located in &files {
        let why = match located.read(&Files::disk()) {
            Ok(Some(text)) => {
                tests.push((located.clone(), text));
                continue;
            }
            Ok(None) => "it is a link that leads out of the project's folder, and orbe runs only the project's own tests".to_string(),
            Err(error) => error.to_string(),
        };
        unread = Some(format!("{}: {why}", located.file.display()));
        break;
    }
    let accept = match screens::named(accept, &tests) {
        Ok(accept) => accept,
        Err(fail) => return finish(registry_client::Outcome::Fail(fail), json),
    };
    let accepts = accept.clone();
    let roots: BTreeSet<&PathBuf> = files.iter().map(|file| &file.root).collect();
    let last: Vec<_> = roots.into_iter().flat_map(|at| picture::take(at)).collect();
    let mut started = tested::Started::now(&files);
    let at_once = side_by_side::at_once(jobs, tests.len());
    let names = tests.iter().map(|(test, _)| test.file.clone()).collect();
    let (progress_after, progress_every) = step_progress();
    let seams = stall::Seams::from_env();
    // Runs one test file, and gives its speed too when that is below real time.
    let run = move |at: usize, stuck| {
        let (located, text): &(test::Located, String) = &tests[at];
        let (file, root) = (&located.file, &located.root);
        let watch = watch_test_steps(step_budget, step_starved(), json, stuck);
        let mut next_progress = progress_after;
        // Each step's simulated and wall time, summed, for the file's speed.
        let (mut step_from, mut step_wall) = (0, std::time::Duration::ZERO);
        let (mut sim_ps, mut wall) = (0, std::time::Duration::ZERO);
        let mut report = test::run_with(
            Files::disk(),
            file,
            text,
            root,
            step_budget,
            &accept,
            &mut |update| {
                match update.phase {
                    StepPhase::Start => {
                        (step_from, step_wall) = (update.t_ps, std::time::Duration::ZERO);
                        next_progress = progress_after;
                        watch.arm(
                            format!("{}:{}: {}", file.display(), update.line, update.text),
                            update.t_ps,
                        );
                    }
                    StepPhase::Slice => {
                        step_wall = update.elapsed;
                        seams.work();
                        watch.beat(update.t_ps);
                        seams.hang(update.t_ps, false);
                    }
                    StepPhase::End => {
                        watch.disarm();
                        sim_ps += update.t_ps.saturating_sub(step_from);
                        wall += step_wall;
                    }
                }
                if !json
                    && update.phase == StepPhase::Slice
                    && update.elapsed >= next_progress
                    && update.elapsed < step_budget
                    && update.t_ps < update.end_ps
                {
                    next_progress = update.elapsed + progress_every;
                    eprintln!(
                        "{}:{}: still running at {} after {} s",
                        file.display(),
                        update.line,
                        orbe_session::time_text(update.t_ps),
                        update.elapsed.as_secs(),
                    );
                }
            },
        );
        // A test's reply names the command a shell runs, as a live session's does.
        if let Some(error) = report
            .lines
            .last_mut()
            .and_then(|line| line.reply.error.as_mut())
            .filter(|error| error.code == orbe_session::Code::Stopped)
        {
            error.hint = error.hint.replacen("`snapshot`", "`orbe snapshot`", 1);
        }
        (report, orbe_session::below_real_time(sim_ps, wall))
    };
    let mut runs = side_by_side::Runs::new(names, at_once, json, std::sync::Arc::new(run));
    let mut reports: Vec<Report> = Vec::new();
    let (mut shown, mut drawn) = (Vec::new(), BTreeSet::new());
    while let Some(ran) = runs.next() {
        let (report, speed) = match ran {
            Ran::Ended(report, speed) => (*report, speed),
            Ran::Stuck(stuck) => {
                stuck.print(json);
                return ExitCode::from(FAILED);
            }
            Ran::Panicked(panic) => std::panic::resume_unwind(panic),
        };
        if !json {
            // With `--accept`, a test's result waits until all have run.
            if accepts.is_empty() {
                let screen = screens::shown(&files[reports.len()], &report, &mut drawn);
                print_report(&report, screen.as_ref(), verbose);
                shown.push(screen);
            }
            // Wall time is not a result, so it goes to stderr.
            if let Some(speed) = speed {
                eprintln!(
                    "{}: ran at {}",
                    report.file.display(),
                    orbe_session::real_time_text(speed)
                );
            }
        }
        reports.push(report);
    }
    if let Some(unread) = unread {
        return io_exit(&unread, json);
    }
    if at_once > 1 && !json {
        eprintln!("Ran {at_once} test files at a time. Results are the same as one by one.");
    }
    // A picture counts as seen, so it is drawn only when what names it is printed too.
    for (located, report) in files.iter().zip(&reports).skip(shown.len()) {
        shown.push(screens::shown(located, report, &mut drawn));
    }
    let root = &files[0].root;
    let (saved, not_accepted) = screens::save(&accepts, root, &mut reports, &last, &mut drawn);
    started.wrote(&saved);
    if !json && !accepts.is_empty() {
        for (report, screen) in reports.iter().zip(&shown) {
            print_report(report, screen.as_ref(), verbose);
        }
    }
    let exit = reports.iter().map(Report::exit).max().unwrap_or(0);
    let timed_out = reports.iter().filter(|r| r.timed_out()).count();
    let stopped = reports.iter().filter(|r| r.stopped()).count();
    let new = (shown.iter().flatten()).filter(|s| s.word == "NEW").count();
    let changed = shown.iter().flatten().count() - new;
    let passed = reports.iter().filter(|r| r.passed()).count();
    let failed = reports.len() - passed - timed_out - stopped - changed - new;
    let verdicts = verdict::verdicts(&reports, &started);
    if json {
        let tests = reports.iter().zip(&shown);
        print_json(&json!({
            "ok": passed == reports.len(),
            "data": {
                "passed": passed,
                "failed": failed,
                "changed": changed,
                "new": new,
                "accepted": saved,
                "not_accepted": not_accepted,
                "stopped": stopped,
                "timed_out": timed_out,
                "tests": tests.map(|(r, s)| report_json(r, s.as_ref(), verbose)).collect::<Vec<_>>(),
                "verdicts": verdicts.iter().map(|v| v.record.clone()).collect::<Vec<_>>(),
            },
        }));
    } else {
        let mut summary = format!("{passed} passed");
        let plain = changed + new == 0 && accepts.is_empty();
        for (count, word, always) in [
            (failed, "failed", plain),
            (changed, "changed", false),
            (new, "new", false),
            (stopped, "stopped", false),
            (timed_out, "timed out", false),
        ] {
            if count > 0 || always {
                summary.push_str(&format!(", {count} {word}"));
            }
        }
        if !saved.is_empty() {
            let (n, s) = (saved.len(), if saved.len() == 1 { "" } else { "s" });
            let saved = saved.join(", ");
            summary.push_str(&format!(". {n} new screen{s} accepted: {saved}"));
        }
        println!("{summary}");
        for why in &not_accepted {
            println!("  {why}");
        }
        for verdict in &verdicts {
            for line in &verdict.lines {
                println!("{line}");
            }
        }
    }
    ExitCode::from(exit)
}

fn print_report(report: &Report, shown: Option<&screens::Shown>, verbose: bool) {
    let file = report.file.display();
    let scene = if report.scenes.is_empty() {
        String::new()
    } else {
        format!(" ({})", report.scenes.join(", "))
    };
    if verbose {
        for line in &report.lines {
            println!("{file}:{}> {}", line.number, line.text);
            for text in line.reply.text().lines() {
                println!("  {text}");
            }
        }
    }
    if let Some(refused) = &report.refused {
        println!("FAIL {file}{scene}");
        for text in refused.text().lines() {
            println!("  {text}");
        }
        return;
    }
    let warnings = report.warnings();
    let problems = report.problems();
    let Some(failure) = report.failure() else {
        if problems.is_empty() {
            println!("PASS {file}{scene}");
        } else {
            println!("FAIL {file}{scene}: a build problem nothing accepted or expected");
            for problem in &problems {
                println!("  {}", problem.text().as_str());
            }
            println!(
                "  hint: fix the circuit or the firmware; accept a warning in the scene only when it is a choice the maker made, or expect it with `expect warning <code> @<pin>` in a test that provokes it"
            );
        }
        return;
    };
    let status = if report.timed_out() {
        "TIMEOUT"
    } else if report.stopped() {
        "STOPPED (orbe cannot run this)"
    } else {
        "FAIL"
    };
    let (status, text) = match shown {
        Some(shown) => (shown.word, &shown.text),
        None => (status, &failure.text),
    };
    println!("{status} {file}:{}{scene}: {text}", failure.number);
    if !verbose {
        let reply = shown.is_none().then(|| failure.reply.text());
        for text in reply.iter().flat_map(|reply| reply.lines()) {
            println!("  {text}");
        }
        if !warnings.is_empty() {
            println!("  warnings before it");
            for warning in &warnings {
                println!("    {warning}");
            }
        }
    }
}

fn report_json(report: &Report, shown: Option<&screens::Shown>, verbose: bool) -> Value {
    let mut entry = json!({ "file": report.file.display().to_string(), "ok": report.passed() });
    if let Some(shown) = shown {
        entry["screen"] = shown.json.clone();
    }
    if report.timed_out() {
        entry["timed_out"] = json!(true);
    }
    if let Some(scene) = report.scene() {
        entry["scene"] = json!(scene);
    }
    if report.scenes.len() > 1 {
        entry["scenes"] = json!(report.scenes);
    }
    if report.stopped() {
        entry["stopped"] = json!(true);
    }
    if let Some(refused) = &report.refused {
        entry["error"] = refused.json()["error"].clone();
    }
    let problems = report.problems();
    if !problems.is_empty() {
        entry["problems"] = json!(problems.iter().map(|d| &d.json).collect::<Vec<_>>());
    }
    let warnings = report.warnings();
    if !warnings.is_empty() {
        entry["warnings"] = json!(warnings);
    }
    if let Some(failure) = report.failure() {
        let reply = &failure.reply;
        let envelope = reply.json();
        entry["line"] = json!(failure.number);
        entry["command"] = json!(failure.text);
        entry["error"] = envelope["error"].clone();
        if let Some(check) = reply.check() {
            entry["expected"] = json!(check.expected);
            entry["actual"] = json!(check.actual.as_str());
        }
        if let Some(data) = envelope.get("data") {
            entry["data"] = data.clone();
        }
    }
    if verbose {
        // The full record, so each step lists every edge it ran.
        let every_edge = orbe_session::Show {
            edges: Some(Vec::new()),
            art: false,
        };
        entry["replies"] = report
            .lines
            .iter()
            .map(|l| json!({ "line": l.number, "command": l.text, "reply": l.reply.json_with(&every_edge) }))
            .collect();
    }
    entry
}

fn print_skill(command: SkillsCommand) -> ExitCode {
    match command {
        SkillsCommand::List { json: true } => {
            let skills: Vec<Value> = skills::SKILLS
                .iter()
                .map(|s| json!({ "name": s.name, "about": s.about }))
                .collect();
            print_json(&json!({ "ok": true, "data": { "skills": skills } }));
        }
        SkillsCommand::List { json: false } => {
            let width = skills::SKILLS
                .iter()
                .map(|s| s.name.len())
                .max()
                .unwrap_or(0);
            for skill in skills::SKILLS {
                println!("{:<width$}  {}", skill.name, skill.about);
            }
        }
        SkillsCommand::Get { name, json } => {
            let Some(skill) = skills::find(&name) else {
                let message = format!("no skill named `{name}`");
                let hint = format!("the skills are {}", skills::names());
                if json {
                    print_json(&json!({
                        "ok": false,
                        "error": { "code": "usage", "message": message, "hint": hint }
                    }));
                } else {
                    eprintln!("error[usage]: {message}\n  hint: {hint}");
                }
                return ExitCode::from(USAGE);
            };
            // The version heads the text, so an agent that kept a skill can tell which orbe
            // it came from.
            let text = format!(
                "<!-- orbe {VERSION}, skill {} -->\n{}",
                skill.name,
                skill.text()
            );
            if json {
                print_json(&json!({
                    "ok": true,
                    "data": { "name": skill.name, "version": VERSION, "text": text },
                }));
            } else {
                print!("{text}");
            }
        }
    }
    ExitCode::SUCCESS
}

fn scene_or_default(scene: Option<PathBuf>) -> PathBuf {
    scene.unwrap_or_else(|| PathBuf::from("scene.jsonc"))
}

fn check(scene: &Path, json: bool) -> ExitCode {
    if let Some(exit) = no_scene(scene, json) {
        return exit;
    }
    let netlist = match orbe_scene::read(&Files::disk(), scene) {
        Ok(netlist) => netlist,
        Err(errors) => return invalid(scene, errors, json),
    };
    // A warning, such as `scene.no_supply`, never fails the check. One an `accept` entry
    // covers prints marked `accepted`.
    let accepted: Vec<bool> = netlist
        .warnings
        .iter()
        .map(|w| netlist.accept_of(w).is_some())
        .collect();
    let warnings = placed(scene, netlist.warnings.clone());
    let count = check_count(&netlist);
    if json {
        let diagnostics: Vec<Value> = warnings
            .iter()
            .zip(&accepted)
            .map(|(w, &accepted)| {
                let mut d = diagnostic_json(w);
                if accepted {
                    d["accepted"] = json!(true);
                }
                d
            })
            .collect();
        print_json(&json!({
            "ok": true,
            "data": {
                "scene": scene.display().to_string(),
                "parts": netlist.parts,
                "nets": netlist.nets.len(),
                "ground": netlist.ground,
                "diagnostics": diagnostics,
                "problems": count.problems,
                "orbe_limits": count.limits,
                "accepted": count.accepted,
                "summary": count.text(),
            },
        }));
    } else {
        let open: Vec<&Diagnostic> = warnings
            .iter()
            .zip(&accepted)
            .filter(|(_, accepted)| !**accepted)
            .map(|(w, _)| w)
            .collect();
        for warning in once(open) {
            out::line(&warning);
        }
        for (w, _) in warnings.iter().zip(&accepted).filter(|(_, a)| **a) {
            let said = format!("accepted warning[{}]: {}", w.code, w.message);
            let line = format!("{}:{}:{}: {said}", w.file, w.line, w.column);
            out::line(&Text::finding(Rank::Accepted, said, line));
        }
        println!(
            "{}: ok, {}, {} nets, ground {}",
            scene.display(),
            orbe_scene::part_counts(netlist.refs.top.len(), netlist.parts),
            netlist.nets.len(),
            netlist.ground
        );
        println!("{}", count.text());
    }
    ExitCode::SUCCESS
}

/// `orbe check`'s one-line count: the build problems and orbe limits a scene shows before it
/// runs that nothing accepts, and the warnings the scene accepts. `orbe test` judges the rest.
struct CheckCount {
    problems: usize,
    limits: usize,
    accepted: usize,
}

impl CheckCount {
    fn text(&self) -> String {
        let mut counts = vec![match self.problems {
            0 => "no build problem before a run".to_string(),
            n => counted(n, "build problem"),
        }];
        if self.limits > 0 {
            counts.push(counted(self.limits, "orbe limit"));
        }
        if self.accepted > 0 {
            counts.push(format!("{} accepted in the scene", self.accepted));
        }
        format!("{}; `orbe test` judges the run", counts.join(", "))
    }
}

fn check_count(netlist: &orbe_scene::Netlist) -> CheckCount {
    use orbe_session::Group;
    let open = |group: Group| {
        netlist
            .warnings
            .iter()
            .filter(|w| Group::of(w.code.as_str()) == Some(group) && netlist.accept_of(w).is_none())
            .count()
    };
    CheckCount {
        problems: open(Group::BuildProblem),
        limits: open(Group::OrbeLimit),
        accepted: netlist
            .refs
            .accepts
            .iter()
            .filter(|a| a.part.is_none())
            .count(),
    }
}

/// `orbe nets`' words: a word that ends in `.jsonc` or names a file is the scene, and the
/// other is a net.
fn scene_and_net(words: Vec<String>) -> (Option<PathBuf>, Option<String>) {
    let (mut scene, mut net) = (None, None);
    for word in words {
        if scene.is_none() && (word.ends_with(".jsonc") || Path::new(&word).is_file()) {
            scene = Some(PathBuf::from(word));
        } else {
            net = Some(word);
        }
    }
    (scene, net)
}

/// Whether `pin`, such as `nano.mcu.PB5`, sits on a part inside a board or a module.
fn inside(pin: &str) -> bool {
    pin.matches('.').count() > 1
}

/// A net's pins, with each part's breadboard holes as ranges, such as `bb.a1 to bb.e1`.
fn pins_text(pins: &[String], holes: &BTreeSet<String>) -> Vec<String> {
    let mut shown = Vec::new();
    let mut by_board: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for pin in pins {
        if holes.contains(pin)
            && let Some((board, hole)) = pin.rsplit_once('.')
        {
            by_board.entry(board).or_default().push(hole.to_string());
        } else {
            shown.push(pin.clone());
        }
    }
    let mut ranges = Vec::new();
    for (board, mut list) in by_board {
        let split = |name: &str| {
            let at = name
                .find(|c: char| c.is_ascii_digit())
                .unwrap_or(name.len());
            let (row, column) = name.split_at(at);
            (row.to_string(), column.parse::<u32>().unwrap_or(0))
        };
        list.sort_by_key(|name| split(name));
        let by_row = orbe_scene::strip_text(&list, &format!("{board}."));
        list.sort_by_key(|name| {
            let (row, column) = split(name);
            (column, row)
        });
        let by_column = orbe_scene::strip_text(&list, &format!("{board}."));
        ranges.push(if by_row.len() <= by_column.len() {
            by_row
        } else {
            by_column
        });
    }
    ranges.extend(shown);
    ranges
}

fn nets(scene: &Path, only: Option<&str>, all: bool, json: bool) -> ExitCode {
    if let Some(exit) = no_scene(scene, json) {
        return exit;
    }
    let (netlist, unbuilt) = match orbe_scene::read_unbuilt(&Files::disk(), scene) {
        Ok(Ok(netlist)) => (netlist, None),
        Ok(Err(unbuilt)) => (unbuilt.netlist, Some(built_hints(scene, unbuilt.errors))),
        Err(errors) => return invalid(scene, errors, json),
    };
    let holes = hole_pins(&netlist);
    // A chip left out for its missing firmware loads none of its nets, so none is marked.
    let floating_nets = if unbuilt.is_some() {
        BTreeSet::new()
    } else {
        netlist.floating()
    };
    let mut pins_of: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut unconnected = Vec::new();
    for (part, map) in &netlist.refs.parts {
        for (pin, net) in &map.pins {
            let dotted = format!("{part}.{pin}");
            match net {
                Some(name) => pins_of.entry(name.clone()).or_default().push(dotted),
                None if !holes.contains(&dotted) => unconnected.push(dotted),
                None => {}
            }
        }
    }
    // A circuit apart keeps its ground's own name here, so no pin looks wired to another board.
    let mut netlist = netlist;
    for own in std::mem::take(&mut netlist.own_grounds) {
        let shared = pins_of.entry(netlist.ground.clone()).or_default();
        let (apart, kept) =
            (std::mem::take(shared).into_iter()).partition(|pin| own.pins.contains(pin));
        *shared = kept;
        pins_of.insert(own.name.clone(), apart);
        netlist.nets.push(own.name);
    }
    let only = match only {
        None => None,
        Some(word) => {
            let word = word.trim_start_matches('@');
            let found = netlist.nets.iter().find(|name| *name == word).or_else(|| {
                pins_of
                    .iter()
                    .find(|(_, pins)| pins.iter().any(|pin| pin == word))
                    .map(|(name, _)| name)
            });
            match found {
                Some(name) => Some(name.clone()),
                None => {
                    let message = format!(
                        "no net or pin on a net named `{word}` in {}",
                        scene.display()
                    );
                    let hint = "`orbe nets` lists each net with its pins";
                    if json {
                        print_json(&json!({
                            "ok": false,
                            "error": { "code": "unknown_ref", "message": message, "hint": hint },
                        }));
                    } else {
                        eprintln!("error[unknown_ref]: {message}\n  hint: {hint}");
                    }
                    return ExitCode::from(FAILED);
                }
            }
        }
    };
    // One net prints whole, the pins inside boards too.
    let all = all || only.is_some();
    let mut hidden = 0;
    let rows: Vec<_> = netlist
        .nets
        .iter()
        .filter(|name| only.as_ref().is_none_or(|one| one == *name))
        .filter_map(|name| {
            let mut pins = pins_of.remove(name).unwrap_or_default();
            if !all {
                pins.retain(|pin| !inside(pin));
                if pins.is_empty() {
                    hidden += 1;
                    return None;
                }
            }
            let floating = floating_nets.contains(name);
            Some((name.clone(), pins_text(&pins, &holes), floating))
        })
        .collect();
    if only.is_some() {
        unconnected.clear();
    } else if !all {
        unconnected.retain(|pin| !inside(pin));
    }
    if json {
        let mut envelope = json!({
            "ok": unbuilt.is_none(),
            "data": {
                "scene": scene.display().to_string(),
                "ground": netlist.ground,
                "nets": rows.iter().map(|(name, pins, floating)| json!({
                    "name": name,
                    "pins": pins,
                    "floating": floating,
                })).collect::<Vec<_>>(),
                "unconnected": unconnected,
            },
        });
        if hidden > 0 {
            envelope["data"]["inside_boards"] = json!(hidden);
        }
        if let Some(errors) = &unbuilt {
            envelope["error"] = unbuilt_error(scene, errors);
            envelope["data"]["diagnostics"] = errors.iter().map(diagnostic_json).collect();
        }
        print_json(&envelope);
    } else {
        for error in once(unbuilt.iter().flatten()) {
            out::line(&error);
        }
        for (name, pins, floating) in &rows {
            let mark = if *floating { " (floating)" } else { "" };
            println!("{name}{mark}: {}", pins.join(" "));
        }
        if !unconnected.is_empty() {
            println!("not connected: {}", unconnected.join(" "));
        }
        if hidden > 0 {
            println!(
                "and {} only pins inside boards share; `--all` lists them",
                counted(hidden, "net")
            );
        }
        if unbuilt.is_some() {
            println!("the nets hold no floating mark until the firmware is built");
        }
    }
    if unbuilt.is_some() {
        ExitCode::from(FAILED)
    } else {
        ExitCode::SUCCESS
    }
}

fn unbuilt_error(scene: &Path, errors: &[Diagnostic]) -> Value {
    json!({
        "code": scene_code(errors).as_str(),
        "message": format!("{} in {}", counted(errors.len(), "error"), scene.display()),
    })
}

/// Each `firmware_missing` error, placed, with a hint that names the skill that builds the
/// scene's boards, where a skill builds one.
fn built_hints(scene: &Path, errors: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let mut errors = placed(scene, errors);
    let missing = |error: &Diagnostic| error.code == orbe_scene::Code::FirmwareMissing;
    if !errors.iter().any(missing) {
        return errors;
    }
    let Ok(parts) = orbe_scene::scene_parts(&Files::disk(), scene) else {
        return errors;
    };
    let named: Vec<String> = skills::SKILLS
        .iter()
        .filter(|skill| {
            skill.boards.iter().any(|board| {
                parts.iter().any(|part| {
                    part.part == *board
                        || part
                            .part
                            .strip_prefix(board)
                            .is_some_and(|rest| rest.starts_with('@'))
                })
            })
        })
        .map(|skill| format!("`orbe skills get {}`", skill.name))
        .collect();
    if named.is_empty() {
        return errors;
    }
    for error in errors.iter_mut().filter(|error| missing(error)) {
        error.hint = format!(
            "build it as {} shows, or fix the path; it is relative to the file that sets it",
            named.join(" or ")
        );
    }
    errors
}

/// Breadboard holes, as `part.pin`, from each part the scene read that has holes.
fn hole_pins(netlist: &orbe_scene::Netlist) -> BTreeSet<String> {
    let mut holes = BTreeSet::new();
    for (name, part) in &netlist.refs.parts {
        for pin in &part.holes {
            holes.insert(format!("{name}.{pin}"));
        }
    }
    holes
}

fn lint(scene: &Path, json: bool) -> ExitCode {
    if let Some(exit) = no_scene(scene, json) {
        return exit;
    }
    let warnings = match orbe_scene::lint_unbuilt(&Files::disk(), scene) {
        Ok(Ok(warnings)) => placed(scene, warnings),
        Ok(Err(unbuilt)) => return lint_unbuilt(scene, unbuilt, json),
        Err(errors) => return invalid(scene, errors, json),
    };
    if json {
        print_json(&json!({
            "ok": true,
            "data": {
                "scene": scene.display().to_string(),
                "diagnostics": warnings.iter().map(diagnostic_json).collect::<Vec<_>>(),
            },
        }));
    } else if warnings.is_empty() {
        println!("{}: no warnings", scene.display());
    } else {
        for warning in once(&warnings) {
            out::line(&warning);
        }
        println!(
            "{} in {}",
            counted(warnings.len(), "warning"),
            scene.display()
        );
    }
    ExitCode::SUCCESS
}

/// `orbe lint` on a scene whose only errors are firmware not built yet: the errors, then every
/// warning the wiring gives, and the rules that wait for the firmware. It exits as `check` does.
fn lint_unbuilt(scene: &Path, unbuilt: orbe_scene::Unbuilt, json: bool) -> ExitCode {
    let errors = built_hints(scene, unbuilt.errors);
    let warnings = placed(scene, unbuilt.warnings);
    let waiting = unbuilt
        .skipped
        .iter()
        .map(|code| format!("`{code}`"))
        .collect::<Vec<_>>();
    if json {
        print_json(&json!({
            "ok": false,
            "error": unbuilt_error(scene, &errors),
            "data": {
                "scene": scene.display().to_string(),
                "diagnostics": errors.iter().chain(&warnings).map(diagnostic_json).collect::<Vec<_>>(),
                "skipped": unbuilt.skipped,
            },
        }));
    } else {
        for found in once(errors.iter().chain(&warnings)) {
            out::line(&found);
        }
        let (last, rest) = waiting
            .split_last()
            .expect("a lint without firmware skips rules");
        println!(
            "{} and {last} read the chips, so they wait for the firmware",
            rest.join(", "),
        );
        println!(
            "{} and {} in {}",
            counted(errors.len(), "error"),
            counted(warnings.len(), "warning"),
            scene.display()
        );
    }
    ExitCode::from(FAILED)
}

/// The `io_error` for a scene that is not there, looked for inside its folder, the project's.
/// A scene that is a link out of the folder is left to the reader, which refuses it the same
/// way whatever the link leads to.
fn no_scene(scene: &Path, json: bool) -> Option<ExitCode> {
    let folder = scene.parent().unwrap_or(Path::new(""));
    if matches!(
        Files::disk().reach_inside(scene, folder),
        Ok(Some((orbe_scene::Kind::File, _)) | None)
    ) {
        return None;
    }
    let error = orbe_session::Error::missing_scene(scene);
    if json {
        print_json(&json!({
            "ok": false,
            "error": {
                "code": error.code.as_str(),
                "message": error.message,
                "hint": error.hint,
            }
        }));
    } else {
        eprintln!(
            "error[{}]: {}\n  hint: {}",
            error.code.as_str(),
            error.message,
            error.hint
        );
    }
    Some(ExitCode::from(IO))
}

/// The code `open` uses for these findings: `part_missing`, `firmware_missing` or `scene_invalid`.
fn scene_code(errors: &[Diagnostic]) -> orbe_session::Code {
    orbe_session::Code::for_findings(errors.iter().map(|error| error.code.as_str()))
}

/// Each finding with its file from the current folder rather than the scene's.
fn placed(scene: &Path, found: Vec<Diagnostic>) -> Vec<Diagnostic> {
    let dir = scene.parent().unwrap_or(Path::new(""));
    found
        .into_iter()
        .map(|d| Diagnostic {
            file: dir.join(&d.file).display().to_string(),
            ..d
        })
        .collect()
}

/// Each finding as it prints, with a hint several share said once, after the last of them.
fn once<'a>(found: impl IntoIterator<Item = &'a Diagnostic>) -> Vec<Text> {
    orbe_session::hinted_once(found.into_iter().map(Diagnostic::text).collect())
}

fn counted(n: usize, noun: &str) -> String {
    format!("{n} {noun}{}", if n == 1 { "" } else { "s" })
}

fn diagnostic_json(d: &Diagnostic) -> Value {
    json!({ "code": d.code.as_str(), "file": d.file, "line": d.line, "column": d.column, "message": d.message, "hint": d.hint })
}

/// A part or Block the reader `orbe check` uses would refuse, printed the same way.
fn scene_refused(errors: &[Diagnostic], json: bool) -> ExitCode {
    if json {
        let found: Vec<Value> = errors.iter().map(diagnostic_json).collect();
        let file = errors
            .first()
            .map(|error| error.file.as_str())
            .unwrap_or("");
        let where_ = if !file.is_empty() && errors.iter().all(|error| error.file == file) {
            format!(" in {file}")
        } else {
            String::new()
        };
        let message = format!("{}{where_}", counted(errors.len(), "error"));
        let code = scene_code(errors);
        print_json(&json!({
            "ok": false,
            "error": { "code": code.as_str(), "message": message },
            "data": { "diagnostics": found }
        }));
    } else {
        for error in once(errors) {
            out::line(&error);
        }
    }
    ExitCode::from(FAILED)
}

fn invalid(scene: &Path, errors: Vec<Diagnostic>, json: bool) -> ExitCode {
    let errors = built_hints(scene, errors);
    let count = format!("{} in {}", counted(errors.len(), "error"), scene.display());
    if json {
        let found: Vec<Value> = errors.iter().map(diagnostic_json).collect();
        let code = scene_code(&errors);
        print_json(
            &json!({ "ok": false, "error": { "code": code.as_str(), "message": count }, "data": { "diagnostics": found } }),
        );
    } else {
        for error in once(&errors) {
            out::line(&error);
        }
        println!("{count}");
    }
    ExitCode::from(FAILED)
}

fn show_part(id: &str, more: part::More, json: bool) -> ExitCode {
    finish(registry_client::show_part(id, more), json)
}

fn search_parts(words: &[String], json: bool) -> ExitCode {
    finish(registry_client::search(words), json)
}

fn list_blocks(json: bool) -> ExitCode {
    finish(registry_client::blocks(), json)
}

/// Prints what `orbe add`, `part`, `search` or `blocks` did, through [`out`] as all output is.
fn finish(outcome: registry_client::Outcome, json: bool) -> ExitCode {
    match outcome {
        registry_client::Outcome::Done(done) => {
            if json {
                print_json(&done.json);
            } else {
                out::text(&done.text);
            }
            ExitCode::SUCCESS
        }
        registry_client::Outcome::Fail(fail) => {
            if json {
                let error = if fail.hint.is_empty() {
                    json!({ "code": fail.code, "message": fail.message })
                } else {
                    json!({ "code": fail.code, "message": fail.message, "hint": fail.hint })
                };
                print_json(&json!({ "ok": false, "error": error }));
            } else {
                let mut lines = fail.message.lines();
                let first = lines.next().unwrap_or("");
                eprint!("error[{}]: {first}", fail.code);
                for line in lines {
                    eprint!("\n{line}");
                }
                if !fail.hint.is_empty() {
                    eprint!("\n  hint: {}", fail.hint);
                }
                eprintln!();
            }
            ExitCode::from(fail.exit)
        }
    }
}

fn build_registry(src: &Path, out: &Path, json: bool) -> ExitCode {
    let built = orbe_registry::out_exists(out)
        .and_then(|_| orbe_registry::build(src))
        .and_then(|registry| {
            registry.write(out)?;
            Ok(registry)
        });
    let registry = match built {
        Ok(registry) => registry,
        Err(error) => {
            let (code, exit) = match &error {
                orbe_registry::Error::Check(errors) => return scene_refused(errors, json),
                orbe_registry::Error::Invalid(_) => ("registry_invalid", FAILED),
                orbe_registry::Error::NotEmpty(_) => ("registry_out_not_empty", FAILED),
                orbe_registry::Error::Io(_) => ("io_error", IO),
            };
            let message = error.to_string();
            let hint = error.hint();
            if json {
                print_json(&json!({
                    "ok": false,
                    "error": { "code": code, "message": message, "hint": hint }
                }));
            } else if hint.is_empty() {
                eprintln!("error[{code}]: {message}");
            } else {
                eprintln!("error[{code}]: {message}\n  hint: {hint}");
            }
            return ExitCode::from(exit);
        }
    };
    let report = &registry.report;
    let warnings = report.warnings();
    if json {
        print_json(&json!({
            "ok": true,
            "data": { "out": out, "report": report, "warnings": warnings }
        }));
    } else {
        println!("wrote {}: {report}", out.display());
        for warning in &warnings {
            eprintln!("warning: {warning}");
        }
    }
    ExitCode::SUCCESS
}

pub(crate) fn io_exit(message: &str, json: bool) -> ExitCode {
    if json {
        print_json(&json!({
            "ok": false,
            "error": { "code": "io_error", "message": message }
        }));
    } else {
        eprintln!("error[io_error]: {message}");
    }
    ExitCode::from(IO)
}

/// A flag's value the command cannot take.
pub(crate) fn usage_exit(message: &str, json: bool) -> ExitCode {
    if json {
        print_json(&json!({
            "ok": false,
            "error": { "code": "usage", "message": message }
        }));
    } else {
        eprintln!("error[usage]: {message}");
    }
    ExitCode::from(USAGE)
}

fn print_json(value: &Value) {
    out::json(value);
}

#[cfg(test)]
mod tests {

    use super::{Word, flag_words, live_words, split_live};

    fn words(line: &str) -> Vec<String> {
        line.split(' ').map(String::from).collect()
    }

    fn flags<'a>(name: &str, args: &'a [String]) -> Vec<&'a str> {
        flag_words(name, args).map(String::as_str).collect()
    }

    /// Each word where a command reads text stays text, and every other flag is a flag.
    #[test]
    fn operand_text_is_never_a_flag() {
        let cases: &[(&str, &str, &[&str])] = &[
            (
                "expect",
                "serial contains --json --json --session s",
                &["--json", "--session"],
            ),
            ("expect", "serial contains -- --json", &["--json"]),
            ("expect", "serial contains -- --help", &["--help"]),
            (
                "expect",
                "--session contains --json serial contains foo",
                &["--session", "--json"],
            ),
            ("expect", "network.mqtt --json --help", &[]),
            ("expect", "network.mqtt t1 --json", &[]),
            (
                "expect",
                "network.mqtt t1 contains --json --json",
                &["--json"],
            ),
            ("expect", "--json -- serial contains --json", &["--json"]),
            (
                "set",
                "network.mqtt.publish --help --json --json",
                &["--json"],
            ),
            ("set", "network.mqtt.publish -- val --json", &["--json"]),
            ("set", "network.mqtt.publish t1 -- --json", &["--json"]),
            (
                "set",
                "--json --session s network.mqtt.publish t",
                &["--json", "--session"],
            ),
            ("set", "@btn1 --json", &[]),
            ("set", "@btn1 --help", &[]),
            ("set", "@btn1 --", &[]),
            ("set", "light 50 --json", &["--json"]),
            // `get network.mqtt` reads the whole broker without a topic, so flags follow it.
            ("get", "network.mqtt --json", &["--json"]),
            ("get", "network.mqtt --help", &["--help"]),
            ("get", "network.mqtt -h", &["-h"]),
            ("get", "network.mqtt --session=mq", &["--session=mq"]),
            (
                "get",
                "network.mqtt --json --session mq",
                &["--json", "--session"],
            ),
            ("get", "network.mqtt -- --json", &[]),
            ("get", "network.mqtt.retained --json --json", &["--json"]),
            // Only the word right after `contains` is text.
            ("expect", "serial contains contains --json", &["--json"]),
            (
                "expect",
                "serial contains contains --session bme",
                &["--session"],
            ),
            ("expect", "serial contains contains --help", &["--help"]),
            ("expect", "serial contains contains -h", &["-h"]),
            (
                "expect",
                "network.mqtt t1 contains contains --json",
                &["--json"],
            ),
            (
                "step",
                "--until serial contains contains --timeout 1ms --json",
                &["--timeout", "--json"],
            ),
            // An LCD line's text is text.
            ("expect", "@lcd.text line 0 --json", &[]),
            ("expect", "@lcd.text line 0 --help", &[]),
            ("expect", "@lcd.text line 0 -h", &[]),
            ("expect", "@lcd.text line 0 hi --json", &["--json"]),
            ("step", "--until @lcd.text line 0 --timeout=5s", &[]),
            ("get", "network --json", &["--json"]),
            ("get", "@led1 --help", &["--help"]),
            ("step", "--until serial contains --timeout=5s", &[]),
            (
                "step",
                "--until serial contains -- --timeout 100ms --json",
                &["--timeout", "--json"],
            ),
            ("step", "--timeout 5s --until @led1 lit", &["--timeout"]),
            ("step", "100ms --json", &["--json"]),
            ("open", "-- -x.jsonc", &[]),
        ];
        for (name, line, want) in cases {
            let args = words(line);
            assert_eq!(&flags(name, &args), want, "orbe {name} {line}");
        }
        assert_eq!(
            live_words("open", &words("--json -- --headed")),
            [Word::Flag, Word::End, Word::Operand]
        );
    }

    /// `step` keeps a `--` that ends the flags, so words after it are never its `--until` or
    /// `--timeout`, and a `--` that is text stays text.
    #[test]
    fn a_lone_dash_dash_ends_steps_own_flags() {
        let split = |name: &str, line: &str| {
            let args = words(line);
            let (words, flags) = split_live(name, &args);
            let flags: Vec<String> = flags.iter().map(|(flag, _)| flag.to_string()).collect();
            (words.join(" "), flags)
        };
        assert_eq!(
            split("step", "--until serial contains foo -- --timeout 1ms"),
            (
                "--until serial contains foo -- --timeout 1ms".into(),
                vec![]
            )
        );
        assert_eq!(
            split("step", "-- --until serial contains foo --timeout 1ms"),
            (
                "-- --until serial contains foo --timeout 1ms".into(),
                vec![]
            )
        );
        assert_eq!(
            split("step", "--until serial contains -- --timeout 1ms --json"),
            (
                "--until serial contains -- --timeout 1ms".into(),
                vec!["--json".into()]
            )
        );
        assert_eq!(split("expect", "-- --json"), ("--json".into(), vec![]));
        let parse = |line: &str| {
            let args = words(line);
            let (words, _) = split_live("step", &args);
            orbe_session::spec("step")
                .unwrap()
                .command(&words, std::path::Path::new("."))
        };
        let error = parse("--until serial contains foo -- --timeout 1ms").unwrap_err();
        assert!(error.contains("is not a condition"), "{error}");
        let error = parse("-- --until serial contains foo --timeout 1ms").unwrap_err();
        assert!(error.contains("takes a duration"), "{error}");
        assert!(parse("--until serial contains -- --timeout 1ms").is_ok());
        assert!(parse("--until serial contains contains --timeout 1ms").is_ok());
    }
}
