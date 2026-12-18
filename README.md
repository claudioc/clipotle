# clipotle

[![Release](https://img.shields.io/github/v/release/claudioc/clipotle)](https://github.com/claudioc/clipotle/releases)
[![License: MIT](https://img.shields.io/github/license/claudioc/clipotle)](LICENSE)
![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux-blue)
![Language](https://img.shields.io/github/languages/top/claudioc/clipotle)
[![CI](https://github.com/claudioc/clipotle/actions/workflows/ci.yml/badge.svg)](https://github.com/claudioc/clipotle/actions/workflows/ci.yml)

Declarative CLI video assembler powered by FFmpeg.

`clipotle` turns directories of photos and short video clips into reproducible MP4 montages driven by a versionable `clipotle.yaml` manifest.

## Platform Compatibility

- **macOS:** primary tested platform (Apple Silicon and Intel), supporting both `h264_videotoolbox` hardware encoding and `libx264`.
- **Linux:** supported via `libx264` (`encoder: auto` automatically selects `libx264`); requires FFmpeg 5.0+ (7.0+ recommended for HEIC/HEIF photos) and `fontconfig`.
- **Windows:** experimental and currently untested. The codebase avoids platform-specific dependencies, though Windows users may need to set an explicit font (such as `Arial` or a `.ttf` path instead of the default `Helvetica`), and FFmpeg path quoting edge cases have not yet been verified on Windows.

## Prerequisites

- Rust toolchain (`rustc` / `cargo`) to build from source.
- `ffmpeg` and `ffprobe` (**5.0+** minimum, **6.0+** or **7.x** recommended; **7.0+** is required for reliable native decoding of iPhone `.heic` / `.heif` photos).
- Required FFmpeg compiled-in features: `drawtext` (`libfreetype` + `libfontconfig`), an H.264 encoder (`libx264` and/or `h264_videotoolbox` on macOS), and standard filters (`xfade`, `acrossfade`, `zoompan`, `gblur`, `sidechaincompress`, `apad`).
- Optional: `fontconfig` (`fc-match`) so `clipotle doctor` can verify font family names before rendering.

If you already have `ffmpeg` installed, run `clipotle doctor` first (even before creating a `clipotle.yaml`) to see right away whether your existing setup has the required version, `drawtext` / `xfade` filters, and H.264 encoders before touching or reinstalling FFmpeg:

```bash
cargo run doctor
```

Install FFmpeg if `doctor` reports missing tools or features:

- **macOS (Homebrew):** `brew install ffmpeg-full` and add `$(brew --prefix ffmpeg-full)/bin` to `PATH` (Homebrew's core `ffmpeg` formula omits `drawtext`, whereas the keg-only `ffmpeg-full` includes `libx264`, `h264_videotoolbox`, `drawtext`, `fontconfig`, and HEIC support)
- **Linux (Debian/Ubuntu):** `sudo apt install ffmpeg fontconfig` (older LTS releases ship FFmpeg 4.x and need a newer package or static build)
- **Windows:** `winget install Gyan.FFmpeg` (full build with `libx264` and `drawtext`)

## Build

```bash
cargo build --release
```

## Usage

Show top-level or subcommand help:

```bash
cargo run -- --help
cargo run init --help
```

Generate a `clipotle.yaml` manifest from a directory of photos and/or video clips:

```bash
cargo run init ./media
```

Options for `init`:

- `-o, --output <PATH>`: target path for the generated manifest (default: `clipotle.yaml` in the current directory).
- `-m, --media-type <all|photo|video>`: filter which media types to include (default: `all`; also accepts `photos` / `videos`).
- `--first <N>`: keep only the `N` oldest clips (must be >= 1; conflicts with `--last`).
- `--last <N>`: keep only the `N` most recent clips, still ordered chronologically (must be >= 1; conflicts with `--first`).
- `-f, --force`: overwrite the target manifest if it already exists (without `--force`, `init` aborts to protect manual edits).

`init` scans supported image (`jpg`, `jpeg`, `png`, `webp`, `heic`, `heif`, `tif`, `tiff`) and video (`mp4`, `mov`, `m4v`, `mkv`, `avi`, `webm`) files in parallel, extracts EXIF / `ffprobe` metadata (falling back to file modification time), sorts clips chronologically, sets `project.source_dir`, writes relative `file` names, and stamps `_added_on` (`init (YYYY-MM-DD)`).

Synchronize an existing `clipotle.yaml` with new or removed files in `project.source_dir` without overwriting existing clip metadata or overrides:

```bash
cargo run update                 # defaults to ./clipotle.yaml
cargo run update --dry-run       # preview added/missing clips without writing
cargo run update --append        # append new clips at the end instead of chronological order
cargo run update --prune         # remove clips whose files are missing on disk
```

Options for `update`:

- `-m, --media-type <all|photo|video>`: filter which media types to include when scanning for new clips (default: `all`).
- `--append`: append newly discovered clips at the end instead of inserting them chronologically.
- `--prune`: remove clips whose source files are missing from disk (without `--prune`, missing files trigger a warning and remain in the manifest).
- `--dry-run`: print a summary of added, missing, or pruned clips without modifying the manifest file.

Validate a manifest and environment before rendering:

```bash
cargo run doctor                 # defaults to ./clipotle.yaml
cargo run doctor path/to/proj.yaml
cargo run doctor --json          # structured JSON output for scripts / AI agents
```

`doctor` verifies `ffmpeg` and `ffprobe` versions (including FFmpeg 5.0+ / HEIC 7.0+ warnings, `drawtext` and `xfade` filter support, and available H.264 encoders such as `libx264` / `h264_videotoolbox`), checks that the YAML manifest exists and passes schema validation, verifies that `project.source_dir`, all non-skipped clip files (and any configured `project.soundtrack.track`) are readable, probes soundtrack duration to report whether it will trim, loop with crossfade, or play once with fade-out (and validates `start_at < track_duration`), warns about any untracked orphan media files in `project.source_dir`, checks configured fonts (via file path or Fontconfig `fc-match`), verifies that the output directory is writable, and reports the number of clips to process.

Render a video (or a fast placeholder preview) from a manifest:

```bash
cargo run render --preview --open          # fast placeholder preview -> out/video.preview.mp4
cargo run render                           # full render -> out/video.mp4 (defaults to ./clipotle.yaml)
cargo run render path/to/proj.yaml --open
```

Options for `render`:

- `--preview`: generate a `<stem>.preview.<ext>` video using numbered placeholder rectangles (`#1 / N`) with your real text overlays, cardinal positions, durations, transitions (`cut` / `crossfade`), and optional background audio.
- `--open`: open the rendered video in the default system player when finished.
- `-f, --force`: overwrite the final output video if it already exists (without `--force`, `render` aborts; `--preview` always overwrites).
- `--no-cache`: ignore cached Stage 1 segments in `.clipotle-cache/` and re-render all clips from scratch.
- `-j, --jobs <N>`: number of parallel worker jobs for Stage 1 rendering (defaults to `min(cpus, 4)` with per-process `-threads` capping).

Encoding settings (`resolution`, `fps`, `encoder`, and `preset`) are configured under `project.encoding` in `clipotle.yaml`:

- `encoder`: `auto` (default, prefers `videotoolbox` when available and falls back to `x264`), `x264` (portable software encoding at CRF 18), or `videotoolbox` (macOS hardware encoding at `-q:v 70` for faster renders with ~20-40% larger files).
- `preset`: `fast`, `medium` (default), or `slow` (used by `x264`; trades encoding speed vs file size while keeping visual quality consistent at CRF 18).

Background soundtrack and per-clip audio mixing (see [ADR-0004](docs/adr/0004-audio-strategy.md)):

- `project.soundtrack`: configures a single background audio file (`track`), gain (`volume`, default `0.35`, range `0.0..=2.0`), optional track seek offset (`start_at`, default `0.0`), `fade_in` (default `0.0`), `fade_out` (default `2.0`), and short-track handling (`on_short`: `loop` with `crossfade` seams defaulting to `2.0s`, or `fade-out` to play once and fade out).
- `defaults.video.audio` and `clips[].audio`: control each video clip's original audio with `none` (mute clip, soundtrack plays), `keep` (layer clip audio with soundtrack), `duck` (lower soundtrack under clip audio), or `solo` (fade soundtrack smoothly to 0 during that clip and back in afterward).

Export the JSON Schema for `clipotle.yaml` (useful for IDE autocompletion with `yaml-language-server` and AI agents):

```bash
cargo run schema                         # print JSON Schema to stdout
cargo run schema -o clipotle.schema.json # write JSON Schema to file
```

## Using with AI Agents

`clipotle` ships with a portable Agent Skill at [skills/clipotle/SKILL.md](skills/clipotle/SKILL.md) (compatible with Antigravity, Claude Code, Codex, Cursor, and Gemini CLI). Point your agent at that skill to have it interview you, run `clipotle init`, customize `clipotle.yaml`, verify with `clipotle doctor --json`, preview with `--preview`, and render your final video.

## Running Tests

```bash
cargo test
```

## Architecture & Design Docs

- [ADR-0001: Core Architecture and FFmpeg Pipeline](docs/adr/0001-architecture-and-pipeline.md)
- [ADR-0002: Project Manifest Schema (`clipotle.yaml`)](docs/adr/0002-manifest-schema.md)
- [ADR-0003: Manifest Update Command (`update`)](docs/adr/0003-manifest-update-command.md)
- [ADR-0004: Audio Strategy and Soundtrack Alignment](docs/adr/0004-audio-strategy.md)

## Contributing

See [AGENTS.md](AGENTS.md) for coding conventions, FFmpeg pipeline invariants, and workflow guidelines.

## License

Released under the [MIT License](LICENSE).
