# ADR-0005: Distribution Strategy for End Users

- **Status:** Accepted
- **Date:** 2026-12-19
- **Related:** [ADR-0001: Core Architecture and FFmpeg Pipeline](./0001-architecture-and-pipeline.md)

## Context

`clipotle` currently requires users to clone the repository, install a Rust toolchain, and compile from source (`cargo build --release`), in addition to installing FFmpeg (`ffmpeg` and `ffprobe`) with `drawtext`, `fontconfig`, and H.264 encoder support.

At the same time, the existing GitHub Actions workflow (`.github/workflows/ci.yml`) runs tests and builds on Linux (and on macOS only via manual `workflow_dispatch`), and creates a GitHub Release when `package.version` advances on `main`, without attaching any compiled binaries.

Users who do not write Rust should be able to install and run `clipotle` without cloning the repository or installing `cargo`.

## Decision

Adopt a phased distribution strategy built around precompiled binaries and external FFmpeg:

### Phase 1: Precompiled Binaries on GitHub Releases (immediate)

- Extend `.github/workflows/ci.yml` so that whenever `tag-release` creates a new GitHub Release, it also builds and uploads release archives with SHA256 checksums:
  - `clipotle-<version>-x86_64-unknown-linux-gnu.tar.gz` (built on `ubuntu-latest`)
  - `clipotle-<version>-aarch64-apple-darwin.tar.gz` (built on `macos-latest`)
- Each archive contains the `clipotle` binary, `README.md`, and `LICENSE`.
- Checksums are published alongside each archive (`.sha256` files or a combined `SHA256SUMS.txt`).
- Users install FFmpeg separately using platform package managers (`brew install ffmpeg-full`, `apt install ffmpeg fontconfig`, `winget install Gyan.FFmpeg`) and verify their setup with `clipotle doctor`.

### Phase 2: Homebrew Tap (planned)

- Publish a separate `claudioc/homebrew-tap` repository with `Formula/clipotle.rb` pointing at the GitHub Release tarballs and SHA256 checksums.
- Declare `ffmpeg-full` as a dependency on macOS so `drawtext`, `fontconfig`, and HEIC support work out of the box (accounting for `ffmpeg-full` being keg-only).
- This gives macOS and Linux users a single-command install (`brew install claudioc/tap/clipotle`) and avoids Gatekeeper quarantine friction on macOS.

### Phase 3: Optional Additional Channels (as needed)

- Consider `cargo-dist` or a lightweight shell installer (`curl | sh`) if cross-platform matrix maintenance grows (for example, Windows or Intel macOS binaries).
- Consider publishing to `crates.io` (`cargo install clipotle`) as a convenience for Rust users.

## Alternatives Rejected

- **Bundling FFmpeg inside `clipotle` releases:** significantly inflates archive sizes, duplicates platform maintenance, and introduces licensing complexity (for example, GPL compliance when shipping `libx264`).
- **Immediate Apple Developer notarization:** requires a paid Apple Developer account and signing setup in CI. Relying on Homebrew in Phase 2 avoids Gatekeeper warnings for most macOS users without adding signing overhead.

## Consequences

- **Positive:**
  - Non-Rust users can download a ready-to-run binary directly from GitHub Releases in Phase 1.
  - Phase 1 produces the exact tarballs and SHA256 checksums required by the Homebrew formula in Phase 2.
  - Keeping FFmpeg external keeps binaries small, license-clean, and compatible with system hardware encoders.
- **Tradeoffs:**
  - CI runs a macOS build on releases (only when `package.version` advances on `main`, not on every push/PR, to keep CI time and cost low).
  - Users installing directly from a GitHub Release archive still need to install FFmpeg themselves and, on macOS, clear the quarantine attribute if downloaded via a browser.
