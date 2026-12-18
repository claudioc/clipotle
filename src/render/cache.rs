use crate::manifest::KenBurnsDirection;
use crate::render::ResolvedEncoder;
use crate::resolve::{RenderPlan, ResolvedClip, ResolvedText};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// Cache format version; bump whenever Stage 1 encoding/filter logic changes.
const CACHE_SCHEMA_VERSION: &str = "stage1-v3";

/// Computes a deterministic 128-bit FNV-1a hex key for a Stage 1 segment, incorporating
/// source file metadata (size + mtime) and every setting that affects its rendered output.
pub fn compute_segment_cache_key(
    plan: &RenderPlan,
    clip: &ResolvedClip,
    encoder: ResolvedEncoder,
    bake_project_text: bool,
) -> String {
    let mut h = Fnv1a128::new();
    h.update(CACHE_SCHEMA_VERSION);
    h.update(&encoder.cache_tag());

    // Source identity and modification fingerprint.
    let canonical = fs::canonicalize(&clip.src_path).unwrap_or_else(|_| clip.src_path.clone());
    h.update(&canonical.to_string_lossy());
    if let Ok(meta) = fs::metadata(&clip.src_path) {
        h.update(&meta.len().to_string());
        if let Ok(mtime) = meta.modified()
            && let Ok(dur) = mtime.duration_since(UNIX_EPOCH)
        {
            h.update(&dur.as_secs().to_string());
            h.update(&dur.subsec_nanos().to_string());
        }
    }

    // Output video format and clip timing/fit settings.
    h.update(&format!(
        "{}x{}@{}|{:?}|{:.4}|{:.4}|{:?}|{:?}",
        plan.width,
        plan.height,
        plan.fps,
        clip.kind,
        clip.segment_duration,
        clip.trim_start,
        clip.fit,
        clip.audio
    ));

    // Effective Ken Burns settings (resolve `Auto` parity based on clip index).
    let effective_dir = match clip.ken_burns.direction {
        KenBurnsDirection::Auto => {
            if clip.index % 2 == 1 {
                "in"
            } else {
                "out"
            }
        }
        KenBurnsDirection::In => "in",
        KenBurnsDirection::Out => "out",
    };
    h.update(&format!(
        "kb:{}:{:.4}:{}:{:?}",
        clip.ken_burns.enabled, clip.ken_burns.zoom, effective_dir, clip.ken_burns.quality
    ));

    // Clip-level text overlays (including per-clip resolved `project.text` if any).
    hash_optional_text(&mut h, clip.text.as_ref());
    hash_optional_text(&mut h, clip.project_text.as_ref());

    // Static project-level text overlay (only when baked into Stage 1).
    h.update(if bake_project_text { "proj:1" } else { "proj:0" });
    if bake_project_text {
        hash_optional_text(&mut h, plan.project_text.as_ref());
    }

    format!("seg_{:032x}", h.finish())
}

/// Returns the `.clipotle-cache` directory path next to the manifest.
pub fn cache_dir_for_manifest(manifest_dir: &Path) -> PathBuf {
    manifest_dir.join(".clipotle-cache")
}

/// Hashes an optional `ResolvedText` deterministically into `h`.
fn hash_optional_text(h: &mut Fnv1a128, text: Option<&ResolvedText>) {
    match text {
        Some(t) => {
            h.update("text:some");
            h.update(&t.content);
            h.update(&format!(
                "{:?}|{}|{}|{}|{}",
                t.position, t.font, t.font_size, t.color, t.margin
            ));
            match &t.text_box {
                Some(b) => h.update(&format!("box:{}:{}", b.color, b.padding)),
                None => h.update("box:none"),
            }
        }
        None => h.update("text:none"),
    }
}

/// Minimal deterministic 128-bit FNV-1a hasher (stable across Rust versions, zero extra deps).
struct Fnv1a128 {
    state: u128,
}

impl Fnv1a128 {
    const OFFSET_BASIS: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013b;

    fn new() -> Self {
        Self {
            state: Self::OFFSET_BASIS,
        }
    }

    fn update(&mut self, data: &str) {
        for &byte in data.as_bytes() {
            self.state ^= u128::from(byte);
            self.state = self.state.wrapping_mul(Self::PRIME);
        }
        // Delimiter prevents accidental concatenation collisions between adjacent fields.
        self.state ^= 0xff;
        self.state = self.state.wrapping_mul(Self::PRIME);
    }

    fn finish(self) -> u128 {
        self.state
    }
}
