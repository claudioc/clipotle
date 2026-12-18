use clap::Parser;
use clipotle::cli::{Cli, Commands};
use clipotle::doctor::run_doctor;
use clipotle::init::run_init;
use std::process::ExitCode;

/// Entry point: parses CLI flags and dispatches to the requested subcommand.
fn main() -> ExitCode {
    let cli = Cli::parse();

    match cli.command {
        Commands::Init(args) => match run_init(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("Error: {err:#}");
                ExitCode::FAILURE
            }
        },
        Commands::Doctor(args) => {
            if run_doctor(&args) {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Commands::Render(args) => {
            eprintln!(
                "Error: render is not implemented yet (manifest: '{}')",
                args.manifest.display()
            );
            ExitCode::FAILURE
        }
    }
}
