use crate::cli::DoctorArgs;
use crate::manifest::{Manifest, TextOverride, VideoEncoder};
use crate::render::resolve_video_encoder;
use anyhow::{Context, Result, bail};
use std::collections::BTreeSet;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::path::{Path, PathBuf};
use std::process::Command;

/// Executes `clipotle doctor`: checks external tools first, then validates the manifest,
/// clip readability, and output directory writability.
/// Prints a structured diagnostic report and returns `true` only if every check passed.
pub fn run_doctor(args: &DoctorArgs) -> bool {
    let mut all_ok = true;

    // 1. Check external tools first so environment diagnostics always run even without a manifest.
    let mut ffmpeg_ok = false;
    for tool in ["ffmpeg", "ffprobe"] {
        match check_tool_version(tool) {
            Ok(version) => {
                println!("[OK] {tool}: {version}");
                if tool == "ffmpeg" {
                    ffmpeg_ok = true;
                }
            }
            Err(err) => {
                println!("[FAIL] {tool}: {err}");
                all_ok = false;
            }
        }
    }

    let mut available_encoders: Vec<String> = Vec::new();
    if ffmpeg_ok {
        match check_ffmpeg_filter("drawtext") {
            Ok(()) => println!("[OK] ffmpeg filter 'drawtext' is available."),
            Err(err) => {
                println!("[FAIL] {err}");
                all_ok = false;
            }
        }
        match detect_h264_encoders() {
            Ok(encs) => {
                if encs.is_empty() {
                    println!("[FAIL] ffmpeg has no supported H.264 encoder (libx264 / h264_videotoolbox).");
                    all_ok = false;
                } else {
                    println!("[OK] ffmpeg H.264 encoders: {}", encs.join(", "));
                    available_encoders = encs;
                }
            }
            Err(err) => {
                println!("[WARN] Could not query ffmpeg encoders: {err}");
            }
        }
    }

    // 2. Check manifest existence and readability.
    if !args.manifest.exists() {
        println!(
            "[FAIL] Configuration file '{}' is missing and cannot be validated.",
            args.manifest.display()
        );
        return false;
    }
    if !args.manifest.is_file() {
        println!(
            "[FAIL] Configuration path '{}' is not a file and cannot be validated.",
            args.manifest.display()
        );
        return false;
    }

    let raw = match fs::read_to_string(&args.manifest) {
        Ok(content) => content,
        Err(err) => {
            println!(
                "[FAIL] Configuration file '{}' could not be read: {err}",
                args.manifest.display()
            );
            return false;
        }
    };

    // 3. Parse YAML and run semantic schema validation.
    let manifest: Manifest = match serde_yml::from_str(&raw) {
        Ok(m) => m,
        Err(err) => {
            println!(
                "[FAIL] Configuration file '{}' contains invalid YAML: {err}",
                args.manifest.display()
            );
            return false;
        }
    };

    if let Err(err) = manifest.validate() {
        println!(
            "[FAIL] Configuration file '{}' failed validation: {err}",
            args.manifest.display()
        );
        return false;
    }
    println!(
        "[OK] Manifest '{}' is valid (version {}).",
        args.manifest.display(),
        manifest.version
    );

    if manifest.project.encoding.encoder == VideoEncoder::Videotoolbox
        && !available_encoders.iter().any(|e| e == "h264_videotoolbox")
    {
        println!(
            "[FAIL] Manifest requests encoder 'videotoolbox', but 'h264_videotoolbox' is not available in ffmpeg."
        );
        all_ok = false;
    } else if ffmpeg_ok {
        match resolve_video_encoder(
            manifest.project.encoding.encoder,
            manifest.project.encoding.preset,
        ) {
            Ok(resolved) => println!(
                "[OK] Selected video encoder: {} (configured: {:?}).",
                resolved.display_name(),
                manifest.project.encoding.encoder
            ),
            Err(err) => {
                println!("[FAIL] {err}");
                all_ok = false;
            }
        }
    }

    let manifest_dir = match resolve_manifest_dir(&args.manifest) {
        Ok(dir) => dir,
        Err(err) => {
            println!("[FAIL] Could not resolve manifest directory: {err}");
            return false;
        }
    };

    // 4. Check source directories and clip files readability.
    match check_sources(&manifest, &manifest_dir) {
        Ok((active, skipped)) => println!(
            "[OK] Source files readable: {active} clip(s) to process ({skipped} skipped)."
        ),
        Err(err) => {
            println!("[FAIL] {err}");
            all_ok = false;
        }
    }

    // 5. Check fonts referenced by enabled text overlays.
    for font in collect_used_fonts(&manifest) {
        match check_font_availability(&font, &manifest_dir) {
            FontCheck::Ok(resolved) => println!("[OK] Font '{font}' -> '{resolved}'"),
            FontCheck::Warn(msg) => println!("[WARN] {msg}"),
            FontCheck::Fail(msg) => {
                println!("[FAIL] {msg}");
                all_ok = false;
            }
        }
    }

    // 6. Check output directory writability.
    let output_path = resolve_path(&manifest_dir, &manifest.project.output);
    let output_dir = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(&manifest_dir);
    match check_dir_writable(output_dir) {
        Ok(writable_target) => println!(
            "[OK] Output directory '{}' is writable (checked '{}').",
            output_dir.display(),
            writable_target.display()
        ),
        Err(err) => {
            println!("[FAIL] {err}");
            all_ok = false;
        }
    }

    if all_ok {
        println!("All checks passed, ready to proceed!");
    } else {
        println!("Doctor found issues; fix the items above before rendering.");
    }

    all_ok
}

/// Verifies that all non-skipped clip sources, their parent directories, and any configured
/// project audio track are readable. Returns `(active_clips, skipped_clips)`.
fn check_sources(manifest: &Manifest, manifest_dir: &Path) -> Result<(usize, usize)> {
    let mut active_clips = 0usize;
    let mut skipped_clips = 0usize;
    let mut checked_dirs: BTreeSet<PathBuf> = BTreeSet::new();

    for (idx, clip) in manifest.clips.iter().enumerate() {
        if clip.is_skipped() {
            skipped_clips += 1;
            continue;
        }
        active_clips += 1;

        let clip_path = resolve_path(manifest_dir, &clip.src);
        if let Some(parent) = clip_path.parent()
            && checked_dirs.insert(parent.to_path_buf())
        {
            fs::read_dir(parent).with_context(|| {
                format!("source directory '{}' is not readable", parent.display())
            })?;
        }
        File::open(&clip_path).with_context(|| {
            format!(
                "clip[{idx}] source '{}' ('{}') is not readable",
                clip.src,
                clip_path.display()
            )
        })?;
    }

    if active_clips == 0 {
        bail!("manifest contains 0 active clips to process");
    }

    if let Some(audio) = &manifest.project.audio {
        let audio_path = resolve_path(manifest_dir, &audio.track);
        File::open(&audio_path).with_context(|| {
            format!(
                "project.audio.track '{}' ('{}') is not readable",
                audio.track,
                audio_path.display()
            )
        })?;
    }

    Ok((active_clips, skipped_clips))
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

/// Verifies that the given filter name (e.g. `drawtext`) is compiled into `ffmpeg`.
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
    } else {
        bail!(
            "ffmpeg is missing the '{filter_name}' filter (requires libfreetype/libfontconfig)"
        );
    }
}

/// Runs `<tool> -version` and returns the first line of its stdout.
fn check_tool_version(tool: &str) -> Result<String> {
    let output = Command::new(tool)
        .arg("-version")
        .output()
        .with_context(|| format!("required tool '{tool}' not found in PATH"))?;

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
