# ADR-0003: Manifest Update Command (`update`)

- **Status:** Proposed (deferred)
- **Date:** 2026-12-18
- **Related:** [ADR-0001: Core Architecture and FFmpeg Pipeline](./0001-architecture-and-pipeline.md), [ADR-0002: Project Manifest Schema (`clipotle.yaml`)](./0002-manifest-schema.md)

## Context

Users often add new photos or video clips to an existing project directory after they have already generated and customized `clipotle.yaml` (captions, custom `text`, `ken_burns` overrides, `trim_start`, `enabled: false`, etc.).

If `clipotle init` silently overwrote an existing manifest, those manual edits would be lost. On the other hand, overloading `init` with implicit merge logic makes its behavior harder to predict.

## Decision

1. **`clipotle init` is strictly for creation:** if the target manifest file already exists, `init` aborts with a non-zero exit code and a clear error message unless `--force` is explicitly provided.
2. **Introduce a dedicated `clipotle update` command (deferred to a later milestone):** `update` will synchronize an existing `clipotle.yaml` with changes in the media directory while preserving user customizations.

## Open Questions (to be designed later)

- **Insertion order:** how newly discovered clips should be placed (chronological insertion vs appending at the end when the user manually reordered clips).
- **Removed files:** whether missing files on disk should be flagged, disabled (`enabled: false`), or removed.
- **Metadata refresh:** whether `update` should leave existing `meta` untouched or offer a flag to re-extract EXIF/`ffprobe` fields.
