use clipotle::manifest::{Manifest, TextPosition};
use clipotle::render::drawtext::cardinal_xy_expressions;
use clipotle::resolve::{interpolate_template, preview_output_path, resolve_render_plan};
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
  - src: media/IMG_0001.jpg
    meta:
      _date_taken: "2026-04-10"
  - src: media/IMG_0002.jpg
    meta:
      _date_taken: "2026-04-11"
      _location: "Kyoto"
      day: "2"
    ken_burns: false
    text: "{trip} - Day {day} ({_index}/{_total}) in {_location}"
  - src: media/IMG_0003.jpg
    enabled: false
  - src: media/VID_0004.mp4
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
fn render_without_preview_explains_preview_flag() {
    let tmp = TempDir::new().unwrap();
    let manifest_path = tmp.path().join("clipotle.yaml");
    fs::write(&manifest_path, "version: 1\n").unwrap();

    let output = clipotle_cmd()
        .args(["render", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--preview"));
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
defaults:
  fit: blur-pillarbox
  date_format: "%Y-%m-%d"
  transition:
    type: crossfade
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
  - src: media/1.jpg
    meta:
      _date_taken: "2026-04-10"
      _location: "Tokyo"
  - src: media/2.jpg
    meta:
      _date_taken: "2026-04-11"
    text: "Custom: {_filename}"
  - src: media/3.jpg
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

    // 2. Hard-cut project (`concat -c copy` fast path).
    let cuts_yaml = crossfade_yaml
        .replace("out/trip.mp4", "out/cuts.mp4")
        .replace("type: crossfade", "type: cut");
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
