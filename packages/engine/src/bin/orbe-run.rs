use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use orbe_engine::runner::{Failure, RunReport, Status, emit, run_file};

#[derive(Parser)]
#[command(name = "orbe-run", version, about = "Run a netlist into a folder")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Simulate netlist.json and write the run folder to --out.
    Run {
        netlist: PathBuf,
        #[arg(long)]
        out: PathBuf,
        /// A folder of blobs, each file named by its SHA-256 in hex, searched after the
        /// `blobs` folder beside the netlist, in the order given. Repeatable.
        #[arg(long = "blobs", value_name = "DIR")]
        blobs: Vec<PathBuf>,
        /// Tests only: lets each transistor that may run as a guarded switch do so, as a
        /// session does.
        #[cfg(feature = "switch-shortcut")]
        #[arg(long)]
        shortcut: bool,
    },
}

fn run(
    netlist: &std::path::Path,
    out: &std::path::Path,
    blobs: &[PathBuf],
    shortcut: bool,
) -> Result<orbe_engine::run_folder::Results, orbe_engine::runner::Failure> {
    #[cfg(feature = "switch-shortcut")]
    if shortcut {
        return orbe_engine::runner::run_file_shortcut(netlist, out, blobs);
    }
    let _ = shortcut;
    run_file(netlist, out, blobs)
}

fn main() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        // --help and --version print text and exit 0. Every other parse
        // failure is a usage_error document.
        Err(e) if !e.use_stderr() => {
            let _ = e.print();
            return ExitCode::SUCCESS;
        }
        Err(e) => {
            let body = Failure {
                message: e.to_string(),
                path: None,
            };
            return emit(Status::UsageError, &body);
        }
    };
    match cli.command {
        Command::Run {
            netlist,
            out,
            blobs,
            #[cfg(feature = "switch-shortcut")]
            shortcut,
        } => match run(&netlist, &out, &blobs, {
            #[cfg(feature = "switch-shortcut")]
            {
                shortcut
            }
            #[cfg(not(feature = "switch-shortcut"))]
            {
                false
            }
        }) {
            Ok(results) => {
                let report = RunReport::new(&out, &results);
                emit(report.status(), &report)
            }
            Err(failure) => emit(Status::IoError, &failure),
        },
    }
}
