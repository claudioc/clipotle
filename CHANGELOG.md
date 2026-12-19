# Changelog

All notable changes to `clipotle` are documented in this file.

## 1.2.1 - 2026-12-19

### Fixes & UX
- **Friendlier missing-manifest check (`clipotle doctor`)**: Reports a `[WARN]` prompting users to run `clipotle init <input_dir>` instead of a `[FAIL]` when no configuration file exists yet, so new users can verify FFmpeg cleanly right after installing.
- **Documentation (`README.md`)**: Reorganized `Install` immediately after `Platform Compatibility` with all three methods ordered from easiest to most hands-on, added a warning about Homebrew `ffmpeg-full`'s heavy dependency tree, and moved `Prerequisites` before `Using with AI Agents`.

## 1.2.0 - 2026-12-19

### Distribution & CI
- **Precompiled release binaries (`.github/workflows/ci.yml`)**: Automated GitHub Release creation now builds and uploads Linux (`x86_64-unknown-linux-gnu`) and macOS Apple Silicon (`aarch64-apple-darwin`) `.tar.gz` archives alongside `.sha256` checksum files.
- **Distribution ADR (`docs/adr/0005-distribution-strategy.md`)**: Documented the phased distribution plan (GitHub Release binaries, planned Homebrew tap with `ffmpeg-full`, and optional future channels).

## 1.1.0 - 2026-12-18

### Features
- **Auto-extracted `_file_size` clip metadata (`src/media.rs`, `src/manifest.rs`)**: Added `_file_size` to `ALLOWED_AUTO_META_KEYS` and populated human-readable file sizes (B, KB, MB, GB) in `clips[].meta` during both `clipotle init` and `clipotle update` (also usable as `{_file_size}` in text overlay templates).

## 1.0.0 - 2026-12-18

### Features
- **Declarative `clipotle.yaml` workflow (`init`, `update`, `doctor`, `render`, `schema`)**: Versioned manifest separating `project`, `defaults`, and `clips`, with deep-merge overrides, shorthands (`ken_burns: false`, `text: false`, `text: "..."`), non-destructive `skip: true`, and reserved `_`-prefixed built-in/auto-extracted metadata keys.
- **Parallel media discovery & incremental sync (`init`, `update`)**: Scans photos and videos in parallel via `rayon` with EXIF and `ffprobe` metadata extraction, `--media-type` filtering, `--first`/`--last` slicing, `project.source_dir` + relative `clips[].file` paths, `_added_on` provenance stamps (`init` / `update`), chronological insertion vs `--append`, missing-file warnings vs `--prune`, and `--dry-run`.
- **Two-stage FFmpeg pipeline & `--preview` mode**: Renders normalized Stage 1 segments in parallel with a content-addressed `.clipotle-cache/` cache and thread-capped worker processes, plus fast numbered placeholder previews (`<stem>.preview.<ext>`). Stage 2 uses `concat -c copy` for hard cuts and isolated 2-input `xfade`/`acrossfade` transitions (`offset=0`) with body slicing for strictly O(1) RAM assembly across 11 transition types.
- **Visual framing, motion & text overlays**: Supports `fit` modes (`crop`, `blur-pillarbox`, `pad`), Ken Burns `zoompan` (`quality: high | normal`, `direction: auto | in | out`), OS-aware default text font (`Helvetica` on macOS, `Arial` on Windows, `Liberation Sans` on Linux), 3x3 cardinal `drawtext` overlays with `{placeholder}` interpolation, empty-line stripping, and mutually exclusive `boxed` / `box` background styling.
- **Encoding & hardware acceleration (`project.encoding`)**: Configurable `resolution`, `fps`, `encoder` (`auto`, `x264`, `videotoolbox` with runtime probe and automatic fallback to `libx264`), and `preset` (`fast`, `medium`, `slow`).
- **Soundtrack & per-clip audio control (`project.soundtrack`, `clips[].audio`)**: Single-track background soundtrack alignment (`track`, `volume`, `start_at`, `fade_in`, `fade_out`, `on_short: loop | fade-out`, `crossfade`) with crossfaded looping and per-clip video audio modes (`none`, `keep`, `duck` via `sidechaincompress`, and `solo` with smooth fade-to-0 / fade-back-in volume automation).
- **Agent-friendly tooling**: `clipotle schema` exports JSON Schema generated from the Rust manifest structs via `schemars`, paired with the portable Agent Skill in `skills/clipotle/SKILL.md`.

### Diagnostics & CI
- **Environment & manifest diagnostics (`clipotle doctor`)**: Reports tool versions, FFmpeg 5.0+ and HEIC 7.0+ warnings, `drawtext`/`xfade` filter checks, H.264 encoder detection, font resolution (`fc-match`), orphan media warnings, soundtrack duration alignment reporting, output writability checks, actionable Homebrew/APT/Winget install hints, and structured `--json` output.
- **Cross-platform CI & automated releases**: GitHub Actions workflow running `clippy`, `cargo test`, and `cargo build --release` on `ubuntu-latest` (with `ffmpeg`, `fontconfig`, `fonts-liberation`) and `macos-latest` (with `ffmpeg-full`), plus automated tagging and GitHub Release creation from `CHANGELOG.md` when `package.version` advances on `main`.
