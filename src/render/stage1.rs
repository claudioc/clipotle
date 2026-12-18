use crate::manifest::{FitMode, KenBurnsDirection, KenBurnsQuality, VideoAudioMode};
use crate::media::MediaKind;
use crate::render::cache::compute_segment_cache_key;
use crate::render::drawtext::build_drawtext_filter;
use crate::render::run_ffmpeg;
use crate::resolve::{RenderPlan, ResolvedClip};
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Result of preparing a single Stage 1 segment (either loaded from cache or freshly rendered).
pub struct SegmentOutcome {
    pub path: PathBuf,
    pub cache_hit: bool,
}

/// Renders a real photo or video clip into a normalized Stage 1 MP4 segment, using the
/// content-addressed disk cache unless `no_cache` is set.
#[allow(clippy::too_many_arguments)]
pub fn render_real_segment(
    plan: &RenderPlan,
    clip: &ResolvedClip,
    manifest_dir: &Path,
    cache_dir: &Path,
    work_dir: &Path,
    ffmpeg_threads: usize,
    bake_project_text: bool,
    no_cache: bool,
) -> Result<SegmentOutcome> {
    let cache_key = compute_segment_cache_key(plan, clip, bake_project_text);
    let cached_path = cache_dir.join(format!("{cache_key}.mp4"));

    if !no_cache && cached_path.is_file() {
        return Ok(SegmentOutcome {
            path: cached_path,
            cache_hit: true,
        });
    }

    // Write to a unique temp file in cache_dir and rename atomically on success.
    let tmp_out = cache_dir.join(format!("{cache_key}.tmp.{}.mp4", std::process::id()));

    let res = match clip.kind {
        MediaKind::Photo => render_photo_segment(
            plan,
            clip,
            manifest_dir,
            work_dir,
            &tmp_out,
            ffmpeg_threads,
            bake_project_text,
        ),
        MediaKind::Video => render_video_segment(
            plan,
            clip,
            manifest_dir,
            work_dir,
            &tmp_out,
            ffmpeg_threads,
            bake_project_text,
        ),
    };

    if let Err(err) = res {
        let _ = fs::remove_file(&tmp_out);
        return Err(err);
    }

    fs::rename(&tmp_out, &cached_path).with_context(|| {
        format!(
            "failed to commit cached segment '{}'",
            cached_path.display()
        )
    })?;

    Ok(SegmentOutcome {
        path: cached_path,
        cache_hit: false,
    })
}

/// Renders a photo clip with configured `fit` mode, optional Ken Burns `zoompan`,
/// text overlays, and a silent stereo audio track.
#[allow(clippy::too_many_arguments)]
fn render_photo_segment(
    plan: &RenderPlan,
    clip: &ResolvedClip,
    manifest_dir: &Path,
    work_dir: &Path,
    output: &Path,
    ffmpeg_threads: usize,
    bake_project_text: bool,
) -> Result<()> {
    let mut filter_steps = Vec::new();
    let mut current_label = "[0:v]".to_string();

    // 1. Fit source image to target WxH canvas.
    let (fit_graph, fitted_label) = build_fit_filter(&current_label, plan.width, plan.height, clip.fit);
    filter_steps.push(fit_graph);
    current_label = fitted_label;

    // 2. Apply Ken Burns zoompan (pre-upscaled to suppress integer-crop wobble) or static fps.
    let use_ken_burns = clip.ken_burns.enabled && clip.ken_burns.zoom > 1.0;
    if use_ken_burns {
        let frames = ((clip.segment_duration * plan.fps as f32).round() as u32).max(1);
        let denom = frames.saturating_sub(1).max(1);
        let zoom = clip.ken_burns.zoom;
        let zoom_in = match clip.ken_burns.direction {
            KenBurnsDirection::In => true,
            KenBurnsDirection::Out => false,
            KenBurnsDirection::Auto => clip.index % 2 == 1,
        };
        let zoom_expr = if zoom_in {
            format!("1+({zoom:.4}-1)*on/{denom}")
        } else {
            format!("{zoom:.4}-({zoom:.4}-1)*on/{denom}")
        };

        let scale_factor = match clip.ken_burns.quality {
            KenBurnsQuality::Normal => 2u32,
            KenBurnsQuality::High => 4u32,
        };
        // Cap pre-upscale at 8K on the longest edge so 4K outputs don't allocate 16K buffers.
        let max_edge = 8192u32;
        let mut up_w = plan.width.saturating_mul(scale_factor);
        let mut up_h = plan.height.saturating_mul(scale_factor);
        let longest = up_w.max(up_h);
        if longest > max_edge {
            let ratio = max_edge as f64 / longest as f64;
            up_w = ((up_w as f64 * ratio).round() as u32).max(plan.width) & !1;
            up_h = ((up_h as f64 * ratio).round() as u32).max(plan.height) & !1;
        }

        let kb_label = "[vkb]".to_string();
        filter_steps.push(format!(
            "{current_label}scale={up_w}:{up_h}:flags=lanczos,zoompan=z='{zoom_expr}':x='iw/2-(iw/zoom/2)':y='ih/2-(ih/zoom/2)':d={frames}:s={}x{}:fps={}{kb_label}",
            plan.width, plan.height, plan.fps
        ));
        current_label = kb_label;
    } else {
        let fps_label = "[vfps]".to_string();
        filter_steps.push(format!("{current_label}fps={}{fps_label}", plan.fps));
        current_label = fps_label;
    }

    // 3. Apply clip-level and (if hard cuts) project-level text overlays.
    let final_label = append_text_overlays(
        &mut filter_steps,
        &current_label,
        plan,
        clip,
        manifest_dir,
        work_dir,
        bake_project_text,
    )?;

    let filter_complex = filter_steps.join(";");
    let duration_str = format!("{:.3}", clip.segment_duration);
    let threads_str = ffmpeg_threads.to_string();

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

    // Static photos need `-loop 1` so FFmpeg produces frames for the full duration.
    if !use_ken_burns {
        args.push("-loop".to_string());
        args.push("1".to_string());
    }

    if use_ken_burns && clip.ken_burns.quality == KenBurnsQuality::High {
        args.push("-sws_flags".to_string());
        args.push("bicubic".to_string());
    }

    args.extend([
        "-i".to_string(),
        clip.src_path.to_string_lossy().to_string(),
        "-f".to_string(),
        "lavfi".to_string(),
        "-i".to_string(),
        "anullsrc=channel_layout=stereo:sample_rate=48000".to_string(),
        "-filter_complex".to_string(),
        filter_complex,
        "-map".to_string(),
        final_label,
        "-map".to_string(),
        "1:a".to_string(),
        "-t".to_string(),
        duration_str,
        "-c:v".to_string(),
        "libx264".to_string(),
        "-preset".to_string(),
        "medium".to_string(),
        "-crf".to_string(),
        "18".to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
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
    run_ffmpeg(&arg_refs).with_context(|| {
        format!(
            "failed to render photo clip #{} ('{}')",
            clip.index,
            clip.src_path.display()
        )
    })
}

/// Renders a video clip with `trim_start`, `duration`, configured `fit` mode, text overlays,
/// and normalized audio (`none` -> silent track, `keep`/`duck` -> original audio if present).
#[allow(clippy::too_many_arguments)]
fn render_video_segment(
    plan: &RenderPlan,
    clip: &ResolvedClip,
    manifest_dir: &Path,
    work_dir: &Path,
    output: &Path,
    ffmpeg_threads: usize,
    bake_project_text: bool,
) -> Result<()> {
    let mut filter_steps = Vec::new();
    let (fit_graph, fitted_label) = build_fit_filter("[0:v]", plan.width, plan.height, clip.fit);
    filter_steps.push(fit_graph);

    let fps_label = "[vfps]".to_string();
    filter_steps.push(format!("{fitted_label}fps={}{fps_label}", plan.fps));

    let final_v_label = append_text_overlays(
        &mut filter_steps,
        &fps_label,
        plan,
        clip,
        manifest_dir,
        work_dir,
        bake_project_text,
    )?;

    let keep_original_audio =
        clip.audio != VideoAudioMode::None && video_has_audio_stream(&clip.src_path);

    let audio_map = if keep_original_audio {
        filter_steps.push("[0:a:0]aresample=48000,aformat=channel_layouts=stereo[aout]".to_string());
        "[aout]".to_string()
    } else {
        "1:a".to_string()
    };

    let filter_complex = filter_steps.join(";");
    let duration_str = format!("{:.3}", clip.segment_duration);
    let trim_str = format!("{:.3}", clip.trim_start);
    let threads_str = ffmpeg_threads.to_string();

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

    if clip.trim_start > 0.0 {
        args.push("-ss".to_string());
        args.push(trim_str);
    }

    args.extend([
        "-t".to_string(),
        duration_str.clone(),
        "-i".to_string(),
        clip.src_path.to_string_lossy().to_string(),
    ]);

    if !keep_original_audio {
        args.extend([
            "-f".to_string(),
            "lavfi".to_string(),
            "-i".to_string(),
            "anullsrc=channel_layout=stereo:sample_rate=48000".to_string(),
        ]);
    }

    args.extend([
        "-filter_complex".to_string(),
        filter_complex,
        "-map".to_string(),
        final_v_label,
        "-map".to_string(),
        audio_map,
        "-t".to_string(),
        duration_str,
        "-c:v".to_string(),
        "libx264".to_string(),
        "-preset".to_string(),
        "medium".to_string(),
        "-crf".to_string(),
        "18".to_string(),
        "-pix_fmt".to_string(),
        "yuv420p".to_string(),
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
    run_ffmpeg(&arg_refs).with_context(|| {
        format!(
            "failed to render video clip #{} ('{}')",
            clip.index,
            clip.src_path.display()
        )
    })
}

/// Builds the FFmpeg filter graph fragment that fits `input_label` into `width`x`height`
/// according to `fit`, returning `(filter_fragment, output_label)`.
fn build_fit_filter(
    input_label: &str,
    width: u32,
    height: u32,
    fit: FitMode,
) -> (String, String) {
    let out_label = "[vfitted]".to_string();
    let fragment = match fit {
        FitMode::Crop => format!(
            "{input_label}scale={width}:{height}:force_original_aspect_ratio=increase,crop={width}:{height},setsar=1{out_label}"
        ),
        FitMode::Pad => format!(
            "{input_label}scale={width}:{height}:force_original_aspect_ratio=decrease,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1{out_label}"
        ),
        FitMode::BlurPillarbox => format!(
            "{input_label}split=2[bg][fg];[bg]scale={width}:{height}:force_original_aspect_ratio=increase,crop={width}:{height},gblur=sigma=20[bg_blur];[fg]scale={width}:{height}:force_original_aspect_ratio=decrease[fg_fit];[bg_blur][fg_fit]overlay=(W-w)/2:(H-h)/2,setsar=1{out_label}"
        ),
    };
    (fragment, out_label)
}

/// Appends clip-level and optional Stage-1 project-level `drawtext` filters onto `filter_steps`.
fn append_text_overlays(
    filter_steps: &mut Vec<String>,
    start_label: &str,
    plan: &RenderPlan,
    clip: &ResolvedClip,
    manifest_dir: &Path,
    work_dir: &Path,
    bake_project_text: bool,
) -> Result<String> {
    let mut current = start_label.to_string();

    if let Some(text) = &clip.text {
        let text_file = work_dir.join(format!("clip_text_{:05}.txt", clip.index));
        let dt = build_drawtext_filter(text, &text_file, manifest_dir)?;
        let next = "[vtxt]".to_string();
        filter_steps.push(format!("{current}{dt}{next}"));
        current = next;
    }

    // Per-clip resolved `project.text` (when it uses clip-scoped placeholders like `{_filename}`),
    // or static `plan.project_text` when baked into Stage 1 for hard cuts.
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
        let dt = build_drawtext_filter(project_text, &proj_file, manifest_dir)?;
        let next = "[vproj]".to_string();
        filter_steps.push(format!("{current}{dt}{next}"));
        current = next;
    }

    Ok(current)
}

/// Probes whether `path` contains at least one audio stream via `ffprobe`.
fn video_has_audio_stream(path: &Path) -> bool {
    Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "a:0",
            "-show_entries",
            "stream=codec_type",
            "-of",
            "csv=p=0",
        ])
        .arg(path)
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}
