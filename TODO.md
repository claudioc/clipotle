# TODO

## Milestone 1: Project Bootstrap, CLI & `init`

- [x] Initialize Git repository (`main`) and create a dedicated feature branch (`feat/bootstrap-cli-init`)
- [x] Bootstrap Rust Cargo project (`Cargo.toml`, `src/main.rs`, `.gitignore`) with core dependencies (`clap`, `serde`, `serde_yml`, `rayon`, `kamadak-exif`, `chrono`, `anyhow`)
- [x] Define CLI interface and argument validation with `clap` (`clipotle --help`, `clipotle init <input_dir> [-o/--output <path>] [--force]`, plus placeholder `render` subcommand)
- [x] Define manifest data structures (`version`, `project`, `defaults`, `clips`) matching ADR-0002, including validation rules (such as `_` prefix reservation in `meta`)
- [x] Implement media discovery and parallel metadata extraction for `init` (EXIF date/caption for images, `ffprobe` for videos, fallback to file mtime/name, chronological sorting)
- [x] Implement `clipotle init` YAML generation (abort if output file exists unless `--force`, write relative `src` paths)
- [x] Add unit and integration tests for CLI validation, manifest serialization/validation, and `init` behavior
- [x] Document build, usage, CLI flags, and test instructions in `README.md`
- [x] Implement `clipotle doctor [manifest]` command (YAML validation, clip/dir readability, output writability, clip count, `ffmpeg`/`ffprobe` versions) with integration tests

## Milestone 2: `render` Pipeline & `--preview` Mode

- [x] Create dedicated feature branch (`feat/render-pipeline`)
- [x] Implement per-clip config resolution (deep-merge `defaults` + shorthands) and `{placeholder}` template interpolation (`_index`, `_total`, `_filename`, `_stem`, `_type`, `date_format`, empty-line stripping)
- [x] Implement `drawtext` helper (3x3 cardinal grid positioning with `margin`, font/fontfile resolution, and safe multiline text file rendering)
- [x] Implement Stage 1 `--preview` mode: render synthetic colored placeholder rectangles with centered clip number (`#1`, `#2`, ...) plus real text overlays, durations, and transitions into `<stem>.preview.mp4`
- [x] Implement Stage 2 assembly (`concat -c copy` for hard cuts, chunked `xfade`/`acrossfade` for crossfades, `project.text` persistent overlay, and optional `project.audio` with volume/fade-out)
- [x] Wire `clipotle render [manifest] [--preview] [--open] [-j/--jobs <N>]` CLI options and progress output
- [x] Add unit tests (resolution, templates, positioning) and end-to-end FFmpeg integration tests for `--preview`
- [x] Document `render --preview` workflow and flags in `README.md`
- [x] Implement Stage 1 real photo and video rendering (`fit` modes `crop` / `blur-pillarbox` / `pad`, Ken Burns `zoompan`, video `trim_start`/duration, audio `none` / `keep` / `duck`, parallel execution with `rayon`, and hash-based segment cache)
- [x] Add end-to-end integration tests for real photo/video rendering and update `README.md`

## Milestone 3: Encoding Performance & Hardware Acceleration

- [x] Add configurable video encoder options under `project.encoding` (`resolution`, `fps`, `encoder`, `preset`) supporting `libx264` presets (`fast`, `medium`, `slow`) and optional hardware encoding (`h264_videotoolbox` on macOS, with automatic fallback to `libx264` in `auto` mode)
- [x] Teach `clipotle doctor` to detect and report available hardware encoders (`ffmpeg -encoders`)
- [x] Include encoder/preset settings in the Stage 1 cache key and bump `CACHE_SCHEMA_VERSION`
- [x] Document encoder options and tradeoffs (speed vs file size) in `README.md`

## Milestone 4: Agent-Friendly Tooling (`SKILL.md`, `schema`, `doctor --json`)

- [x] Add `clipotle schema [-o <path>]` subcommand generating JSON Schema from `Manifest` structs via `schemars`
- [x] Add `--json` output mode to `clipotle doctor` for structured machine-readable diagnostics
- [x] Create portable Agent Skill in `skills/clipotle/SKILL.md` for interactive video creation workflows
- [x] Update `AGENTS.md` to require keeping `skills/clipotle/SKILL.md` in sync with schema/CLI changes
- [x] Add integration tests for `schema` and `doctor --json` and document them in `README.md`

## Milestone 5: `project.source_dir`, `clips[].file`, `_added_on` & `update` Command

- [x] Refactor manifest schema (`project.source_dir`, `clips[].file`, `_added_on` in allowed auto-extracted meta keys)
- [x] Add `clipotle update [manifest]` CLI subcommand (`--append`, `--prune`, `--dry-run`, `-m/--media-type`)
- [x] Update `init` to emit `project.source_dir`, relative `file` names, and `_added_on: init (YYYY-MM-DD)`
- [x] Implement `clipotle update` (`update (YYYY-MM-DD)`, chronological insertion vs `--append`, missing file warnings vs `--prune`, `--dry-run`, non-destructive preservation)
- [x] Update `resolve` and add `orphan_files` detection warning to `clipotle doctor`
- [x] Update existing tests and add `tests/cli_update.rs` integration tests
- [x] Update `README.md`, `skills/clipotle/SKILL.md`, `AGENTS.md`, local `clipotle.yaml`, bump version to `0.3.0`, and verify tests/release build

## Milestone 6: Soundtrack & Per-Clip Audio Control (ADR-0004)

- [x] Rename `project.audio` to `project.soundtrack` (`ProjectSoundtrackConfig`) with `track`, `volume`, `start_at`, `fade_in`, `fade_out`, `on_short` (`loop | fade-out`), `crossfade`, semantic validation, and `JsonSchema`
- [x] Add `solo` variant to `VideoAudioMode` (`none | keep | duck | solo`) and compute timeline `[start, end]` mute windows for `solo` clips in `src/resolve.rs`
- [x] Update Stage 2 soundtrack muxing in `src/render/mod.rs` to support `start_at`, `fade_in`, `fade_out`, `on_short` (`loop` with `acrossfade` seams vs. `fade-out`), and smooth fade-to-0/fade-back-in volume automation for `solo` clip windows
- [x] Update `clipotle doctor` to probe soundtrack duration with `ffprobe`, report video vs. audio duration and alignment strategy, and validate `start_at < track_duration`
- [x] Add unit and integration tests for soundtrack validation, `doctor` audio diagnostics, `on_short` (`loop` and `fade-out`), and `solo` clip windows
- [x] Update `README.md`, `skills/clipotle/SKILL.md`, `docs/adr/0002-manifest-schema.md`, mark ADR-0004 as `Accepted`, bump `Cargo.toml` version to `0.4.0`, and verify all tests/release build

## Milestone 7: End-User Distribution (ADR-0005)

- [x] Write `docs/adr/0005-distribution-strategy.md`
- [x] Extend `.github/workflows/ci.yml` to build and upload Linux (`x86_64-unknown-linux-gnu`) and macOS (`aarch64-apple-darwin`) release archives with SHA256 checksums on new GitHub Releases
- [x] Document prebuilt binary installation in `README.md`
- [x] Phase 2: Create `claudioc/homebrew-tap` formula pointing at GitHub Release archives and declaring `ffmpeg-full` on macOS
