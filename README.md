# clipotle

[![Release](https://img.shields.io/github/v/release/claudioc/clipotle)](https://github.com/claudioc/clipotle/releases)
![Platforms](https://img.shields.io/badge/platforms-macOS%20%7C%20Linux-blue)
![Language](https://img.shields.io/github/languages/top/claudioc/clipotle)
[![CI](https://github.com/claudioc/clipotle/actions/workflows/ci.yml/badge.svg)](https://github.com/claudioc/clipotle/actions/workflows/ci.yml)

Declarative CLI video assembler powered by [FFmpeg](https://ffmpeg.org/).

`clipotle` turns directories of photos and short video clips into reproducible MP4 montages driven by a versionable `clipotle.yaml` manifest.

## Table of Contents

- [Platform Compatibility](#platform-compatibility)
- [Install](#install)
- [Motivation](#motivation)
- [Quick Start](#quick-start)
- [Commands](#commands)
  - [`init`](#init)
  - [`update`](#update)
  - [`doctor`](#doctor)
  - [`render`](#render)
  - [`schema`](#schema)
- [Performance](#performance)
- [Prerequisites](#prerequisites)
- [Using with AI Agents](#using-with-ai-agents)
- [Running Tests](#running-tests)
- [Architecture & Design Docs](#architecture--design-docs)
- [Contributing](#contributing)
- [License](#license)

## Platform Compatibility

- **macOS:** primary tested platform (Apple Silicon), supporting both `h264_videotoolbox` hardware encoding and `libx264`.
- **Linux:** supported via `libx264` (`encoder: auto` automatically selects `libx264`); requires [FFmpeg](https://ffmpeg.org/) 5.0+ (7.0+ recommended for [HEIC/HEIF](#prerequisites) photos) and `fontconfig`.
- **Windows:** experimental and currently untested. The codebase avoids platform-specific dependencies, though Windows users may need to set an explicit font (such as `Arial` or a `.ttf` path instead of the default `Helvetica`), and FFmpeg path quoting edge cases have not yet been verified on Windows.

## Install

Choose one of the three installation options below (ordered from easiest to most hands-on):

| Method | Best for | Requirements | Tradeoff |
| :--- | :--- | :--- | :--- |
| **1. Homebrew** | macOS users who want a single command | Homebrew | Works out of the box, but pulls in a large `ffmpeg-full` dependency tree on macOS |
| **2. Precompiled Binary** | Users who want a lightweight install | FFmpeg installed separately | Small ~1 MB download; you manage FFmpeg yourself |
| **3. Build from Source** | Contributors and Rust users | Rust toolchain + FFmpeg | Most flexible, but requires compiling |

### 1. Homebrew (easiest, works out of the box)

```bash
brew install claudioc/tap/clipotle
```

On macOS (Apple Silicon), Homebrew installs `ffmpeg-full` as a dependency and configures `clipotle` to use it automatically (no manual `PATH` edit required). On Linux (x86_64), it installs `ffmpeg` and `fontconfig`.

> [!WARNING]
> Recent versions of Homebrew's `ffmpeg-full` are heavy and pull in a large set of upstream dependencies that `clipotle` does not control or use directly (for example `llama.cpp`, `whisper.cpp`, `ggml`, and Vulkan libraries). If you want a leaner installation, use option 2 (precompiled binary) and manage your own FFmpeg build.

To upgrade later:

```bash
brew update
brew upgrade clipotle
```

### 2. Precompiled Binary (lightweight, bring your own FFmpeg)

Requires FFmpeg installed separately; see [Prerequisites](#prerequisites) for version and feature requirements.

Download a precompiled binary archive (with SHA256 checksum) from [GitHub Releases](https://github.com/claudioc/clipotle/releases):

- **macOS (Apple Silicon):** `clipotle-<version>-aarch64-apple-darwin.tar.gz`
- **Linux (x86_64):** `clipotle-<version>-x86_64-unknown-linux-gnu.tar.gz`

Extract the archive and move `clipotle` somewhere on your `PATH` (for example `/usr/local/bin`):

```bash
tar -xzf clipotle-<version>-<target>.tar.gz
sudo mv clipotle-<version>-<target>/clipotle /usr/local/bin/
```

On macOS, if the archive was downloaded through a browser and Gatekeeper blocks the binary, clear its quarantine attribute:

```bash
xattr -d com.apple.quarantine /usr/local/bin/clipotle
```

Verify your download against the matching `.sha256` file with `shasum -a 256 -c` (macOS) or `sha256sum -c` (Linux), then run `clipotle doctor` to check FFmpeg and font availability.

### 3. Build from Source (requires Rust and FFmpeg)

Requires a Rust toolchain and FFmpeg; see [Prerequisites](#prerequisites) for details.

```bash
cargo build --release
```

The compiled binary is placed at `./target/release/clipotle`.

## Motivation

Most personal video montages fall into two repetitive patterns:

1. **Photo series:** turning a folder of dozens or hundreds of photos (for example, one photo a day over a year) into a video with subtle Ken Burns motion, dates, and captions extracted from EXIF metadata.
2. **Short video clips:** stitching together many short clips from a trip with consistent framing, transitions, a background soundtrack, and the occasional clip where you want to keep (or `solo`) the original audio.

Doing this by hand in a GUI timeline editor is tedious and hard to reproduce when you later tweak a caption, swap a song, or add new photos. `clipotle` lets you describe the whole montage in a single, versionable `clipotle.yaml` file (or let an AI agent build it with you via [skills/clipotle/SKILL.md](skills/clipotle/SKILL.md)), preview timing in seconds, and re-render cleanly with segment caching.

## Quick Start

For the impatient, turn a folder of photos and videos into an MP4 in four commands (use `cargo run -- ...` or `./target/release/clipotle ...` if `clipotle` is not in your `PATH`):

```bash
clipotle init ./media                # 1. scan media and create clipotle.yaml
clipotle doctor                      # 2. verify FFmpeg, fonts, paths, and soundtrack
clipotle render --preview --open     # 3. fast placeholder preview to check timing and text
clipotle render --open               # 4. render the final MP4 (out/video.mp4)
```

## Commands

Show top-level or subcommand help:

```bash
clipotle --help
clipotle init --help
```

### `init`

Generate a `clipotle.yaml` manifest from a directory of photos and/or video clips:

```bash
clipotle init ./media
```

`init` scans supported image (`jpg`, `jpeg`, `png`, `webp`, `heic`, `heif`, `tif`, `tiff`) and video (`mp4`, `mov`, `m4v`, `mkv`, `avi`, `webm`) files in parallel, extracts EXIF / `ffprobe` metadata (falling back to file modification time), records `_file_size`, sorts clips chronologically, sets `project.source_dir`, writes relative `file` names, and stamps `_added_on` (`init (YYYY-MM-DD)`).

<details>
<summary>Options for <code>init</code></summary>

- `-o, --output <PATH>`: target path for the generated manifest (default: `clipotle.yaml` in the current directory).
- `-m, --media-type <all|photo|video>`: filter which media types to include (default: `all`; also accepts `photos` / `videos`).
- `--first <N>`: keep only the `N` oldest clips (must be >= 1; conflicts with `--last`).
- `--last <N>`: keep only the `N` most recent clips, still ordered chronologically (must be >= 1; conflicts with `--first`).
- `-f, --force`: overwrite the target manifest if it already exists (without `--force`, `init` aborts to protect manual edits).

</details>

### `update`

Synchronize an existing `clipotle.yaml` with new or removed files in `project.source_dir` without overwriting existing clip metadata or overrides:

```bash
clipotle update                 # defaults to ./clipotle.yaml
clipotle update --dry-run       # preview added/missing clips without writing
clipotle update --append        # append new clips at the end instead of chronological order
clipotle update --prune         # remove clips whose files are missing on disk
```

<details>
<summary>Options for <code>update</code></summary>

- `-m, --media-type <all|photo|video>`: filter which media types to include when scanning for new clips (default: `all`).
- `--append`: append newly discovered clips at the end instead of inserting them chronologically.
- `--prune`: remove clips whose source files are missing from disk (without `--prune`, missing files trigger a warning and remain in the manifest).
- `--dry-run`: print a summary of added, missing, or pruned clips without modifying the manifest file.

</details>

### `doctor`

Validate a manifest and environment before rendering:

```bash
clipotle doctor                 # defaults to ./clipotle.yaml
clipotle doctor path/to/proj.yaml
clipotle doctor --json          # structured JSON output for scripts / AI agents
```

`doctor` verifies `ffmpeg` and `ffprobe` versions (including FFmpeg 5.0+ / HEIC 7.0+ warnings, `drawtext` and `xfade` filter support, and available H.264 encoders such as `libx264` / `h264_videotoolbox`), checks that the YAML manifest exists and passes schema validation, verifies that `project.source_dir`, all non-skipped clip files (and any configured `project.soundtrack.track`) are readable, probes soundtrack duration to report whether it will trim, loop with crossfade, or play once with fade-out (and validates `start_at < track_duration`), warns about any untracked orphan media files in `project.source_dir`, checks configured fonts (via file path or Fontconfig `fc-match`), verifies that the output directory is writable, and reports the number of clips to process.

### `render`

Render a video (or a fast placeholder preview) from a manifest:

```bash
clipotle render --preview --open          # fast placeholder preview -> out/video.preview.mp4
clipotle render                           # full render -> out/video.mp4 (defaults to ./clipotle.yaml)
clipotle render path/to/proj.yaml --open
```

<details>
<summary>Options for <code>render</code></summary>

- `--preview`: generate a `<stem>.preview.<ext>` video using numbered placeholder rectangles (`#1 / N`) with your real text overlays, cardinal positions, durations, transitions (`cut` / `crossfade`), and optional background soundtrack.
- `--open`: open the rendered video in the default system player when finished.
- `-f, --force`: overwrite the final output video if it already exists (without `--force`, `render` aborts; `--preview` always overwrites).
- `--no-cache`: ignore cached Stage 1 segments in `.clipotle-cache/` and re-render all clips from scratch.
- `-j, --jobs <N>`: number of parallel worker jobs for Stage 1 rendering (defaults to `min(cpus, 4)` with per-process `-threads` capping).

</details>

Encoding settings (`resolution`, `fps`, `encoder`, and `preset`) are configured under `project.encoding` in `clipotle.yaml`:

- `encoder`: `auto` (default, prefers `videotoolbox` when available and falls back to `x264`), `x264` (portable software encoding at CRF 18), or `videotoolbox` (macOS hardware encoding at `-q:v 70` for faster renders with ~20-40% larger files).
- `preset`: `fast`, `medium` (default), or `slow` (used by `x264`; trades encoding speed vs file size while keeping visual quality consistent at CRF 18).

Background soundtrack and per-clip audio mixing (see [ADR-0004](docs/adr/0004-audio-strategy.md)):

- `project.soundtrack`: configures a single background audio file (`track`), gain (`volume`, default `0.35`, range `0.0..=2.0`), optional track seek offset (`start_at`, default `0.0`), `fade_in` (default `0.0`), `fade_out` (default `2.0`), and short-track handling (`on_short`: `loop` with `crossfade` seams defaulting to `2.0s`, or `fade-out` to play once and fade out).
- `defaults.video.audio` and `clips[].audio`: control each video clip's original audio with `none` (mute clip, soundtrack plays), `keep` (layer clip audio with soundtrack), `duck` (lower soundtrack under clip audio), or `solo` (fade soundtrack smoothly to 0 during that clip and back in afterward).

### `schema`

Export the JSON Schema for `clipotle.yaml` (useful for IDE autocompletion with `yaml-language-server` and AI agents):

```bash
clipotle schema                         # print JSON Schema to stdout
clipotle schema -o clipotle.schema.json # write JSON Schema to file
```

## Performance

Cold-render benchmarks (`--no-cache`) measured on a **MacBook Pro M1 Pro (16 GB RAM)** at **1080p / 30 fps**:

| Workload | Encoder / Preset | Ken Burns / Transition | Wall Time | CPU |
| :--- | :--- | :--- | :--- | :--- |
| 25 clips | `x264` / `medium` | `normal` quality | `1m 28s` | ~716% |
| 25 clips | `x264` / `medium` | `high` quality | `1m 38s` | ~663% |
| 25 clips | `videotoolbox` (`auto`) | `high` quality | `41.2s` | ~204% |
| 100 clips | `x264` / `medium` | `0.3s` crossfade | `5m 30s` | ~677% |
| 100 clips | `x264` / `medium` | `1.5s` crossfade | `6m 31s` | ~655% |

- On Apple Silicon, `encoder: auto` selects `h264_videotoolbox`, which ran **more than 2x faster** with roughly **8x less user CPU time** than `libx264/medium` on the 25-clip benchmark (at ~20-40% larger file size).
- Stage 2 keeps memory usage strictly **O(1)** regardless of clip count via isolated 2-input `xfade` slices followed by `concat -c copy`.
- Subsequent renders reuse Stage 1 segments cached in `.clipotle-cache/`, so tweaking transitions, soundtrack settings, or a single clip skips re-rendering unchanged segments.

## Prerequisites

- [FFmpeg](https://ffmpeg.org/) (`ffmpeg` and `ffprobe`): **5.0+** minimum, **6.0+** or **7.x** recommended. **7.0+** is required for reliable native decoding of [HEIC/HEIF](https://en.wikipedia.org/wiki/High_Efficiency_Image_File_Format) photos (the High Efficiency Image Format used by default on modern iPhones for `.heic` / `.heif` captures).
- Required FFmpeg compiled-in features: `drawtext` (`libfreetype` + `libfontconfig`), an H.264 encoder (`libx264` and/or `h264_videotoolbox` on macOS), and standard filters (`xfade`, `acrossfade`, `zoompan`, `gblur`, `sidechaincompress`, `apad`).
- Optional: `fontconfig` (`fc-match`) so `clipotle doctor` can verify font family names before rendering.
- Rust toolchain (`rustc` / `cargo`): only required if you build from source instead of downloading a prebuilt binary.

If you already have `ffmpeg` installed, run `clipotle doctor` first (even before creating a `clipotle.yaml`) to see right away whether your existing setup has the required version, `drawtext` / `xfade` filters, and H.264 encoders before touching or reinstalling FFmpeg:

```bash
cargo run doctor
```

Install FFmpeg if `doctor` reports missing tools or features:

- **macOS ([Homebrew](https://brew.sh/)):** `brew install ffmpeg-full` and add `$(brew --prefix ffmpeg-full)/bin` to `PATH` (Homebrew's core `ffmpeg` formula omits `drawtext`, whereas the keg-only `ffmpeg-full` includes `libx264`, `h264_videotoolbox`, `drawtext`, `fontconfig`, and HEIC support)
- **Linux (Debian/Ubuntu):** `sudo apt install ffmpeg fontconfig` (older LTS releases ship FFmpeg 4.x and need a newer package or static build)
- **Windows:** `winget install Gyan.FFmpeg` (full build with `libx264` and `drawtext`)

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
- [ADR-0005: Distribution Strategy for End Users](docs/adr/0005-distribution-strategy.md)

## Contributing

See [AGENTS.md](AGENTS.md) for coding conventions, FFmpeg pipeline invariants, and workflow guidelines.

## License

Released under the [MIT License](LICENSE).
