# TODO

## Milestone 1: Project Bootstrap, CLI & `init`

- [ ] Initialize Git repository (`main`) and create a dedicated feature branch (`feat/bootstrap-cli-init`)
- [ ] Bootstrap Rust Cargo project (`Cargo.toml`, `src/main.rs`, `.gitignore`) with core dependencies (`clap`, `serde`, `serde_yml`, `rayon`, `kamadak-exif`, `chrono`, `anyhow`)
- [ ] Define CLI interface and argument validation with `clap` (`clipotle --help`, `clipotle init <input_dir> [-o/--output <path>] [--force]`, plus placeholder `render` subcommand)
- [ ] Define manifest data structures (`version`, `project`, `defaults`, `clips`) matching ADR-0002, including validation rules (such as `_` prefix reservation in `meta`)
- [ ] Implement media discovery and parallel metadata extraction for `init` (EXIF date/caption for images, `ffprobe` for videos, fallback to file mtime/name, chronological sorting)
- [ ] Implement `clipotle init` YAML generation (abort if output file exists unless `--force`, write relative `src` paths)
- [ ] Add unit and integration tests for CLI validation, manifest serialization/validation, and `init` behavior
- [ ] Document build, usage, CLI flags, and test instructions in `README.md`
