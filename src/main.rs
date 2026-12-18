use clap::Parser;
use clipotle::cli::{Cli, Commands};
use clipotle::doctor::run_doctor;
use clipotle::init::run_init;
use clipotle::manifest::Manifest;
use clipotle::render::run_render;
use clipotle::update::run_update;
use std::fs;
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
        Commands::Update(args) => match run_update(&args) {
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
        Commands::Schema(args) => match Manifest::json_schema_string() {
            Ok(schema) => {
                if let Some(path) = args.output {
                    if let Err(err) = fs::write(&path, format!("{schema}\n")) {
                        eprintln!("Error: failed to write schema '{}': {err}", path.display());
                        return ExitCode::FAILURE;
                    }
                    println!("Schema written to {}", path.display());
                } else {
                    println!("{schema}");
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("Error: {err:#}");
                ExitCode::FAILURE
            }
        },
    }
}
