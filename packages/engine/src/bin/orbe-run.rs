use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use orbe_engine::runner::{Failure, RunReport, Status, emit, run_file, run_file_profiled};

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
        /// Add the run's step and solve counts and where its wall time went to the report.
        /// The run folder is the same.
        #[arg(long)]
        profile: bool,
    },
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
            profile: false,
        } => match run_file(&netlist, &out, &blobs) {
            Ok(results) => {
                #[allow(clippy::disallowed_methods)]
                if let Some(path) = std::env::var_os("ORBE_NEAR_OUT") {
                    let _ = std::fs::write(path, orbe_engine::near::take_json());
                }
                let report = RunReport::new(&out, &results);
                emit(report.status(), &report)
            }
            Err(failure) => emit(Status::IoError, &failure),
        },
        Command::Run {
            netlist,
            out,
            blobs,
            profile: true,
        } => match run_file_profiled(&netlist, &out, &blobs, clock) {
            Ok((results, profiled)) => {
                let report = RunReport::new(&out, &results).with_profile(profiled);
                emit(report.status(), &report)
            }
            Err(failure) => emit(Status::IoError, &failure),
        },
    }
}

/// Nanoseconds since this process first asked. Only the profile reads it, so no result does.
#[allow(clippy::disallowed_methods)]
fn clock() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    let start = START.get_or_init(std::time::Instant::now);
    u64::try_from(start.elapsed().as_nanos()).unwrap_or(u64::MAX)
}
