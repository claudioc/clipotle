use crate::cli::DoctorArgs;
use crate::manifest::{Manifest, SoundtrackShortPolicy, TextOverride, VideoEncoder};
use crate::media::{classify_media, probe_media_duration};
use crate::render::resolve_video_encoder;
use crate::resolve::{compute_timeline_and_solo_windows, resolve_render_plan};
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::{BTreeSet, HashSet};
use std::env;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Single diagnostic check item for structured `--json` output.
#[derive(Debug, Serialize)]
struct DoctorCheck {
    status: &'static str,
    name: String,
    message: String,
}

/// Top-level structured report emitted by `clipotle doctor --json`.
#[derive(Debug, Serialize)]
struct DoctorReport {
    ok: bool,
    checks: Vec<DoctorCheck>,
}

/// Collects diagnostic checks and either prints them live or emits JSON at the end.
struct Reporter {
    json: bool,
    all_ok: bool,
    checks: Vec<DoctorCheck>,
}

impl Reporter {
    fn new(json: bool) -> Self {
        Self {
            json,
            all_ok: true,
            checks: Vec::new(),
        }
    }

    fn ok(&mut self, name: impl Into<String>, message: impl Into<String>) {
        let msg = message.into();
        if !self.json {
            println!("[OK] {msg}");
        }
        self.checks.push(DoctorCheck {
            status: "ok",
            name: name.into(),
            message: msg,
        });
    }

    fn warn(&mut self, name: impl Into<String>, message: impl Into<String>) {
        let msg = message.into();
        if !self.json {
            println!("[WARN] {msg}");
        }
        self.checks.push(DoctorCheck {
            status: "warn",
            name: name.into(),
            message: msg,
        });
    }

    fn fail(&mut self, name: impl Into<String>, message: impl Into<String>) {
        let msg = message.into();
        self.all_ok = false;
        if !self.json {
            println!("[FAIL] {msg}");
        }
        self.checks.push(DoctorCheck {
            status: "fail",
            name: name.into(),
            message: msg,
        });
    }

    /// Finalizes the report, printing JSON when `--json` is enabled or a summary line otherwise.
    fn finish(self, print_summary: bool) -> bool {
        if self.json {
            let report = DoctorReport {
                ok: self.all_ok,
                checks: self.checks,
            };
            if let Ok(serialized) = serde_json::to_string_pretty(&report) {
                println!("{serialized}");
            }
        } else if print_summary {
            if self.all_ok {
                println!("All checks passed, ready to proceed!");
            } else {
                println!("Doctor found issues; fix the items above before rendering.");
            }
        }
        self.all_ok
    }
}

/// Executes `clipotle doctor`: checks external tools first, then validates the manifest,
/// clip readability, configured fonts, and output directory writability.
/// Prints a structured diagnostic report (or JSON with `--json`) and returns `true` only if every check passed.
pub fn run_doctor(args: &DoctorArgs) -> bool {
    let mut rep = Reporter::new(args.json);

    // 1. Check external tools first so environment diagnostics always run even without a manifest.
    let mut ffmpeg_ok = false;
    let mut ffprobe_ok = false;
    let mut ffmpeg_major: Option<u32> = None;
    for tool in ["ffmpeg", "ffprobe"] {
        match check_tool_version(tool) {
            Ok(version) => {
                rep.ok(tool, format!("{tool}: {version}"));
                if tool == "ffmpeg" {
                    ffmpeg_ok = true;
                    ffmpeg_major = parse_ffmpeg_major_version(&version);
                } else if tool == "ffprobe" {
                    ffprobe_ok = true;
                }
            }
            Err(err) => rep.fail(tool, format!("{tool}: {err}")),
        }
    }

    if let Some(major) = ffmpeg_major
        && major < 5
    {
        rep.warn(
            "ffmpeg_version",
            format!(
                "FFmpeg {major}.x detected; FFmpeg 5.0+ is required (6.0+/7.x recommended) for xfade transitions and soundtrack mixing."
            ),
        );
    }

    let mut available_encoders: Vec<String> = Vec::new();
    if ffmpeg_ok {
        match check_ffmpeg_filter("drawtext") {
            Ok(()) => rep.ok("ffmpeg_drawtext", "ffmpeg filter 'drawtext' is available."),
            Err(err) => rep.fail("ffmpeg_drawtext", err.to_string()),
        }
        match check_ffmpeg_filter("xfade") {
            Ok(()) => rep.ok("ffmpeg_xfade", "ffmpeg filter 'xfade' is available."),
            Err(err) => rep.fail("ffmpeg_xfade", err.to_string()),
        }
        match detect_h264_encoders() {
            Ok(encs) => {
                if encs.is_empty() {
                    rep.fail(
                        "ffmpeg_encoders",
                        "ffmpeg has no supported H.264 encoder (libx264 / h264_videotoolbox).",
                    );
                } else {
                    rep.ok(
                        "ffmpeg_encoders",
                        format!("ffmpeg H.264 encoders: {}", encs.join(", ")),
                    );
                    available_encoders = encs;
                }
            }
            Err(err) => rep.warn(
                "ffmpeg_encoders",
                format!("Could not query ffmpeg encoders: {err}"),
            ),
        }
    }

    // 2. Check manifest existence and readability.
    if !args.manifest.exists() {
        rep.warn(
            "manifest",
            format!(
                "No configuration file found at '{}'. Run `clipotle init <input_dir>` to create one.",
                args.manifest.display()
            ),
        );
        return rep.finish(false);
    }
    if !args.manifest.is_file() {
        rep.fail(
            "manifest",
            format!(
                "Configuration path '{}' is not a file and cannot be validated.",
                args.manifest.display()
            ),
        );
        return rep.finish(false);
    }

    let raw = match fs::read_to_string(&args.manifest) {
        Ok(content) => content,
        Err(err) => {
            rep.fail(
                "manifest",
                format!(
                    "Configuration file '{}' could not be read: {err}",
                    args.manifest.display()
                ),
            );
            return rep.finish(false);
        }
    };

    // 3. Parse YAML and run semantic schema validation.
    let manifest: Manifest = match serde_yml::from_str(&raw) {
        Ok(m) => m,
        Err(err) => {
            rep.fail(
                "manifest",
                format!(
                    "Configuration file '{}' contains invalid YAML: {err}",
                    args.manifest.display()
                ),
            );
            return rep.finish(false);
        }
    };

    if let Err(err) = manifest.validate() {
        rep.fail(
            "manifest",
            format!(
                "Configuration file '{}' failed validation: {err}",
                args.manifest.display()
            ),
        );
        return rep.finish(false);
    }
    rep.ok(
        "manifest",
        format!(
            "Manifest '{}' is valid (version {}).",
            args.manifest.display(),
            manifest.version
        ),
    );

    if let Some(major) = ffmpeg_major
        && major < 7
        && manifest_uses_heic(&manifest)
    {
        rep.warn(
            "ffmpeg_heic",
            format!(
                "Manifest contains HEIC/HEIF photo(s), which require FFmpeg 7.0+ for reliable native decoding (detected FFmpeg {major}.x)."
            ),
        );
    }

    if manifest.project.encoding.encoder == VideoEncoder::Videotoolbox
        && !available_encoders.iter().any(|e| e == "h264_videotoolbox")
    {
        rep.fail(
            "video_encoder",
            "Manifest requests encoder 'videotoolbox', but 'h264_videotoolbox' is not available in ffmpeg.",
        );
    } else if ffmpeg_ok {
        match resolve_video_encoder(
            manifest.project.encoding.encoder,
            manifest.project.encoding.preset,
        ) {
            Ok(resolved) => rep.ok(
                "video_encoder",
                format!(
                    "Selected video encoder: {} (configured: {:?}).",
                    resolved.display_name(),
                    manifest.project.encoding.encoder
                ),
            ),
            Err(err) => rep.fail("video_encoder", err.to_string()),
        }
    }

    let manifest_dir = match resolve_manifest_dir(&args.manifest) {
        Ok(dir) => dir,
        Err(err) => {
            rep.fail(
                "manifest_dir",
                format!("Could not resolve manifest directory: {err}"),
            );
            return rep.finish(false);
        }
    };

    // 4. Check source directory, clip files readability, and untracked orphan files.
    let source_dir = resolve_path(&manifest_dir, &manifest.project.source_dir);
    match check_sources(&manifest, &manifest_dir, &source_dir) {
        Ok((active, skipped)) => {
            rep.ok(
                "sources",
                format!("Source files readable: {active} clip(s) to process ({skipped} skipped)."),
            );
            if let Ok(orphans) = find_orphan_files(&manifest, &source_dir)
                && !orphans.is_empty()
            {
                let sample: Vec<&str> = orphans.iter().take(5).map(String::as_str).collect();
                let extra = if orphans.len() > 5 {
                    format!(", ... (+{} more)", orphans.len() - 5)
                } else {
                    String::new()
                };
                rep.warn(
                    "orphan_files",
                    format!(
                        "{} untracked media file(s) in '{}' ({}{}); run `clipotle update` to add them.",
                        orphans.len(),
                        manifest.project.source_dir,
                        sample.join(", "),
                        extra
                    ),
                );
            }
        }
        Err(err) => rep.fail("sources", err.to_string()),
    }

    // 4b. Probe configured soundtrack duration and report alignment strategy.
    if ffprobe_ok && let Some(st) = &manifest.project.soundtrack {
        let track_path = resolve_path(&manifest_dir, &st.track);
        if track_path.is_file() {
            match check_soundtrack(&manifest, &manifest_dir, &track_path) {
                Ok(msg) => rep.ok("soundtrack", msg),
                Err(err) => rep.fail("soundtrack", err.to_string()),
            }
        }
    }

    // 5. Check fonts referenced by enabled text overlays.
    for font in collect_used_fonts(&manifest) {
        let check_name = format!("font:{font}");
        match check_font_availability(&font, &manifest_dir) {
            FontCheck::Ok(resolved) => rep.ok(check_name, format!("Font '{font}' -> '{resolved}'")),
            FontCheck::Warn(msg) => rep.warn(check_name, msg),
            FontCheck::Fail(msg) => rep.fail(check_name, msg),
        }
    }

    // 6. Check output directory writability.
    let output_path = resolve_path(&manifest_dir, &manifest.project.output);
    let output_dir = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(&manifest_dir);
    match check_dir_writable(output_dir) {
        Ok(writable_target) => rep.ok(
            "output_dir",
            format!(
                "Output directory '{}' is writable (checked '{}').",
                output_dir.display(),
                writable_target.display()
            ),
        ),
        Err(err) => rep.fail("output_dir", err.to_string()),
    }

    rep.finish(true)
}

/// Verifies that `source_dir`, all non-skipped clip files, and any configured project audio
/// track are readable. Returns `(active_clips, skipped_clips)`.
fn check_sources(
    manifest: &Manifest,
    manifest_dir: &Path,
    source_dir: &Path,
) -> Result<(usize, usize)> {
    if !source_dir.exists() {
        bail!(
            "source directory '{}' ('{}') does not exist",
            manifest.project.source_dir,
            source_dir.display()
        );
    }
    if !source_dir.is_dir() {
        bail!(
            "source directory '{}' ('{}') is not a directory",
            manifest.project.source_dir,
            source_dir.display()
        );
    }
    fs::read_dir(source_dir).with_context(|| {
        format!("source directory '{}' is not readable", source_dir.display())
    })?;

    let mut active_clips = 0usize;
    let mut skipped_clips = 0usize;
    let mut checked_dirs: BTreeSet<PathBuf> = BTreeSet::new();
    checked_dirs.insert(source_dir.to_path_buf());

    for (idx, clip) in manifest.clips.iter().enumerate() {
        if clip.is_skipped() {
            skipped_clips += 1;
            continue;
        }
        active_clips += 1;

        let clip_path = resolve_path(source_dir, &clip.file);
        if let Some(parent) = clip_path.parent()
            && checked_dirs.insert(parent.to_path_buf())
        {
            fs::read_dir(parent).with_context(|| {
                format!("source directory '{}' is not readable", parent.display())
            })?;
        }
        File::open(&clip_path).with_context(|| {
            format!(
                "clip[{idx}] file '{}' ('{}') is not readable",
                clip.file,
                clip_path.display()
            )
        })?;
    }

    if active_clips == 0 {
        bail!("manifest contains 0 active clips to process");
    }

    if let Some(soundtrack) = &manifest.project.soundtrack {
        let track_path = resolve_path(manifest_dir, &soundtrack.track);
        File::open(&track_path).with_context(|| {
            format!(
                "project.soundtrack.track '{}' ('{}') is not readable",
                soundtrack.track,
                track_path.display()
            )
        })?;
    }

    Ok((active_clips, skipped_clips))
}

/// Probes the configured soundtrack duration, validates `start_at`, and formats an alignment
/// summary comparing usable audio length against the estimated video duration.
fn check_soundtrack(manifest: &Manifest, manifest_dir: &Path, track_path: &Path) -> Result<String> {
    let st = manifest
        .project
        .soundtrack
        .as_ref()
        .context("project.soundtrack is missing")?;
    let track_dur = probe_media_duration(track_path)?;
    if st.start_at >= track_dur {
        bail!(
            "project.soundtrack.start_at ({:.2}s) must be less than track duration ({track_dur:.2}s)",
            st.start_at
        );
    }

    let plan = resolve_render_plan(manifest, manifest_dir)?;
    let (video_dur, _) = compute_timeline_and_solo_windows(&plan);
    let usable_dur = (track_dur - st.start_at).max(0.0);

    let summary = if usable_dur >= video_dur {
        format!(
            "Soundtrack '{}': track {track_dur:.2}s (usable {usable_dur:.2}s) vs video ~{video_dur:.2}s -> will trim with {:.2}s fade-out.",
            st.track,
            st.fade_out.min(video_dur)
        )
    } else if st.on_short == SoundtrackShortPolicy::FadeOut {
        format!(
            "Soundtrack '{}': track {track_dur:.2}s (usable {usable_dur:.2}s) vs video ~{video_dur:.2}s -> will play once with {:.2}s fade-out.",
            st.track,
            st.fade_out.min(usable_dur)
        )
    } else {
        let eff_cf = st.crossfade.min((usable_dur * 0.45).max(0.0));
        format!(
            "Soundtrack '{}': track {track_dur:.2}s (usable {usable_dur:.2}s) vs video ~{video_dur:.2}s -> will loop ({eff_cf:.2}s crossfade) with {:.2}s fade-out.",
            st.track,
            st.fade_out.min(video_dur)
        )
    };

    Ok(summary)
}

/// Scans `source_dir` (non-recursively) for supported media files not referenced by any entry
/// in `manifest.clips` (active or skipped).
fn find_orphan_files(manifest: &Manifest, source_dir: &Path) -> Result<Vec<String>> {
    let mut tracked_names: HashSet<String> = HashSet::new();
    let mut tracked_canon: HashSet<PathBuf> = HashSet::new();

    for clip in &manifest.clips {
        let normalized = clip.file.replace('\\', "/");
        let trimmed = normalized.strip_prefix("./").unwrap_or(&normalized);
        tracked_names.insert(trimmed.to_string());
        let resolved = resolve_path(source_dir, &clip.file);
        if let Ok(canon) = fs::canonicalize(&resolved) {
            tracked_canon.insert(canon);
        }
    }

    let mut orphans = Vec::new();
    for entry in fs::read_dir(source_dir)? {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || classify_media(&path).is_none() {
            continue;
        }

        let is_tracked = tracked_names.contains(name)
            || fs::canonicalize(&path)
                .map(|c| tracked_canon.contains(&c))
                .unwrap_or(false);

        if !is_tracked {
            orphans.push(name.to_string());
        }
    }

    orphans.sort();
    Ok(orphans)
}

/// Resolves the directory containing the manifest file as an absolute path.
fn resolve_manifest_dir(manifest: &Path) -> Result<PathBuf> {
    let cwd = env::current_dir().context("failed to determine current working directory")?;
    let abs = if manifest.is_absolute() {
        manifest.to_path_buf()
    } else {
        cwd.join(manifest)
    };
    Ok(abs.parent().map(Path::to_path_buf).unwrap_or(cwd))
}

/// Resolves a manifest-relative path string against `base_dir`.
fn resolve_path(base_dir: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

/// Verifies that `dir` (or its nearest existing ancestor if `dir` will be created on render)
/// is writable by creating and immediately removing a temporary probe file.
fn check_dir_writable(dir: &Path) -> Result<PathBuf> {
    let mut probe_dir = dir.to_path_buf();
    while !probe_dir.exists() {
        if let Some(parent) = probe_dir.parent()
            && !parent.as_os_str().is_empty()
        {
            probe_dir = parent.to_path_buf();
        } else {
            bail!("output directory '{}' has no existing parent", dir.display());
        }
    }

    if !probe_dir.is_dir() {
        bail!(
            "output directory path '{}' is not a directory",
            probe_dir.display()
        );
    }

    let probe_file = probe_dir.join(format!(".clipotle-doctor-probe-{}", std::process::id()));
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe_file)
        .with_context(|| format!("output directory '{}' is not writable", probe_dir.display()))?;
    let _ = fs::remove_file(&probe_file);

    Ok(probe_dir)
}

/// Outcome of checking a single configured font.
enum FontCheck {
    Ok(String),
    Warn(String),
    Fail(String),
}

/// Collects all unique font names/paths referenced by enabled text overlays in the manifest.
fn collect_used_fonts(manifest: &Manifest) -> BTreeSet<String> {
    let mut fonts = BTreeSet::new();

    if let Some(project_text) = &manifest.project.text
        && project_text.enabled
    {
        fonts.insert(project_text.font.clone());
    }

    if manifest.defaults.text.enabled {
        fonts.insert(manifest.defaults.text.font.clone());
    }

    for clip in &manifest.clips {
        if clip.is_skipped() {
            continue;
        }
        if let Some(TextOverride::Patch(patch)) = &clip.text
            && patch.enabled != Some(false)
            && let Some(font) = &patch.font
        {
            fonts.insert(font.clone());
        }
    }

    fonts
}

/// Checks whether `font` is available either as a readable font file path or via Fontconfig (`fc-match`).
fn check_font_availability(font: &str, manifest_dir: &Path) -> FontCheck {
    let resolved_path = resolve_path(manifest_dir, font);
    let looks_like_path = font.contains('/')
        || font.contains('\\')
        || Path::new(font)
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| {
                matches!(
                    e.to_ascii_lowercase().as_str(),
                    "ttf" | "otf" | "ttc" | "woff" | "woff2"
                )
            });

    if looks_like_path || resolved_path.is_file() {
        return match File::open(&resolved_path) {
            Ok(_) => FontCheck::Ok(resolved_path.display().to_string()),
            Err(err) => FontCheck::Fail(format!(
                "Font file '{font}' ('{}') is not readable: {err}",
                resolved_path.display()
            )),
        };
    }

    let output = match Command::new("fc-match")
        .args(["-f", "%{family}\t%{file}\n", font])
        .output()
    {
        Ok(out) => out,
        Err(_) => {
            return FontCheck::Warn(format!(
                "Could not verify font '{font}' ('fc-match' not found in PATH)."
            ));
        }
    };

    if !output.status.success() {
        return FontCheck::Fail(format!(
            "Failed to query Fontconfig for font '{font}' (exit status {}).",
            output.status
        ));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let line = stdout.trim();
    let mut parts = line.splitn(2, '\t');
    let families = parts.next().unwrap_or("").trim();
    let file = parts.next().unwrap_or("").trim();

    let exact_match = families
        .split(',')
        .any(|f| f.trim().eq_ignore_ascii_case(font.trim()));

    if exact_match && !file.is_empty() {
        FontCheck::Ok(file.to_string())
    } else {
        FontCheck::Fail(format!(
            "Font '{font}' not found (Fontconfig would fall back to '{families}' at '{file}')."
        ))
    }
}

/// Queries `ffmpeg -hide_banner -encoders` and returns the supported H.264 encoders found.
fn detect_h264_encoders() -> Result<Vec<String>> {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-encoders"])
        .output()
        .context("failed to query ffmpeg encoders")?;

    if !output.status.success() {
        bail!("'ffmpeg -encoders' exited with status {}", output.status);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut found = Vec::new();
    for candidate in ["libx264", "h264_videotoolbox"] {
        let present = stdout.lines().any(|line| {
            let mut tokens = line.split_whitespace();
            tokens.next().is_some() && tokens.next() == Some(candidate)
        });
        if present {
            found.push(candidate.to_string());
        }
    }
    Ok(found)
}

/// Verifies that the given filter name (e.g. `drawtext`, `xfade`) is compiled into `ffmpeg`.
fn check_ffmpeg_filter(filter_name: &str) -> Result<()> {
    let output = Command::new("ffmpeg")
        .args(["-hide_banner", "-filters"])
        .output()
        .context("failed to query ffmpeg filters")?;

    if !output.status.success() {
        bail!("'ffmpeg -filters' exited with status {}", output.status);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let found = stdout.lines().any(|line| {
        let mut tokens = line.split_whitespace();
        // Format: `<capabilities> <filter_name> <io> <description>`
        tokens.next().is_some() && tokens.next() == Some(filter_name)
    });

    if found {
        Ok(())
    } else if filter_name == "drawtext" {
        bail!(
            "ffmpeg is missing the 'drawtext' filter (requires libfreetype/libfontconfig; on macOS, Homebrew's core 'ffmpeg' omits drawtext, so run 'brew install ffmpeg-full' and add '$(brew --prefix ffmpeg-full)/bin' to PATH)"
        );
    } else {
        bail!(
            "ffmpeg is missing the '{filter_name}' filter (upgrade to FFmpeg 5.0+)"
        );
    }
}

/// Runs `<tool> -version` and returns the first line of its stdout.
fn check_tool_version(tool: &str) -> Result<String> {
    let output = Command::new(tool)
        .arg("-version")
        .output()
        .with_context(|| {
            format!(
                "required tool '{tool}' not found in PATH (install FFmpeg 5.0+, e.g. 'brew install ffmpeg-full' on macOS and add its bin dir to PATH, 'sudo apt install ffmpeg fontconfig' on Debian/Ubuntu, or 'winget install Gyan.FFmpeg' on Windows)"
            )
        })?;

    if !output.status.success() {
        bail!("'{tool} -version' exited with status {}", output.status);
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let first_line = stdout
        .lines()
        .next()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .unwrap_or("unknown version");
    Ok(first_line.to_string())
}

/// Parses the FFmpeg major release number from a `-version` line (e.g. `7.1`, `n7.0.2`,
/// `6.1.1-3ubuntu5`), returning `None` for git snapshot versions such as `N-115234-g...`.
fn parse_ffmpeg_major_version(version_line: &str) -> Option<u32> {
    let after_prefix = version_line.strip_prefix("ffmpeg version ")?;
    let token = after_prefix.split_whitespace().next()?;
    let ver = token.strip_prefix('n').unwrap_or(token);
    let major_str = ver.split('.').next()?;
    if major_str.is_empty() || !major_str.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    major_str.parse::<u32>().ok()
}

/// Returns `true` if any active (non-skipped) clip has a `.heic` or `.heif` extension.
fn manifest_uses_heic(manifest: &Manifest) -> bool {
    manifest.clips.iter().any(|clip| {
        !clip.is_skipped()
            && Path::new(&clip.file)
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| {
                    let lower = ext.to_ascii_lowercase();
                    lower == "heic" || lower == "heif"
                })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_standard_and_prefixed_ffmpeg_major_versions() {
        assert_eq!(
            parse_ffmpeg_major_version("ffmpeg version 7.1 Copyright (c) 2000-2024"),
            Some(7)
        );
        assert_eq!(
            parse_ffmpeg_major_version("ffmpeg version 6.1.1-3ubuntu5 Copyright (c) 2000-2024"),
            Some(6)
        );
        assert_eq!(
            parse_ffmpeg_major_version("ffmpeg version n7.0.2-15-g1234abcd Copyright"),
            Some(7)
        );
        assert_eq!(
            parse_ffmpeg_major_version("ffmpeg version 4.4.2-0ubuntu0.22.04.1"),
            Some(4)
        );
        assert_eq!(
            parse_ffmpeg_major_version("ffmpeg version N-115234-gabcdef Copyright"),
            None
        );
    }
}
