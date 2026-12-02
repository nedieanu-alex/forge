//! `--screenshot`: ask egui for a screenshot after N frames, save it as PNG, then close.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use anyhow::Context as _;

/// Wall-clock limit after which the process exits with code 2 if no image arrived.
pub const WATCHDOG: Duration = Duration::from_secs(20);

const PENDING: u8 = 0;
const DONE: u8 = 1;
const FAILED: u8 = 2;

/// Shared result flag, readable after the window closed.
#[derive(Clone, Debug)]
pub struct ScreenshotStatus(Arc<AtomicU8>);

impl ScreenshotStatus {
    /// True when saving failed or the watchdog fired.
    pub fn is_failed(&self) -> bool {
        self.0.load(Ordering::SeqCst) == FAILED
    }
}

/// Drives the screenshot request from inside the app's frame loop.
pub struct ScreenshotDriver {
    path: PathBuf,
    after_frames: u32,
    frames: u32,
    requested: bool,
    rx: Option<Receiver<Arc<egui::ColorImage>>>,
    status: ScreenshotStatus,
}

impl ScreenshotDriver {
    /// Create the driver and start the wall-clock watchdog thread.
    pub fn new(path: PathBuf, after_frames: u32) -> Self {
        let status = ScreenshotStatus(Arc::new(AtomicU8::new(PENDING)));
        let watched = status.clone();
        std::thread::spawn(move || {
            let step = Duration::from_millis(100);
            let mut waited = Duration::ZERO;
            while waited < WATCHDOG {
                if watched.0.load(Ordering::SeqCst) != PENDING {
                    return;
                }
                std::thread::sleep(step);
                waited += step;
            }
            tracing::error!("screenshot watchdog: no image after {WATCHDOG:?}");
            std::process::exit(2);
        });
        Self {
            path,
            after_frames,
            frames: 0,
            requested: false,
            rx: None,
            status,
        }
    }

    /// A handle to read the outcome after `run_native` returned.
    pub fn status(&self) -> ScreenshotStatus {
        self.status.clone()
    }

    /// Call once per frame. Requests the screenshot at frame N, saves it when it arrives
    /// and then closes the window.
    pub fn on_frame(&mut self, ctx: &egui::Context) {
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
                        self.status.0.store(DONE, Ordering::SeqCst);
                    }
                    Err(err) => {
                        tracing::error!("screenshot failed: {err:#}");
                        self.status.0.store(FAILED, Ordering::SeqCst);
                    }
                }
                self.rx = None;
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            Err(TryRecvError::Empty) => ctx.request_repaint(),
            Err(TryRecvError::Disconnected) => {
                self.status.0.store(FAILED, Ordering::SeqCst);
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
