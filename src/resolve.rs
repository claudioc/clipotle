use crate::manifest::{
    ClipEntry, EncoderPreset, FitMode, KenBurnsConfig, KenBurnsOverride, Manifest,
    SoundtrackShortPolicy, TextConfig, TextOverride, TextPosition, TransitionConfig,
    TransitionType, VideoAudioMode, VideoEncoder,
};
use crate::media::{MediaKind, classify_media};
use anyhow::{Result, bail};
use chrono::NaiveDate;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Fully resolved rendering plan derived from a validated `Manifest`.
#[derive(Debug, Clone)]
pub struct RenderPlan {
    pub width: u32,
    pub height: u32,
    pub fps: u32,
    pub encoder: VideoEncoder,
    pub preset: EncoderPreset,
    pub output_path: PathBuf,
    pub project_text: Option<ResolvedText>,
    pub project_soundtrack: Option<ResolvedSoundtrack>,
    pub clips: Vec<ResolvedClip>,
}

/// Resolved background soundtrack configuration.
#[derive(Debug, Clone)]
pub struct ResolvedSoundtrack {
    pub track: PathBuf,
    pub volume: f32,
    pub start_at: f32,
    pub fade_in: f32,
    pub fade_out: f32,
    pub on_short: SoundtrackShortPolicy,
    pub crossfade: f32,
}

/// Timeline `[start, end]` window (in seconds) during which a `solo` clip silences the soundtrack.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SoloWindow {
    pub start: f32,
    pub end: f32,
}

/// Computes the default box padding as one third of `font_size` (minimum 1 px).
fn default_box_padding(font_size: u32) -> u32 {
    (font_size / 3).max(1)
}

/// Resolved background box behind a text overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTextBox {
    pub color: String,
    pub padding: u32,
}

/// Resolved text overlay ready to pass to FFmpeg `drawtext`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedText {
    pub content: String,
    pub position: TextPosition,
    pub font: String,
    pub font_size: u32,
    pub color: String,
    pub margin: u32,
    pub text_box: Option<ResolvedTextBox>,
}

/// Resolved transition applied after a clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedTransition {
    pub kind: TransitionType,
    pub duration: f32,
}

/// Fully resolved per-clip configuration after deep-merging `defaults` and overrides.
#[derive(Debug, Clone)]
pub struct ResolvedClip {
    pub index: usize,
    pub total: usize,
    pub src_path: PathBuf,
    pub kind: MediaKind,
    /// Clean visible duration requested by the user.
    pub duration: f32,
    /// Actual Stage 1 segment duration including incoming/outgoing `xfade` transition handles.
    pub segment_duration: f32,
    pub trim_start: f32,
    pub fit: FitMode,
    pub ken_burns: KenBurnsConfig,
    pub audio: VideoAudioMode,
    pub text: Option<ResolvedText>,
    /// Per-clip resolved `project.text` when `project.text.template` references clip-scoped placeholders.
    pub project_text: Option<ResolvedText>,
    pub transition: ResolvedTransition,
}

/// Resolves a validated `Manifest` into a concrete `RenderPlan` with all defaults merged
/// and all `{placeholder}` templates interpolated.
pub fn resolve_render_plan(manifest: &Manifest, manifest_dir: &Path) -> Result<RenderPlan> {
    manifest.validate()?;

    let (width, height) = parse_resolution(&manifest.project.encoding.resolution)?;
    let source_dir = resolve_path(manifest_dir, &manifest.project.source_dir);
    let output_path = resolve_path(manifest_dir, &manifest.project.output);

    let active_clips: Vec<&ClipEntry> = manifest
        .clips
        .iter()
        .filter(|c| !c.is_skipped())
        .collect();

    if active_clips.is_empty() {
        bail!("manifest contains 0 active clips to render");
    }

    let total = active_clips.len();

    let project_text_is_per_clip = manifest
        .project
        .text
        .as_ref()
        .is_some_and(|cfg| cfg.enabled && template_uses_clip_vars(&cfg.template, &manifest.project.meta));

    let project_text = if project_text_is_per_clip {
        None
    } else {
        manifest
            .project
            .text
            .as_ref()
            .and_then(|cfg| resolve_project_text(cfg, &manifest.project.meta, total))
    };

    let project_soundtrack = manifest.project.soundtrack.as_ref().map(|s| ResolvedSoundtrack {
        track: resolve_path(manifest_dir, &s.track),
        volume: s.volume,
        start_at: s.start_at,
        fade_in: s.fade_in,
        fade_out: s.fade_out,
        on_short: s.on_short,
        crossfade: s.crossfade,
    });

    let mut clips = Vec::with_capacity(total);
    for (idx, clip) in active_clips.into_iter().enumerate() {
        let one_based = idx + 1;
        let src_path = resolve_path(&source_dir, &clip.file);
        let kind = classify_media(&src_path).unwrap_or(MediaKind::Photo);

        let duration = clip.duration.unwrap_or(match kind {
            MediaKind::Photo => manifest.defaults.photo.duration,
            MediaKind::Video => manifest.defaults.video.duration,
        });

        let trim_start = clip.trim_start.unwrap_or(0.0);
        let fit = clip.fit.unwrap_or(manifest.defaults.fit);
        let ken_burns = merge_ken_burns(&manifest.defaults.photo.ken_burns, clip.ken_burns.as_ref());
        let audio = match kind {
            MediaKind::Video => clip.audio.unwrap_or(manifest.defaults.video.audio),
            MediaKind::Photo => VideoAudioMode::None,
        };
        let transition = merge_transition(&manifest.defaults.transition, clip.transition.as_ref());

        let vars = build_clip_variables(
            manifest,
            clip,
            &src_path,
            kind,
            one_based,
            total,
        );
        let text = resolve_clip_text(&manifest.defaults.text, clip.text.as_ref(), &vars);
        let clip_project_text = if project_text_is_per_clip {
            manifest
                .project
                .text
                .as_ref()
                .and_then(|cfg| interpolate_text_config(cfg, &vars))
        } else {
            None
        };

        clips.push(ResolvedClip {
            index: one_based,
            total,
            src_path,
            kind,
            duration,
            segment_duration: duration,
            trim_start,
            fit,
            ken_burns,
            audio,
            text,
            project_text: clip_project_text,
            transition,
        });
    }

    // Add incoming/outgoing xfade transition handles so every clip retains its full clean `duration`.
    for i in 0..clips.len() {
        let incoming = if i > 0 && clips[i - 1].transition.kind.xfade_name().is_some() {
            clips[i - 1].transition.duration
        } else {
            0.0
        };
        let outgoing = if i + 1 < clips.len() && clips[i].transition.kind.xfade_name().is_some() {
            clips[i].transition.duration
        } else {
            0.0
        };
        clips[i].segment_duration = clips[i].duration + incoming + outgoing;
    }

    Ok(RenderPlan {
        width,
        height,
        fps: manifest.project.encoding.fps,
        encoder: manifest.project.encoding.encoder,
        preset: manifest.project.encoding.preset,
        output_path,
        project_text,
        project_soundtrack,
        clips,
    })
}

/// Computes the assembled timeline duration (in seconds) and merged `[start, end]` windows
/// for `audio: solo` video clips.
pub fn compute_timeline_and_solo_windows(plan: &RenderPlan) -> (f32, Vec<SoloWindow>) {
    let mut cursor = 0.0_f32;
    let mut raw_windows: Vec<SoloWindow> = Vec::new();
    let count = plan.clips.len();

    for (i, clip) in plan.clips.iter().enumerate() {
        let body_start = cursor;
        let body_end = body_start + clip.duration;
        if clip.kind == MediaKind::Video && clip.audio == VideoAudioMode::Solo {
            raw_windows.push(SoloWindow {
                start: body_start,
                end: body_end,
            });
        }

        let outgoing_trans = if i + 1 < count
            && clip.transition.kind.xfade_name().is_some()
            && clip.transition.duration > 0.0
        {
            clip.transition.duration
        } else {
            0.0
        };
        cursor = body_end + outgoing_trans;
    }

    let mut merged: Vec<SoloWindow> = Vec::with_capacity(raw_windows.len());
    for win in raw_windows {
        if let Some(prev) = merged.last_mut()
            && win.start <= prev.end + 0.05
        {
            prev.end = prev.end.max(win.end);
        } else {
            merged.push(win);
        }
    }

    (cursor, merged)
}

/// Derives the preview output path by inserting `.preview` before the file extension
/// (for example `out/video.mp4` -> `out/video.preview.mp4`).
pub fn preview_output_path(output: &Path) -> PathBuf {
    let parent = output.parent();
    let stem = output
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("video");
    let ext = output.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
    let file_name = format!("{stem}.preview.{ext}");
    match parent {
        Some(dir) if !dir.as_os_str().is_empty() => dir.join(file_name),
        _ => PathBuf::from(file_name),
    }
}

/// Interpolates `{placeholder}` tokens using `vars`, stripping lines whose placeholders
/// all resolved to empty strings so missing metadata never leaves blank lines.
pub fn interpolate_template(template: &str, vars: &BTreeMap<String, String>) -> String {
    let mut rendered_lines = Vec::new();

    for line in template.lines() {
        let mut out = String::with_capacity(line.len());
        let mut had_placeholder = false;
        let mut chars = line.chars().peekable();

        while let Some(ch) = chars.next() {
            if ch == '{' {
                let mut key = String::new();
                let mut closed = false;
                for inner in chars.by_ref() {
                    if inner == '}' {
                        closed = true;
                        break;
                    }
                    key.push(inner);
                }
                if closed && !key.is_empty() {
                    had_placeholder = true;
                    if let Some(val) = vars.get(key.trim()) {
                        out.push_str(val);
                    }
                } else {
                    out.push('{');
                    out.push_str(&key);
                }
            } else {
                out.push(ch);
            }
        }

        // Drop lines that only contained empty/missing placeholders.
        if had_placeholder && out.trim().is_empty() {
            continue;
        }
        rendered_lines.push(out);
    }

    rendered_lines.join("\n").trim().to_string()
}

/// Parses `<width>x<height>` into numeric dimensions.
fn parse_resolution(res: &str) -> Result<(u32, u32)> {
    let parts: Vec<&str> = res.split('x').collect();
    if parts.len() != 2 {
        bail!("invalid resolution '{res}'");
    }
    let width: u32 = parts[0].parse()?;
    let height: u32 = parts[1].parse()?;
    Ok((width, height))
}

/// Resolves a manifest-relative path against `base_dir`.
fn resolve_path(base_dir: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

/// Builds the full placeholder variable map for a clip following ADR-0002 precedence:
/// built-in `_` placeholders -> `project.meta` -> `clips[].meta` (with `date_format` applied).
fn build_clip_variables(
    manifest: &Manifest,
    clip: &ClipEntry,
    src_path: &Path,
    kind: MediaKind,
    index: usize,
    total: usize,
) -> BTreeMap<String, String> {
    let mut vars = BTreeMap::new();

    // Built-in `_` placeholders.
    vars.insert("_index".to_string(), index.to_string());
    vars.insert("_total".to_string(), total.to_string());
    if let Some(name) = src_path.file_name().and_then(|n| n.to_str()) {
        vars.insert("_filename".to_string(), name.to_string());
    }
    if let Some(stem) = src_path.file_stem().and_then(|s| s.to_str()) {
        vars.insert("_stem".to_string(), stem.to_string());
    }
    vars.insert(
        "_type".to_string(),
        match kind {
            MediaKind::Photo => "photo",
            MediaKind::Video => "video",
        }
        .to_string(),
    );

    // Project-level user variables.
    for (k, v) in &manifest.project.meta {
        vars.insert(k.clone(), v.clone());
    }

    // Clip-level metadata and user variables (overrides project.meta).
    for (k, v) in &clip.meta {
        let formatted = if k == "_date_taken" {
            format_date_value(v, &manifest.defaults.date_format)
        } else {
            v.clone()
        };
        vars.insert(k.clone(), formatted);
    }

    vars
}

/// Formats an ISO `YYYY-MM-DD` date string using `date_format`; returns the original string
/// unchanged if it does not match `YYYY-MM-DD`.
fn format_date_value(raw: &str, date_format: &str) -> String {
    match NaiveDate::parse_from_str(raw.trim(), "%Y-%m-%d") {
        Ok(date) => date.format(date_format).to_string(),
        Err(_) => raw.to_string(),
    }
}

/// Deep-merges per-clip Ken Burns override onto `defaults.photo.ken_burns`.
fn merge_ken_burns(base: &KenBurnsConfig, override_cfg: Option<&KenBurnsOverride>) -> KenBurnsConfig {
    let mut resolved = base.clone();
    if let Some(ov) = override_cfg {
        match ov {
            KenBurnsOverride::Enabled(flag) => resolved.enabled = *flag,
            KenBurnsOverride::Patch(patch) => {
                if let Some(enabled) = patch.enabled {
                    resolved.enabled = enabled;
                }
                if let Some(zoom) = patch.zoom {
                    resolved.zoom = zoom;
                }
                if let Some(direction) = patch.direction {
                    resolved.direction = direction;
                }
                if let Some(quality) = patch.quality {
                    resolved.quality = quality;
                }
            }
        }
    }
    resolved
}

/// Resolves transition config, clamping duration to `0.0` for hard cuts (`none`).
fn merge_transition(base: &TransitionConfig, override_cfg: Option<&TransitionConfig>) -> ResolvedTransition {
    let chosen = override_cfg.unwrap_or(base);
    let duration = match chosen.kind {
        TransitionType::None => 0.0,
        _ => chosen.duration.unwrap_or(0.3).max(0.0),
    };
    ResolvedTransition {
        kind: chosen.kind,
        duration,
    }
}

/// Returns `true` if `template` contains any `{placeholder}` that is not available at
/// project scope (`_total` or keys in `project_meta`), meaning it must be resolved per clip.
fn template_uses_clip_vars(template: &str, project_meta: &BTreeMap<String, String>) -> bool {
    let mut chars = template.chars();
    while let Some(ch) = chars.next() {
        if ch == '{' {
            let mut key = String::new();
            let mut closed = false;
            for inner in chars.by_ref() {
                if inner == '}' {
                    closed = true;
                    break;
                }
                key.push(inner);
            }
            let trimmed = key.trim();
            if closed && !trimmed.is_empty() && trimmed != "_total" && !project_meta.contains_key(trimmed) {
                return true;
            }
        }
    }
    false
}

/// Computes the RGB negative of a foreground color with ~50% opacity (`0x80` alpha)
/// so `boxed: true` always produces a contrasting backdrop automatically.
pub fn invert_color_with_alpha(fg: &str) -> String {
    let trimmed = fg.trim();
    if trimmed.eq_ignore_ascii_case("white") {
        return "#00000080".to_string();
    }
    if trimmed.eq_ignore_ascii_case("black") {
        return "#FFFFFF80".to_string();
    }

    let hex = trimmed
        .strip_prefix('#')
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"));

    if let Some(h) = hex {
        let rgb = if h.len() == 3 {
            let mut bytes = [0u8; 3];
            let ok = h.chars().enumerate().all(|(i, c)| {
                if let Some(d) = c.to_digit(16) {
                    bytes[i] = (d as u8) * 17;
                    true
                } else {
                    false
                }
            });
            ok.then_some(bytes)
        } else if h.len() == 6 || h.len() == 8 {
            let r = u8::from_str_radix(&h[0..2], 16).ok();
            let g = u8::from_str_radix(&h[2..4], 16).ok();
            let b = u8::from_str_radix(&h[4..6], 16).ok();
            match (r, g, b) {
                (Some(r), Some(g), Some(b)) => Some([r, g, b]),
                _ => None,
            }
        } else {
            None
        };

        if let Some([r, g, b]) = rgb {
            return format!("#{:02X}{:02X}{:02X}80", 255 - r, 255 - g, 255 - b);
        }
    }

    "#00000080".to_string()
}

/// Resolves `boxed` / `box` settings on a `TextConfig` into an optional `ResolvedTextBox`.
fn resolve_text_box(cfg: &TextConfig) -> Option<ResolvedTextBox> {
    let fallback_padding = default_box_padding(cfg.font_size);
    if let Some(box_cfg) = &cfg.box_cfg {
        return Some(ResolvedTextBox {
            color: box_cfg
                .color
                .clone()
                .unwrap_or_else(|| invert_color_with_alpha(&cfg.color)),
            padding: box_cfg.padding.unwrap_or(fallback_padding),
        });
    }
    if cfg.boxed == Some(true) {
        return Some(ResolvedTextBox {
            color: invert_color_with_alpha(&cfg.color),
            padding: fallback_padding,
        });
    }
    None
}

/// Interpolates a `TextConfig` against `vars`, returning `None` if disabled or empty.
fn interpolate_text_config(cfg: &TextConfig, vars: &BTreeMap<String, String>) -> Option<ResolvedText> {
    if !cfg.enabled {
        return None;
    }
    let content = interpolate_template(&cfg.template, vars);
    if content.is_empty() {
        return None;
    }
    let text_box = resolve_text_box(cfg);
    Some(ResolvedText {
        content,
        position: cfg.position,
        font: cfg.font.clone(),
        font_size: cfg.font_size,
        color: cfg.color.clone(),
        margin: cfg.margin,
        text_box,
    })
}

/// Resolves optional project-level persistent text overlay.
fn resolve_project_text(
    cfg: &TextConfig,
    project_meta: &BTreeMap<String, String>,
    total: usize,
) -> Option<ResolvedText> {
    let mut vars = project_meta.clone();
    vars.insert("_total".to_string(), total.to_string());
    interpolate_text_config(cfg, &vars)
}

/// Deep-merges per-clip text override onto `defaults.text` and interpolates placeholders.
fn resolve_clip_text(
    base: &TextConfig,
    override_cfg: Option<&TextOverride>,
    vars: &BTreeMap<String, String>,
) -> Option<ResolvedText> {
    let mut cfg = base.clone();
    if let Some(ov) = override_cfg {
        match ov {
            TextOverride::Enabled(flag) => cfg.enabled = *flag,
            TextOverride::Template(tpl) => {
                cfg.enabled = true;
                cfg.template = tpl.clone();
            }
            TextOverride::Patch(patch) => {
                if let Some(enabled) = patch.enabled {
                    cfg.enabled = enabled;
                }
                if let Some(tpl) = &patch.template {
                    cfg.template = tpl.clone();
                }
                if let Some(pos) = patch.position {
                    cfg.position = pos;
                }
                if let Some(font) = &patch.font {
                    cfg.font = font.clone();
                }
                if let Some(size) = patch.font_size {
                    cfg.font_size = size;
                }
                if let Some(color) = &patch.color {
                    cfg.color = color.clone();
                }
                if let Some(margin) = patch.margin {
                    cfg.margin = margin;
                }
                if let Some(boxed) = patch.boxed {
                    cfg.boxed = Some(boxed);
                    cfg.box_cfg = None;
                } else if let Some(box_cfg) = &patch.box_cfg {
                    cfg.boxed = None;
                    cfg.box_cfg = Some(box_cfg.clone());
                }
            }
        }
    }

    interpolate_text_config(&cfg, vars)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_clip(index: usize, kind: MediaKind, duration: f32, audio: VideoAudioMode, trans_dur: f32) -> ResolvedClip {
        ResolvedClip {
            index,
            total: 3,
            src_path: PathBuf::from(format!("clip_{index}.mov")),
            kind,
            duration,
            segment_duration: duration,
            trim_start: 0.0,
            fit: FitMode::Crop,
            ken_burns: KenBurnsConfig {
                enabled: false,
                zoom: 1.0,
                direction: crate::manifest::KenBurnsDirection::Auto,
                quality: crate::manifest::KenBurnsQuality::High,
            },
            audio,
            text: None,
            project_text: None,
            transition: ResolvedTransition {
                kind: if trans_dur > 0.0 {
                    TransitionType::Crossfade
                } else {
                    TransitionType::None
                },
                duration: trans_dur,
            },
        }
    }

    fn test_plan(clips: Vec<ResolvedClip>) -> RenderPlan {
        RenderPlan {
            width: 1920,
            height: 1080,
            fps: 30,
            encoder: VideoEncoder::Auto,
            preset: EncoderPreset::Medium,
            output_path: PathBuf::from("out.mp4"),
            project_text: None,
            project_soundtrack: None,
            clips,
        }
    }

    #[test]
    fn solo_window_middle_clip_without_transitions() {
        let plan = test_plan(vec![
            test_clip(1, MediaKind::Video, 2.0, VideoAudioMode::None, 0.0),
            test_clip(2, MediaKind::Video, 3.0, VideoAudioMode::Solo, 0.0),
            test_clip(3, MediaKind::Video, 2.5, VideoAudioMode::None, 0.0),
        ]);
        let (total, windows) = compute_timeline_and_solo_windows(&plan);
        assert!((total - 7.5).abs() < 1e-4);
        assert_eq!(windows.len(), 1);
        assert!((windows[0].start - 2.0).abs() < 1e-4);
        assert!((windows[0].end - 5.0).abs() < 1e-4);
    }

    #[test]
    fn solo_windows_merge_adjacent_clips_and_shift_with_transitions() {
        let plan = test_plan(vec![
            test_clip(1, MediaKind::Video, 2.0, VideoAudioMode::None, 0.5),
            test_clip(2, MediaKind::Video, 2.0, VideoAudioMode::Solo, 0.0),
            test_clip(3, MediaKind::Video, 1.5, VideoAudioMode::Solo, 0.4),
            test_clip(4, MediaKind::Video, 2.0, VideoAudioMode::None, 0.0),
        ]);
        let (total, windows) = compute_timeline_and_solo_windows(&plan);
        assert!((total - 8.4).abs() < 1e-4);
        assert_eq!(windows.len(), 1);
        assert!((windows[0].start - 2.5).abs() < 1e-4);
        assert!((windows[0].end - 6.0).abs() < 1e-4);
    }
}
