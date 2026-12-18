use clipotle::manifest::{
    ClipEntry, KenBurnsOverride, Manifest, TextOverride, TextPosition,
};
use std::collections::BTreeMap;
use std::fs;
use std::process::Command;
use tempfile::TempDir;

/// Helper that constructs a Command pointing to the compiled `clipotle` binary.
fn clipotle_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_clipotle"))
}

#[test]
fn cli_help_displays_subcommands_and_flags() {
    let output = clipotle_cmd().arg("--help").output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains(&format!("clipotle v{}", env!("CARGO_PKG_VERSION"))));
    assert!(stdout.contains("MIT License"));
    assert!(stdout.contains("init"));
    assert!(stdout.contains("update"));
    assert!(stdout.contains("render"));

    let init_help = clipotle_cmd().args(["init", "--help"]).output().unwrap();
    assert!(init_help.status.success());
    let init_stdout = String::from_utf8_lossy(&init_help.stdout);
    assert!(init_stdout.contains("--output"));
    assert!(init_stdout.contains("--media-type"));
    assert!(init_stdout.contains("--first"));
    assert!(init_stdout.contains("--last"));
    assert!(init_stdout.contains("--force"));
}

#[test]
fn init_fails_on_missing_input_dir() {
    let tmp = TempDir::new().unwrap();
    let missing = tmp.path().join("does-not-exist");

    let output = clipotle_cmd()
        .args(["init", missing.to_str().unwrap()])
        .output()
        .unwrap();

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("does not exist"));
}

#[test]
fn init_fails_when_no_supported_media_found() {
    let tmp = TempDir::new().unwrap();
    fs::write(tmp.path().join("notes.txt"), "hello").unwrap();
    fs::write(tmp.path().join(".hidden.jpg"), "ignored").unwrap();

    let out_yaml = tmp.path().join("clipotle.yaml");
    let output = clipotle_cmd()
        .args([
            "init",
            tmp.path().to_str().unwrap(),
            "-o",
            out_yaml.to_str().unwrap(),
        ])
        .output()
        .unwrap();

    assert!(!output.status.success());
    assert!(!out_yaml.exists());
}

#[test]
fn init_generates_manifest_and_respects_overwrite_guard() {
    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();

    fs::write(media_dir.join("IMG_0002.jpg"), b"fake-jpeg-2").unwrap();
    fs::write(media_dir.join("IMG_0001.jpg"), b"fake-jpeg-1").unwrap();
    fs::write(media_dir.join("VID_0003.mp4"), b"fake-mp4").unwrap();
    fs::write(media_dir.join("README.txt"), b"ignored").unwrap();
    fs::write(media_dir.join(".DS_Store"), b"ignored").unwrap();

    let out_yaml = tmp.path().join("clipotle.yaml");

    // First run succeeds and creates a valid manifest with relative paths.
    let first = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            out_yaml.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        first.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert!(out_yaml.exists());

    let raw = fs::read_to_string(&out_yaml).unwrap();
    assert!(raw.contains("# auto | x264 | videotoolbox"));
    assert!(raw.contains("# fast | medium | slow"));
    assert!(raw.contains("# crop | blur-pillarbox | pad"));
    assert!(raw.contains("# none | crossfade | fadeblack"));
    assert!(raw.contains("# auto | in | out"));
    assert!(raw.contains("# high | normal"));
    assert!(raw.contains("# none | keep | duck"));
    assert!(raw.contains("# NW | N | NE | W | C | E | SW | S | SE"));
    let manifest: Manifest = serde_yml::from_str(&raw).unwrap();
    manifest.validate().unwrap();
    assert_eq!(manifest.version, 1);
    assert_eq!(manifest.project.source_dir, "media");
    assert_eq!(manifest.clips.len(), 3);
    assert!(manifest.clips.iter().all(|c| !c.file.contains('/')));
    assert!(
        manifest
            .clips
            .iter()
            .all(|c| c.meta.contains_key("_date_taken")
                && c.meta.contains_key("_file_size")
                && c.meta
                    .get("_added_on")
                    .is_some_and(|v| v.starts_with("init (")))
    );

    // Second run without --force must abort and keep existing content untouched.
    fs::write(&out_yaml, "# custom user edits\n").unwrap();
    let second = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            out_yaml.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(!second.status.success());
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(stderr.contains("--force"));
    assert_eq!(
        fs::read_to_string(&out_yaml).unwrap(),
        "# custom user edits\n"
    );

    // Third run with --force overwrites the manifest cleanly.
    let third = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            out_yaml.to_str().unwrap(),
            "--force",
        ])
        .output()
        .unwrap();
    assert!(third.status.success());
    let regenerated: Manifest =
        serde_yml::from_str(&fs::read_to_string(&out_yaml).unwrap()).unwrap();
    assert_eq!(regenerated.clips.len(), 3);
}

#[test]
fn manifest_rejects_underscore_keys_in_project_meta() {
    let mut manifest = Manifest::with_defaults("media".to_string(), vec![]);
    manifest
        .project
        .meta
        .insert("_trip".to_string(), "Japan".to_string());

    let err = manifest.validate().unwrap_err();
    assert!(err.to_string().contains("_trip"));
}

#[test]
fn manifest_rejects_unknown_or_builtin_underscore_keys_in_clip_meta() {
    let mut meta = BTreeMap::new();
    meta.insert("_date_taken".to_string(), "2026-04-10".to_string());
    meta.insert("_added_on".to_string(), "init (2026-04-10)".to_string());
    meta.insert("day".to_string(), "1".to_string());

    let valid_clip = ClipEntry {
        file: "a.jpg".to_string(),
        skip: None,
        meta: meta.clone(),
        duration: None,
        fit: None,
        trim_start: None,
        ken_burns: None,
        audio: None,
        text: None,
        transition: None,
    };
    Manifest::with_defaults("media".to_string(), vec![valid_clip.clone()])
        .validate()
        .unwrap();

    // Arbitrary `_`-prefixed key must fail.
    let mut custom_underscore = valid_clip.clone();
    custom_underscore
        .meta
        .insert("_custom".to_string(), "nope".to_string());
    assert!(
        Manifest::with_defaults("media".to_string(), vec![custom_underscore])
            .validate()
            .is_err()
    );

    // Read-only built-in placeholder `_filename` must fail.
    let mut builtin_override = valid_clip;
    builtin_override
        .meta
        .insert("_filename".to_string(), "spoof.jpg".to_string());
    assert!(
        Manifest::with_defaults("media".to_string(), vec![builtin_override])
            .validate()
            .is_err()
    );
}

#[test]
fn manifest_parses_shorthands_and_cardinal_positions() {
    let yaml = r##"
version: 1
project:
  output: out/trip.mp4
  source_dir: media
  encoding:
    resolution: 1080x1920
    fps: 30
    encoder: auto
    preset: fast
  meta:
    trip: "Japan 2026"
  text:
    template: "{trip}"
    position: center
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
    template: "{_date_taken}"
    position: se
    font: Inter
    font_size: 36
    color: "#FFFFFF"
    margin: 40
clips:
  - file: 1.jpg
    ken_burns: false
    text: "Day 1 in {_location}"
  - file: 2.jpg
    text: false
"##;

    let manifest: Manifest = serde_yml::from_str(yaml).unwrap();
    manifest.validate().unwrap();
    let proj_text = manifest.project.text.unwrap();
    assert_eq!(proj_text.position, TextPosition::C);
    assert_eq!(proj_text.font, clipotle::manifest::default_text_font());
    assert_eq!(proj_text.font_size, 26);
    assert_eq!(proj_text.color, "#FFFFFF");
    assert_eq!(proj_text.margin, 40);
    assert_eq!(manifest.defaults.text.position, TextPosition::SE);
    assert_eq!(
        manifest.clips[0].ken_burns,
        Some(KenBurnsOverride::Enabled(false))
    );
    assert_eq!(
        manifest.clips[0].text,
        Some(TextOverride::Template("Day 1 in {_location}".to_string()))
    );
    assert_eq!(manifest.clips[1].text, Some(TextOverride::Enabled(false)));
}

#[test]
fn init_filters_media_by_media_type() {
    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();

    fs::write(media_dir.join("IMG_0001.jpg"), b"fake-jpeg-1").unwrap();
    fs::write(media_dir.join("IMG_0002.png"), b"fake-png-2").unwrap();
    fs::write(media_dir.join("VID_0003.mp4"), b"fake-mp4-3").unwrap();

    // Photos only (also exercising plural alias `photos`).
    let photos_yaml = tmp.path().join("photos.yaml");
    let res = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            photos_yaml.to_str().unwrap(),
            "--media-type",
            "photos",
        ])
        .output()
        .unwrap();
    assert!(res.status.success());
    let photos_manifest: Manifest =
        serde_yml::from_str(&fs::read_to_string(&photos_yaml).unwrap()).unwrap();
    assert_eq!(photos_manifest.clips.len(), 2);
    assert!(photos_manifest.clips.iter().all(|c| !c.file.ends_with(".mp4")));

    // Videos only.
    let videos_yaml = tmp.path().join("videos.yaml");
    let res = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            videos_yaml.to_str().unwrap(),
            "-m",
            "video",
        ])
        .output()
        .unwrap();
    assert!(res.status.success());
    let videos_manifest: Manifest =
        serde_yml::from_str(&fs::read_to_string(&videos_yaml).unwrap()).unwrap();
    assert_eq!(videos_manifest.clips.len(), 1);
    assert_eq!(videos_manifest.clips[0].file, "VID_0003.mp4");

    // Invalid media-type is rejected by clap.
    let bad = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "--media-type",
            "audio",
        ])
        .output()
        .unwrap();
    assert!(!bad.status.success());
}

#[test]
fn init_respects_first_and_last_options() {
    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();

    for i in 1..=5 {
        fs::write(media_dir.join(format!("IMG_000{i}.jpg")), b"fake-jpeg").unwrap();
    }

    // `--first 2` keeps the 2 oldest clips in chronological order.
    let first_yaml = tmp.path().join("first.yaml");
    let res = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            first_yaml.to_str().unwrap(),
            "--first",
            "2",
        ])
        .output()
        .unwrap();
    assert!(res.status.success());
    let first_manifest: Manifest =
        serde_yml::from_str(&fs::read_to_string(&first_yaml).unwrap()).unwrap();
    let first_files: Vec<&str> = first_manifest.clips.iter().map(|c| c.file.as_str()).collect();
    assert_eq!(first_files, vec!["IMG_0001.jpg", "IMG_0002.jpg"]);

    // `--last 2` keeps the 2 most recent clips, still ordered chronologically.
    let last_yaml = tmp.path().join("last.yaml");
    let res = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "-o",
            last_yaml.to_str().unwrap(),
            "--last",
            "2",
        ])
        .output()
        .unwrap();
    assert!(res.status.success());
    let last_manifest: Manifest =
        serde_yml::from_str(&fs::read_to_string(&last_yaml).unwrap()).unwrap();
    let last_files: Vec<&str> = last_manifest.clips.iter().map(|c| c.file.as_str()).collect();
    assert_eq!(last_files, vec!["IMG_0004.jpg", "IMG_0005.jpg"]);

    // `--first` and `--last` are mutually exclusive.
    let conflict = clipotle_cmd()
        .args([
            "init",
            media_dir.to_str().unwrap(),
            "--first",
            "2",
            "--last",
            "2",
        ])
        .output()
        .unwrap();
    assert!(!conflict.status.success());

    // Zero is rejected by CLI validation.
    let zero = clipotle_cmd()
        .args(["init", media_dir.to_str().unwrap(), "--last", "0"])
        .output()
        .unwrap();
    assert!(!zero.status.success());
}

#[test]
fn manifest_validates_soundtrack_and_solo_audio_mode() {
    let valid_yaml = r##"
version: 1
project:
  output: out/video.mp4
  source_dir: media
  soundtrack:
    track: assets/song.mp3
    volume: 0.4
    start_at: 2.0
    fade_in: 0.5
    fade_out: 1.5
    on_short: fade-out
    crossfade: 1.0
defaults:
  fit: crop
  date_format: "%Y-%m-%d"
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
    enabled: false
    template: "{_date_taken}"
    position: SE
    font: Helvetica
    font_size: 24
    color: "#FFFFFF"
    margin: 20
clips:
  - file: cat.mov
    audio: solo
"##;
    let parsed: Manifest = serde_yml::from_str(valid_yaml).unwrap();
    assert!(parsed.validate().is_ok());

    for (needle, replacement, err_substr) in [
        ("volume: 0.4", "volume: 2.5", "project.soundtrack.volume"),
        ("start_at: 2.0", "start_at: -1.0", "project.soundtrack.start_at"),
        ("fade_in: 0.5", "fade_in: -0.5", "project.soundtrack.fade_in"),
        ("fade_out: 1.5", "fade_out: -0.1", "project.soundtrack.fade_out"),
        ("crossfade: 1.0", "crossfade: -0.2", "project.soundtrack.crossfade"),
        (
            "track: assets/song.mp3",
            "track: \"\"",
            "project.soundtrack.track",
        ),
    ] {
        let bad_yaml = valid_yaml.replace(needle, replacement);
        let m: Manifest = serde_yml::from_str(&bad_yaml).unwrap();
        let err = m.validate().unwrap_err().to_string();
        assert!(
            err.contains(err_substr),
            "expected '{err_substr}' in '{err}'"
        );
    }
}
