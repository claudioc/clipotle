# ADR-0004: Audio Strategy and Soundtrack Alignment

- **Status:** Accepted
- **Date:** 2026-12-18
- **Related:** [ADR-0001: Core Architecture and FFmpeg Pipeline](./0001-architecture-and-pipeline.md), [ADR-0002: Project Manifest Schema (`clipotle.yaml`)](./0002-manifest-schema.md)

## Context

`clipotle` handles two distinct audio layers:

1. **Project-wide background music:** an external audio file mixed underneath the assembled video timeline.
2. **Per-clip original audio:** microphone audio embedded inside individual video clips.

Previously, both layers used the key name `audio` (`project.audio` and `defaults.video.audio` / `clips[].audio`), which invited confusion when reading or editing a manifest (for instance, setting `video.audio: none` looks like it might disable music if the project key is also called `audio`).

In addition, real projects regularly hit two timeline coordination challenges:
- **Length mismatch:** a provided audio file rarely matches the exact length of the generated video. It may be significantly longer than a short montage or shorter than a long slideshow, and users need predictable behavior in both cases.
- **Mixed clip audio needs:** a montage may want to strip background noise from most clips, keep or duck music under some clips, and completely silence the music for a specific moment (such as a short clip with a cat meowing in the middle of the video).

## Decision

Adopt a clear split between `project.soundtrack` and per-clip `audio`, define explicit length-alignment rules, and add a `solo` clip audio mode.

### 1. Rename `project.audio` to `project.soundtrack`

- Rename `project.audio` to **`project.soundtrack`** so the manifest cleanly separates the project-wide background music (`project.soundtrack`) from each video clip's original audio (`defaults.video.audio` and `clips[].audio`).
- Target a single audio track (`track`) in v1. Because `clipotle` is still unreleased, no backward-compatibility alias is needed.

### 2. Soundtrack Schema and Length Alignment (`project.soundtrack`)

```yaml
project:
  soundtrack:
    track: assets/soundtrack.mp3   # required path (relative to clipotle.yaml or absolute)
    volume: 0.35                    # optional gain multiplier in 0.0..=2.0 (default: 0.35)
    start_at: 0.0                   # optional offset in seconds into the track (default: 0.0)
    fade_in: 0.0                    # optional fade-in duration in seconds (default: 0.0)
    fade_out: 2.0                   # optional fade-out duration in seconds (default: 2.0)
    on_short: loop                  # optional: loop | fade-out (default: loop)
    crossfade: 2.0                  # optional loop-seam crossfade in seconds (default: 2.0)
```

Let `usable_audio_duration = track_duration - start_at` and `video_duration` be the assembled video duration:

- **Audio longer than or equal to video (`usable_audio_duration >= video_duration`):**
  - Seek into the track at `start_at`, apply `fade_in` at the start if non-zero, trim at `video_duration`, and apply `fade_out` ending cleanly at `video_duration`.
- **Audio shorter than video (`usable_audio_duration < video_duration`), controlled by `on_short`:**
  - **`loop` (default):** repeat the usable portion of the track until `video_duration` is covered, joining loop seams with an audio crossfade of `crossfade` seconds (via FFmpeg `acrossfade`) to prevent abrupt jumps or clicks, then trim to `video_duration` and apply `fade_out` at the end of the video.
  - **`fade-out`:** play the track once starting from `start_at`, apply `fade_out` at the end of the track itself, and leave the remainder of the video with clip audio (or silence) only.

### 3. Per-Clip Original Audio (`defaults.video.audio` and `clips[].audio`)

Extend `VideoAudioMode` to four explicit modes:

- **`none`:** strip/mute the clip's original audio; the project soundtrack plays normally.
- **`keep`:** mix the clip's original audio on top of the soundtrack at normal soundtrack volume.
- **`duck`:** mix the clip's original audio and automatically lower soundtrack volume while the clip has audio (via FFmpeg `sidechaincompress`). Note the trade-off: global `sidechaincompress` ducks the soundtrack whenever any audible clip track plays if `duck` is enabled in the project.
- **`solo`:** play only the clip's original audio and smoothly silence the soundtrack for the full duration of that clip. Using NLE-style volume automation, the soundtrack fades down to `0` at the start of the `solo` window (for example over a `0.3s` ramp), stays at `0` for the clip's span, and fades back in on the following clip. The soundtrack continues advancing silently underneath rather than pausing and resuming.

### 4. Example Manifest (Mixed Muted Clips + `solo` Cat Clip)

```yaml
project:
  soundtrack:
    track: my_nice_track.mp3   # background soundtrack for the whole video
    volume: 0.35
    start_at: 0.0
    fade_in: 0.5
    fade_out: 2.0
    on_short: loop             # loop | fade-out
    crossfade: 2.0

defaults:
  video:
    audio: none                # strip each video clip's original mic audio (soundtrack still plays)

clips:
  - file: clip1.mov            # muted clip -> only soundtrack plays
  - file: clip2.mov            # muted clip -> only soundtrack plays
  - file: cat_meow.mov
    audio: solo                # plays cat's original audio, silences the soundtrack here
  - file: clip4.mov            # muted clip -> soundtrack fades back in
```

### 5. `clipotle doctor` Integration

When `project.soundtrack` is configured, `clipotle doctor` should probe the track duration with `ffprobe`, compare `usable_audio_duration` (`track_duration - start_at`) against the estimated total video duration, and report:
- Track duration, usable duration after `start_at`, and estimated video duration.
- Which alignment strategy will run during `render` (`trim + fade-out`, `loop with crossfade`, or `play once + fade-out`).
- A validation error if `start_at >= track_duration` (or if `start_at < 0.0`, `fade_in < 0.0`, `fade_out < 0.0`, `crossfade < 0.0`, or `volume` is out of range).

### 6. Deferred / Future Work

- Multi-track playlists (`project.soundtrack.tracks: [...]` with inter-track `crossfade`).
- `on_short: fit-photos` to proportionally scale photo clip durations so the montage finishes exactly with the audio track.
- Fine-grained per-clip soundtrack mixing (dipping the soundtrack to a custom target level for a clip's duration and configuring the fade-down / fade-up ramp duration).
- Optional pause-and-resume soundtrack behavior across `solo` clips instead of letting the soundtrack advance silently underneath.
- Optional loudness normalization (`loudnorm`).

## Consequences

### Positive
- Separating `project.soundtrack` from `clips[].audio` removes ambiguity between background music and clip audio.
- Predictable handling of both short and long audio files (`loop` with crossfaded seams vs. `fade-out` vs. automatic trim).
- `solo` makes isolated foreground audio moments (like speech, ambient sound, or a single clip in the middle of a music montage) effortless without manual audio editors.
- `doctor` surfaces timing mismatches before rendering begins.

### Negative / Trade-offs
- Seamless `acrossfade` looping and `solo` volume envelopes add filter-graph complexity to Stage 2 audio muxing.
- In `solo` mode, keeping the soundtrack advancing silently underneath (instead of pausing/resuming) is simpler and sounds natural musically, though it does not preserve exact song position across `solo` gaps.
- When `duck` and `keep` clips are mixed in the same manifest alongside a soundtrack, global `sidechaincompress` reacts to all audible clip tracks uniformly.
