pub mod drawtext;

use crate::cli::RenderArgs;
use crate::manifest::{Manifest, TransitionType};
use crate::render::drawtext::{build_drawtext_filter, build_preview_badge_filter};
use crate::resolve::{RenderPlan, ResolvedClip, preview_output_path, resolve_render_plan};
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

/// Alternating dark background colors used in `--preview` mode so cuts and crossfades stand out.
const PREVIEW_PALETTE: &[&str] = &[
    "0x1e293b", "0x27272a", "0x1e1b4b", "0x14262b", "0x2d1f2f", "0x1f2937",
];

/// Maximum number of segments combined in a single FFmpeg `xfade` chunk.
const XFADE_CHUNK_SIZE: usize = 16;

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

/// Executes `clipotle render`. Currently implements `--preview` mode end-to-end
/// (Stage 1 synthetic placeholders + Stage 2 assembly); full media rendering is next.
pub fn run_render(args: &RenderArgs) -> Result<()> {
    if !args.preview {
        bail!(
            "full media rendering is not implemented yet; run with `--preview` to generate a fast layout preview"
        );
    }

    if !args.manifest.exists() {
        bail!("manifest '{}' does not exist", args.manifest.display());
    }
    let raw = fs::read_to_string(&args.manifest)
        .with_context(|| format!("failed to read manifest '{}'", args.manifest.display()))?;
    let manifest: Manifest = serde_yml::from_str(&raw)
        .with_context(|| format!("failed to parse YAML in '{}'", args.manifest.display()))?;

    let manifest_dir = resolve_manifest_dir(&args.manifest)?;
    let plan = resolve_render_plan(&manifest, &manifest_dir)?;
    let target_output = preview_output_path(&plan.output_path);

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

    let work_dir = TempWorkDir::new("clipotle-preview")?;
    let has_crossfades = plan
        .clips
        .iter()
        .take(plan.clips.len().saturating_sub(1))
        .any(|c| c.transition.kind == TransitionType::Crossfade && c.transition.duration > 0.0);

    println!(
        "Stage 1 (preview): rendering {} placeholder clip(s) with {} worker(s)...",
        plan.clips.len(),
        jobs
    );

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .build()
        .context("failed to build worker thread pool")?;

    // Bake `project.text` into Stage 1 only when hard cuts are used (so Stage 2 stays stream-copy).
    let bake_project_text_in_stage1 = !has_crossfades;

    let segments: Vec<PathBuf> = pool.install(|| {
        plan.clips
            .par_iter()
            .map(|clip| {
                render_preview_segment(
                    &plan,
                    clip,
                    &manifest.defaults.text.font,
                    &manifest_dir,
                    work_dir.path(),
                    ffmpeg_threads,
                    bake_project_text_in_stage1,
                )
            })
            .collect::<Result<Vec<PathBuf>>>()
    })?;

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
        &manifest_dir,
        work_dir.path(),
        &target_output,
        jobs,
        ffmpeg_threads,
    )?;

    println!("Preview written to {}", target_output.display());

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

    // Bake project-level text in Stage 1 when Stage 2 uses `concat -c copy`.
    if bake_project_text && let Some(project_text) = &plan.project_text {
        let proj_file = work_dir.join(format!("proj_text_{:05}.txt", clip.index));
        vf_parts.push(build_drawtext_filter(project_text, &proj_file, manifest_dir)?);
    }

    let vf = vf_parts.join(",");
    let color_src = format!(
        "color=c={bg_color}:s={}x{}:r={}:d={:.3}",
        plan.width, plan.height, plan.fps, clip.duration
    );
    let duration_str = format!("{:.3}", clip.duration);

    run_ffmpeg(&[
        "-y",
        "-v",
        "error",
        "-threads",
        &ffmpeg_threads.to_string(),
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

/// Runs Stage 2 assembly: hard cuts (`concat -c copy`) or chunked `xfade`/`acrossfade`,
/// optional `project.text` compositing, and optional `project.audio` muxing.
#[allow(clippy::too_many_arguments)]
fn assemble_stage2(
    plan: &RenderPlan,
    segments: &[PathBuf],
    has_crossfades: bool,
    manifest_dir: &Path,
    work_dir: &Path,
    target_output: &Path,
    jobs: usize,
    ffmpeg_threads: usize,
) -> Result<()> {
    let assembled_video = if plan.project_audio.is_some() {
        work_dir.join("assembled_no_music.mp4")
    } else {
        target_output.to_path_buf()
    };

    if !has_crossfades {
        concat_hard_cuts(segments, work_dir, &assembled_video)?;
    } else {
        let durations: Vec<f32> = plan.clips.iter().map(|c| c.duration).collect();
        let transitions: Vec<f32> = plan
            .clips
            .iter()
            .take(plan.clips.len().saturating_sub(1))
            .map(|c| {
                if c.transition.kind == TransitionType::Crossfade {
                    c.transition.duration
                } else {
                    0.0
                }
            })
            .collect();

        assemble_crossfades_chunked(
            segments,
            &durations,
            &transitions,
            plan.project_text.as_ref(),
            manifest_dir,
            work_dir,
            &assembled_video,
            jobs,
            ffmpeg_threads,
        )?;
    }

    if let Some(audio) = &plan.project_audio {
        let total_duration = estimate_total_duration(plan);
        mux_background_audio(
            &assembled_video,
            &audio.track,
            audio.volume,
            audio.fade_out,
            total_duration,
            target_output,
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

/// Joins segments with `xfade` / `acrossfade`, splitting into parallel chunks of
/// `XFADE_CHUNK_SIZE` when there are many clips so filter graphs stay bounded.
#[allow(clippy::too_many_arguments)]
fn assemble_crossfades_chunked(
    segments: &[PathBuf],
    durations: &[f32],
    transitions: &[f32],
    project_text: Option<&crate::resolve::ResolvedText>,
    manifest_dir: &Path,
    work_dir: &Path,
    output: &Path,
    jobs: usize,
    ffmpeg_threads: usize,
) -> Result<()> {
    if segments.len() <= XFADE_CHUNK_SIZE {
        return run_xfade_batch(
            segments,
            durations,
            transitions,
            project_text,
            manifest_dir,
            work_dir,
            output,
            ffmpeg_threads,
        );
    }

    // Split into chunks, run xfade per chunk in parallel, then merge the resulting chunks.
    let mut chunk_ranges: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    while start < segments.len() {
        let end = (start + XFADE_CHUNK_SIZE).min(segments.len());
        chunk_ranges.push((start, end));
        start = end;
    }

    let pool = rayon::ThreadPoolBuilder::new()
        .num_threads(jobs)
        .build()
        .context("failed to build Stage 2 thread pool")?;

    let chunk_results: Vec<(PathBuf, f32)> = pool.install(|| {
        chunk_ranges
            .par_iter()
            .enumerate()
            .map(|(chunk_idx, &(s, e))| {
                let chunk_out = work_dir.join(format!("chunk_{chunk_idx:03}.mp4"));
                let chunk_segs = &segments[s..e];
                let chunk_durs = &durations[s..e];
                let chunk_trans = &transitions[s..e - 1];
                let chunk_dur = compute_batch_duration(chunk_durs, chunk_trans);
                run_xfade_batch(
                    chunk_segs,
                    chunk_durs,
                    chunk_trans,
                    None,
                    manifest_dir,
                    work_dir,
                    &chunk_out,
                    ffmpeg_threads,
                )?;
                Ok((chunk_out, chunk_dur))
            })
            .collect::<Result<Vec<(PathBuf, f32)>>>()
    })?;

    let merged_segs: Vec<PathBuf> = chunk_results.iter().map(|(p, _)| p.clone()).collect();
    let merged_durs: Vec<f32> = chunk_results.iter().map(|(_, d)| *d).collect();
    let boundary_trans: Vec<f32> = chunk_ranges
        .iter()
        .take(chunk_ranges.len().saturating_sub(1))
        .map(|&(_, end)| transitions[end - 1])
        .collect();

    assemble_crossfades_chunked(
        &merged_segs,
        &merged_durs,
        &boundary_trans,
        project_text,
        manifest_dir,
        work_dir,
        output,
        jobs,
        ffmpeg_threads,
    )
}

/// Runs a single FFmpeg `xfade` + `acrossfade` filter graph for a batch of segments,
/// optionally compositing `project_text` on top of the final joined stream.
#[allow(clippy::too_many_arguments)]
fn run_xfade_batch(
    segments: &[PathBuf],
    durations: &[f32],
    transitions: &[f32],
    project_text: Option<&crate::resolve::ResolvedText>,
    manifest_dir: &Path,
    work_dir: &Path,
    output: &Path,
    ffmpeg_threads: usize,
) -> Result<()> {
    if segments.len() == 1 {
        if let Some(text) = project_text {
            let text_file = work_dir.join("proj_text_final.txt");
            let vf = build_drawtext_filter(text, &text_file, manifest_dir)?;
            return run_ffmpeg(&[
                "-y",
                "-v",
                "error",
                "-i",
                &segments[0].to_string_lossy(),
                "-vf",
                &vf,
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "copy",
                "-movflags",
                "+faststart",
                &output.to_string_lossy(),
            ]);
        }
        fs::copy(&segments[0], output).context("failed to copy single segment to output")?;
        return Ok(());
    }

    let mut args: Vec<String> = vec![
        "-y".to_string(),
        "-v".to_string(),
        "error".to_string(),
        "-threads".to_string(),
        ffmpeg_threads.to_string(),
    ];

    for seg in segments {
        args.push("-i".to_string());
        args.push(seg.to_string_lossy().to_string());
    }

    let mut filter_parts: Vec<String> = Vec::new();
    let mut prev_v = "[0:v]".to_string();
    let mut prev_a = "[0:a]".to_string();
    let mut running_duration = durations[0];

    for i in 1..segments.len() {
        let trans_dur = transitions[i - 1]
            .min((running_duration - 0.05).max(0.0))
            .min((durations[i] - 0.05).max(0.0));
        let v_out = format!("[v{i}]");
        let a_out = format!("[a{i}]");

        if trans_dur > 0.0 {
            let offset = (running_duration - trans_dur).max(0.0);
            filter_parts.push(format!(
                "{prev_v}[{i}:v]xfade=transition=fade:duration={trans_dur:.3}:offset={offset:.3}{v_out}"
            ));
            filter_parts.push(format!(
                "{prev_a}[{i}:a]acrossfade=d={trans_dur:.3}{a_out}"
            ));
            running_duration = running_duration + durations[i] - trans_dur;
        } else {
            filter_parts.push(format!("{prev_v}[{i}:v]concat=n=2:v=1:a=0{v_out}"));
            filter_parts.push(format!("{prev_a}[{i}:a]concat=n=2:v=0:a=1{a_out}"));
            running_duration += durations[i];
        }

        prev_v = v_out;
        prev_a = a_out;
    }

    let final_v = if let Some(text) = project_text {
        let text_file = work_dir.join("proj_text_final.txt");
        let drawtext = build_drawtext_filter(text, &text_file, manifest_dir)?;
        let out_label = "[vfinal]".to_string();
        filter_parts.push(format!("{prev_v}{drawtext}{out_label}"));
        out_label
    } else {
        prev_v
    };

    let filter_complex = filter_parts.join(";");
    args.extend([
        "-filter_complex".to_string(),
        filter_complex,
        "-map".to_string(),
        final_v,
        "-map".to_string(),
        prev_a,
        "-c:v".to_string(),
        "libx264".to_string(),
        "-preset".to_string(),
        "ultrafast".to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
        "-c:a".to_string(),
        "aac".to_string(),
        "-ar".to_string(),
        "48000".to_string(),
        "-ac".to_string(),
        "2".to_string(),
        "-movflags".to_string(),
        "+faststart".to_string(),
        output.to_string_lossy().to_string(),
    ]);

    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_ffmpeg(&arg_refs).context("Stage 2 xfade assembly failed")
}

/// Mixes a background music track onto the assembled video with volume scaling and fade-out.
fn mux_background_audio(
    video_path: &Path,
    audio_track: &Path,
    volume: f32,
    fade_out: f32,
    total_duration: f32,
    output: &Path,
) -> Result<()> {
    let fade_dur = fade_out.min(total_duration).max(0.0);
    let fade_start = (total_duration - fade_dur).max(0.0);
    let af = if fade_dur > 0.0 {
        format!(
            "[1:a]volume={volume:.3},afade=t=out:st={fade_start:.3}:d={fade_dur:.3}[bg];[0:a][bg]amix=inputs=2:duration=first:dropout_transition=0[aout]"
        )
    } else {
        format!(
            "[1:a]volume={volume:.3}[bg];[0:a][bg]amix=inputs=2:duration=first:dropout_transition=0[aout]"
        )
    };

    run_ffmpeg(&[
        "-y",
        "-v",
        "error",
        "-i",
        &video_path.to_string_lossy(),
        "-i",
        &audio_track.to_string_lossy(),
        "-filter_complex",
        &af,
        "-map",
        "0:v",
        "-map",
        "[aout]",
        "-c:v",
        "copy",
        "-c:a",
        "aac",
        "-ar",
        "48000",
        "-ac",
        "2",
        "-shortest",
        "-movflags",
        "+faststart",
        &output.to_string_lossy(),
    ])
    .context("Stage 2 background audio mux failed")
}

/// Computes the expected duration of a batch of clips after subtracting crossfade overlaps.
fn compute_batch_duration(durations: &[f32], transitions: &[f32]) -> f32 {
    if durations.is_empty() {
        return 0.0;
    }
    let mut total = durations[0];
    for i in 1..durations.len() {
        let overlap = transitions[i - 1]
            .min((total - 0.05).max(0.0))
            .min((durations[i] - 0.05).max(0.0));
        total = total + durations[i] - overlap;
    }
    total
}

/// Estimates the total timeline duration of a `RenderPlan` for audio fade-out calculation.
fn estimate_total_duration(plan: &RenderPlan) -> f32 {
    let durs: Vec<f32> = plan.clips.iter().map(|c| c.duration).collect();
    let trans: Vec<f32> = plan
        .clips
        .iter()
        .take(plan.clips.len().saturating_sub(1))
        .map(|c| {
            if c.transition.kind == TransitionType::Crossfade {
                c.transition.duration
            } else {
                0.0
            }
        })
        .collect();
    compute_batch_duration(&durs, &trans)
}

/// Executes `ffmpeg` with the given arguments and surfaces stderr on failure.
fn run_ffmpeg(args: &[&str]) -> Result<()> {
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
