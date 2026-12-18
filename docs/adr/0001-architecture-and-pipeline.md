# ADR-0001: Core Architecture and FFmpeg Pipeline

- **Status:** Proposed
- **Date:** 2026-12-18
- **Related:** [ADR-0002: Project Manifest Schema (`clipotle.yaml`)](./0002-manifest-schema.md), [ADR-0003: Manifest Update Command (`update`)](./0003-manifest-update-command.md), [ADR-0004: Audio Strategy and Soundtrack Alignment](./0004-audio-strategy.md)

## Context

We want to build `clipotle`, a CLI tool that streamlines creating short videos from two common personal media workflows:

1. **Photo series (potentially hundreds of images):** for example, taking one photo almost every day over a year and assembling them into a single video with subtle motion (Ken Burns effect), an overlaid date, and an optional caption (extracted from EXIF metadata when available, or customized), with configurable text position.
2. **Short video clip series:** for example, concatenating many short 2-second clips recorded during a trip into one cohesive video, with consistent framing, optional date/caption overlays, and smooth transitions or clean cuts.

The tool should be driven from the command line using a declarative instruction file (such as YAML) so projects are reproducible, easy to tweak, and versionable.

Existing tools do not fit well:
- Consumer apps (Apple Photos, Google Photos, Immich) are not scriptable or CLI-driven.
- `editly` offers a similar declarative concept, but relies on native `gl`/`canvas` dependencies and is lightly maintained.
- `melt` (MLT Framework) is powerful but verbose to configure and lacks built-in EXIF/geocoding automation.
- Pure Python frame-by-frame rendering (MoviePy) is too slow for hundreds of high-resolution photos.

## Decision

Build `clipotle` as a **Rust CLI** (single native binary, using `clap`, `serde`, and `rayon`) that orchestrates **FFmpeg** via a two-stage rendering pipeline, driven by a declarative YAML project file.

### 1. Declarative Workflow (`init` + `render`)

1. **`clipotle init <input_dir> [-o <path>] [--force]`**: scans media files, extracts available metadata in parallel across files (EXIF `DateTimeOriginal`, optional EXIF caption, optional GPS coordinates for images; `ffprobe` for `creation_time` and stream info on videos), sorts them chronologically (falling back to file modification time/name), and writes `./clipotle.yaml` by default (or the path passed via `-o`/`--output`; see [ADR-0002](./0002-manifest-schema.md)). Aborts if the target file already exists unless `--force` is passed (incremental syncing is deferred to `clipotle update`, see [ADR-0003](./0003-manifest-update-command.md)).
2. **Manual refinement (optional):** the user edits `clipotle.yaml` to adjust global settings (resolution, aspect ratio, Ken Burns, font/position, transitions, audio track) or override/exclude individual clips and captions.
3. **`clipotle render clipotle.yaml`**: executes the FFmpeg pipeline and produces the final MP4.

### 2. Two-Stage FFmpeg Pipeline

Building a single giant `filter_complex` graph for 300+ photos exhausts memory and is hard to debug or cache. Instead, `clipotle` splits rendering into two stages:

1. **Stage 1: Per-clip normalization and effects (parallelizable + cacheable)**
   - Each photo or video clip is rendered independently into a normalized intermediate segment with identical resolution, frame rate (e.g., 30 fps), pixel format (`yuv420p`), and audio stream (adding silent audio via `anullsrc` if a clip has no audio track, so concatenation never fails).
   - **Photos:** apply upscale before `zoompan` (to avoid pixel jitter in FFmpeg's Ken Burns filter) and `drawtext` for date/caption at the configured position.
   - **Videos:** scale/crop or pad to target aspect ratio, `trim` to target duration (e.g., 2s), normalize audio, and apply `drawtext` if enabled.
   - Intermediate segments can be cached by a hash of clip path + settings, making re-renders after small edits near-instant.
   - Worker concurrency should cap `-threads` per `ffmpeg` process to avoid CPU oversubscription.

2. **Stage 2: Assembly**
   - **Hard cuts (e.g., "1 Second Everyday" style):** use FFmpeg's `concat` demuxer with `-c copy` (sequential remux, virtually instant).
   - **Crossfades / transitions (parallelizable):** avoid a single giant `xfade` / `acrossfade` chain across hundreds of clips. Instead, parallelize using either:
     - **Chunked / tree reduction:** group segments into batches (e.g., 15-20 clips), run `xfade` / `acrossfade` in parallel per batch, then merge the resulting chunks.
     - **Isolated transition rendering + `concat -c copy`:** render only the short overlap windows between adjacent clips in parallel (also cacheable per pair), then stream-copy concatenate the untouched clip bodies and transitions (requires identical codec parameters and clean keyframe boundaries).
   - **Background audio (optional):** trim and fade-out preparation of the music track can run in parallel with Stage 1, leaving only the fast final mux (`-shortest`) in Stage 2.

## Consequences

### Positive
- **Single native binary:** zero Python runtime or virtualenv setup, easy distribution, strong compile-time schema and CLI validation.
- **Fast and scalable:** parallel metadata extraction in `init` + parallel per-clip rendering and caching in `render` handle 365+ photos cleanly without blowing up RAM.
- **Reproducible:** `clipotle.yaml` serves as both documentation and build recipe for each video project.
- **Full control:** direct use of FFmpeg filters avoids fragile native Node/GL bindings while keeping output quality high.

### Negative / Trade-offs
- **External dependency:** requires `ffmpeg` (and `ffprobe`) installed on the host system.
- **FFmpeg filter quirks:** `zoompan` and `drawtext` escaping/font handling require careful wrapper logic in Rust.

## Open Questions

- **GPS reverse-geocoding:** whether to include offline city/country lookup (e.g., GeoNames + spatial index) in v1 or defer to v2.
- **Orientation handling:** default behavior when mixing portrait and landscape photos in a 16:9 or 9:16 canvas (smart crop vs blur-pillarbox vs fit with solid background).
- **Audio mixing:** when concatenating short video clips that have ambient audio, whether to keep original audio, duck it under background music, or mute it by default.
