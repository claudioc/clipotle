use clipotle::media::probe_media_duration;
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

/// Probes stream count by stream selector (`v` or `a`) via `ffprobe`.
fn has_stream(path: &Path, selector: &str) -> bool {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            selector,
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .unwrap();
    out.status.success() && !String::from_utf8_lossy(&out.stdout).trim().is_empty()
}

#[test]
fn render_soundtrack_loop_fade_out_trim_and_solo_windows() {
    if !has_ffmpeg_and_ffprobe() {
        eprintln!("skipping end-to-end soundtrack test: ffmpeg/ffprobe not found in PATH");
        return;
    }

    let tmp = TempDir::new().unwrap();
    let media_dir = tmp.path().join("media");
    fs::create_dir(&media_dir).unwrap();

    // Generate 3 short 1.5s video clips (1 and 3 silent/muted, 2 has audible 880 Hz tone for `solo`).
    for (idx, freq) in [(1, 220), (2, 880), (3, 220)] {
        let video_src = format!("color=c=0x224466:s=320x180:r=24:d=1.5");
        let audio_src = format!("sine=frequency={freq}:duration=1.5");
        let out = media_dir.join(format!("clip_{idx}.mp4"));
        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                &video_src,
                "-f",
                "lavfi",
                "-i",
                &audio_src,
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
                out.to_str().unwrap(),
            ])
            .output()
            .unwrap();
        assert!(status.status.success());
    }

    // Generate a 1.6s short soundtrack and an 8.0s long soundtrack.
    let short_track = tmp.path().join("short.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=1.6",
                short_track.to_str().unwrap(),
            ])
            .output()
            .unwrap()
            .status
            .success()
    );

    let long_track = tmp.path().join("long.wav");
    assert!(
        Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=330:duration=8.0",
                long_track.to_str().unwrap(),
            ])
            .output()
            .unwrap()
            .status
            .success()
    );

    // 1. Short soundtrack with `on_short: loop` + `audio: solo` on middle clip + crossfades.
    let loop_yaml = r##"
version: 1
project:
  output: out/loop_solo.mp4
  source_dir: media
  encoding:
    resolution: 320x180
    fps: 24
    encoder: x264
    preset: fast
  soundtrack:
    track: short.wav
    volume: 0.35
    start_at: 0.0
    fade_in: 0.2
    fade_out: 0.5
    on_short: loop
    crossfade: 0.4
defaults:
  fit: crop
  date_format: "%Y-%m-%d"
  transition:
    type: crossfade
    duration: 0.2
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
    template: "{_index}"
    position: SE
    font: Helvetica
    font_size: 20
    color: "#FFFFFF"
    margin: 20
clips:
  - file: clip_1.mp4
  - file: clip_2.mp4
    audio: solo
  - file: clip_3.mp4
"##;
    let loop_manifest = tmp.path().join("loop.yaml");
    fs::write(&loop_manifest, loop_yaml).unwrap();

    let res_loop = clipotle_cmd()
        .args(["render", loop_manifest.to_str().unwrap(), "-j", "2"])
        .output()
        .unwrap();
    assert!(
        res_loop.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&res_loop.stdout),
        String::from_utf8_lossy(&res_loop.stderr)
    );
    let out_loop = tmp.path().join("out/loop_solo.mp4");
    assert!(out_loop.exists());
    assert!(has_stream(&out_loop, "v:0"));
    assert!(has_stream(&out_loop, "a:0"));
    let dur_loop = probe_media_duration(&out_loop).unwrap();
    // 3 * 1.0s clips + 2 * 0.2s crossfade transitions = 3.4s
    assert!(
        (dur_loop - 3.4).abs() < 0.25,
        "expected ~3.4s video, got {dur_loop:.2}s"
    );

    // 2. Short soundtrack with `on_short: fade-out`.
    let fade_yaml = loop_yaml
        .replace("out/loop_solo.mp4", "out/fade_out.mp4")
        .replace("on_short: loop", "on_short: fade-out");
    let fade_manifest = tmp.path().join("fade.yaml");
    fs::write(&fade_manifest, fade_yaml).unwrap();

    let res_fade = clipotle_cmd()
        .args(["render", fade_manifest.to_str().unwrap(), "-j", "2"])
        .output()
        .unwrap();
    assert!(
        res_fade.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&res_fade.stdout),
        String::from_utf8_lossy(&res_fade.stderr)
    );
    let out_fade = tmp.path().join("out/fade_out.mp4");
    assert!(out_fade.exists());
    assert!(has_stream(&out_fade, "v:0"));
    assert!(has_stream(&out_fade, "a:0"));

    // 3. Long soundtrack with `start_at` and `fade_in` (trim branch).
    let trim_yaml = loop_yaml
        .replace("out/loop_solo.mp4", "out/trim.mp4")
        .replace("track: short.wav", "track: long.wav")
        .replace("start_at: 0.0", "start_at: 1.0");
    let trim_manifest = tmp.path().join("trim.yaml");
    fs::write(&trim_manifest, trim_yaml).unwrap();

    let res_trim = clipotle_cmd()
        .args(["render", trim_manifest.to_str().unwrap(), "-j", "2"])
        .output()
        .unwrap();
    assert!(
        res_trim.status.success(),
        "stdout: {}\nstderr: {}",
        String::from_utf8_lossy(&res_trim.stdout),
        String::from_utf8_lossy(&res_trim.stderr)
    );
    let out_trim = tmp.path().join("out/trim.mp4");
    assert!(out_trim.exists());
    assert!(has_stream(&out_trim, "v:0"));
    assert!(has_stream(&out_trim, "a:0"));
}
