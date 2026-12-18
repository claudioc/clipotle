use clipotle::manifest::{Manifest, TextPosition, TransitionType};
use clipotle::render::drawtext::cardinal_xy_expressions;
use clipotle::resolve::{
    ResolvedTextBox, interpolate_template, invert_color_with_alpha, preview_output_path,
    resolve_render_plan,
};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::Command;
use tempfile::TempDir;

/// Helper that constructs a Command pointing to the compiled `clipotle` binary.
fn clipotle_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_clipotle"))
}

/// Returns true if both `ffmpeg` and `ffprobe` are available in PATH.
fn has_ffmpeg_and_ffprobe() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .output()
        .is_ok_and(|o| o.status.success())
        && Command::new("ffprobe")
            .arg("-version")
            .output()
            .is_ok_and(|o| o.status.success())
}

#[test]
fn preview_output_path_inserts_preview_before_extension() {
    assert_eq!(
        preview_output_path(Path::new("out/video.mp4")),
        Path::new("out/video.preview.mp4")
    );
    assert_eq!(
        preview_output_path(Path::new("trip.mov")),
        Path::new("trip.preview.mov")
    );
}

#[test]
fn interpolate_template_strips_empty_placeholder_lines() {
    let mut vars = BTreeMap::new();
    vars.insert("_date_taken".to_string(), "10 Apr 2026".to_string());

    let rendered = interpolate_template("{_date_taken}\n{_caption}\n{_location}", &vars);
    assert_eq!(rendered, "10 Apr 2026");

    vars.insert("_location".to_string(), "Tokyo".to_string());
    let rendered_two = interpolate_template("{_date_taken}\n{_caption}\n{_location}", &vars);
    assert_eq!(rendered_two, "10 Apr 2026\nTokyo");
}

#[test]
fn cardinal_xy_expressions_map_grid_correctly() {
    assert_eq!(
        cardinal_xy_expressions(TextPosition::NW, 40),
        ("40".to_string(), "40".to_string())
    );
    assert_eq!(
        cardinal_xy_expressions(TextPosition::C, 40),
        ("(w-text_w)/2".to_string(), "(h-text_h)/2".to_string())
    );
    assert_eq!(
        cardinal_xy_expressions(TextPosition::SE, 30),
        ("w-text_w-30".to_string(), "h-text_h-30".to_string())
    );
}

#[test]
fn resolve_plan_merges_defaults_shorthands_and_formats_dates() {
    let yaml = r##"
version: 1
project:
  output: out/japan.mp4
  source_dir: media
  encoding:
    resolution: 1280x720
    fps: 30
  meta:
    trip: "Japan 2026"
  text:
    template: "{trip} ({_total} clips)"
    position: NW
    font: Helvetica
    font_size: 24
    color: "#FFFFFF"
    margin: 20
defaults:
  fit: blur-pillarbox
  date_format: "%d %b %Y"
  transition:
    type: crossfade
    duration: 0.3
  photo:
    duration: 2.5
    ken_burns:
      enabled: true
      zoom: 1.08
      direction: auto
  video:
    duration: 2.0
    audio: none
  text:
    enabled: true
    template: "{_date_taken}\n{_location}"
    position: SE
    font: Helvetica
    font_size: 36
    color: "#FFFFFF"
    margin: 40
clips:
  - file: IMG_0001.jpg
    meta:
      _date_taken: "2026-04-10"
  - file: IMG_0002.jpg
    meta:
      _date_taken: "2026-04-11"
      _location: "Kyoto"
      day: "2"
    ken_burns: false
    text: "{trip} - Day {day} ({_index}/{_total}) in {_location}"
  - file: IMG_0003.jpg
    skip: true
  - file: VID_0004.mp4
    text: false
"##;

    let manifest: Manifest = serde_yml::from_str(yaml).unwrap();
    let plan = resolve_render_plan(&manifest, Path::new("/tmp/proj")).unwrap();

    assert_eq!(plan.width, 1280);
    assert_eq!(plan.height, 720);
    assert_eq!(plan.clips.len(), 3);
    assert_eq!(
        plan.project_text.as_ref().unwrap().content,
        "Japan 2026 (3 clips)"
    );

    // Clip 1: date formatted, missing `_location` line stripped cleanly.
    assert_eq!(plan.clips[0].text.as_ref().unwrap().content, "10 Apr 2026");
    assert!(plan.clips[0].ken_burns.enabled);

    // Clip 2: string shorthand template + project/clip meta + built-in `_index`/`_total`.
    assert_eq!(
        plan.clips[1].text.as_ref().unwrap().content,
        "Japan 2026 - Day 2 (2/3) in Kyoto"
    );
    assert!(!plan.clips[1].ken_burns.enabled);

    // Clip 3 (was 4th before skipping disabled clip): `text: false`.
    assert!(plan.clips[2].text.is_none());
    assert_eq!(plan.clips[2].duration, 2.0);
}

#[test]
fn resolve_plan_supports_per_clip_placeholders_in_project_text() {
    let yaml = r##"
version: 1
project:
  output: out/debug.mp4
  source_dir: media
  encoding:
    resolution: 640x360
    fps: 24
  text:
    template: "{_index}/{_total} {_filename}"
    position: NW
defaults:
  fit: blur-pillarbox
  date_format: "%Y-%m-%d"
  photo:
    duration: 1.0
    ken_burns:
      enabled: false
      zoom: 1.0
      direction: auto
  video:
    duration: 1.0
    audio: none
  text:
    enabled: false
    template: "{_date_taken}"
    position: SE
    font: Helvetica
    font_size: 26
    color: "#FFFFFF"
    margin: 40
clips:
  - file: first.jpg
  - file: second.jpg
"##;

    let manifest: Manifest = serde_yml::from_str(yaml).unwrap();
    let plan = resolve_render_plan(&manifest, Path::new("/tmp/proj")).unwrap();

    // Since `project.text` uses clip-scoped placeholders, it resolves per clip instead of statically.
    assert!(plan.project_text.is_none());
    assert_eq!(plan.clips[0].transition.kind, TransitionType::None);
    assert_eq!(
        plan.clips[0].project_text.as_ref().unwrap().content,
        "1/2 first.jpg"
    );
    assert_eq!(
        plan.clips[1].project_text.as_ref().unwrap().content,
        "2/2 second.jpg"
    );
}

#[test]
fn boxed_and_box_rules_and_color_inversion() {
    assert_eq!(invert_color_with_alpha("#FFFFFF"), "#00000080");
    assert_eq!(invert_color_with_alpha("#000000"), "#FFFFFF80");
    assert_eq!(invert_color_with_alpha("#102030"), "#EFDFCF80");
    assert_eq!(invert_color_with_alpha("white"), "#00000080");
    assert_eq!(invert_color_with_alpha("black"), "#FFFFFF80");

    // Valid: `boxed: true` on defaults, custom `box:` on clip 1, `boxed: false` on clip 2.
    let valid_yaml = r##"
version: 1
project:
  output: out/boxed.mp4
  source_dir: media
  encoding:
    resolution: 640x360
    fps: 24
  text:
    template: "Title"
    position: NW
    color: "#000000"
    boxed: true
defaults:
  fit: blur-pillarbox
  date_format: "%Y-%m-%d"
  transition:
    type: slideleft
    duration: 0.3
  photo:
    duration: 1.0
    ken_burns:
      enabled: false
      zoom: 1.0
      direction: auto
  video:
    duration: 1.0
    audio: none
  text:
    enabled: true
    template: "{_filename}"
    position: SE
    font_size: 36
    boxed: true
clips:
  - file: 1.jpg
  - file: 2.jpg
    text:
      box:
        color: "#222222CC"
        padding: 18
  - file: 3.jpg
    text:
      boxed: false
"##;
    let manifest: Manifest = serde_yml::from_str(valid_yaml).unwrap();
    let plan = resolve_render_plan(&manifest, Path::new("/tmp/proj")).unwrap();

    assert_eq!(plan.clips[0].transition.kind, TransitionType::Slideleft);
    // Project text is black with default font_size 26 -> padding 26 / 3 = 8.
    assert_eq!(
        plan.project_text.as_ref().unwrap().text_box,
        Some(ResolvedTextBox {
            color: "#FFFFFF80".to_string(),
            padding: 8,
        })
    );
    // Clip 1 inherits white text with font_size 36 -> padding 36 / 3 = 12.
    assert_eq!(
        plan.clips[0].text.as_ref().unwrap().text_box,
        Some(ResolvedTextBox {
            color: "#00000080".to_string(),
            padding: 12,
        })
    );
    // Clip 2 overrides with custom box.
    assert_eq!(
        plan.clips[1].text.as_ref().unwrap().text_box,
        Some(ResolvedTextBox {
            color: "#222222CC".to_string(),
            padding: 18,
        })
    );
    // Clip 3 explicitly disables box.
    assert_eq!(plan.clips[2].text.as_ref().unwrap().text_box, None);

    // Invalid: specifying both `boxed` and `box` on the same block must fail validation.
    let invalid_yaml = valid_yaml.replace(
        "    boxed: true\nclips:",
        "    boxed: true\n    box:\n      padding: 10\nclips:",
    );
    let bad_manifest: Manifest = serde_yml::from_str(&invalid_yaml).unwrap();
    let err = bad_manifest.validate().unwrap_err();
    assert!(err.to_string().contains("cannot specify both 'boxed' and 'box'"));
}

#[test]
fn transition_handles_are_added_to_segment_durations() {
    let yaml = r##"
version: 1
project:
  output: out/handles.mp4
  source_dir: media
  encoding:
    resolution: 640x360
    fps: 24
defaults:
  fit: blur-pillarbox
  date_format: "%Y-%m-%d"
  transition:
    type: crossfade
    duration: 3.0
  photo:
    duration: 2.0
    ken_burns:
      enabled: false
      zoom: 1.0
      direction: auto
  video:
    duration: 2.0
    audio: none
  text:
    enabled: false
    template: "{_filename}"
    position: SE
clips:
  - file: 1.jpg
  - file: 2.jpg
  - file: 3.jpg
"##;

    let manifest: Manifest = serde_yml::from_str(yaml).unwrap();
    let plan = resolve_render_plan(&manifest, Path::new("/tmp/proj")).unwrap();

    // Clip 1: 2.0 clean + 3.0 outgoing = 5.0
    // Clip 2: 3.0 incoming + 2.0 clean + 3.0 outgoing = 8.0
    // Clip 3: 3.0 incoming + 2.0 clean = 5.0
    assert_eq!(plan.clips[0].segment_duration, 5.0);
    assert_eq!(plan.clips[1].segment_duration, 8.0);
    assert_eq!(plan.clips[2].segment_duration, 5.0);
}

#[test]
fn render_real_photos_and_video_with_segment_cache() {
    if !has_ffmpeg_and_ffprobe() {
        eprintln!("skipping real render test: ffmpeg/ffprobe not found in PATH");
        return;
    }

    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();

    // Generate a portrait photo (300x500), a landscape photo (640x360), and a short 2s video with audio.
    let portrait_jpg = media_dir.join("portrait.jpg");
    let landscape_jpg = media_dir.join("landscape.jpg");
    let clip_mp4 = media_dir.join("clip.mp4");

    assert!(
        Command::new("ffmpeg")
            .args([
                "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=0x2563eb:s=300x500",
                "-frames:v", "1", portrait_jpg.to_str().unwrap(),
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("ffmpeg")
            .args([
                "-y", "-v", "error", "-f", "lavfi", "-i", "color=c=0x16a34a:s=640x360",
                "-frames:v", "1", landscape_jpg.to_str().unwrap(),
            ])
            .status()
            .unwrap()
            .success()
    );
    assert!(
        Command::new("ffmpeg")
            .args([
                "-y", "-v", "error",
                "-f", "lavfi", "-i", "color=c=0xdc2626:s=480x360:r=24:d=2",
                "-f", "lavfi", "-i", "sine=frequency=440:duration=2",
                "-c:v", "libx264", "-preset", "ultrafast", "-pix_fmt", "yuv420p",
                "-c:a", "aac", "-shortest", clip_mp4.to_str().unwrap(),
            ])
            .status()
            .unwrap()
            .success()
    );

    let yaml = r##"
version: 1
project:
  output: out/final.mp4
  source_dir: media
  encoding:
    resolution: 640x360
    fps: 24
  meta:
    trip: "Real Render Test"
  text:
    template: "{trip}"
    position: NW
    font: Helvetica
    font_size: 20
    color: "#FFFFFF"
    margin: 20
    boxed: true
defaults:
  fit: blur-pillarbox
  date_format: "%Y-%m-%d"
  transition:
    type: slideleft
    duration: 0.2
  photo:
    duration: 1.0
    ken_burns:
      enabled: true
      zoom: 1.08
      direction: auto
  video:
    duration: 1.0
    audio: keep
  text:
    enabled: true
    template: "{_date_taken}"
    position: SE
    font: Helvetica
    font_size: 24
    color: "#FFFFFF"
    margin: 20
clips:
  - file: portrait.jpg
    meta:
      _date_taken: "2026-04-10"
  - file: landscape.jpg
    fit: crop
    ken_burns: false
    meta:
      _date_taken: "2026-04-11"
  - file: clip.mp4
    trim_start: 0.5
    fit: pad
    meta:
      _date_taken: "2026-04-12"
"##;

    let manifest_path = tmp.path().join("clipotle.yaml");
    fs::write(&manifest_path, yaml).unwrap();

    // First full render: all 3 segments rendered fresh.
    let first = clipotle_cmd()
        .args(["render", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&first.stdout),
        String::from_utf8_lossy(&first.stderr)
    );
    let first_stdout = String::from_utf8_lossy(&first.stdout);
    assert!(first_stdout.contains("3 rendered, 0 reused from cache"));

    let out_mp4 = tmp.path().join("out/final.mp4");
    assert!(out_mp4.exists());

    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(&out_mp4)
        .output()
        .unwrap();
    assert!(probe.status.success());
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "640,360");

    // Re-running without `--force` must abort when the output video already exists.
    let blocked = clipotle_cmd()
        .args(["render", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(!blocked.status.success());
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("--force"));

    // Second render with `--force`: all 3 segments reused from `.clipotle-cache/`.
    let second = clipotle_cmd()
        .args(["render", manifest_path.to_str().unwrap(), "--force"])
        .output()
        .unwrap();
    assert!(second.status.success());
    let second_stdout = String::from_utf8_lossy(&second.stdout);
    assert!(second_stdout.contains("0 rendered, 3 reused from cache"));

    // Third render with `--no-cache --force` and `preset: fast` in manifest: forces re-rendering.
    let fast_yaml = yaml.replace("fps: 24", "fps: 24\n    encoder: x264\n    preset: fast");
    fs::write(&manifest_path, fast_yaml).unwrap();
    let third = clipotle_cmd()
        .args([
            "render",
            manifest_path.to_str().unwrap(),
            "--no-cache",
            "--force",
        ])
        .output()
        .unwrap();
    assert!(third.status.success());
    let third_stdout = String::from_utf8_lossy(&third.stdout);
    assert!(third_stdout.contains("libx264/fast"));
    assert!(third_stdout.contains("3 rendered, 0 reused from cache"));
}

#[test]
fn render_preview_generates_valid_mp4_for_crossfades_and_hard_cuts() {
    if !has_ffmpeg_and_ffprobe() {
        eprintln!("skipping end-to-end preview test: ffmpeg/ffprobe not found in PATH");
        return;
    }

    let tmp = TempDir::new().unwrap();

    // 1. Crossfade project with project.text and per-clip text overrides.
    let crossfade_yaml = r##"
version: 1
project:
  output: out/trip.mp4
  source_dir: media
  encoding:
    resolution: 640x360
    fps: 24
  meta:
    trip: "Test Trip"
  text:
    template: "{trip}"
    position: NW
    font: Helvetica
    font_size: 20
    color: "#FFFFFF"
    margin: 20
    boxed: true
defaults:
  fit: blur-pillarbox
  date_format: "%Y-%m-%d"
  transition:
    type: slideleft
    duration: 0.2
  photo:
    duration: 1.0
    ken_burns:
      enabled: true
      zoom: 1.08
      direction: auto
  video:
    duration: 1.0
    audio: none
  text:
    enabled: true
    template: "{_date_taken}\n{_location}"
    position: SE
    font: Helvetica
    font_size: 24
    color: "#FFFFFF"
    margin: 20
clips:
  - file: 1.jpg
    meta:
      _date_taken: "2026-04-10"
      _location: "Tokyo"
  - file: 2.jpg
    meta:
      _date_taken: "2026-04-11"
    text: "Custom: {_filename}"
  - file: 3.jpg
    text: false
"##;
    let cf_manifest = tmp.path().join("crossfade.yaml");
    fs::write(&cf_manifest, crossfade_yaml).unwrap();

    let res = clipotle_cmd()
        .args(["render", cf_manifest.to_str().unwrap(), "--preview"])
        .output()
        .unwrap();
    assert!(
        res.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&res.stdout),
        String::from_utf8_lossy(&res.stderr)
    );

    let cf_preview = tmp.path().join("out/trip.preview.mp4");
    assert!(cf_preview.exists(), "expected {}", cf_preview.display());
    assert!(!tmp.path().join("out/trip.mp4").exists());

    let probe = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "stream=width,height",
            "-of",
            "csv=p=0",
        ])
        .arg(&cf_preview)
        .output()
        .unwrap();
    assert!(probe.status.success());
    assert_eq!(String::from_utf8_lossy(&probe.stdout).trim(), "640,360");

    // 2. Hard-cut project (`type: none`, `concat -c copy` fast path).
    let cuts_yaml = crossfade_yaml
        .replace("out/trip.mp4", "out/cuts.mp4")
        .replace("type: slideleft", "type: none");
    let cuts_manifest = tmp.path().join("cuts.yaml");
    fs::write(&cuts_manifest, cuts_yaml).unwrap();

    let res_cuts = clipotle_cmd()
        .args(["render", cuts_manifest.to_str().unwrap(), "--preview"])
        .output()
        .unwrap();
    assert!(
        res_cuts.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&res_cuts.stdout),
        String::from_utf8_lossy(&res_cuts.stderr)
    );
    let cuts_preview = tmp.path().join("out/cuts.preview.mp4");
    assert!(cuts_preview.exists());
}
