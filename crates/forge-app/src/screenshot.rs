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
