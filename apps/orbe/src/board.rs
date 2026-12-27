//! `orbe board`: makes the part file of a hole board or of a KiCad board, lists the soldering a
//! scene holds, and says where two scenes join their parts differently.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Subcommand;
use orbe_board::{Board, copper, guess, holes, kicad, part};
use orbe_scene::Files;

#[derive(Subcommand)]
pub(crate) enum BoardCommand {
    /// Makes a hole board of a size in holes, such as `30x20`, as a part folder.
    Holes {
        #[arg(value_name = "COLUMNSxROWS", value_parser = size)]
        size: (usize, usize),
        /// Copper strips along the rows, instead of one pad at each hole.
        #[arg(long)]
        strips: bool,
        /// The part folder to write, such as `boards/perf`.
        #[arg(long, value_name = "FOLDER")]
        out: PathBuf,
    },
    /// Makes a solderable breadboard with the holes of `breadboard-400`, as a part folder.
    Proto {
        #[arg(long, value_name = "FOLDER")]
        out: PathBuf,
    },
    /// Reads a KiCad board file into a part folder, and says what a person still has to.
    Read {
        /// The `.kicad_pcb` file.
        file: PathBuf,
        /// The part folder to write, such as `boards/dev`.
        #[arg(long, value_name = "FOLDER")]
        out: PathBuf,
        /// Also write a first draft of a scene here, with the parts orbe recognises.
        #[arg(long, value_name = "FILE")]
        scene: Option<PathBuf>,
    },
    /// Prints what a placer needs of a scene as JSON: each part's box, legs and nets.
    Facts { scene: PathBuf },
    /// Lists what to cut and solder on a scene's boards, from the scene.
    List { scene: Option<PathBuf> },
    /// Says which pins two scenes join differently, such as a breadboard and its hole board.
    Same { one: PathBuf, other: PathBuf },
}

fn size(text: &str) -> Result<(usize, usize), String> {
    (text.split_once('x'))
        .and_then(|(c, r)| Some((c.parse().ok()?, r.parse().ok()?)))
        .ok_or_else(|| "write columns and rows, such as 30x20".into())
}

pub(crate) fn board(command: BoardCommand) -> ExitCode {
    let done = match command {
        BoardCommand::Holes {
            size: (columns, rows),
            strips,
            out,
        } => holes::board(columns, rows, strips).and_then(|board| write(&board, &out)),
        BoardCommand::Proto { out } => write(&holes::proto(), &out),
        BoardCommand::Read { file, out, scene } => read(&file, &out, scene.as_deref()),
        BoardCommand::List { scene } => {
            let scene = crate::scene_or_default(scene);
            match netlist(&scene) {
                Ok(netlist) => Ok(orbe_scene::solder_list(&netlist)),
                Err(exit) => return exit,
            }
        }
        BoardCommand::Facts { scene } => match netlist(&scene) {
            Ok(netlist) => facts(&scene, &netlist),
            Err(exit) => return exit,
        },
        BoardCommand::Same { one, other } => match (netlist(&one), netlist(&other)) {
            (Ok(a), Ok(b)) => return same(&one, &a, &other, &b),
            (Err(exit), _) | (_, Err(exit)) => return exit,
        },
    };
    match done {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            eprintln!("error[board]: {message}");
            ExitCode::from(crate::FAILED)
        }
    }
}

fn netlist(scene: &Path) -> Result<orbe_scene::Netlist, ExitCode> {
    match orbe_scene::read_unbuilt(&Files::disk(), scene) {
        Ok(Ok(netlist)) => Ok(netlist),
        Ok(Err(unbuilt)) => Ok(unbuilt.netlist),
        Err(errors) => Err(crate::invalid(scene, errors, false)),
    }
}

fn write(board: &Board, folder: &Path) -> Result<String, String> {
    let id = folder
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default();
    if !orbe_scene::is_id(id) {
        return Err(format!(
            "`{id}` is not a part id. Name the folder in kebab-case"
        ));
    }
    let files = part::files(board, id);
    let put = |name: String, bytes: &[u8]| {
        let path = folder.join(name);
        std::fs::write(&path, bytes).map_err(|e| format!("{}: {e}", path.display()))
    };
    std::fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
    put("part.jsonc".into(), files.part.as_bytes())?;
    put(format!("{id}.anchors.json"), files.anchors.as_bytes())?;
    put(format!("{id}.glb"), &files.model)?;
    Ok(format!("wrote {}: {}\n", folder.display(), board.title))
}

fn read(file: &Path, folder: &Path, scene: Option<&Path>) -> Result<String, String> {
    let text = std::fs::read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
    let title = file.file_stem().and_then(|n| n.to_str()).unwrap_or("board");
    let board = kicad::read(&text, title)?;
    let mut said = write(&board, folder)?;
    said += &format!(
        "{} footprints, {} pads, {} nets of two pads or more, {} tracks, {} vias, {} filled areas\n",
        board.prints.len(),
        board.pads.len(),
        board.strips.iter().filter(|s| s.len() > 1).count(),
        board.tracks.len(),
        board.vias.len(),
        board.fills.len(),
    );
    for split in copper::splits(&board) {
        let pieces: Vec<String> = split.pieces.iter().map(|p| p.join(" ")).collect();
        said += &format!(
            "no copper joins all of {}: {}\n",
            split.net,
            pieces.join(" | ")
        );
    }
    let mut known = 0;
    let mut lacks = Vec::new();
    for (k, print) in board.prints.iter().enumerate() {
        match guess::guess(&board, k) {
            guess::Guess::Part { .. } => known += 1,
            guess::Guess::Unknown => {
                lacks.push(format!(
                    "  {}: {} on {}\n",
                    print.name,
                    print.value.replace('\n', " "),
                    print.shape
                ));
            }
            guess::Guess::Nothing => {}
        }
    }
    said += &format!(
        "orbe has a part for {known} footprints and none it recognises for {}\n",
        lacks.len()
    );
    said.extend(lacks);
    if let Some(scene) = scene {
        let part = folder
            .strip_prefix(scene.parent().unwrap_or(Path::new("")))
            .unwrap_or(folder);
        std::fs::write(
            scene,
            guess::scene(&board, &format!("./{}", part.display())),
        )
        .map_err(|e| format!("{}: {e}", scene.display()))?;
        said += &format!("wrote {}, a first draft to finish\n", scene.display());
    }
    Ok(said)
}

/// Each top-level part's box on the bench, in the viewer's world, and each pin's net.
fn facts(scene: &Path, netlist: &orbe_scene::Netlist) -> Result<String, String> {
    let (message, _) = orbe_session::viewer::layout_scene(&Files::disk(), scene)?;
    let nets: BTreeMap<&String, _> = (netlist.refs.top.iter())
        .map(|part| (part, &netlist.refs.parts[part].pins))
        .collect();
    let built = &message["built"];
    let out = serde_json::json!({ "nets": nets, "instances": built["instances"], "boxes": built["boxes"], "solder": netlist.view.solder });
    Ok(format!("{out}\n"))
}

/// Each pin of the scene's own parts by the net it is on, less the boards they sit on.
fn pins(netlist: &orbe_scene::Netlist) -> BTreeMap<String, String> {
    let holes = crate::hole_pins(netlist);
    let boards: BTreeSet<&str> = holes
        .iter()
        .filter_map(|h| Some(h.split_once('.')?.0))
        .collect();
    let mut out = BTreeMap::new();
    for part in netlist
        .refs
        .top
        .iter()
        .filter(|part| !boards.contains(part.as_str()))
    {
        for (pin, net) in &netlist.refs.parts[part].pins {
            let name = format!("{part}.{pin}");
            out.insert(name.clone(), net.clone().unwrap_or(name));
        }
    }
    out
}

fn same(one: &Path, a: &orbe_scene::Netlist, other: &Path, b: &orbe_scene::Netlist) -> ExitCode {
    let (a, b) = (pins(a), pins(b));
    let mut out = String::new();
    for (from, to, file) in [(&a, &b, other), (&b, &a, one)] {
        let parts = |pins: &BTreeMap<String, String>| -> BTreeSet<String> {
            pins.keys()
                .filter_map(|p| Some(p.split_once('.')?.0.to_string()))
                .collect()
        };
        for part in parts(from).difference(&parts(to)) {
            out += &format!(
                "only the other scene has `{part}`, not {}\n",
                file.display()
            );
        }
        let mut nets: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for (pin, net) in from.iter().filter(|(pin, _)| to.contains_key(*pin)) {
            nets.entry(net).or_default().push(pin);
        }
        for joined in nets.values() {
            let mut pieces: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
            for pin in joined {
                pieces.entry(&to[*pin]).or_default().push(pin);
            }
            if pieces.len() > 1 {
                let pieces: Vec<String> = pieces.values().map(|p| p.join(" ")).collect();
                out += &format!("{} does not join: {}\n", file.display(), pieces.join(" | "));
            }
        }
    }
    if out.is_empty() {
        println!("both scenes join the same {} pins the same way", a.len());
        return ExitCode::SUCCESS;
    }
    print!("{out}");
    ExitCode::from(crate::FAILED)
}
