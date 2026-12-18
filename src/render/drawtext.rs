use crate::manifest::TextPosition;
use crate::resolve::ResolvedText;
use anyhow::{Context, Result};
use std::fs;
use std::path::Path;

/// Returns the FFmpeg `drawtext` `(x, y)` expressions for a 3x3 cardinal grid position
/// with the given pixel margin.
pub fn cardinal_xy_expressions(position: TextPosition, margin: u32) -> (String, String) {
    let m = margin.to_string();
    let x = match position {
        TextPosition::NW | TextPosition::W | TextPosition::SW => m.clone(),
        TextPosition::N | TextPosition::C | TextPosition::S => "(w-text_w)/2".to_string(),
        TextPosition::NE | TextPosition::E | TextPosition::SE => format!("w-text_w-{m}"),
    };
    let y = match position {
        TextPosition::NW | TextPosition::N | TextPosition::NE => m,
        TextPosition::W | TextPosition::C | TextPosition::E => "(h-text_h)/2".to_string(),
        TextPosition::SW | TextPosition::S | TextPosition::SE => format!("h-text_h-{margin}"),
    };
    (x, y)
}

/// Escapes a filesystem path or option value for use inside an FFmpeg filter argument.
pub fn escape_filter_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ':' => out.push_str("\\:"),
            '\'' => out.push_str("\\'"),
            ',' => out.push_str("\\,"),
            '[' => out.push_str("\\["),
            ']' => out.push_str("\\]"),
            ';' => out.push_str("\\;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Builds an FFmpeg `drawtext` filter for a `ResolvedText` overlay by writing its content
/// to `text_file_path` so multiline strings, quotes, colons, and UTF-8 render safely.
pub fn build_drawtext_filter(
    text: &ResolvedText,
    text_file_path: &Path,
    manifest_dir: &Path,
) -> Result<String> {
    fs::write(text_file_path, &text.content).with_context(|| {
        format!(
            "failed to write drawtext temp file '{}'",
            text_file_path.display()
        )
    })?;

    let (x, y) = cardinal_xy_expressions(text.position, text.margin);
    let font_arg = format_font_option(&text.font, manifest_dir);
    let escaped_file = escape_filter_value(&text_file_path.to_string_lossy());
    let color = normalize_ffmpeg_color(&text.color);

    let mut filter = format!(
        "drawtext={font_arg}:textfile='{escaped_file}':reload=0:fontsize={}:fontcolor={color}:x={x}:y={y}",
        text.font_size
    );

    if let Some(b) = &text.text_box {
        let box_color = normalize_ffmpeg_color(&b.color);
        filter.push_str(&format!(
            ":box=1:boxcolor={box_color}:boxborderw={}",
            b.padding
        ));
    } else {
        filter.push_str(":shadowcolor=black@0.65:shadowx=2:shadowy=2");
    }

    Ok(filter)
}

/// Builds a centered `drawtext` filter displaying the placeholder clip number (e.g. `#1 / 10`)
/// for `--preview` mode.
pub fn build_preview_badge_filter(
    index: usize,
    total: usize,
    font: &str,
    height: u32,
    text_file_path: &Path,
    manifest_dir: &Path,
) -> Result<String> {
    let label = format!("#{index} / {total}");
    fs::write(text_file_path, &label).with_context(|| {
        format!(
            "failed to write preview badge file '{}'",
            text_file_path.display()
        )
    })?;

    let font_size = (height / 8).clamp(32, 160);
    let font_arg = format_font_option(font, manifest_dir);
    let escaped_file = escape_filter_value(&text_file_path.to_string_lossy());

    Ok(format!(
        "drawtext={font_arg}:textfile='{escaped_file}':reload=0:fontsize={font_size}:fontcolor=white@0.85:x=(w-text_w)/2:y=(h-text_h)/2"
    ))
}

/// Chooses `fontfile=...` if `font` points to a file path, or `font=...` for Fontconfig family names.
fn format_font_option(font: &str, manifest_dir: &Path) -> String {
    let candidate = if Path::new(font).is_absolute() {
        Path::new(font).to_path_buf()
    } else {
        manifest_dir.join(font)
    };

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

    if looks_like_path || candidate.is_file() {
        let escaped = escape_filter_value(&candidate.to_string_lossy());
        format!("fontfile='{escaped}'")
    } else {
        let escaped = escape_filter_value(font);
        format!("font='{escaped}'")
    }
}

/// Converts `#RRGGBB` / `#RRGGBBAA` hex strings into FFmpeg's `0xRRGGBB` / `0xRRGGBBAA` format.
fn normalize_ffmpeg_color(color: &str) -> String {
    let trimmed = color.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        format!("0x{hex}")
    } else {
        trimmed.to_string()
    }
}
