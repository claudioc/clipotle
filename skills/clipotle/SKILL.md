---
name: clipotle
description: Create, customize, validate, preview, and render photo/video montage manifests (`clipotle.yaml`) using the `clipotle` CLI. Use when the user wants to assemble a directory of photos or short video clips into an MP4 video with Ken Burns motion, transitions, text overlays, or background music.
---

# `clipotle` Video Assembly Skill

Guide the user through turning a folder of photos and/or short video clips into an MP4 video using `clipotle`, without requiring them to memorize the YAML schema.

## Workflow

Follow this interactive loop step by step:

1. **Gather requirements (brief interview)**
   Ask only what the user has not already specified:
   - **Source media folder** (and whether to include `all`, `photo`, or `video` only, plus optional `--first N` or `--last N` for quick tests).
   - **Output format**: landscape (`1920x1080`) vs vertical (`1080x1920`), and frame rate (default `30`).
   - **Framing (`fit`)**: `blur-pillarbox` (blurred backdrop behind mismatched aspect ratios, default), `crop` (fill frame), or `pad` (black bars).
   - **Pacing & motion**: photo duration (default `2.5s`), video clip duration (default `2.0s`), Ken Burns on/off (`quality: high | normal`, `zoom: 1.08`), and transitions (`none`, `crossfade`, `fadeblack`, `dissolve`, `slideleft`, etc., with duration e.g. `0.3s`).
   - **Text overlays**: whether to show dates/captions/locations (`defaults.text`), a project-wide title/watermark or debug filename (`project.text`), cardinal position (`NW`..`SE`, `C`), and whether to enable `boxed: true` for contrast.
   - **Audio**: optional background soundtrack (`project.soundtrack`: `track`, `volume`, `start_at`, `fade_in`, `fade_out`, `on_short: loop | fade-out`, `crossfade`) and per-clip video audio mode (`none`, `keep`, `duck`, `solo`). Use `solo` to fade the soundtrack smoothly down to silence for a single clip (for example a cute moment or spoken clip) and back in afterward.

2. **Generate the starter manifest**
   ```bash
   clipotle init <input_dir> [-o clipotle.yaml] [-m all|photo|video] [--first N | --last N] [--force]
   ```
   Never pass `--force` without user confirmation if the manifest already exists.
   To add new media files to an existing project without losing manual edits, run:
   ```bash
   clipotle update [clipotle.yaml] [--append] [--prune] [--dry-run] [-m all|photo|video]
   ```

3. **Customize `clipotle.yaml`**
   Edit the generated manifest to apply the user's preferences. If you ever need the exact machine-readable schema for every field and enum, run:
   ```bash
   clipotle schema
   ```

4. **Validate before rendering**
   Run `clipotle doctor --json [clipotle.yaml]` and inspect the JSON `checks` array. Fix any `fail` items (missing fonts, invalid `_`-prefixed meta keys, missing media/audio paths, unwritable output dir) and re-run until `"ok": true`.

5. **Fast visual check (`--preview`)**
   Before running a full render, offer to generate a fast placeholder preview (`<stem>.preview.mp4`) so the user can verify text placement, pacing, and transitions in seconds:
   ```bash
   clipotle render [clipotle.yaml] --preview --open
   ```

6. **Final render**
   Once the user approves the preview (or asks to render directly):
   ```bash
   clipotle render [clipotle.yaml] --open
   ```
   Pass `-f` / `--force` only when overwriting an existing final MP4 with user consent. Pass `--no-cache` only if Stage 1 cache should be bypassed.

## `clipotle.yaml` Quick Reference

```yaml
version: 1
project:
  output: out/video.mp4
  source_dir: media           # directory containing clips (relative to clipotle.yaml or absolute)
  encoding:
    resolution: '1920x1080'   # <width>x<height>
    fps: 30
    encoder: auto             # auto | x264 | videotoolbox
    preset: medium            # fast | medium | slow (used by x264)
  meta:                       # user-defined project variables (NO leading `_`)
    trip: "Japan 2026"
  text:                       # optional project-level overlay (supports per-clip placeholders too)
    template: "{trip}"
    position: NW              # NW | N | NE | W | C | E | SW | S | SE (case-insensitive, `center` -> `C`)
    font: Helvetica           # optional (default: Helvetica)
    font_size: 26             # optional (default: 26)
    color: "#FFFFFF"          # optional (default: #FFFFFF)
    margin: 40                # optional (default: 40)
    boxed: true               # optional: auto-inverted background box (mutually exclusive with `box`)
  soundtrack:                 # optional background soundtrack
    track: assets/music.mp3
    volume: 0.35              # 0.0..=2.0 (default: 0.35)
    start_at: 0.0             # seconds offset into track (default: 0.0)
    fade_in: 0.5              # seconds (default: 0.0)
    fade_out: 2.0             # seconds (default: 2.0)
    on_short: loop            # loop | fade-out (default: loop)
    crossfade: 2.0            # loop-seam crossfade in seconds (default: 2.0)

defaults:
  fit: blur-pillarbox         # crop | blur-pillarbox | pad
  date_format: '%Y-%m-%d'     # strftime format applied to ISO `_date_taken`
  transition:                 # optional (defaults to `none`)
    type: crossfade           # none (alias: cut) | crossfade (alias: fade) | fadeblack | fadewhite | dissolve | slideleft | slideright | wipeleft | wiperight | smoothleft | smoothright | zoomin
    duration: 0.3
  photo:
    duration: 2.5
    ken_burns:
      enabled: true
      zoom: 1.08
      direction: auto         # auto | in | out
      quality: high           # high (4x smooth) | normal (2x faster)
  video:
    duration: 2.0
    audio: none               # none | keep | duck | solo
  text:
    enabled: true
    template: "{_date_taken}\n{_caption}"
    position: SE
    font: Helvetica
    font_size: 36
    color: "#FFFFFF"
    margin: 40
    # boxed: true  OR  box: { color: "#00000080", padding: 12 }  (never both)

clips:
  - file: IMG_0001.jpg        # path relative to project.source_dir
    skip: true                # omit clip without deleting entry
    duration: 4.0             # per-clip override
    trim_start: 1.5           # video start offset in seconds
    fit: crop
    ken_burns: false          # shorthand for { enabled: false }
    audio: keep
    text: "Custom {_location}" # shorthand for { enabled: true, template: "..." }, or `false` to disable
    meta:
      _added_on: "init (2026-04-10)"
      _date_taken: "2026-04-10"
      day: "1"                # user variable (no leading `_`)
```

## Critical Validation Rules

- **Leading `_` in `meta` is reserved for `clipotle`:**
  - `project.meta` forbids any key starting with `_`.
  - `clips[].meta` allows leading `_` only for known auto-extracted keys: `_date_taken`, `_location`, `_caption`, `_camera`, `_duration`, `_file_size`, `_added_on`.
  - Built-in read-only placeholders available in templates: `{_index}`, `{_total}`, `{_filename}`, `{_stem}`, `{_type}`.
- **`boxed` vs `box`:** never set both `boxed` and `box` on the same `text` block.
- **Empty placeholder lines:** lines whose placeholders all resolve to empty are stripped automatically.
- **Soundtrack bounds:** `project.soundtrack.volume` must be in `0.0..=2.0`; timing fields (`start_at`, `fade_in`, `fade_out`, `crossfade`) must be `>= 0`; and `start_at` must be strictly less than the probed track duration.
