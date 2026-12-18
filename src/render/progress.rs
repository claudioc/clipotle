use std::io::{self, IsTerminal, Write};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

/// Lightweight, thread-safe terminal progress bar for parallel Stage 1 / Stage 2 work.
pub struct ProgressBar {
    label: String,
    total: usize,
    done: AtomicUsize,
    cached: AtomicUsize,
    started: Instant,
    is_tty: bool,
    draw_lock: Mutex<()>,
}

impl ProgressBar {
    /// Creates and immediately draws a new progress bar at `0 / total`.
    pub fn new(label: impl Into<String>, total: usize) -> Self {
        let bar = Self {
            label: label.into(),
            total: total.max(1),
            done: AtomicUsize::new(0),
            cached: AtomicUsize::new(0),
            started: Instant::now(),
            is_tty: io::stderr().is_terminal(),
            draw_lock: Mutex::new(()),
        };
        bar.render();
        bar
    }

    /// Advances the completed count by 1 (and optionally the cache-hit count) and redraws.
    pub fn inc(&self, cache_hit: bool) {
        self.done.fetch_add(1, Ordering::Relaxed);
        if cache_hit {
            self.cached.fetch_add(1, Ordering::Relaxed);
        }
        self.render();
    }

    /// Sets the completed count directly (clamped to `total`) and redraws.
    pub fn set(&self, value: usize) {
        self.done.store(value.min(self.total), Ordering::Relaxed);
        self.render();
    }

    /// Marks the bar as 100% complete and prints a trailing newline when attached to a TTY.
    pub fn finish(&self) {
        self.done.store(self.total, Ordering::Relaxed);
        self.render();
        if self.is_tty {
            let _guard = self.draw_lock.lock();
            let mut err = io::stderr().lock();
            let _ = writeln!(err);
            let _ = err.flush();
        }
    }

    /// Draws the current bar state to stderr (only overwrites in-place on interactive TTYs).
    fn render(&self) {
        if !self.is_tty {
            return;
        }
        let _guard = self.draw_lock.lock();
        let done = self.done.load(Ordering::Relaxed).min(self.total);
        let cached = self.cached.load(Ordering::Relaxed);
        let elapsed = self.started.elapsed().as_secs();
        let mins = elapsed / 60;
        let secs = elapsed % 60;

        let width = 24usize;
        let filled = (done * width) / self.total;
        let empty = width - filled;
        let pct = (done * 100) / self.total;

        let cache_note = if cached > 0 {
            format!(" ({cached} cached)")
        } else {
            String::new()
        };

        let mut err = io::stderr().lock();
        let _ = write!(
            err,
            "\r{} [{}{}] {:3}% {}/{}{} [{:02}:{:02}]",
            self.label,
            "█".repeat(filled),
            "░".repeat(empty),
            pct,
            done,
            self.total,
            cache_note,
            mins,
            secs,
        );
        let _ = err.flush();
    }
}
