use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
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
fn doctor_reports_tools_and_diagnostic_when_manifest_is_missing() {
    let tmp = TempDir::new().unwrap();
    let missing = tmp.path().join("clipotle.yaml");

    let output = clipotle_cmd()
        .args(["doctor", missing.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    // Must not emit an unhandled `Error:` crash on stderr.
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    // Tool checks must run before reporting the missing manifest.
    assert!(stdout.contains("ffmpeg:"));
    assert!(stdout.contains("ffprobe:"));
    assert!(stdout.contains("is missing and cannot be validated"));
}

#[test]
fn doctor_fails_on_invalid_manifest_schema() {
    let tmp = TempDir::new().unwrap();
    let manifest_path = tmp.path().join("clipotle.yaml");

    let invalid_yaml = r##"
version: 1
project:
  output: out/video.mp4
  source_dir: media
  encoding:
    resolution: 1920x1080
    fps: 30
  meta:
    _reserved: "should fail"
defaults:
  fit: blur-pillarbox
  date_format: "%Y-%m-%d"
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
    template: "{_date_taken}"
    position: SE
    font: Helvetica
    font_size: 36
    color: "#FFFFFF"
    margin: 40
clips: []
"##;
    fs::write(&manifest_path, invalid_yaml).unwrap();

    let output = clipotle_cmd()
        .args(["doctor", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.is_empty(), "unexpected stderr: {stderr}");
    assert!(stdout.contains("[FAIL]"));
    assert!(stdout.contains("_reserved"));
}

#[test]
fn doctor_fails_when_clip_source_is_missing() {
    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();
    let img = media_dir.join("IMG_0001.jpg");
    fs::write(&img, b"fake-jpeg").unwrap();

    let manifest_path = tmp.path().join("clipotle.yaml");
    let init = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            manifest_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(init.status.success());

    // Delete the media file after init so doctor catches it.
    fs::remove_file(&img).unwrap();

    let output = clipotle_cmd()
        .args(["doctor", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("[FAIL]"));
    assert!(stdout.contains("is not readable"));
}

#[cfg(unix)]
#[test]
fn doctor_fails_when_output_dir_is_not_writable() {
    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();
    fs::write(media_dir.join("IMG_0001.jpg"), b"fake-jpeg").unwrap();

    let manifest_path = tmp.path().join("clipotle.yaml");
    let init = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            manifest_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(init.status.success());

    let out_dir = tmp.path().join("out");
    fs::create_dir(&out_dir).unwrap();
    fs::set_permissions(&out_dir, fs::Permissions::from_mode(0o555)).unwrap();

    let output = clipotle_cmd()
        .args(["doctor", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();

    // Restore permissions so TempDir cleanup always succeeds.
    fs::set_permissions(&out_dir, fs::Permissions::from_mode(0o755)).unwrap();

    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("[FAIL]"));
    assert!(stdout.contains("not writable"));
}

#[test]
fn doctor_succeeds_on_valid_project_when_ffmpeg_installed() {
    if !has_ffmpeg_and_ffprobe() {
        eprintln!("skipping doctor success test: ffmpeg/ffprobe not found in PATH");
        return;
    }

    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();
    fs::write(media_dir.join("IMG_0001.jpg"), b"fake-jpeg-1").unwrap();
    fs::write(media_dir.join("IMG_0002.jpg"), b"fake-jpeg-2").unwrap();

    let manifest_path = tmp.path().join("clipotle.yaml");
    let init = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            manifest_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(init.status.success());

    let output = clipotle_cmd()
        .args(["doctor", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("2 clip(s) to process"));
    assert!(stdout.contains("ffmpeg:"));
    assert!(stdout.contains("ffprobe:"));
    assert!(stdout.contains("drawtext"));
    assert!(stdout.contains("ffmpeg H.264 encoders:"));
    assert!(stdout.contains("Selected video encoder:"));
    assert!(stdout.contains("Font 'Helvetica'"));
    assert!(stdout.contains("All checks passed, ready to proceed!"));
}

#[test]
fn doctor_fails_when_configured_font_is_missing() {
    if Command::new("fc-match")
        .arg("--version")
        .output()
        .is_err()
    {
        eprintln!("skipping font check test: fc-match not found in PATH");
        return;
    }

    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();
    fs::write(media_dir.join("IMG_0001.jpg"), b"fake-jpeg-1").unwrap();

    let manifest_path = tmp.path().join("clipotle.yaml");
    let init = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            manifest_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(init.status.success());

    // Replace default Helvetica with a non-existent font family.
    let updated = fs::read_to_string(&manifest_path)
        .unwrap()
        .replace("font: Helvetica", "font: DefinitelyNotARealFontXYZ123");
    fs::write(&manifest_path, updated).unwrap();

    let output = clipotle_cmd()
        .args(["doctor", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("[FAIL] Font 'DefinitelyNotARealFontXYZ123' not found"));
}

#[test]
fn doctor_json_emits_structured_report() {
    let tmp = TempDir::new().unwrap();
    let missing = tmp.path().join("clipotle.yaml");

    let output = clipotle_cmd()
        .args(["doctor", "--json", missing.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["ok"], serde_json::Value::Bool(false));
    let checks = parsed["checks"].as_array().unwrap();
    assert!(checks.iter().any(|c| c["name"] == "manifest" && c["status"] == "fail"));
}

#[test]
fn schema_subcommand_outputs_valid_json_schema() {
    let output = clipotle_cmd().arg("schema").output().unwrap();
    assert!(output.status.success());

    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["title"], "Manifest");
    let defs = parsed["definitions"].as_object().unwrap();
    assert!(defs.contains_key("EncodingConfig"));
    assert!(defs.contains_key("TransitionType"));
    assert!(defs.contains_key("TextPosition"));
}
