use anyhow::{Result, bail};
use schemars::{JsonSchema, schema_for};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Supported manifest schema version.
pub const MANIFEST_VERSION: u32 = 1;

/// Auto-extracted metadata keys permitted with a leading `_` inside `clips[].meta`.
pub const ALLOWED_AUTO_META_KEYS: &[&str] = &[
    "_date_taken",
    "_location",
    "_caption",
    "_camera",
    "_duration",
    "_file_size",
    "_added_on",
];

/// Top-level representation of `clipotle.yaml` (see ADR-0002).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct Manifest {
    pub version: u32,
    pub project: ProjectConfig,
    pub defaults: DefaultsConfig,
    pub clips: Vec<ClipEntry>,
}

/// Output-level settings applied once to the final rendered video.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct ProjectConfig {
    pub output: String,
    pub source_dir: String,
    #[serde(default)]
    pub encoding: EncodingConfig,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meta: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<TextConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soundtrack: Option<ProjectSoundtrackConfig>,
}

/// Video encoding settings grouped under `project.encoding`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct EncodingConfig {
    #[serde(default = "default_resolution")]
    pub resolution: String,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default)]
    pub encoder: VideoEncoder,
    #[serde(default)]
    pub preset: EncoderPreset,
}

impl Default for EncodingConfig {
    fn default() -> Self {
        Self {
            resolution: default_resolution(),
            fps: default_fps(),
            encoder: VideoEncoder::default(),
            preset: EncoderPreset::default(),
        }
    }
}

/// H.264 video encoder selection.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum VideoEncoder {
    /// Automatically prefer hardware encoding (`h264_videotoolbox`) when available, else `libx264` (default).
    #[default]
    Auto,
    /// Portable software encoding via `libx264`.
    X264,
    /// macOS Apple Silicon / hardware encoding via `h264_videotoolbox`.
    Videotoolbox,
}

/// Speed/compression preset for `libx264` (visual quality stays constant at CRF 18).
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum EncoderPreset {
    Fast,
    #[default]
    Medium,
    Slow,
}

impl EncoderPreset {
    /// Returns the FFmpeg `-preset` argument string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Medium => "medium",
            Self::Slow => "slow",
        }
    }
}

/// Policy applied when `project.soundtrack` is shorter than the assembled video.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SoundtrackShortPolicy {
    /// Loop the track with crossfaded seams until the video ends (default).
    #[default]
    Loop,
    /// Play the track once, fade it out at its end, and leave the rest without music.
    FadeOut,
}

/// Optional background soundtrack configuration at the project level.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct ProjectSoundtrackConfig {
    pub track: String,
    #[serde(default = "default_audio_volume")]
    pub volume: f32,
    #[serde(default)]
    pub start_at: f32,
    #[serde(default)]
    pub fade_in: f32,
    #[serde(default = "default_audio_fade_out")]
    pub fade_out: f32,
    #[serde(default)]
    pub on_short: SoundtrackShortPolicy,
    #[serde(default = "default_audio_crossfade")]
    pub crossfade: f32,
}

/// Default settings inherited by every clip and overridable per clip.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct DefaultsConfig {
    pub fit: FitMode,
    pub date_format: String,
    #[serde(default)]
    pub transition: TransitionConfig,
    pub photo: PhotoDefaults,
    pub video: VideoDefaults,
    pub text: TextConfig,
}

/// Canvas fitting strategy for media whose aspect ratio differs from `project.resolution`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum FitMode {
    Crop,
    BlurPillarbox,
    Pad,
}

/// Transition configuration between adjacent clips.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct TransitionConfig {
    #[serde(rename = "type")]
    pub kind: TransitionType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f32>,
}

impl Default for TransitionConfig {
    /// Defaults to hard cuts (`none`) when `defaults.transition` is omitted.
    fn default() -> Self {
        Self {
            kind: TransitionType::None,
            duration: None,
        }
    }
}

/// Transition types supported during Stage 2 assembly.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum TransitionType {
    #[serde(alias = "cut")]
    None,
    #[serde(alias = "fade")]
    Crossfade,
    Fadeblack,
    Fadewhite,
    Dissolve,
    Slideleft,
    Slideright,
    Wipeleft,
    Wiperight,
    Smoothleft,
    Smoothright,
    Zoomin,
}

impl TransitionType {
    /// Returns the FFmpeg `xfade` transition name, or `None` for a hard cut (`none`).
    pub fn xfade_name(self) -> Option<&'static str> {
        match self {
            Self::None => None,
            Self::Crossfade => Some("fade"),
            Self::Fadeblack => Some("fadeblack"),
            Self::Fadewhite => Some("fadewhite"),
            Self::Dissolve => Some("dissolve"),
            Self::Slideleft => Some("slideleft"),
            Self::Slideright => Some("slideright"),
            Self::Wipeleft => Some("wipeleft"),
            Self::Wiperight => Some("wiperight"),
            Self::Smoothleft => Some("smoothleft"),
            Self::Smoothright => Some("smoothright"),
            Self::Zoomin => Some("zoomin"),
        }
    }
}

/// Default settings for photo clips.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct PhotoDefaults {
    pub duration: f32,
    pub ken_burns: KenBurnsConfig,
}

/// Quality preset for Ken Burns `zoompan` rendering.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum KenBurnsQuality {
    /// Faster 2x pre-upscale (can show slight sub-pixel wobble on slow zooms).
    Normal,
    /// Smooth 4x pre-upscale (capped at 8K) with bicubic downscaling.
    #[default]
    High,
}

/// Ken Burns motion effect configuration.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct KenBurnsConfig {
    pub enabled: bool,
    pub zoom: f32,
    pub direction: KenBurnsDirection,
    #[serde(default)]
    pub quality: KenBurnsQuality,
}

/// Direction of the Ken Burns zoom effect.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum KenBurnsDirection {
    Auto,
    In,
    Out,
}

/// Default settings for video clips.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct VideoDefaults {
    pub duration: f32,
    pub audio: VideoAudioMode,
}

/// Handling of original audio tracks on video clips.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum VideoAudioMode {
    None,
    Keep,
    Duck,
    Solo,
}

/// Custom background box styling for `drawtext`.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
pub struct TextBoxConfig {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding: Option<u32>,
}

/// Full text overlay configuration for project-level or clip-level text.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct TextConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub template: String,
    pub position: TextPosition,
    #[serde(default = "default_text_font")]
    pub font: String,
    #[serde(default = "default_text_font_size")]
    pub font_size: u32,
    #[serde(default = "default_text_color")]
    pub color: String,
    #[serde(default = "default_text_margin")]
    pub margin: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boxed: Option<bool>,
    #[serde(default, rename = "box", skip_serializing_if = "Option::is_none")]
    pub box_cfg: Option<TextBoxConfig>,
}

/// 3x3 cardinal grid positions for text overlays.
#[derive(Debug, Clone, Copy, Serialize, JsonSchema, PartialEq, Eq)]
pub enum TextPosition {
    NW,
    N,
    NE,
    W,
    C,
    E,
    SW,
    S,
    SE,
}

impl<'de> Deserialize<'de> for TextPosition {
    /// Accepts cardinal codes case-insensitively as well as `"center"` for `C`.
    fn deserialize<D>(deserializer: D) -> std::result::Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        match raw.trim().to_ascii_uppercase().as_str() {
            "NW" => Ok(Self::NW),
            "N" => Ok(Self::N),
            "NE" => Ok(Self::NE),
            "W" => Ok(Self::W),
            "C" | "CENTER" => Ok(Self::C),
            "E" => Ok(Self::E),
            "SW" => Ok(Self::SW),
            "S" => Ok(Self::S),
            "SE" => Ok(Self::SE),
            _ => Err(serde::de::Error::custom(format!(
                "invalid text position '{raw}': expected one of NW, N, NE, W, C, center, E, SW, S, SE"
            ))),
        }
    }
}

/// Partial override for Ken Burns settings on an individual clip.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct KenBurnsPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zoom: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub direction: Option<KenBurnsDirection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<KenBurnsQuality>,
}

/// Supports either a boolean shorthand (`ken_burns: false`) or a partial config object.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(untagged)]
pub enum KenBurnsOverride {
    Enabled(bool),
    Patch(KenBurnsPatch),
}

/// Partial override for text overlay settings on an individual clip.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct TextPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<TextPosition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub font_size: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boxed: Option<bool>,
    #[serde(default, rename = "box", skip_serializing_if = "Option::is_none")]
    pub box_cfg: Option<TextBoxConfig>,
}

/// Supports `text: false`, `text: "template"`, or a partial config object.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
#[serde(untagged)]
pub enum TextOverride {
    Enabled(bool),
    Template(String),
    Patch(TextPatch),
}

/// Single media entry in `clips`, with optional metadata and per-clip overrides.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct ClipEntry {
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub meta: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fit: Option<FitMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trim_start: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ken_burns: Option<KenBurnsOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<VideoAudioMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<TextOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<TransitionConfig>,
}

impl ClipEntry {
    /// Returns `true` when this clip is marked `skip: true`.
    pub fn is_skipped(&self) -> bool {
        self.skip == Some(true)
    }
}

impl Manifest {
    /// Generates a pretty-printed JSON Schema describing the `clipotle.yaml` manifest format.
    pub fn json_schema_string() -> Result<String> {
        let schema = schema_for!(Manifest);
        Ok(serde_json::to_string_pretty(&schema)?)
    }

    /// Creates a starter manifest with sensible defaults and the given source directory and clips.
    pub fn with_defaults(source_dir: String, clips: Vec<ClipEntry>) -> Self {
        Self {
            version: MANIFEST_VERSION,
            project: ProjectConfig {
                output: "out/video.mp4".to_string(),
                source_dir,
                encoding: EncodingConfig::default(),
                meta: BTreeMap::new(),
                text: None,
                soundtrack: None,
            },
            defaults: DefaultsConfig {
                fit: FitMode::BlurPillarbox,
                date_format: "%Y-%m-%d".to_string(),
                transition: TransitionConfig {
                    kind: TransitionType::Crossfade,
                    duration: Some(0.3),
                },
                photo: PhotoDefaults {
                    duration: 2.5,
                    ken_burns: KenBurnsConfig {
                        enabled: true,
                        zoom: 1.08,
                        direction: KenBurnsDirection::Auto,
                        quality: KenBurnsQuality::High,
                    },
                },
                video: VideoDefaults {
                    duration: 2.0,
                    audio: VideoAudioMode::None,
                },
                text: TextConfig {
                    enabled: true,
                    template: "{_date_taken}\n{_caption}".to_string(),
                    position: TextPosition::SE,
                    font: default_text_font(),
                    font_size: 36,
                    color: "#FFFFFF".to_string(),
                    margin: 40,
                    boxed: None,
                    box_cfg: None,
                },
            },
            clips,
        }
    }

    /// Validates semantic constraints across the manifest, including `_`-prefixed meta rules.
    pub fn validate(&self) -> Result<()> {
        if self.version != MANIFEST_VERSION {
            bail!(
                "unsupported manifest version {}: expected {}",
                self.version,
                MANIFEST_VERSION
            );
        }

        if self.project.source_dir.trim().is_empty() {
            bail!("project.source_dir must not be empty");
        }

        validate_resolution(&self.project.encoding.resolution)?;

        if self.project.encoding.fps == 0 {
            bail!("project.encoding.fps must be greater than 0");
        }

        if self.defaults.photo.duration <= 0.0 {
            bail!("defaults.photo.duration must be greater than 0");
        }

        if self.defaults.video.duration <= 0.0 {
            bail!("defaults.video.duration must be greater than 0");
        }

        if let Some(proj_text) = &self.project.text
            && proj_text.boxed.is_some()
            && proj_text.box_cfg.is_some()
        {
            bail!("project.text cannot specify both 'boxed' and 'box'");
        }

        if self.defaults.text.boxed.is_some() && self.defaults.text.box_cfg.is_some() {
            bail!("defaults.text cannot specify both 'boxed' and 'box'");
        }

        if let Some(st) = &self.project.soundtrack {
            if st.track.trim().is_empty() {
                bail!("project.soundtrack.track must not be empty");
            }
            if !st.volume.is_finite() || !(0.0..=2.0).contains(&st.volume) {
                bail!("project.soundtrack.volume must be between 0.0 and 2.0");
            }
            if !st.start_at.is_finite() || st.start_at < 0.0 {
                bail!("project.soundtrack.start_at must be >= 0");
            }
            if !st.fade_in.is_finite() || st.fade_in < 0.0 {
                bail!("project.soundtrack.fade_in must be >= 0");
            }
            if !st.fade_out.is_finite() || st.fade_out < 0.0 {
                bail!("project.soundtrack.fade_out must be >= 0");
            }
            if !st.crossfade.is_finite() || st.crossfade < 0.0 {
                bail!("project.soundtrack.crossfade must be >= 0");
            }
        }

        // `project.meta` is strictly for user-defined variables; leading `_` is forbidden.
        for key in self.project.meta.keys() {
            if key.starts_with('_') {
                bail!(
                    "invalid key '{key}' in project.meta: keys starting with '_' are reserved for clipotle"
                );
            }
        }

        // In `clips[].meta`, only known auto-extracted metadata keys may start with `_`.
        for (idx, clip) in self.clips.iter().enumerate() {
            if clip.file.trim().is_empty() {
                bail!("clips[{idx}].file must not be empty");
            }
            if let Some(duration) = clip.duration
                && duration <= 0.0
            {
                bail!("clips[{idx}].duration must be greater than 0");
            }
            if let Some(trim_start) = clip.trim_start
                && trim_start < 0.0
            {
                bail!("clips[{idx}].trim_start must be >= 0");
            }
            if let Some(TextOverride::Patch(patch)) = &clip.text
                && patch.boxed.is_some()
                && patch.box_cfg.is_some()
            {
                bail!("clips[{idx}].text ({}) cannot specify both 'boxed' and 'box'", clip.file);
            }
            for key in clip.meta.keys() {
                if key.starts_with('_') && !ALLOWED_AUTO_META_KEYS.contains(&key.as_str()) {
                    bail!(
                        "invalid key '{key}' in clips[{idx}].meta ({}): keys starting with '_' are reserved for clipotle (allowed auto-extracted keys: {})",
                        clip.file,
                        ALLOWED_AUTO_META_KEYS.join(", ")
                    );
                }
            }
        }

        Ok(())
    }
}

/// Validates that a resolution string has the form `<width>x<height>` with positive integers.
fn validate_resolution(res: &str) -> Result<()> {
    let parts: Vec<&str> = res.split('x').collect();
    if parts.len() != 2 {
        bail!("invalid project.resolution '{res}': expected '<width>x<height>' (e.g. 1920x1080)");
    }
    let width: u32 = parts[0].parse().map_err(|_| {
        anyhow::anyhow!("invalid width in project.resolution '{res}': expected positive integer")
    })?;
    let height: u32 = parts[1].parse().map_err(|_| {
        anyhow::anyhow!("invalid height in project.resolution '{res}': expected positive integer")
    })?;
    if width == 0 || height == 0 {
        bail!("project.resolution dimensions must be greater than 0 (got '{res}')");
    }
    Ok(())
}

fn default_resolution() -> String {
    "1920x1080".to_string()
}

fn default_fps() -> u32 {
    30
}

fn default_true() -> bool {
    true
}

/// Returns a platform-native default sans-serif font family available out of the box.
pub fn default_text_font() -> String {
    #[cfg(target_os = "macos")]
    {
        "Helvetica".to_string()
    }
    #[cfg(target_os = "windows")]
    {
        "Arial".to_string()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        "Liberation Sans".to_string()
    }
}

fn default_text_font_size() -> u32 {
    26
}

fn default_text_color() -> String {
    "#FFFFFF".to_string()
}

fn default_text_margin() -> u32 {
    40
}

fn default_audio_volume() -> f32 {
    0.35
}

fn default_audio_fade_out() -> f32 {
    2.0
}

fn default_audio_crossfade() -> f32 {
    2.0
}
