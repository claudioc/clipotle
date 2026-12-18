use crate::cli::InitArgs;
use crate::manifest::{ClipEntry, Manifest};
use crate::media::scan_media_dir;
use anyhow::{Context, Result, bail};
use chrono::Utc;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// Executes `clipotle init`: validates inputs, scans media in parallel, and writes `clipotle.yaml`.
pub fn run_init(args: &InitArgs) -> Result<()> {
    if !args.input_dir.exists() {
        bail!(
            "input directory '{}' does not exist",
            args.input_dir.display()
        );
    }
    if !args.input_dir.is_dir() {
        bail!(
            "input path '{}' is not a directory",
            args.input_dir.display()
        );
    }

    if args.output.exists() && !args.force {
        bail!(
            "manifest '{}' already exists; pass --force to overwrite",
            args.output.display()
        );
    }

    let mut discovered = scan_media_dir(&args.input_dir, args.media_type)?;
    if discovered.is_empty() {
        bail!(
            "no matching media files (filter: {:?}) found in '{}'",
            args.media_type,
            args.input_dir.display()
        );
    }

    if let Some(first) = args.first {
        discovered.truncate(first.get());
    } else if let Some(last) = args.last {
        let keep = last.get();
        if discovered.len() > keep {
            let drop_count = discovered.len() - keep;
            discovered.drain(..drop_count);
        }
    }

    let manifest_dir = resolve_manifest_dir(&args.output)?;
    let source_dir = format_relative_dir(&args.input_dir, &manifest_dir);
    let added_on = format!("init ({})", Utc::now().format("%Y-%m-%d"));

    let clips: Vec<ClipEntry> = discovered
        .into_iter()
        .map(|item| {
            let file = format_relative_file(&item.path, &args.input_dir);
            let mut meta = item.meta;
            meta.insert("_added_on".to_string(), added_on.clone());
            ClipEntry {
                file,
                skip: None,
                meta,
                duration: None,
                fit: None,
                trim_start: None,
                ken_burns: None,
                audio: None,
                text: None,
                transition: None,
            }
        })
        .collect();

    let clip_count = clips.len();
    let manifest = Manifest::with_defaults(source_dir, clips);
    manifest.validate()?;

    if let Some(parent) = args.output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create parent directory '{}'",
                parent.display()
            )
        })?;
    }

    let raw_yaml =
        serde_yml::to_string(&manifest).context("failed to serialize manifest to YAML")?;
    let yaml = annotate_manifest_yaml(&raw_yaml);
    fs::write(&args.output, yaml)
        .with_context(|| format!("failed to write manifest '{}'", args.output.display()))?;

    println!(
        "Created {} with {} clip(s).",
        args.output.display(),
        clip_count
    );

    Ok(())
}

/// Appends inline option-hint comments to enum fields in the `defaults:` header of a generated
/// manifest, stopping before `clips:` so clip data is never modified.
pub(crate) fn annotate_manifest_yaml(yaml: &str) -> String {
    let mut in_clips = false;
    let mut out = String::with_capacity(yaml.len() + 256);

    for line in yaml.lines() {
        if line.starts_with("clips:") {
            in_clips = true;
        }

        if !in_clips {
            let trimmed = line.trim_start();
            let comment = if trimmed.starts_with("encoder:") {
                Some("# auto | x264 | videotoolbox")
            } else if trimmed.starts_with("preset:") {
                Some("# fast | medium | slow")
            } else if trimmed.starts_with("fit:") {
                Some("# crop | blur-pillarbox | pad")
            } else if trimmed.starts_with("type:") {
                Some("# none | crossfade | fadeblack | fadewhite | dissolve | slideleft | slideright | wipeleft | wiperight | smoothleft | smoothright | zoomin")
            } else if trimmed.starts_with("direction:") {
                Some("# auto | in | out")
            } else if trimmed.starts_with("quality:") {
                Some("# high | normal")
            } else if trimmed.starts_with("audio:") {
                Some("# none | keep | duck | solo")
            } else if trimmed.starts_with("on_short:") {
                Some("# loop | fade-out")
            } else if trimmed.starts_with("position:") {
                Some("# NW | N | NE | W | C | E | SW | S | SE")
            } else {
                None
            };

            if let Some(hint) = comment {
                out.push_str(line);
                out.push_str("  ");
                out.push_str(hint);
                out.push('\n');
                continue;
            }
        }

        out.push_str(line);
        out.push('\n');
    }

    out
}

/// Resolves the absolute directory that will contain a manifest file.
pub(crate) fn resolve_manifest_dir(output: &Path) -> Result<PathBuf> {
    let cwd = env::current_dir().context("failed to determine current working directory")?;
    let abs_output = if output.is_absolute() {
        output.to_path_buf()
    } else {
        cwd.join(output)
    };
    Ok(abs_output
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or(cwd))
}

/// Computes a portable forward-slash directory path to `target_dir` relative to `manifest_dir`.
fn format_relative_dir(target_dir: &Path, manifest_dir: &Path) -> String {
    let abs_target = fs::canonicalize(target_dir).unwrap_or_else(|_| target_dir.to_path_buf());
    let abs_base = fs::canonicalize(manifest_dir).unwrap_or_else(|_| manifest_dir.to_path_buf());
    let rel = pathdiff::diff_paths(&abs_target, &abs_base).unwrap_or(abs_target);
    let rendered = rel.to_string_lossy().replace('\\', "/");
    if rendered.is_empty() {
        ".".to_string()
    } else {
        rendered
    }
}

/// Computes a portable forward-slash path to `media_path` relative to `source_dir`.
pub(crate) fn format_relative_file(media_path: &Path, source_dir: &Path) -> String {
    let abs_media = fs::canonicalize(media_path).unwrap_or_else(|_| media_path.to_path_buf());
    let abs_source = fs::canonicalize(source_dir).unwrap_or_else(|_| source_dir.to_path_buf());
    let rel = pathdiff::diff_paths(&abs_media, &abs_source).unwrap_or(abs_media);
    rel.to_string_lossy().replace('\\', "/")
}
