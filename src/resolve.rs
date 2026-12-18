use crate::manifest::{
    ClipEntry, FitMode, KenBurnsConfig, KenBurnsOverride, Manifest, TextConfig, TextOverride,
    TextPosition, TransitionConfig, TransitionType, VideoAudioMode,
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
    pub output_path: PathBuf,
    pub project_text: Option<ResolvedText>,
    pub project_audio: Option<ResolvedAudio>,
    pub clips: Vec<ResolvedClip>,
}

/// Resolved background audio track configuration.
#[derive(Debug, Clone)]
pub struct ResolvedAudio {
    pub track: PathBuf,
    pub volume: f32,
    pub fade_out: f32,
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
    pub duration: f32,
    pub trim_start: f32,
    pub fit: FitMode,
    pub ken_burns: KenBurnsConfig,
    pub audio: VideoAudioMode,
    pub text: Option<ResolvedText>,
    pub transition: ResolvedTransition,
}

/// Resolves a validated `Manifest` into a concrete `RenderPlan` with all defaults merged
/// and all `{placeholder}` templates interpolated.
pub fn resolve_render_plan(manifest: &Manifest, manifest_dir: &Path) -> Result<RenderPlan> {
    manifest.validate()?;

    let (width, height) = parse_resolution(&manifest.project.resolution)?;
    let output_path = resolve_path(manifest_dir, &manifest.project.output);

    let enabled_clips: Vec<&ClipEntry> = manifest
        .clips
        .iter()
        .filter(|c| c.enabled != Some(false))
        .collect();

    if enabled_clips.is_empty() {
        bail!("manifest contains 0 enabled clips to render");
    }

    let total = enabled_clips.len();

    let project_text = manifest
        .project
        .text
        .as_ref()
        .and_then(|cfg| resolve_project_text(cfg, &manifest.project.meta, total));

    let project_audio = manifest.project.audio.as_ref().map(|a| ResolvedAudio {
        track: resolve_path(manifest_dir, &a.track),
        volume: a.volume,
        fade_out: a.fade_out,
    });

    let mut clips = Vec::with_capacity(total);
    for (idx, clip) in enabled_clips.into_iter().enumerate() {
        let one_based = idx + 1;
        let src_path = resolve_path(manifest_dir, &clip.src);
        let kind = classify_media(&src_path).unwrap_or(MediaKind::Photo);

        let duration = clip.duration.unwrap_or(match kind {
            MediaKind::Photo => manifest.defaults.photo.duration,
            MediaKind::Video => manifest.defaults.video.duration,
        });

        let trim_start = clip.trim_start.unwrap_or(0.0);
        let fit = clip.fit.unwrap_or(manifest.defaults.fit);
        let ken_burns = merge_ken_burns(&manifest.defaults.photo.ken_burns, clip.ken_burns.as_ref());
        let audio = clip.audio.unwrap_or(manifest.defaults.video.audio);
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

        clips.push(ResolvedClip {
            index: one_based,
            total,
            src_path,
            kind,
            duration,
            trim_start,
            fit,
            ken_burns,
            audio,
            text,
            transition,
        });
    }

    Ok(RenderPlan {
        width,
        height,
        fps: manifest.project.fps,
        output_path,
        project_text,
        project_audio,
        clips,
    })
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
            }
        }
    }
    resolved
}

/// Resolves transition config, clamping duration to `0.0` for hard cuts.
fn merge_transition(base: &TransitionConfig, override_cfg: Option<&TransitionConfig>) -> ResolvedTransition {
    let chosen = override_cfg.unwrap_or(base);
    let duration = match chosen.kind {
        TransitionType::Cut => 0.0,
        TransitionType::Crossfade => chosen.duration.unwrap_or(0.3).max(0.0),
    };
    ResolvedTransition {
        kind: chosen.kind,
        duration,
    }
}

/// Resolves optional project-level persistent text overlay.
fn resolve_project_text(
    cfg: &TextConfig,
    project_meta: &BTreeMap<String, String>,
    total: usize,
) -> Option<ResolvedText> {
    if !cfg.enabled {
        return None;
    }
    let mut vars = project_meta.clone();
    vars.insert("_total".to_string(), total.to_string());
    let content = interpolate_template(&cfg.template, &vars);
    if content.is_empty() {
        return None;
    }
    Some(ResolvedText {
        content,
        position: cfg.position,
        font: cfg.font.clone(),
        font_size: cfg.font_size,
        color: cfg.color.clone(),
        margin: cfg.margin,
    })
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
            }
        }
    }

    if !cfg.enabled {
        return None;
    }

    let content = interpolate_template(&cfg.template, vars);
    if content.is_empty() {
        return None;
    }

    Some(ResolvedText {
        content,
        position: cfg.position,
        font: cfg.font,
        font_size: cfg.font_size,
        color: cfg.color,
        margin: cfg.margin,
    })
}
