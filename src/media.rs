use crate::cli::MediaFilter;
use anyhow::{Context, Result};
use chrono::{DateTime, NaiveDateTime, Utc};
use exif::{In, Reader, Tag};
use rayon::prelude::*;
use serde::Deserialize;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Supported photo file extensions (lowercase).
const PHOTO_EXTENSIONS: &[&str] = &[
    "jpg", "jpeg", "png", "webp", "heic", "heif", "tif", "tiff",
];

/// Supported video file extensions (lowercase).
const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mov", "m4v", "mkv", "avi", "webm"];

/// Supported media asset types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaKind {
    Photo,
    Video,
}

/// Discovered media asset with extracted metadata and chronological sort key.
#[derive(Debug, Clone)]
pub struct DiscoveredMedia {
    pub path: PathBuf,
    pub kind: MediaKind,
    pub sort_timestamp: Option<DateTime<Utc>>,
    pub meta: BTreeMap<String, String>,
}

/// Classifies a file path as photo or video based on its extension.
pub fn classify_media(path: &Path) -> Option<MediaKind> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if PHOTO_EXTENSIONS.contains(&ext.as_str()) {
        Some(MediaKind::Photo)
    } else if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        Some(MediaKind::Video)
    } else {
        None
    }
}

/// Scans `input_dir` (non-recursively) for supported media files matching `filter`,
/// extracts metadata in parallel, and returns them sorted chronologically with filename tie-breaking.
pub fn scan_media_dir(input_dir: &Path, filter: MediaFilter) -> Result<Vec<DiscoveredMedia>> {
    let mut candidates: Vec<(PathBuf, MediaKind)> = Vec::new();
    for entry in fs::read_dir(input_dir)
        .with_context(|| format!("failed to read input directory '{}'", input_dir.display()))?
    {
        let entry = entry?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        // Skip hidden files such as macOS AppleDouble (`._*`) or `.DS_Store`.
        if let Some(name) = path.file_name().and_then(|n| n.to_str())
            && name.starts_with('.')
        {
            continue;
        }
        if let Some(kind) = classify_media(&path)
            && matches_filter(kind, filter)
        {
            candidates.push((path, kind));
        }
    }

    let mut discovered: Vec<DiscoveredMedia> = candidates
        .into_par_iter()
        .map(|(path, kind)| extract_media_info(path, kind))
        .collect();

    // Sort chronologically (items with timestamps first), falling back to filename for stability.
    discovered.sort_by(|a, b| {
        let ts_cmp = match (&a.sort_timestamp, &b.sort_timestamp) {
            (Some(ta), Some(tb)) => ta.cmp(tb),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => std::cmp::Ordering::Equal,
        };
        ts_cmp.then_with(|| a.path.file_name().cmp(&b.path.file_name()))
    });

    Ok(discovered)
}

/// Returns true when a discovered `MediaKind` passes the requested `MediaFilter`.
fn matches_filter(kind: MediaKind, filter: MediaFilter) -> bool {
    match filter {
        MediaFilter::All => true,
        MediaFilter::Photo => kind == MediaKind::Photo,
        MediaFilter::Video => kind == MediaKind::Video,
    }
}

/// Extracts metadata for a single photo or video (including `_file_size`), falling back to file modification time.
fn extract_media_info(path: PathBuf, kind: MediaKind) -> DiscoveredMedia {
    let mut meta = BTreeMap::new();
    let mut sort_timestamp = match kind {
        MediaKind::Photo => extract_photo_exif(&path, &mut meta),
        MediaKind::Video => extract_video_ffprobe(&path, &mut meta),
    };

    if let Ok(fs_meta) = fs::metadata(&path) {
        meta.insert("_file_size".to_string(), format_file_size(fs_meta.len()));
        if sort_timestamp.is_none()
            && let Ok(modified) = fs_meta.modified()
        {
            let dt: DateTime<Utc> = modified.into();
            sort_timestamp = Some(dt);
            meta.entry("_date_taken".to_string())
                .or_insert_with(|| dt.format("%Y-%m-%d").to_string());
        }
    }

    DiscoveredMedia {
        path,
        kind,
        sort_timestamp,
        meta,
    }
}

/// Formats a byte count as a compact human-readable file size string (B, KB, MB, or GB).
pub fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;

    if bytes < 1024 {
        format!("{bytes} B")
    } else if (bytes as f64) < MB {
        format!("{:.1} KB", bytes as f64 / KB)
    } else if (bytes as f64) < GB {
        format!("{:.2} MB", bytes as f64 / MB)
    } else {
        format!("{:.2} GB", bytes as f64 / GB)
    }
}

/// Reads EXIF tags (`DateTimeOriginal`, `ImageDescription`, `Model`) from an image file.
/// Returns the parsed UTC timestamp if available; silently ignores files without EXIF data.
fn extract_photo_exif(path: &Path, meta: &mut BTreeMap<String, String>) -> Option<DateTime<Utc>> {
    let file = File::open(path).ok()?;
    let mut reader = BufReader::new(file);
    let exif = Reader::new().read_from_container(&mut reader).ok()?;

    if let Some(field) = exif.get_field(Tag::ImageDescription, In::PRIMARY) {
        let caption = clean_exif_string(&field.display_value().to_string());
        if !caption.is_empty() {
            meta.insert("_caption".to_string(), caption);
        }
    }

    if let Some(field) = exif.get_field(Tag::Model, In::PRIMARY) {
        let camera = clean_exif_string(&field.display_value().to_string());
        if !camera.is_empty() {
            meta.insert("_camera".to_string(), camera);
        }
    }

    let date_field = exif
        .get_field(Tag::DateTimeOriginal, In::PRIMARY)
        .or_else(|| exif.get_field(Tag::DateTime, In::PRIMARY))?;
    let raw = clean_exif_string(&date_field.display_value().to_string());
    let parsed = parse_exif_datetime(&raw)?;
    meta.insert("_date_taken".to_string(), parsed.format("%Y-%m-%d").to_string());
    Some(parsed)
}

/// Parses EXIF datetime strings (`YYYY:MM:DD HH:MM:SS` or `YYYY-MM-DD HH:MM:SS`) into UTC.
fn parse_exif_datetime(raw: &str) -> Option<DateTime<Utc>> {
    NaiveDateTime::parse_from_str(raw, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(raw, "%Y:%m:%d %H:%M:%S"))
        .ok()
        .map(|ndt| ndt.and_utc())
}

/// Strips surrounding quotes and whitespace from EXIF display values.
fn clean_exif_string(raw: &str) -> String {
    raw.trim().trim_matches('"').trim().to_string()
}

#[derive(Debug, Deserialize)]
struct FfprobeOutput {
    format: Option<FfprobeFormat>,
}

#[derive(Debug, Deserialize)]
struct FfprobeFormat {
    duration: Option<String>,
    tags: Option<BTreeMap<String, String>>,
}

/// Invokes `ffprobe` on a video file to extract `creation_time` and duration.
/// Returns `None` gracefully if `ffprobe` is unavailable or metadata is missing.
fn extract_video_ffprobe(path: &Path, meta: &mut BTreeMap<String, String>) -> Option<DateTime<Utc>> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "quiet",
            "-print_format",
            "json",
            "-show_format",
        ])
        .arg(path)
        .output()
        .ok()?;

    if !output.status.success() {
        return None;
    }

    let parsed: FfprobeOutput = serde_json::from_slice(&output.stdout).ok()?;
    let format = parsed.format?;

    if let Some(duration_str) = format.duration
        && let Ok(secs) = duration_str.parse::<f64>()
    {
        meta.insert("_duration".to_string(), format!("{secs:.2}s"));
    }

    let tags = format.tags?;
    let creation = tags
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("creation_time"))
        .map(|(_, v)| v.as_str())?;

    let dt = DateTime::parse_from_rfc3339(creation)
        .ok()
        .map(|d| d.with_timezone(&Utc))?;
    meta.insert("_date_taken".to_string(), dt.format("%Y-%m-%d").to_string());
    Some(dt)
}

/// Probes the container duration (in seconds) of an audio or video file via `ffprobe`.
pub fn probe_media_duration(path: &Path) -> Result<f32> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
        ])
        .arg(path)
        .output()
        .with_context(|| format!("failed to run ffprobe on '{}'", path.display()))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        anyhow::bail!(
            "ffprobe failed for '{}': {}",
            path.display(),
            stderr.trim()
        );
    }

    let raw = String::from_utf8_lossy(&output.stdout);
    let duration: f32 = raw.trim().parse().with_context(|| {
        format!(
            "ffprobe returned invalid duration '{}' for '{}'",
            raw.trim(),
            path.display()
        )
    })?;

    if !duration.is_finite() || duration <= 0.0 {
        anyhow::bail!(
            "probed duration ({duration}) for '{}' must be finite and greater than 0",
            path.display()
        );
    }

    Ok(duration)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_file_sizes_across_unit_boundaries() {
        assert_eq!(format_file_size(0), "0 B");
        assert_eq!(format_file_size(512), "512 B");
        assert_eq!(format_file_size(1024), "1.0 KB");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(1024 * 1024), "1.00 MB");
        assert_eq!(format_file_size(5 * 1024 * 1024 / 2), "2.50 MB");
        assert_eq!(format_file_size(1024 * 1024 * 1024), "1.00 GB");
    }
}
