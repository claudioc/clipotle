use clipotle::manifest::{Manifest, TextOverride};
use std::fs::{self, FileTimes};
use std::process::Command;
use std::time::{Duration, SystemTime};
use tempfile::TempDir;

/// Helper that constructs a Command pointing to the compiled `clipotle` binary.
fn clipotle_cmd() -> Command {
    Command::new(env!("CARGO_BIN_EXE_clipotle"))
}

/// Writes a minimal `clipotle.yaml` pointing at `media_dir` for deterministic date-based tests.
fn write_test_manifest(manifest_path: &std::path::Path, media_dir_name: &str, yaml_clips: &str) {
    let yaml = format!(
        r##"version: 1
project:
  output: out/video.mp4
  source_dir: {media_dir_name}
  encoding:
    resolution: 640x360
    fps: 24
defaults:
  fit: blur-pillarbox
  date_format: '%Y-%m-%d'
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
    enabled: false
    template: '{{_date_taken}}'
    position: SE
clips:
{yaml_clips}
"##
    );
    fs::write(manifest_path, yaml).unwrap();
}

#[test]
fn update_inserts_chronologically_and_preserves_existing_edits() {
    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();

    fs::write(media_dir.join("middle.jpg"), b"mid").unwrap();
    let manifest_path = tmp.path().join("clipotle.yaml");

    // Initialize via `clipotle init` first to verify `_added_on: init (...)`.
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

    // Customize existing clip's metadata and text override.
    let mut initial: Manifest =
        serde_yml::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    assert!(
        initial.clips[0]
            .meta
            .get("_added_on")
            .is_some_and(|v| v.starts_with("init ("))
    );
    initial.clips[0]
        .meta
        .insert("_date_taken".to_string(), "2026-04-10".to_string());
    initial.clips[0]
        .meta
        .insert("note".to_string(), "keep-me".to_string());
    initial.clips[0].text = Some(TextOverride::Template("Custom {note}".to_string()));
    fs::write(&manifest_path, serde_yml::to_string(&initial).unwrap()).unwrap();

    // Remove `middle.jpg` from the initial `init` check and set up deterministic dates:
    // existing clips are `2026-04-10` and `2030-12-25`, while new clips are older (`2025-01-01`),
    // middle (current time ~2026), and newer (`2032-01-01`).
    fs::remove_file(media_dir.join("middle.jpg")).unwrap();

    let two_existing = r#"  - file: apr10.jpg
    meta:
      _added_on: 'init (2026-04-10)'
      _date_taken: '2026-04-10'
      note: 'custom-apr10'
    text: 'Keep me'
  - file: dec25.jpg
    meta:
      _added_on: 'init (2026-04-10)'
      _date_taken: '2030-12-25'"#;

    fs::write(media_dir.join("apr10.jpg"), b"a").unwrap();
    fs::write(media_dir.join("dec25.jpg"), b"z").unwrap();

    let old_file = media_dir.join("old_new.jpg");
    fs::write(&old_file, b"old").unwrap();
    // ~2025-01-01 UTC
    let old_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_735_689_600);
    fs::File::options()
        .write(true)
        .open(&old_file)
        .unwrap()
        .set_times(FileTimes::new().set_modified(old_time))
        .unwrap();

    fs::write(media_dir.join("mid_new.jpg"), b"m").unwrap();

    let future_file = media_dir.join("future_new.jpg");
    fs::write(&future_file, b"fut").unwrap();
    // ~2032-01-01 UTC
    let future_time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_956_528_000);
    fs::File::options()
        .write(true)
        .open(&future_file)
        .unwrap()
        .set_times(FileTimes::new().set_modified(future_time))
        .unwrap();

    write_test_manifest(&manifest_path, "media", two_existing);

    // Dry-run must report 3 new clips without modifying the manifest on disk.
    let before_dry = fs::read_to_string(&manifest_path).unwrap();
    let dry = clipotle_cmd()
        .args(["update", "--dry-run", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(dry.status.success());
    let dry_stdout = String::from_utf8_lossy(&dry.stdout);
    assert!(dry_stdout.contains("3 new clip(s) would be added"));
    assert_eq!(fs::read_to_string(&manifest_path).unwrap(), before_dry);

    // Real update inserts `old_new.jpg`, `mid_new.jpg`, and `future_new.jpg` chronologically
    // around `apr10.jpg` and `dec25.jpg`, and stamps `_added_on: update (...)`.
    let upd = clipotle_cmd()
        .args(["update", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(
        upd.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&upd.stderr)
    );

    let updated: Manifest =
        serde_yml::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    let files: Vec<&str> = updated.clips.iter().map(|c| c.file.as_str()).collect();
    assert_eq!(
        files,
        vec![
            "old_new.jpg",
            "apr10.jpg",
            "mid_new.jpg",
            "dec25.jpg",
            "future_new.jpg",
        ]
    );

    // Existing clip customization and `_added_on` are preserved untouched.
    assert_eq!(
        updated.clips[1].meta.get("note").map(String::as_str),
        Some("custom-apr10")
    );
    assert_eq!(
        updated.clips[1].text,
        Some(TextOverride::Template("Keep me".to_string()))
    );
    assert_eq!(
        updated.clips[1].meta.get("_added_on").map(String::as_str),
        Some("init (2026-04-10)")
    );
    assert!(
        updated.clips[0]
            .meta
            .get("_added_on")
            .is_some_and(|v| v.starts_with("update ("))
    );
    assert_eq!(
        updated.clips[0].meta.get("_file_size").map(String::as_str),
        Some("3 B")
    );
    assert_eq!(
        updated.clips[2].meta.get("_file_size").map(String::as_str),
        Some("1 B")
    );
    assert_eq!(
        updated.clips[4].meta.get("_file_size").map(String::as_str),
        Some("3 B")
    );
    assert!(
        updated.clips[2]
            .meta
            .get("_added_on")
            .is_some_and(|v| v.starts_with("update ("))
    );
    assert!(
        updated.clips[4]
            .meta
            .get("_added_on")
            .is_some_and(|v| v.starts_with("update ("))
    );
}

#[test]
fn update_append_and_missing_prune_behavior() {
    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();

    fs::write(media_dir.join("present.jpg"), b"ok").unwrap();
    fs::write(media_dir.join("new_clip.jpg"), b"new").unwrap();

    let clips_yaml = r#"  - file: present.jpg
    meta:
      _date_taken: '2026-04-10'
  - file: gone.jpg
    meta:
      _date_taken: '2026-04-11'"#;
    let manifest_path = tmp.path().join("clipotle.yaml");
    write_test_manifest(&manifest_path, "media", clips_yaml);

    // Default `update --append`: warns about `gone.jpg` without removing it, appends `new_clip.jpg` at end.
    let upd = clipotle_cmd()
        .args(["update", "--append", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(upd.status.success());
    let stdout = String::from_utf8_lossy(&upd.stdout);
    assert!(stdout.contains("[WARN] Missing file: gone.jpg"));

    let after_append: Manifest =
        serde_yml::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    let files: Vec<&str> = after_append.clips.iter().map(|c| c.file.as_str()).collect();
    assert_eq!(files, vec!["present.jpg", "gone.jpg", "new_clip.jpg"]);

    // `update --prune` removes `gone.jpg`.
    let pruned = clipotle_cmd()
        .args(["update", "--prune", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();
    assert!(pruned.status.success());
    let after_prune: Manifest =
        serde_yml::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
    let pruned_files: Vec<&str> = after_prune.clips.iter().map(|c| c.file.as_str()).collect();
    assert_eq!(pruned_files, vec!["present.jpg", "new_clip.jpg"]);
}

#[test]
fn doctor_warns_about_orphan_files_in_source_dir() {
    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();
    fs::write(media_dir.join("IMG_0001.jpg"), b"one").unwrap();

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

    // Drop an untracked media file into `source_dir`.
    fs::write(media_dir.join("IMG_0002_orphan.jpg"), b"two").unwrap();

    let output = clipotle_cmd()
        .args(["doctor", "--json", manifest_path.to_str().unwrap()])
        .output()
        .unwrap();

    let parsed: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let checks = parsed["checks"].as_array().unwrap();
    let orphan_check = checks
        .iter()
        .find(|c| c["name"] == "orphan_files")
        .expect("expected orphan_files warning check in doctor --json output");
    assert_eq!(orphan_check["status"], "warn");
    assert!(
        orphan_check["message"]
            .as_str()
            .unwrap()
            .contains("IMG_0002_orphan.jpg")
    );
}
