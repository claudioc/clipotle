use clap::Parser;
use clipotle::cli::{Cli, Commands};
use clipotle::doctor::run_doctor;
use clipotle::init::run_init;
use clipotle::render::run_render;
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
        Commands::Render(args) => match run_render(&args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("Error: {err:#}");
                ExitCode::FAILURE
            }
        },
    }
}
