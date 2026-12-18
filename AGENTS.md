# Agent & Contributor Guidelines (`clipotle`)

This file documents the architecture, conventions, and workflow rules for AI coding agents and human contributors working on `clipotle`.

## Project Overview

`clipotle` is a Rust CLI tool that assembles directories of photos and short video clips into MP4 videos via FFmpeg, driven by a declarative `clipotle.yaml` manifest.

Before making architectural changes, read the ADRs in `docs/adr/`:
- [ADR-0001: Core Architecture and FFmpeg Pipeline](docs/adr/0001-architecture-and-pipeline.md)
- [ADR-0002: Project Manifest Schema (`clipotle.yaml`)](docs/adr/0002-manifest-schema.md)
- [ADR-0003: Manifest Update Command (`update`)](docs/adr/0003-manifest-update-command.md)
- [ADR-0004: Audio Strategy and Soundtrack Alignment](docs/adr/0004-audio-strategy.md)

## Repository Layout

- `src/cli.rs`: `clap` CLI definitions and argument validation (`init`, `update`, `doctor`, `render`, `schema`).
- `src/manifest.rs`: Typed `clipotle.yaml` schema (`serde`) and semantic validation.
- `src/media.rs`: Parallel media discovery and EXIF/`ffprobe` metadata extraction (`rayon`).
- `src/init.rs`: `clipotle init` manifest generation and inline enum comments.
- `src/update.rs`: `clipotle update` incremental manifest synchronization (`--append`, `--prune`, `--dry-run`).
- `src/doctor.rs`: Environment, manifest, file readability, orphan file detection, font (`fc-match`), and output writability diagnostics.
- `src/resolve.rs`: Deep-merge of `defaults` + per-clip overrides, `{placeholder}` interpolation, and transition handle calculation.
- `src/render/`: Two-stage FFmpeg pipeline (`stage1.rs`, `cache.rs`, `drawtext.rs`, `progress.rs`, `mod.rs`).
- `skills/clipotle/SKILL.md`: Portable Agent Skill guiding AI agents to interactively build and render `clipotle.yaml` projects.
- `tests/`: Integration tests (`cli_init.rs`, `cli_update.rs`, `cli_doctor.rs`, `cli_render_preview.rs`).

## Build & Test Commands

```bash
cargo build --release
cargo test
cargo run -- --help
```

## Coding & Documentation Conventions

- **English only:** everything committed to the repository (code, comments, documentation, `TODO.md`, ADRs, commit messages) must be written in English.
- **Function comments:** every non-trivial function must have a concise English comment explaining its purpose and any non-obvious behavior.
- **No em-dashes in prose:** avoid em-dashes in documentation and comments; use commas, colons, or parentheses instead.
- **Keep `README.md` and `skills/clipotle/SKILL.md` in sync:** any change to user-facing functionality (build steps, CLI flags, manifest schema, enum values, validation rules, test commands, new features) must be documented in `README.md` AND reflected in `skills/clipotle/SKILL.md` in the same change so downstream AI agents always have accurate instructions.
- **Manifest compatibility & validation:**
  - Keep `version: 1` manifests backward-compatible whenever adding optional fields (use `#[serde(default)]`).
  - Keep `#[derive(JsonSchema)]` on all manifest types so `clipotle schema` always stays in sync with the Rust structs.
  - Leading `_` keys in `meta` are reserved for `clipotle` (`project.meta` forbids `_`; `clips[].meta` allows only known auto-extracted metadata keys).
- **FFmpeg pipeline invariants:**
  - Always cap `-threads`, `-filter_threads`, and `-filter_complex_threads` per worker process to prevent CPU/thread oversubscription.
  - Keep Stage 2 memory usage O(1) via isolated 2-input `xfade` transitions (`offset=0`) + `concat -c copy`; avoid chaining many `xfade` inputs in a single FFmpeg process.
  - Bump `CACHE_SCHEMA_VERSION` in `src/render/cache.rs` whenever Stage 1 encoding or filter behavior changes in a way that invalidates cached segments.

## Git & Development Workflow

- **Dedicated branch:** always create and switch to a dedicated Git branch (for example `git switch -c feat/<topic>` or `fix/<topic>`) before modifying code, rather than committing directly to `main`.
- **Plan in `TODO.md`:** before starting a multi-step feature or new milestone, add unchecked `[ ]` items to `TODO.md` and mark them `[x]` as each step finishes.
- **Bump version on completed features:** when completing a user-facing feature or bug fix, bump `package.version` in `Cargo.toml` following SemVer (minor for new features, patch for bug fixes) and add a matching section in `CHANGELOG.md` so the automated release workflow publishes accurate release notes.
- **Verify before committing:** run `cargo test` and ensure all unit and integration tests pass with zero compiler warnings.
