pub mod cache;
pub mod drawtext;
pub mod progress;
pub mod stage1;

use crate::cli::RenderArgs;
use crate::manifest::{
    EncoderPreset, Manifest, SoundtrackShortPolicy, VideoAudioMode, VideoEncoder,
};
use crate::media::probe_media_duration;
use crate::render::cache::cache_dir_for_manifest;
use crate::render::drawtext::{build_drawtext_filter, build_preview_badge_filter};
use crate::render::progress::ProgressBar;
use crate::render::stage1::render_real_segment;
use crate::resolve::{
    RenderPlan, ResolvedClip, ResolvedSoundtrack, SoloWindow,
    compute_timeline_and_solo_windows, preview_output_path, resolve_render_plan,
};
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use std::env;
use std::fs;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// Concrete H.264 encoder chosen for a render run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedEncoder {
    X264(EncoderPreset),
    Videotoolbox,
}

impl ResolvedEncoder {
    /// Returns the FFmpeg video codec arguments for either `--preview` or full rendering.
    pub fn ffmpeg_args(self, preview: bool) -> Vec<&'static str> {
        if preview {
            return vec![
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "28",
                "-pix_fmt",
                "yuv420p",
            ];
        }
        match self {
            Self::X264(preset) => vec![
                "-c:v",
                "libx264",
                "-preset",
                preset.as_str(),
                "-crf",
                "18",
                "-pix_fmt",
                "yuv420p",
            ],
            Self::Videotoolbox => vec![
                "-c:v",
                "h264_videotoolbox",
                "-q:v",
                "70",
                "-pix_fmt",
                "yuv420p",
            ],
        }
    }

    /// Returns a human-readable label for progress logs.
    pub fn display_name(self) -> String {
        match self {
            Self::X264(preset) => format!("libx264/{}", preset.as_str()),
            Self::Videotoolbox => "h264_videotoolbox".to_string(),
        }
    }

    /// Returns a stable cache key tag representing this encoder configuration.
    pub fn cache_tag(self) -> String {
        match self {
            Self::X264(preset) => format!("enc:x264:{}", preset.as_str()),
            Self::Videotoolbox => "enc:videotoolbox:q70".to_string(),
        }
    }
}

/// Resolves the requested `VideoEncoder` + `EncoderPreset` into a concrete `ResolvedEncoder`.
/// In `Auto` mode, probes whether `h264_videotoolbox` can actually open a hardware session
/// and falls back to `libx264` if unavailable.
pub fn resolve_video_encoder(
    requested: VideoEncoder,
    preset: EncoderPreset,
) -> Result<ResolvedEncoder> {
    match requested {
        VideoEncoder::X264 => Ok(ResolvedEncoder::X264(preset)),
        VideoEncoder::Videotoolbox => {
            if probe_videotoolbox_usable() {
                Ok(ResolvedEncoder::Videotoolbox)
            } else {
                bail!(
                    "encoder 'videotoolbox' (h264_videotoolbox) is not available or could not open a hardware session on this system"
                );
            }
        }
        VideoEncoder::Auto => {
            if probe_videotoolbox_usable() {
                Ok(ResolvedEncoder::Videotoolbox)
            } else {
                Ok(ResolvedEncoder::X264(preset))
            }
        }
    }
}

/// Runs a tiny 1-frame null encode to verify that `h264_videotoolbox` is both compiled in
/// and able to open a hardware compression session at runtime.
fn probe_videotoolbox_usable() -> bool {
    Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "color=c=black:s=64x64:r=24:d=0.05",
            "-frames:v",
            "1",
            "-c:v",
            "h264_videotoolbox",
            "-q:v",
            "70",
            "-pix_fmt",
            "yuv420p",
            "-f",
            "null",
            "-",
        ])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Alternating dark background colors used in `--preview` mode so cuts and crossfades stand out.
const PREVIEW_PALETTE: &[&str] = &[
    "0x1e293b", "0x27272a", "0x1e1b4b", "0x14262b", "0x2d1f2f", "0x1f2937",
];

/// RAII temporary working directory cleaned up automatically when dropped.
struct TempWorkDir {
    path: PathBuf,
}

impl TempWorkDir {
    /// Creates a unique directory inside the system temp directory.
    fn new(prefix: &str) -> Result<Self> {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = env::temp_dir().join(format!("{prefix}-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&path).with_context(|| {
            format!("failed to create temporary work dir '{}'", path.display())
        })?;
        Ok(Self { path })
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempWorkDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Executes `clipotle render`: runs Stage 1 (either `--preview` placeholders or cached
/// real photo/video rendering) in parallel, followed by Stage 2 assembly.
pub fn run_render(args: &RenderArgs) -> Result<()> {
    if !args.manifest.exists() {
        bail!("manifest '{}' does not exist", args.manifest.display());
    }
    let raw = fs::read_to_string(&args.manifest)
        .with_context(|| format!("failed to read manifest '{}'", args.manifest.display()))?;
    let manifest: Manifest = serde_yml::from_str(&raw)
        .with_context(|| format!("failed to parse YAML in '{}'", args.manifest.display()))?;

    let manifest_dir = resolve_manifest_dir(&args.manifest)?;
    let plan = resolve_render_plan(&manifest, &manifest_dir)?;
    let target_output = if args.preview {
        preview_output_path(&plan.output_path)
    } else {
        plan.output_path.clone()
    };

    if !args.preview && target_output.exists() && !args.force {
        bail!(
            "output video '{}' already exists; pass --force to overwrite",
            target_output.display()
        );
    }

    if let Some(parent) = target_output.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).with_context(|| {
            format!(
                "failed to create output directory '{}'",
                parent.display()
            )
        })?;
    }

    let total_cpus = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4);
    let jobs = args
        .jobs
        .map(|j| j.get())
        .unwrap_or_else(|| total_cpus.min(4))
        .max(1);
    let ffmpeg_threads = (total_cpus / jobs).max(1);

    let encoder = if args.preview {
        ResolvedEncoder::X264(plan.preset)
    } else {
        resolve_video_encoder(plan.encoder, plan.preset)?
    };

    let work_dir = TempWorkDir::new(if args.preview {
        "clipotle-preview"
    } else {
        "clipotle-render"
    })?;
    let has_crossfades = plan
        .clips
        .iter()
        .take(plan.clips.len().saturating_sub(1))
        .any(|c| c.transition.kind.xfade_name().is_some() && c.transition.duration > 0.0);

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .build()
        .context("failed to build worker thread pool")?;

    // Bake `project.text` into Stage 1 only when hard cuts are used (so Stage 2 stays stream-copy).
    let bake_project_text_in_stage1 = !has_crossfades;

    let segments: Vec<PathBuf> = if args.preview {
        println!(
            "Stage 1 (preview): rendering {} placeholder clip(s) with {} worker(s)...",
            plan.clips.len(),
            jobs
        );
        let bar = ProgressBar::new("Stage 1 (preview)", plan.clips.len());
        let res = pool.install(|| {
            plan.clips
                .par_iter()
                .map(|clip| {
                    let seg = render_preview_segment(
                        &plan,
                        clip,
                        &manifest.defaults.text.font,
                        &manifest_dir,
                        work_dir.path(),
                        ffmpeg_threads,
                        bake_project_text_in_stage1,
                    )?;
                    bar.inc(false);
                    Ok(seg)
                })
                .collect::<Result<Vec<PathBuf>>>()
        });
        bar.finish();
        res?
    } else {
        let cache_dir = cache_dir_for_manifest(&manifest_dir);
        fs::create_dir_all(&cache_dir).with_context(|| {
            format!(
                "failed to create cache directory '{}'",
                cache_dir.display()
            )
        })?;

        println!(
            "Stage 1: rendering {} clip(s) with {} worker(s) (encoder: {}, cache: {})...",
            plan.clips.len(),
            jobs,
            encoder.display_name(),
            if args.no_cache { "disabled" } else { "enabled" }
        );

        let bar = ProgressBar::new("Stage 1", plan.clips.len());
        let outcomes = pool.install(|| {
            plan.clips
                .par_iter()
                .map(|clip| {
                    let outcome = render_real_segment(
                        &plan,
                        clip,
                        encoder,
                        &manifest_dir,
                        &cache_dir,
                        work_dir.path(),
                        ffmpeg_threads,
                        bake_project_text_in_stage1,
                        args.no_cache,
                    )?;
                    bar.inc(outcome.cache_hit);
                    Ok(outcome)
                })
                .collect::<Result<Vec<_>>>()
        });
        bar.finish();
        let outcomes = outcomes?;

        let cache_hits = outcomes.iter().filter(|o| o.cache_hit).count();
        let rendered = outcomes.len() - cache_hits;
        println!(
            "Stage 1 complete: {rendered} rendered, {cache_hits} reused from cache."
        );
        outcomes.into_iter().map(|o| o.path).collect()
    };

    println!(
        "Stage 2 (assembly): joining {} segment(s) ({})...",
        segments.len(),
        if has_crossfades {
            "crossfades"
        } else {
            "hard cuts"
        }
    );

    assemble_stage2(
        &plan,
        &segments,
        has_crossfades,
        args.preview,
        encoder,
        &manifest_dir,
        work_dir.path(),
        &target_output,
        jobs,
        ffmpeg_threads,
    )?;

    if args.preview {
        println!("Preview written to {}", target_output.display());
    } else {
        println!("Video written to {}", target_output.display());
    }

    if args.open {
        open_in_default_player(&target_output)?;
    }

    Ok(())
}

/// Renders a single Stage 1 synthetic placeholder segment for `--preview` mode.
fn render_preview_segment(
    plan: &RenderPlan,
    clip: &ResolvedClip,
    fallback_font: &str,
    manifest_dir: &Path,
    work_dir: &Path,
    ffmpeg_threads: usize,
    bake_project_text: bool,
) -> Result<PathBuf> {
    let seg_path = work_dir.join(format!("seg_{:05}.mp4", clip.index));
    let bg_color = PREVIEW_PALETTE[(clip.index - 1) % PREVIEW_PALETTE.len()];

    let mut vf_parts: Vec<String> = Vec::new();

    // Centered clip number badge (`#1 / N`).
    let badge_font = clip
        .text
        .as_ref()
        .map(|t| t.font.as_str())
        .unwrap_or(fallback_font);
    let badge_file = work_dir.join(format!("badge_{:05}.txt", clip.index));
    vf_parts.push(build_preview_badge_filter(
        clip.index,
        clip.total,
        badge_font,
        plan.height,
        &badge_file,
        manifest_dir,
    )?);

    // Real clip-level text overlay (with interpolated placeholders and cardinal positioning).
    if let Some(text) = &clip.text {
        let text_file = work_dir.join(format!("clip_text_{:05}.txt", clip.index));
        vf_parts.push(build_drawtext_filter(text, &text_file, manifest_dir)?);
    }

    // Per-clip resolved `project.text` (e.g. `{_filename}`), or static `plan.project_text` for hard cuts.
    let project_overlay = clip
        .project_text
        .as_ref()
        .or(if bake_project_text {
            plan.project_text.as_ref()
        } else {
            None
        });
    if let Some(project_text) = project_overlay {
        let proj_file = work_dir.join(format!("proj_text_{:05}.txt", clip.index));
        vf_parts.push(build_drawtext_filter(project_text, &proj_file, manifest_dir)?);
    }

    let vf = vf_parts.join(",");
    let color_src = format!(
        "color=c={bg_color}:s={}x{}:r={}:d={:.3}",
        plan.width, plan.height, plan.fps, clip.segment_duration
    );
    let duration_str = format!("{:.3}", clip.segment_duration);

    let threads_str = ffmpeg_threads.to_string();
    run_ffmpeg(&[
        "-y",
        "-v",
        "error",
        "-threads",
        &threads_str,
        "-filter_threads",
        &threads_str,
        "-filter_complex_threads",
        &threads_str,
        "-f",
        "lavfi",
        "-i",
        &color_src,
        "-f",
        "lavfi",
        "-i",
        "anullsrc=channel_layout=stereo:sample_rate=48000",
        "-t",
        &duration_str,
        "-vf",
        &vf,
        "-c:v",
        "libx264",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-c:a",
        "aac",
        "-ar",
        "48000",
        "-ac",
        "2",
        "-shortest",
        &seg_path.to_string_lossy(),
    ])
    .with_context(|| format!("failed to render preview segment #{}", clip.index))?;

    Ok(seg_path)
}

/// Runs Stage 2 assembly: hard cuts (`concat -c copy`) or isolated `xfade`/`acrossfade`,
/// optional `project.text` compositing, and optional `project.soundtrack` muxing.
#[allow(clippy::too_many_arguments)]
fn assemble_stage2(
    plan: &RenderPlan,
    segments: &[PathBuf],
    has_crossfades: bool,
    preview: bool,
    encoder: ResolvedEncoder,
    manifest_dir: &Path,
    work_dir: &Path,
    target_output: &Path,
    jobs: usize,
    ffmpeg_threads: usize,
) -> Result<()> {
    let assembled_video = if plan.project_soundtrack.is_some() {
        work_dir.join("assembled_no_music.mp4")
    } else {
        target_output.to_path_buf()
    };

    if !has_crossfades {
        concat_hard_cuts(segments, work_dir, &assembled_video)?;
    } else {
        assemble_isolated_transitions(
            plan,
            segments,
            preview,
            encoder,
            manifest_dir,
            work_dir,
            &assembled_video,
            jobs,
            ffmpeg_threads,
        )?;
    }

    if let Some(soundtrack) = &plan.project_soundtrack {
        let (total_duration, solo_windows) = compute_timeline_and_solo_windows(plan);
        let duck_music = plan.clips.iter().any(|c| c.audio == VideoAudioMode::Duck);
        mux_background_audio(
            &assembled_video,
            soundtrack,
            total_duration,
            duck_music,
            &solo_windows,
            target_output,
            ffmpeg_threads,
        )?;
    }

    Ok(())
}

/// Joins normalized segments using FFmpeg's `concat` demuxer with `-c copy` (no re-encode).
fn concat_hard_cuts(segments: &[PathBuf], work_dir: &Path, output: &Path) -> Result<()> {
    let list_path = work_dir.join("concat.txt");
    let mut contents = String::new();
    for seg in segments {
        let escaped = seg.to_string_lossy().replace('\'', "'\\''");
        contents.push_str(&format!("file '{escaped}'\n"));
    }
    fs::write(&list_path, contents).context("failed to write concat list")?;

    run_ffmpeg(&[
        "-y",
        "-v",
        "error",
        "-f",
        "concat",
        "-safe",
        "0",
        "-i",
        &list_path.to_string_lossy(),
        "-c",
        "copy",
        "-movflags",
        "+faststart",
        &output.to_string_lossy(),
    ])
    .context("Stage 2 concat failed")
}

/// Describes a single independent Stage 2 slice (either a clip's clean body or a 2-input
/// transition window) that will be joined via `concat -c copy`.
enum Stage2Job {
    /// Reuse a Stage 1 segment verbatim without re-encoding.
    PassThrough { src: PathBuf },
    /// Trim a clip's clean body `[trim_start .. trim_start + duration]` from its Stage 1 segment.
    Body {
        index: usize,
        src: PathBuf,
        trim_start: f32,
        duration: f32,
        out: PathBuf,
    },
    /// Render an isolated 2-input `xfade` + `acrossfade` at `offset=0` (O(1) RAM).
    Transition {
        index: usize,
        left_src: PathBuf,
        left_start: f32,
        right_src: PathBuf,
        xfade_name: &'static str,
        duration: f32,
        out: PathBuf,
    },
}

/// Assembles a timeline containing `xfade` transitions using isolated 2-input transition
/// rendering + body slicing in parallel, followed by a single `concat -c copy`.
/// Keeps memory strictly O(1) regardless of total clip count.
#[allow(clippy::too_many_arguments)]
fn assemble_isolated_transitions(
    plan: &RenderPlan,
    segments: &[PathBuf],
    preview: bool,
    encoder: ResolvedEncoder,
    manifest_dir: &Path,
    work_dir: &Path,
    output: &Path,
    jobs: usize,
    ffmpeg_threads: usize,
) -> Result<()> {
    let mut job_list: Vec<Stage2Job> = Vec::with_capacity(segments.len() * 2);

    for i in 0..segments.len() {
        let incoming = if i > 0 && plan.clips[i - 1].transition.kind.xfade_name().is_some() {
            plan.clips[i - 1].transition.duration
        } else {
            0.0
        };
        let outgoing =
            if i + 1 < segments.len() && plan.clips[i].transition.kind.xfade_name().is_some() {
                plan.clips[i].transition.duration
            } else {
                0.0
            };

        if incoming == 0.0 && outgoing == 0.0 && plan.project_text.is_none() {
            job_list.push(Stage2Job::PassThrough {
                src: segments[i].clone(),
            });
        } else {
            job_list.push(Stage2Job::Body {
                index: i,
                src: segments[i].clone(),
                trim_start: incoming,
                duration: plan.clips[i].duration,
                out: work_dir.join(format!("s2_body_{i:05}.mp4")),
            });
        }

        if i + 1 < segments.len()
            && let Some(xfade_name) = plan.clips[i].transition.kind.xfade_name()
            && plan.clips[i].transition.duration > 0.0
        {
            let trans_dur = plan.clips[i].transition.duration;
            let left_start = (plan.clips[i].segment_duration - trans_dur).max(0.0);
            job_list.push(Stage2Job::Transition {
                index: i,
                left_src: segments[i].clone(),
                left_start,
                right_src: segments[i + 1].clone(),
                xfade_name,
                duration: trans_dur,
                out: work_dir.join(format!("s2_trans_{i:05}.mp4")),
            });
        }
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .build()
        .context("failed to build Stage 2 thread pool")?;

    let bar = ProgressBar::new("Stage 2 (transitions)", job_list.len());
    let slice_paths: Result<Vec<PathBuf>> = pool.install(|| {
        job_list
            .par_iter()
            .map(|job| {
                let path = match job {
                    Stage2Job::PassThrough { src } => src.clone(),
                    Stage2Job::Body {
                        index,
                        src,
                        trim_start,
                        duration,
                        out,
                    } => {
                        render_body_slice(
                            *index,
                            src,
                            *trim_start,
                            *duration,
                            plan.fps,
                            plan.project_text.as_ref(),
                            preview,
                            encoder,
                            manifest_dir,
                            work_dir,
                            out,
                            ffmpeg_threads,
                        )?;
                        out.clone()
                    }
                    Stage2Job::Transition {
                        index,
                        left_src,
                        left_start,
                        right_src,
                        xfade_name,
                        duration,
                        out,
                    } => {
                        render_transition_slice(
                            *index,
                            left_src,
                            *left_start,
                            right_src,
                            xfade_name,
                            *duration,
                            plan.fps,
                            plan.project_text.as_ref(),
                            preview,
                            encoder,
                            manifest_dir,
                            work_dir,
                            out,
                            ffmpeg_threads,
                        )?;
                        out.clone()
                    }
                };
                bar.inc(false);
                Ok(path)
            })
            .collect()
    });
    bar.finish();
    let slice_paths = slice_paths?;

    concat_hard_cuts(&slice_paths, work_dir, output)
}

/// Extracts a clip's clean body slice `[trim_start .. trim_start + duration]` with exact frame
/// boundaries and optional static `project.text` overlay.
#[allow(clippy::too_many_arguments)]
fn render_body_slice(
    index: usize,
    src: &Path,
    trim_start: f32,
    duration: f32,
    fps: u32,
    project_text: Option<&crate::resolve::ResolvedText>,
    preview: bool,
    encoder: ResolvedEncoder,
    manifest_dir: &Path,
    work_dir: &Path,
    output: &Path,
    ffmpeg_threads: usize,
) -> Result<()> {
    let threads_str = ffmpeg_threads.to_string();
    let start_str = format!("{trim_start:.3}");
    let dur_str = format!("{duration:.3}");

    let mut args: Vec<String> = vec![
        "-y".to_string(),
        "-v".to_string(),
        "error".to_string(),
        "-threads".to_string(),
        threads_str.clone(),
        "-filter_threads".to_string(),
        threads_str.clone(),
        "-filter_complex_threads".to_string(),
        threads_str,
    ];

    if trim_start > 0.0 {
        args.push("-ss".to_string());
        args.push(start_str);
    }

    args.extend([
        "-i".to_string(),
        src.to_string_lossy().to_string(),
        "-t".to_string(),
        dur_str,
    ]);

    if let Some(text) = project_text {
        let text_file = work_dir.join(format!("proj_body_{index:05}.txt"));
        let drawtext = build_drawtext_filter(text, &text_file, manifest_dir)?;
        args.extend(["-vf".to_string(), drawtext]);
    }

    args.extend(["-r".to_string(), fps.to_string()]);
    args.extend(encoder.ffmpeg_args(preview).into_iter().map(str::to_string));
    args.extend([
        "-c:a".to_string(),
        "aac".to_string(),
        "-b:a".to_string(),
        "192k".to_string(),
        "-ar".to_string(),
        "48000".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "-shortest".to_string(),
        output.to_string_lossy().to_string(),
    ]);

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_ffmpeg(&arg_refs).with_context(|| format!("failed to render Stage 2 body slice #{index}"))
}

/// Renders an isolated 2-input `xfade` + `acrossfade` transition window at `offset=0`
/// between the tail of `left_src` and the head of `right_src`.
#[allow(clippy::too_many_arguments)]
fn render_transition_slice(
    index: usize,
    left_src: &Path,
    left_start: f32,
    right_src: &Path,
    xfade_name: &str,
    duration: f32,
    fps: u32,
    project_text: Option<&crate::resolve::ResolvedText>,
    preview: bool,
    encoder: ResolvedEncoder,
    manifest_dir: &Path,
    work_dir: &Path,
    output: &Path,
    ffmpeg_threads: usize,
) -> Result<()> {
    let threads_str = ffmpeg_threads.to_string();
    let left_start_str = format!("{left_start:.3}");
    let dur_str = format!("{duration:.3}");

    let mut filter_parts = vec![
        format!(
            "[0:v]setpts=PTS-STARTPTS,fps={fps}[v0];[1:v]setpts=PTS-STARTPTS,fps={fps}[v1];[v0][v1]xfade=transition={xfade_name}:duration={duration:.3}:offset=0[vx]"
        ),
        format!(
            "[0:a]asetpts=PTS-STARTPTS,apad=whole_dur={duration:.3},atrim=0:{duration:.3}[a0];[1:a]asetpts=PTS-STARTPTS,apad=whole_dur={duration:.3},atrim=0:{duration:.3}[a1];[a0][a1]acrossfade=d={duration:.3}[ax]"
        ),
    ];

    let final_v = if let Some(text) = project_text {
        let text_file = work_dir.join(format!("proj_trans_{index:05}.txt"));
        let drawtext = build_drawtext_filter(text, &text_file, manifest_dir)?;
        filter_parts.push(format!("[vx]{drawtext}[vout]"));
        "[vout]"
    } else {
        "[vx]"
    };

    let filter_complex = filter_parts.join(";");
    let mut args: Vec<String> = vec![
        "-y".to_string(),
        "-v".to_string(),
        "error".to_string(),
        "-threads".to_string(),
        threads_str.clone(),
        "-filter_threads".to_string(),
        threads_str.clone(),
        "-filter_complex_threads".to_string(),
        threads_str,
        "-ss".to_string(),
        left_start_str,
        "-t".to_string(),
        dur_str.clone(),
        "-i".to_string(),
        left_src.to_string_lossy().to_string(),
        "-t".to_string(),
        dur_str.clone(),
        "-i".to_string(),
        right_src.to_string_lossy().to_string(),
        "-filter_complex".to_string(),
        filter_complex,
        "-map".to_string(),
        final_v.to_string(),
        "-map".to_string(),
        "[ax]".to_string(),
        "-t".to_string(),
        dur_str,
        "-r".to_string(),
        fps.to_string(),
    ];
    args.extend(encoder.ffmpeg_args(preview).into_iter().map(str::to_string));
    args.extend([
        "-c:a".to_string(),
        "aac".to_string(),
        "-b:a".to_string(),
        "192k".to_string(),
        "-ar".to_string(),
        "48000".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "-shortest".to_string(),
        output.to_string_lossy().to_string(),
    ]);

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_ffmpeg(&arg_refs).with_context(|| format!("failed to render Stage 2 transition #{index}"))
}

/// Ramp duration (in seconds) when fading the soundtrack down/up around `audio: solo` clips.
const SOLO_RAMP_SECS: f32 = 0.3;

/// Builds the FFmpeg `-filter_complex` graph for mixing `project.soundtrack` (`[1:a]`)
/// with the assembled video audio (`[0:a]`), handling trim, loop/fade-out, fades, `solo`
/// windows, and optional sidechain ducking.
pub(crate) fn build_soundtrack_filter_graph(
    soundtrack: &ResolvedSoundtrack,
    track_dur: f32,
    total_duration: f32,
    duck_music: bool,
    solo_windows: &[SoloWindow],
) -> String {
    let usable_dur = (track_dur - soundtrack.start_at).max(0.0);
    let mut parts = Vec::new();
    parts.push("[1:a]aresample=48000,aformat=channel_layouts=stereo,asetpts=PTS-STARTPTS[st_raw]".to_string());

    if usable_dur >= total_duration {
        let len_label = "[st_len]";
        parts.push(format!(
            "[st_raw]atrim=0:{total_duration:.3},asetpts=PTS-STARTPTS{len_label}"
        ));
        append_soundtrack_fades(
            &mut parts,
            len_label,
            "[st_faded]",
            total_duration,
            soundtrack.fade_in,
            soundtrack.fade_out,
        );
    } else if soundtrack.on_short == SoundtrackShortPolicy::FadeOut {
        append_soundtrack_fades(
            &mut parts,
            "[st_raw]",
            "[st_track_faded]",
            usable_dur,
            soundtrack.fade_in,
            soundtrack.fade_out,
        );
        parts.push(format!(
            "[st_track_faded]apad=whole_dur={total_duration:.3},atrim=0:{total_duration:.3},asetpts=PTS-STARTPTS[st_faded]"
        ));
    } else {
        let raw_cf = soundtrack.crossfade.min((usable_dur * 0.45).max(0.0));
        let cf = if raw_cf >= 0.01 { raw_cf } else { 0.0 };
        let step = (usable_dur - cf).max(0.05);

        let mut covered = usable_dur;
        let mut copies = 1usize;
        while covered + 0.001 < total_duration {
            covered += step;
            copies += 1;
        }
        copies = copies.max(2);

        let split_labels: Vec<String> = (0..copies).map(|i| format!("[l{i}]")).collect();
        parts.push(format!(
            "[st_raw]asplit={copies}{}",
            split_labels.join("")
        ));

        if cf > 0.0 {
            let mut prev = split_labels[0].clone();
            for (idx, next_lbl) in split_labels.iter().enumerate().skip(1) {
                let out_lbl = if idx + 1 == copies {
                    "[st_looped]".to_string()
                } else {
                    format!("[lm{idx}]")
                };
                parts.push(format!(
                    "{prev}{next_lbl}acrossfade=d={cf:.3}:c1=tri:c2=tri{out_lbl}"
                ));
                prev = out_lbl;
            }
        } else {
            parts.push(format!(
                "{}concat=n={copies}:v=0:a=1[st_looped]",
                split_labels.join("")
            ));
        }

        parts.push(format!(
            "[st_looped]atrim=0:{total_duration:.3},asetpts=PTS-STARTPTS[st_len]"
        ));
        append_soundtrack_fades(
            &mut parts,
            "[st_len]",
            "[st_faded]",
            total_duration,
            soundtrack.fade_in,
            soundtrack.fade_out,
        );
    }

    if solo_windows.is_empty() {
        parts.push(format!("[st_faded]volume={:.3}[bg]", soundtrack.volume));
    } else {
        let mut factors = Vec::with_capacity(solo_windows.len());
        for win in solo_windows {
            factors.push(build_solo_window_expr(win, total_duration));
        }
        let expr = format!("{:.3}*{}", soundtrack.volume, factors.join("*"));
        parts.push(format!("[st_faded]volume='{expr}':eval=frame[bg]"));
    }

    if duck_music {
        parts.push("[0:a]asplit=2[fg][sc]".to_string());
        parts.push(
            "[bg][sc]sidechaincompress=threshold=0.03:ratio=6:attack=50:release=300[bg_ducked]"
                .to_string(),
        );
        parts.push(
            "[fg][bg_ducked]amix=inputs=2:duration=first:dropout_transition=0:normalize=0[aout]"
                .to_string(),
        );
    } else {
        parts.push(
            "[0:a][bg]amix=inputs=2:duration=first:dropout_transition=0:normalize=0[aout]"
                .to_string(),
        );
    }

    parts.join(";")
}

/// Appends optional `fade_in` and `fade_out` `afade` stages over an audio span of `span_dur` seconds.
fn append_soundtrack_fades(
    parts: &mut Vec<String>,
    in_label: &str,
    out_label: &str,
    span_dur: f32,
    fade_in: f32,
    fade_out: f32,
) {
    let fin = fade_in.min(span_dur).max(0.0);
    let fout = fade_out.min(span_dur).max(0.0);
    let mut filters = Vec::new();
    if fin > 0.005 {
        filters.push(format!("afade=t=in:st=0:d={fin:.3}"));
    }
    if fout > 0.005 {
        let fade_start = (span_dur - fout).max(0.0);
        filters.push(format!("afade=t=out:st={fade_start:.3}:d={fout:.3}"));
    }

    if filters.is_empty() {
        parts.push(format!("{in_label}anull{out_label}"));
    } else {
        parts.push(format!("{in_label}{}{out_label}", filters.join(",")));
    }
}

/// Builds a smooth `[0.0..=1.0]` FFmpeg `volume` multiplier expression for a single `solo` window.
fn build_solo_window_expr(win: &SoloWindow, total_duration: f32) -> String {
    let down_start = (win.start - SOLO_RAMP_SECS).max(0.0);
    let down_len = win.start - down_start;
    let up_end = (win.end + SOLO_RAMP_SECS).min(total_duration);
    let up_len = up_end - win.end;

    let mut inner = if up_len > 0.005 {
        format!(
            "if(between(t\\,{:.3}\\,{:.3})\\,((t-{:.3})/{up_len:.3})\\,1)",
            win.end, up_end, win.end
        )
    } else {
        "1".to_string()
    };

    inner = format!(
        "if(between(t\\,{:.3}\\,{:.3})\\,0\\,{inner})",
        win.start, win.end
    );

    if down_len > 0.005 {
        inner = format!(
            "if(between(t\\,{down_start:.3}\\,{:.3})\\,(({:.3}-t)/{down_len:.3})\\,{inner})",
            win.start, win.start
        );
    }

    format!("({inner})")
}

/// Mixes `project.soundtrack` onto the assembled video, probing its duration to apply
/// trim, seamless looping, fade-in/fade-out, `solo` clip mute windows, and sidechain ducking.
fn mux_background_audio(
    video_path: &Path,
    soundtrack: &ResolvedSoundtrack,
    total_duration: f32,
    duck_music: bool,
    solo_windows: &[SoloWindow],
    output: &Path,
    ffmpeg_threads: usize,
) -> Result<()> {
    let track_dur = probe_media_duration(&soundtrack.track)?;
    if soundtrack.start_at >= track_dur {
        bail!(
            "project.soundtrack.start_at ({:.2}s) must be less than track duration ({:.2}s)",
            soundtrack.start_at,
            track_dur
        );
    }

    let af = build_soundtrack_filter_graph(
        soundtrack,
        track_dur,
        total_duration,
        duck_music,
        solo_windows,
    );

    let threads_str = ffmpeg_threads.to_string();
    let start_str = format!("{:.3}", soundtrack.start_at);
    let mut args: Vec<String> = vec![
        "-y".to_string(),
        "-v".to_string(),
        "error".to_string(),
        "-threads".to_string(),
        threads_str.clone(),
        "-filter_threads".to_string(),
        threads_str.clone(),
        "-filter_complex_threads".to_string(),
        threads_str,
        "-i".to_string(),
        video_path.to_string_lossy().to_string(),
    ];

    if soundtrack.start_at > 0.0 {
        args.push("-ss".to_string());
        args.push(start_str);
    }

    args.extend([
        "-i".to_string(),
        soundtrack.track.to_string_lossy().to_string(),
        "-filter_complex".to_string(),
        af,
        "-map".to_string(),
        "0:v".to_string(),
        "-map".to_string(),
        "[aout]".to_string(),
        "-c:v".to_string(),
        "copy".to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
        "-ar".to_string(),
        "48000".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "-shortest".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        output.to_string_lossy().to_string(),
    ]);

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_ffmpeg_with_progress(&arg_refs, "Stage 2 (audio mux)", total_duration)
        .context("Stage 2 background soundtrack mux failed")
}

/// Executes `ffmpeg` with `-progress pipe:1 -nostats` and updates a live `ProgressBar`
/// based on `out_time_us` relative to `expected_duration_secs`.
fn run_ffmpeg_with_progress(
    args: &[&str],
    label: &str,
    expected_duration_secs: f32,
) -> Result<()> {
    let mut full_args = Vec::with_capacity(args.len() + 3);
    full_args.push("-nostats");
    full_args.push("-progress");
    full_args.push("pipe:1");
    full_args.extend_from_slice(args);

    let mut child = Command::new("ffmpeg")
        .args(&full_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("failed to spawn 'ffmpeg' (is it installed and in PATH?)")?;

    let stdout = child.stdout.take().context("failed to capture ffmpeg stdout")?;
    let stderr = child.stderr.take().context("failed to capture ffmpeg stderr")?;

    // Drain stderr on a background thread so the pipe never blocks ffmpeg.
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = String::new();
        let mut reader = stderr;
        let _ = reader.read_to_string(&mut buf);
        buf
    });

    let total_tenths = ((expected_duration_secs * 10.0).round() as usize).max(1);
    let bar = ProgressBar::new(label, total_tenths);

    for line in BufReader::new(stdout).lines().map_while(Result::ok) {
        if let Some(us_str) = line.strip_prefix("out_time_us=")
            && let Ok(us) = us_str.trim().parse::<u64>()
        {
            let tenths = (us / 100_000) as usize;
            bar.set(tenths);
        }
    }

    let status = child.wait().context("failed to wait for ffmpeg")?;
    let stderr_text = stderr_handle.join().unwrap_or_default();

    if !status.success() {
        bar.finish();
        bail!(
            "ffmpeg exited with status {}: {}",
            status,
            stderr_text.trim()
        );
    }

    bar.finish();
    Ok(())
}

/// Executes `ffmpeg` with the given arguments and surfaces stderr on failure.
pub(crate) fn run_ffmpeg(args: &[&str]) -> Result<()> {
    let output = Command::new("ffmpeg")
        .args(args)
        .output()
        .context("failed to spawn 'ffmpeg' (is it installed and in PATH?)")?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        bail!(
            "ffmpeg exited with status {}: {}",
            output.status,
            stderr.trim()
        );
    }
    Ok(())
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

/// Opens the rendered video using the OS default application (`open` on macOS, `xdg-open` on Linux).
fn open_in_default_player(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    let launcher = "open";
    #[cfg(all(unix, not(target_os = "macos")))]
    let launcher = "xdg-open";
    #[cfg(windows)]
    let launcher = "cmd";

    #[cfg(not(windows))]
    let status = Command::new(launcher)
        .arg(path)
        .status()
        .with_context(|| format!("failed to launch '{launcher}' for '{}'", path.display()))?;

    #[cfg(windows)]
    let status = Command::new(launcher)
        .args(["/C", "start", ""])
        .arg(path)
        .status()
        .with_context(|| format!("failed to open '{}'", path.display()))?;

    if !status.success() {
        bail!("failed to open '{}' (exit status {status})", path.display());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_soundtrack(on_short: SoundtrackShortPolicy) -> ResolvedSoundtrack {
        ResolvedSoundtrack {
            track: PathBuf::from("music.mp3"),
            volume: 0.4,
            start_at: 0.0,
            fade_in: 0.5,
            fade_out: 2.0,
            on_short,
            crossfade: 1.5,
        }
    }

    #[test]
    fn soundtrack_graph_trims_when_track_is_longer() {
        let st = sample_soundtrack(SoundtrackShortPolicy::Loop);
        let graph = build_soundtrack_filter_graph(&st, 30.0, 10.0, false, &[]);
        assert!(graph.contains("atrim=0:10.000"));
        assert!(graph.contains("afade=t=in:st=0:d=0.500"));
        assert!(graph.contains("afade=t=out:st=8.000:d=2.000"));
        assert!(graph.contains("[st_faded]volume=0.400[bg]"));
        assert!(graph.contains("amix=inputs=2:duration=first:dropout_transition=0:normalize=0[aout]"));
    }

    #[test]
    fn soundtrack_graph_loops_with_acrossfade_when_short() {
        let st = sample_soundtrack(SoundtrackShortPolicy::Loop);
        let graph = build_soundtrack_filter_graph(&st, 6.0, 14.0, false, &[]);
        assert!(graph.contains("asplit="));
        assert!(graph.contains("acrossfade=d=1.500:c1=tri:c2=tri"));
        assert!(graph.contains("atrim=0:14.000"));
        assert!(graph.contains("afade=t=out:st=12.000:d=2.000"));
    }

    #[test]
    fn soundtrack_graph_fade_out_pads_with_apad_when_short() {
        let st = sample_soundtrack(SoundtrackShortPolicy::FadeOut);
        let graph = build_soundtrack_filter_graph(&st, 6.0, 15.0, true, &[]);
        assert!(graph.contains("afade=t=out:st=4.000:d=2.000"));
        assert!(graph.contains("apad=whole_dur=15.000,atrim=0:15.000"));
        assert!(graph.contains("sidechaincompress="));
    }

    #[test]
    fn soundtrack_graph_applies_solo_volume_envelope() {
        let st = sample_soundtrack(SoundtrackShortPolicy::Loop);
        let solo = vec![SoloWindow {
            start: 2.0,
            end: 5.0,
        }];
        let graph = build_soundtrack_filter_graph(&st, 20.0, 10.0, false, &solo);
        assert!(graph.contains(":eval=frame[bg]"));
        assert!(graph.contains("between(t\\,1.700\\,2.000)"));
        assert!(graph.contains("between(t\\,2.000\\,5.000)\\,0\\,"));
        assert!(graph.contains("between(t\\,5.000\\,5.300)"));
    }
}
