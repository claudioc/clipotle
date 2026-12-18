use crate::cli::UpdateArgs;
use crate::init::{annotate_manifest_yaml, format_relative_file, resolve_manifest_dir};
use crate::manifest::{ClipEntry, Manifest};
use crate::media::scan_media_dir;
use anyhow::{Context, Result, bail};
use chrono::{NaiveDate, Utc};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Chronological sort key for inserting new clips while preserving existing relative order.
#[derive(Debug, Clone, Eq, PartialEq)]
struct ChronoKey {
    date: Option<NaiveDate>,
    file: String,
}

impl Ord for ChronoKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        let date_cmp = match (&self.date, &other.date) {
            (Some(a), Some(b)) => a.cmp(b),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        date_cmp.then_with(|| self.file.cmp(&other.file))
    }
}

impl PartialOrd for ChronoKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Executes `clipotle update`: scans `project.source_dir` for new or missing media files
/// and updates `clipotle.yaml` without overwriting existing clip metadata or overrides.
pub fn run_update(args: &UpdateArgs) -> Result<()> {
    if !args.manifest.exists() {
        bail!("manifest '{}' does not exist", args.manifest.display());
    }
    if !args.manifest.is_file() {
        bail!("manifest path '{}' is not a file", args.manifest.display());
    }

    let raw = fs::read_to_string(&args.manifest)
        .with_context(|| format!("failed to read manifest '{}'", args.manifest.display()))?;
    let mut manifest: Manifest = serde_yml::from_str(&raw)
        .with_context(|| format!("failed to parse YAML in '{}'", args.manifest.display()))?;
    manifest
        .validate()
        .context("manifest validation failed")?;

    let manifest_dir = resolve_manifest_dir(&args.manifest)?;
    let source_dir = resolve_path(&manifest_dir, &manifest.project.source_dir);
    if !source_dir.exists() {
        bail!(
            "project.source_dir '{}' ('{}') does not exist",
            manifest.project.source_dir,
            source_dir.display()
        );
    }
    if !source_dir.is_dir() {
        bail!(
            "project.source_dir '{}' ('{}') is not a directory",
            manifest.project.source_dir,
            source_dir.display()
        );
    }

    // 1. Identify missing files among existing clips.
    let mut missing_indices: HashSet<usize> = HashSet::new();
    let mut existing_canonical: HashSet<PathBuf> = HashSet::new();
    let mut existing_normalized: HashSet<String> = HashSet::new();

    for (idx, clip) in manifest.clips.iter().enumerate() {
        let resolved = resolve_path(&source_dir, &clip.file);
        existing_normalized.insert(normalize_rel_file(&clip.file));
        if resolved.exists() {
            if let Ok(canon) = fs::canonicalize(&resolved) {
                existing_canonical.insert(canon);
            }
        } else {
            missing_indices.insert(idx);
            println!("[WARN] Missing file: {}", clip.file);
        }
    }

    // 2. Scan `source_dir` for supported media files matching `args.media_type`.
    let discovered = scan_media_dir(&source_dir, args.media_type)?;
    let added_on = format!("update ({})", Utc::now().format("%Y-%m-%d"));

    let mut new_clips: Vec<ClipEntry> = Vec::new();
    for item in discovered {
        let rel_file = format_relative_file(&item.path, &source_dir);
        let norm_file = normalize_rel_file(&rel_file);
        let already_present = existing_normalized.contains(&norm_file)
            || fs::canonicalize(&item.path)
                .map(|c| existing_canonical.contains(&c))
                .unwrap_or(false);

        if already_present {
            continue;
        }

        let mut meta = item.meta;
        meta.insert("_added_on".to_string(), added_on.clone());
        new_clips.push(ClipEntry {
            file: rel_file,
            skip: None,
            meta,
            duration: None,
            fit: None,
            trim_start: None,
            ken_burns: None,
            audio: None,
            text: None,
            transition: None,
        });
    }

    let added_count = new_clips.len();
    let missing_count = missing_indices.len();
    let pruned_count = if args.prune { missing_count } else { 0 };

    if args.dry_run {
        println!(
            "Dry run for {}: {} new clip(s) would be added, {} missing ({} would be pruned).",
            args.manifest.display(),
            added_count,
            missing_count,
            pruned_count
        );
        for clip in &new_clips {
            println!("  + {}", clip.file);
        }
        return Ok(());
    }

    // 3. Apply pruning if requested (without modifying existing surviving clips).
    if args.prune && !missing_indices.is_empty() {
        let mut idx = 0usize;
        manifest.clips.retain(|_| {
            let keep = !missing_indices.contains(&idx);
            idx += 1;
            keep
        });
    }

    // 4. Insert newly discovered clips either chronologically or appended at the end.
    if args.append {
        manifest.clips.extend(new_clips);
    } else {
        for clip in new_clips {
            insert_chronologically(&mut manifest.clips, clip);
        }
    }

    if added_count == 0 && pruned_count == 0 {
        println!(
            "No changes to {} ({} clip(s), {} missing).",
            args.manifest.display(),
            manifest.clips.len(),
            missing_count
        );
        return Ok(());
    }

    manifest.validate()?;
    let raw_yaml =
        serde_yml::to_string(&manifest).context("failed to serialize manifest to YAML")?;
    let yaml = annotate_manifest_yaml(&raw_yaml);
    fs::write(&args.manifest, yaml)
        .with_context(|| format!("failed to write manifest '{}'", args.manifest.display()))?;

    println!(
        "Updated {}: {} added, {} pruned, {} total clip(s).",
        args.manifest.display(),
        added_count,
        pruned_count,
        manifest.clips.len()
    );

    Ok(())
}

/// Inserts `new_clip` before the first existing clip with a strictly greater chronological key,
/// preserving existing clips' relative order.
fn insert_chronologically(clips: &mut Vec<ClipEntry>, new_clip: ClipEntry) {
    let new_key = clip_chrono_key(&new_clip);
    let pos = clips
        .iter()
        .position(|existing| clip_chrono_key(existing) > new_key)
        .unwrap_or(clips.len());
    clips.insert(pos, new_clip);
}

/// Builds a `ChronoKey` from a clip's `_date_taken` metadata (`YYYY-MM-DD`) and `file` name.
fn clip_chrono_key(clip: &ClipEntry) -> ChronoKey {
    let date = clip
        .meta
        .get("_date_taken")
        .and_then(|raw| NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d").ok());
    ChronoKey {
        date,
        file: normalize_rel_file(&clip.file),
    }
}

/// Resolves a relative path string against `base_dir`.
fn resolve_path(base_dir: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

/// Normalizes leading `./` and Windows backslashes for reliable filename deduplication.
fn normalize_rel_file(raw: &str) -> String {
    let forward = raw.replace('\\', "/");
    forward
        .strip_prefix("./")
        .unwrap_or(&forward)
        .to_string()
}
