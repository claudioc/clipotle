use clap::{Args, Parser, Subcommand, ValueEnum};
use std::num::NonZeroUsize;
use std::path::PathBuf;

/// Top-level CLI parser for clipotle.
#[derive(Debug, Parser)]
#[command(
    name = "clipotle",
    version,
    before_help = concat!("clipotle v", env!("CARGO_PKG_VERSION")),
    after_help = "Copyright (c) 2026 Claudio Cicali (MIT License)",
    about = "Declarative CLI video assembler powered by FFmpeg",
    long_about = "Generate and render reproducible photo/video montage projects from a declarative clipotle.yaml manifest."
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

/// Supported CLI subcommands.
#[derive(Debug, Subcommand)]
pub enum Commands {
    /// Scan a media directory and generate a clipotle.yaml project manifest.
    Init(InitArgs),

    /// Sync an existing clipotle.yaml manifest with its project.source_dir.
    Update(UpdateArgs),

    /// Validate a clipotle.yaml manifest, paths, permissions, and external tools.
    Doctor(DoctorArgs),

    /// Render a video from a clipotle.yaml project manifest.
    Render(RenderArgs),

    /// Print the JSON Schema for clipotle.yaml (for IDE autocompletion and AI agents).
    Schema(SchemaArgs),
}

/// Media type filter for `clipotle init`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum MediaFilter {
    /// Include both photos and video clips.
    All,
    /// Include only photo files.
    #[value(alias = "photos")]
    Photo,
    /// Include only video files.
    #[value(alias = "videos")]
    Video,
}

/// Arguments for the `init` subcommand.
#[derive(Debug, Args)]
pub struct InitArgs {
    /// Directory containing source photos and/or video clips.
    pub input_dir: PathBuf,

    /// Path where the generated manifest will be written.
    #[arg(short, long, default_value = "clipotle.yaml")]
    pub output: PathBuf,

    /// Filter which media types to include in the manifest.
    #[arg(short = 'm', long = "media-type", value_enum, default_value_t = MediaFilter::All)]
    pub media_type: MediaFilter,

    /// Keep only the N oldest clips (chronologically).
    #[arg(long, value_name = "N", conflicts_with = "last")]
    pub first: Option<NonZeroUsize>,

    /// Keep only the N most recent clips (still ordered chronologically).
    #[arg(long, value_name = "N", conflicts_with = "first")]
    pub last: Option<NonZeroUsize>,

    /// Overwrite the manifest file if it already exists.
    #[arg(short, long)]
    pub force: bool,
}

/// Arguments for the `update` subcommand.
#[derive(Debug, Args)]
pub struct UpdateArgs {
    /// Path to the clipotle.yaml manifest file.
    #[arg(default_value = "clipotle.yaml")]
    pub manifest: PathBuf,

    /// Append newly discovered clips at the end instead of inserting chronologically.
    #[arg(long)]
    pub append: bool,

    /// Remove clips whose source files are missing from disk.
    #[arg(long)]
    pub prune: bool,

    /// Preview added, missing, or pruned clips without modifying the manifest file.
    #[arg(long = "dry-run")]
    pub dry_run: bool,

    /// Filter which media types to include when scanning for new clips.
    #[arg(short = 'm', long = "media-type", value_enum, default_value_t = MediaFilter::All)]
    pub media_type: MediaFilter,
}

/// Arguments for the `doctor` subcommand.
#[derive(Debug, Args)]
pub struct DoctorArgs {
    /// Path to the clipotle.yaml manifest file.
    #[arg(default_value = "clipotle.yaml")]
    pub manifest: PathBuf,

    /// Emit structured JSON diagnostics instead of human-readable text.
    #[arg(long)]
    pub json: bool,
}

/// Arguments for the `schema` subcommand.
#[derive(Debug, Args)]
pub struct SchemaArgs {
    /// Optional file path to write the JSON Schema to (prints to stdout when omitted).
    #[arg(short, long)]
    pub output: Option<PathBuf>,
}

/// Arguments for the `render` subcommand.
#[derive(Debug, Args)]
pub struct RenderArgs {
    /// Path to the clipotle.yaml manifest file.
    #[arg(default_value = "clipotle.yaml")]
    pub manifest: PathBuf,

    /// Render a fast placeholder preview (`*.preview.mp4`) with numbered rectangles
    /// instead of decoding real photos/videos.
    #[arg(long)]
    pub preview: bool,

    /// Open the rendered video in the default system player when finished.
    #[arg(long)]
    pub open: bool,

    /// Ignore cached Stage 1 segments and re-render all clips from scratch.
    #[arg(long = "no-cache")]
    pub no_cache: bool,

    /// Overwrite the output video if it already exists (previews always overwrite).
    #[arg(short, long)]
    pub force: bool,

    /// Number of parallel worker jobs for Stage 1 rendering.
    #[arg(short = 'j', long, value_name = "N")]
    pub jobs: Option<NonZeroUsize>,
}
