//! `--screenshot`: ask egui for a screenshot after N frames, save it as PNG, then close.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context as _;

/// Wall-clock limit after which the watchdog asks the window to close (exit code 2).
pub const WATCHDOG: Duration = Duration::from_secs(20);

/// After the watchdog asked the window to close, how long the event loop gets before the
/// watchdog thread ends the process itself.
pub const HARD_EXIT_GRACE: Duration = Duration::from_secs(3);

const PENDING: u8 = 0;
const DONE: u8 = 1;
const FAILED: u8 = 2;
const TIMED_OUT: u8 = 3;

/// Shared result flag, readable after the window closed.
#[derive(Clone, Debug)]
pub struct ScreenshotStatus(Arc<AtomicU8>);

impl ScreenshotStatus {
    /// True when saving failed or the watchdog fired.
    pub fn is_failed(&self) -> bool {
        matches!(self.0.load(Ordering::SeqCst), FAILED | TIMED_OUT)
    }

    /// True when the watchdog fired before an image arrived.
    pub fn is_timed_out(&self) -> bool {
        self.0.load(Ordering::SeqCst) == TIMED_OUT
    }

    /// Record the outcome unless the status already left pending (a timed-out run stays timed out).
    fn settle(&self, outcome: u8) {
        let _ = self
            .0
            .compare_exchange(PENDING, outcome, Ordering::SeqCst, Ordering::SeqCst);
    }
}

/// The egui context the watchdog may ask to close the window; set once the window exists.
pub type ContextSlot = Arc<OnceLock<egui::Context>>;

/// Start the wall-clock watchdog thread.
///
/// If the status is still pending after `timeout`, it is set to timed out, logged, and the window
/// is asked to close through `ctx` (`main` then returns exit code 2 after `run_native` returns,
/// so the log is flushed). If the process is still alive `grace` after that (event loop hung),
/// or there is no window to close, `hard_exit` runs (the real one calls `process::exit(2)`).
pub fn spawn_watchdog(
    timeout: Duration,
    grace: Duration,
    status: ScreenshotStatus,
    ctx: ContextSlot,
    hard_exit: impl FnOnce() + Send + 'static,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || {
        let start = Instant::now();
        while start.elapsed() < timeout {
            if status.0.load(Ordering::SeqCst) != PENDING {
                return;
            }
            let left = timeout.saturating_sub(start.elapsed());
            std::thread::sleep(left.min(Duration::from_millis(100)));
        }
        if status
            .0
            .compare_exchange(PENDING, TIMED_OUT, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        tracing::error!("screenshot watchdog: no image after {timeout:?}; closing the window");
        match ctx.get() {
            Some(ctx) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                ctx.request_repaint();
                std::thread::sleep(grace);
                tracing::error!("screenshot watchdog: window still open after {grace:?}; exiting");
            }
            // No window yet: nothing to close. Give the log writer a moment, then exit.
            None => std::thread::sleep(Duration::from_millis(300)),
        }
        hard_exit();
    })
}

/// Drives the screenshot request from inside the app's frame loop.
pub struct ScreenshotDriver {
    path: PathBuf,
    after_frames: u32,
    frames: u32,
    requested: bool,
    rx: Option<Receiver<Arc<egui::ColorImage>>>,
    status: ScreenshotStatus,
    ctx: ContextSlot,
}

impl ScreenshotDriver {
    /// Create the driver and start the wall-clock watchdog thread.
    pub fn new(path: PathBuf, after_frames: u32) -> Self {
        Self::with_watchdog(path, after_frames, WATCHDOG, HARD_EXIT_GRACE, || {
            std::process::exit(2)
        })
    }

    /// Like [`new`](Self::new) with an injectable timeout, grace period and last-resort exit.
    pub fn with_watchdog(
        path: PathBuf,
        after_frames: u32,
        timeout: Duration,
        grace: Duration,
        hard_exit: impl FnOnce() + Send + 'static,
    ) -> Self {
        let status = ScreenshotStatus(Arc::new(AtomicU8::new(PENDING)));
        let ctx: ContextSlot = Arc::new(OnceLock::new());
        spawn_watchdog(timeout, grace, status.clone(), ctx.clone(), hard_exit);
        Self {
            path,
            after_frames,
            frames: 0,
            requested: false,
            rx: None,
            status,
            ctx,
        }
    }

    /// Tell the watchdog which window to close (idempotent; `on_frame` also does it).
    pub fn attach(&self, ctx: &egui::Context) {
        let _ = self.ctx.set(ctx.clone());
    }

    /// A handle to read the outcome after `run_native` returned.
    pub fn status(&self) -> ScreenshotStatus {
        self.status.clone()
    }

    /// Call once per frame. Requests the screenshot at frame N, saves it when it arrives
    /// and then closes the window.
    pub fn on_frame(&mut self, ctx: &egui::Context) {
        self.attach(ctx);
        self.frames += 1;
        if !self.requested && self.frames >= self.after_frames {
            let (tx, rx) = channel();
            self.rx = Some(rx);
            self.requested = true;
            ctx.request_screenshot(move |image| {
                let _ = tx.send(image);
            });
        }
        let Some(rx) = &self.rx else {
            ctx.request_repaint();
            return;
        };
        match rx.try_recv() {
            Ok(image) => {
                match save_png(&image, &self.path) {
                    Ok(()) => {
                        let [w, h] = image.resolution();
                        tracing::info!(
                            path = %self.path.display(),
                            width = w,
                            height = h,
                            "screenshot saved"
                        );
                        self.status.settle(DONE);
                    }
                    Err(err) => {
                        tracing::error!("screenshot failed: {err:#}");
                        self.status.settle(FAILED);
                    }
                }
                self.rx = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(TryRecvError::Empty) => ctx.request_repaint(),
            Err(TryRecvError::Disconnected) => {
                self.status.settle(FAILED);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::items_after_test_module)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let exe = std::env::current_exe().expect("test exe path");
        let base = exe
            .parent()
            .expect("deps dir")
            .join("forge-app-scratch-shot")
            .join(name);
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).expect("create scratch");
        base
    }

    fn image(w: usize, h: usize) -> egui::ColorImage {
        egui::ColorImage::filled([w, h], egui::Color32::TRANSPARENT)
    }

    fn pending_status() -> ScreenshotStatus {
        ScreenshotStatus(Arc::new(AtomicU8::new(PENDING)))
    }

    /// Run empty headless passes until a `Close` viewport command shows up (or give up).
    fn close_requested(ctx: &egui::Context) -> bool {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            let mut out = ctx.run_ui(egui::RawInput::default(), |_ui| {});
            out.textures_delta.clear();
            let closed = out
                .viewport_output
                .values()
                .flat_map(|v| v.commands.iter())
                .any(|c| matches!(c, egui::ViewportCommand::Close));
            if closed {
                return true;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        false
    }

    #[test]
    fn watchdog_timeout_sets_flag_and_requests_close_without_exiting() {
        let ctx = egui::Context::default();
        let slot: ContextSlot = Arc::new(OnceLock::new());
        assert!(slot.set(ctx.clone()).is_ok());
        let status = pending_status();
        let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = exited.clone();
        // A long grace: the hard exit must not run while the window may still close itself.
        spawn_watchdog(
            Duration::from_millis(50),
            Duration::from_secs(60),
            status.clone(),
            slot,
            move || flag.store(true, Ordering::SeqCst),
        );
        assert!(
            close_requested(&ctx),
            "watchdog never asked the window to close"
        );
        assert!(status.is_timed_out());
        assert!(status.is_failed(), "a timeout is exit code 2");
        assert!(
            !exited.load(Ordering::SeqCst),
            "must not exit straight from the thread"
        );
    }

    #[test]
    fn watchdog_hard_exits_when_the_window_does_not_close() {
        let ctx = egui::Context::default();
        let slot: ContextSlot = Arc::new(OnceLock::new());
        assert!(slot.set(ctx).is_ok());
        let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = exited.clone();
        let handle = spawn_watchdog(
            Duration::from_millis(20),
            Duration::from_millis(50),
            pending_status(),
            slot,
            move || flag.store(true, Ordering::SeqCst),
        );
        handle.join().expect("watchdog thread");
        assert!(
            exited.load(Ordering::SeqCst),
            "fallback exit must run after the grace"
        );
    }

    #[test]
    fn watchdog_without_a_window_goes_straight_to_the_fallback_exit() {
        let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = exited.clone();
        let status = pending_status();
        let handle = spawn_watchdog(
            Duration::from_millis(20),
            Duration::from_secs(60),
            status.clone(),
            Arc::new(OnceLock::new()),
            move || flag.store(true, Ordering::SeqCst),
        );
        handle.join().expect("watchdog thread");
        assert!(exited.load(Ordering::SeqCst));
        assert!(status.is_timed_out());
    }

    #[test]
    fn watchdog_stands_down_when_the_screenshot_finished() {
        let status = pending_status();
        let exited = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = exited.clone();
        let handle = spawn_watchdog(
            Duration::from_millis(300),
            Duration::from_millis(10),
            status.clone(),
            Arc::new(OnceLock::new()),
            move || flag.store(true, Ordering::SeqCst),
        );
        status.settle(DONE);
        handle.join().expect("watchdog thread");
        assert!(!exited.load(Ordering::SeqCst));
        assert!(!status.is_timed_out() && !status.is_failed());
    }

    #[test]
    fn a_late_image_does_not_hide_a_timeout() {
        let status = pending_status();
        status.0.store(TIMED_OUT, Ordering::SeqCst);
        status.settle(DONE);
        assert!(status.is_timed_out());
    }

    #[test]
    fn on_frame_gives_the_watchdog_its_window() {
        let ctx = egui::Context::default();
        let mut d = ScreenshotDriver::new(scratch("attach").join("a.png"), 100);
        assert!(d.ctx.get().is_none());
        d.on_frame(&ctx);
        assert!(d.ctx.get().is_some());
        d.status.0.store(DONE, Ordering::SeqCst);
    }

    #[test]
    fn save_png_creates_nested_missing_folders() {
        let path = scratch("nested").join("a").join("b c").join("out.png");
        save_png(&image(8, 4), &path).expect("save");
        let decoded = image::open(&path).expect("decode").into_rgba8();
        assert_eq!(decoded.dimensions(), (8, 4));
        assert_eq!(decoded.get_pixel(0, 0).0, [0, 0, 0, 0]);
    }

    #[test]
    fn save_png_to_relative_bare_file_name_has_no_parent_to_create() {
        // `Path::new("x.png").parent()` is Some(""): must not try to create "".
        let path = scratch("bare").join("x.png");
        save_png(&image(2, 2), &path).expect("save");
        assert!(path.is_file());
    }

    #[test]
    fn save_png_to_impossible_path_is_an_error_not_a_panic() {
        let base = scratch("impossible");
        let file = base.join("plain.txt");
        std::fs::write(&file, b"x").expect("write");
        let err = save_png(&image(2, 2), &file.join("sub").join("out.png")).expect_err("fail");
        assert!(format!("{err:#}").contains("cannot create"), "{err:#}");
        // Writing onto an existing folder is also an error.
        let dir = base.join("is_a_dir.png");
        std::fs::create_dir_all(&dir).expect("dir");
        let err = save_png(&image(2, 2), &dir).expect_err("fail");
        assert!(format!("{err:#}").contains("cannot write"), "{err:#}");
    }

    #[test]
    fn save_png_overwrites_an_existing_file() {
        let path = scratch("overwrite").join("o.png");
        save_png(&image(2, 2), &path).expect("first");
        save_png(&image(6, 3), &path).expect("second");
        assert_eq!(image::open(&path).expect("decode").width(), 6);
    }

    #[test]
    fn frames_are_counted_and_request_waits_for_n() {
        let ctx = egui::Context::default();
        let mut d = ScreenshotDriver::new(scratch("count").join("c.png"), 3);
        d.on_frame(&ctx);
        d.on_frame(&ctx);
        assert_eq!(d.frames, 2);
        assert!(
            !d.requested && d.rx.is_none(),
            "not requested before frame 3"
        );
        d.on_frame(&ctx);
        assert!(d.requested && d.rx.is_some(), "requested at frame 3");
        assert!(!d.status().is_failed());
        // A late frame does not request a second time.
        d.on_frame(&ctx);
        assert_eq!(d.frames, 4);
        // Resolve so the 20 s watchdog thread stops.
        d.status.0.store(DONE, Ordering::SeqCst);
    }

    #[test]
    fn zero_frames_requests_on_the_first_frame() {
        let ctx = egui::Context::default();
        let mut d = ScreenshotDriver::new(scratch("zero").join("z.png"), 0);
        d.on_frame(&ctx);
        assert!(d.requested);
        d.status.0.store(DONE, Ordering::SeqCst);
    }

    #[test]
    fn delivered_image_is_saved_and_marks_done() {
        let ctx = egui::Context::default();
        let path = scratch("deliver").join("d.png");
        let mut d = ScreenshotDriver::new(path.clone(), 1);
        let (tx, rx) = channel();
        d.requested = true;
        d.rx = Some(rx);
        tx.send(Arc::new(image(5, 5))).expect("send");
        d.on_frame(&ctx);
        assert!(path.is_file());
        assert!(!d.status().is_failed());
        assert_eq!(d.status.0.load(Ordering::SeqCst), DONE);
        assert!(d.rx.is_none());
    }

    #[test]
    fn unwritable_target_marks_failed() {
        let ctx = egui::Context::default();
        let base = scratch("unwritable");
        let file = base.join("plain.txt");
        std::fs::write(&file, b"x").expect("write");
        let mut d = ScreenshotDriver::new(file.join("o.png"), 1);
        let (tx, rx) = channel();
        d.requested = true;
        d.rx = Some(rx);
        tx.send(Arc::new(image(2, 2))).expect("send");
        d.on_frame(&ctx);
        assert!(d.status().is_failed(), "exit code 2 path");
    }

    #[test]
    fn dropped_sender_marks_failed() {
        let ctx = egui::Context::default();
        let mut d = ScreenshotDriver::new(scratch("disc").join("x.png"), 1);
        let (tx, rx) = channel::<Arc<egui::ColorImage>>();
        d.requested = true;
        d.rx = Some(rx);
        drop(tx);
        d.on_frame(&ctx);
        assert!(d.status().is_failed());
    }
}

/// Write an egui screenshot as an RGBA PNG.
pub fn save_png(image: &egui::ColorImage, path: &Path) -> anyhow::Result<()> {
    let [w, h] = image.resolution();
    let (w, h) = (
        u32::try_from(w).context("screenshot too wide")?,
        u32::try_from(h).context("screenshot too tall")?,
    );
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    image::save_buffer(path, image.as_raw(), w, h, image::ExtendedColorType::Rgba8)
        .with_context(|| format!("cannot write {}", path.display()))
}
