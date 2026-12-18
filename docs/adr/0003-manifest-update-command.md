# ADR-0003: Manifest Update Command (`update`)

- **Status:** Accepted
- **Date:** 2026-12-18
- **Related:** [ADR-0001: Core Architecture and FFmpeg Pipeline](./0001-architecture-and-pipeline.md), [ADR-0002: Project Manifest Schema (`clipotle.yaml`)](./0002-manifest-schema.md)

## Context

Users often add or remove photos or video clips in a project directory after they have already generated and customized `clipotle.yaml` (captions, custom `text`, `ken_burns` overrides, `trim_start`, `skip: true`, etc.).

If `clipotle init` silently overwrote an existing manifest, those manual edits would be lost. Storing full directory prefixes on every clip (`clips[].src`) also duplicates the media directory across every entry and makes moving or scanning `source_dir` more cumbersome.

## Decision

1. **`clipotle init` is strictly for creation:** if the target manifest file already exists, `init` aborts with a non-zero exit code and a clear error message unless `--force` is explicitly provided.
2. **Store `project.source_dir` + `clips[].file`:** `project.source_dir` holds the media directory path (relative to `clipotle.yaml` or absolute), and each entry in `clips` specifies `file` relative to `project.source_dir`.
3. **Track provenance with `_added_on`:** `init` stamps `clips[].meta._added_on` as `init (YYYY-MM-DD)`, and `update` stamps newly discovered clips as `update (YYYY-MM-DD)`.
4. **Dedicated `clipotle update [manifest]` command:**
   - Scans `project.source_dir` (respecting `-m / --media-type <all|photo|video>`).
   - **Existing clips are never overwritten:** `meta` and per-clip overrides on existing entries remain untouched.
   - **Insertion order:** inserts newly discovered clips chronologically by default while preserving existing clips' relative order, or appends them at the end when `--append` is passed.
   - **Missing files:** emits a warning for each manifest entry whose file no longer exists on disk and leaves it in place by default; removes missing entries when `--prune` is passed.
   - **Dry-run preview:** `--dry-run` prints a summary of added/missing/pruned clips without modifying `clipotle.yaml`.
5. **Doctor integration:** `clipotle doctor` validates `project.source_dir` and emits a non-fatal warning (`orphan_files` in `--json`) when supported media files in `source_dir` are not present in `clips:`, suggesting `clipotle update`.

## Consequences

### Positive
- Clean manifests without repeated directory prefixes across hundreds of clips.
- Safe, predictable incremental updates that preserve manual edits and show clear provenance via `_added_on`.
- `doctor` helps catch both missing referenced files and untracked orphan files in `source_dir`.
