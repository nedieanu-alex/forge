//! The `forge` binary: wiring only.
//!
//! On Windows this is a GUI-subsystem program in every build profile, so no console window opens.
//! Without a console there is no stderr: logging to it is then a silent no-op (std discards writes
//! to a missing handle) and the file log under `--data-dir` carries the output. `--help` and CLI
//! errors print nowhere on Windows for now; errors still exit with a non-zero code.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod cli;
mod logging;
mod screenshot;

use std::ffi::OsStr;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Context as _;
use clap::Parser as _;
use forge_paths::DataDir;
use forge_ui::Shell;
use tracing::level_filters::LevelFilter;

use crate::cli::Cli;
use crate::screenshot::{ScreenshotDriver, ScreenshotStatus};

/// The window icon, embedded from the design folder.
const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../../design/logo/forge-256.png");

/// Decode the window icon PNG to RGBA for the OS.
fn window_icon() -> anyhow::Result<egui::IconData> {
    let img = image::load_from_memory_with_format(WINDOW_ICON_PNG, image::ImageFormat::Png)
        .context("window icon is not a valid PNG")?
        .into_rgba8();
    let (width, height) = img.dimensions();
    Ok(egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    })
}

struct ForgeApp {
    shell: Shell,
    started: Instant,
    frames: u32,
    screenshot: Option<ScreenshotDriver>,
}

impl eframe::App for ForgeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if self.frames == 0 {
            // Dark native title bar (winit window theme), set on the first frame. The window is
            // already visible at this point, so the OS bar may show light for one frame.
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
            tracing::info!(
                startup_ms = self.started.elapsed().as_millis() as u64,
                "first frame: process start to first ui pass"
            );
        } else if self.frames == 1 {
            tracing::info!(
                startup_ms = self.started.elapsed().as_millis() as u64,
                "second frame: first frame has been presented"
            );
        }
        self.frames = self.frames.saturating_add(1);
        self.shell.show(ui);
        if let Some(driver) = &mut self.screenshot {
            // Screenshot mode only: render back to back so N frames cost N frames of work, not N
            // repaint intervals. Normal mode never repaints in a loop (idle CPU stays near 0).
            ui.ctx().request_repaint();
            driver.on_frame(ui.ctx());
        }
    }
}

/// Log which GPU adapter wgpu picked (CI diagnoses missing GPUs from this line).
fn log_adapter(cc: &eframe::CreationContext<'_>) {
    let Some(state) = &cc.wgpu_render_state else {
        tracing::warn!("no wgpu render state");
        return;
    };
    let info = state.adapter.get_info();
    tracing::info!(
        name = %info.name,
        backend = ?info.backend,
        device_type = ?info.device_type,
        driver = %info.driver,
        available = state.available_adapters.len(),
        "wgpu adapter"
    );
    for other in &state.available_adapters {
        let other = other.get_info();
        tracing::debug!(
            name = %other.name,
            backend = ?other.backend,
            device_type = ?other.device_type,
            "wgpu adapter available"
        );
    }
}

/// The native GPU API of this OS. Asking wgpu for only this one skips probing Vulkan and GL
/// drivers at startup (about 100 ms here) and avoids overlay layers hooking into Vulkan.
/// DX12 also has a software adapter (WARP), which GPU-less CI runners use.
#[cfg(windows)]
const DEFAULT_BACKENDS: eframe::wgpu::Backends = eframe::wgpu::Backends::DX12;
#[cfg(target_os = "macos")]
const DEFAULT_BACKENDS: eframe::wgpu::Backends = eframe::wgpu::Backends::METAL;
#[cfg(not(any(windows, target_os = "macos")))]
const DEFAULT_BACKENDS: eframe::wgpu::Backends =
    eframe::wgpu::Backends::PRIMARY.union(eframe::wgpu::Backends::GL);

/// The wgpu backends to ask for: the OS's native one, unless `WGPU_BACKEND` (passed in as
/// `override_`) names valid ones. An invalid or empty override logs a warning and falls back.
fn backends_for(override_: Option<&OsStr>) -> eframe::wgpu::Backends {
    let Some(raw) = override_ else {
        return DEFAULT_BACKENDS;
    };
    match raw
        .to_str()
        .map(eframe::wgpu::Backends::from_comma_list)
        .filter(|backends| !backends.is_empty())
    {
        Some(backends) => backends,
        None => {
            tracing::warn!(
                value = %raw.to_string_lossy(),
                "ignoring WGPU_BACKEND: no valid backend name; using the default for this OS"
            );
            DEFAULT_BACKENDS
        }
    }
}

/// wgpu setup: the OS's native backend unless `WGPU_BACKEND` says otherwise.
fn wgpu_configuration() -> eframe::egui_wgpu::WgpuConfiguration {
    let mut config = eframe::egui_wgpu::WgpuConfiguration::default();
    if let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup {
        let backends = std::env::var_os("WGPU_BACKEND");
        setup.instance_descriptor.backends = backends_for(backends.as_deref());
    }
    config
}

/// Exit code of the process: 2 when the screenshot failed or the watchdog fired, else 0.
fn exit_code(status: Option<&ScreenshotStatus>) -> ExitCode {
    if status.is_some_and(ScreenshotStatus::is_failed) {
        ExitCode::from(2)
    } else {
        ExitCode::SUCCESS
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(err) => {
            // No console in the GUI build: stderr is a no-op there, the file log has the details.
            eprintln!("forge: {err:#}");
            ExitCode::FAILURE
        }
    }
}

/// Everything `main` does. The log guard lives in here, so it is dropped (and the log file
/// flushed) before the process exit code is returned.
fn run() -> anyhow::Result<ExitCode> {
    let started = Instant::now();
    let cli = Cli::parse();
    let data = cli
        .data_dir
        .as_deref()
        .map(DataDir::from_flag)
        .transpose()
        .context("invalid --data-dir")?;
    let level: LevelFilter = cli
        .log_level
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid --log-level {:?}", cli.log_level))?;
    let _log = logging::init(data.as_ref(), level)?;

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Forge")
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([960.0, 600.0]);
    match window_icon() {
        Ok(icon) => viewport = viewport.with_icon(icon),
        Err(err) => tracing::warn!("starting without a window icon: {err:#}"),
    }
    let options = eframe::NativeOptions {
        viewport,
        wgpu_options: wgpu_configuration(),
        ..Default::default()
    };

    let frames = cli.effective_exit_after_frames();
    let screenshot = cli
        .screenshot
        .zip(frames)
        .map(|(path, frames)| ScreenshotDriver::new(path, frames));
    let status = screenshot.as_ref().map(ScreenshotDriver::status);
    tracing::debug!(
        ms = started.elapsed().as_millis() as u64,
        "opening the window"
    );
    let mut screenshot = screenshot;

    eframe::run_native(
        "Forge",
        options,
        Box::new(move |cc| {
            tracing::info!(
                ms = started.elapsed().as_millis() as u64,
                "window and GPU ready"
            );
            log_adapter(cc);
            let shell = Shell::new(&cc.egui_ctx);
            tracing::info!(ms = started.elapsed().as_millis() as u64, "shell created");
            if let Some(driver) = &screenshot {
                driver.attach(&cc.egui_ctx);
            }
            Ok(Box::new(ForgeApp {
                shell,
                started,
                frames: 0,
                screenshot: screenshot.take(),
            }))
        }),
    )
    .map_err(|err| {
        // The GUI-subsystem exe has no stderr, so the file log is the only place this lands.
        tracing::error!("window failed: {err}");
        anyhow::anyhow!("window failed: {err}")
    })?;

    if status.as_ref().is_some_and(ScreenshotStatus::is_timed_out) {
        tracing::error!("exiting with code 2: the screenshot watchdog fired");
    }
    Ok(exit_code(status.as_ref()))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    /// The attribute is compiled out under `cfg(test)`, so check the source line itself. The built
    /// exe is checked in `tests/gui_subsystem.rs`.
    #[test]
    #[cfg(windows)]
    fn main_rs_declares_windows_gui_subsystem() {
        let src = include_str!("main.rs");
        assert!(
            src.lines().any(|l| l.trim_start()
                == r#"#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]"#),
            "main.rs must keep the windows_subsystem attribute (no console window)"
        );
    }

    #[test]
    #[cfg(windows)]
    fn no_override_means_dx12_on_windows() {
        assert_eq!(backends_for(None), eframe::wgpu::Backends::DX12);
    }

    #[test]
    #[cfg(target_os = "macos")]
    fn no_override_means_metal_on_macos() {
        assert_eq!(backends_for(None), eframe::wgpu::Backends::METAL);
    }

    #[test]
    fn valid_overrides_are_used() {
        use eframe::wgpu::Backends;
        assert_eq!(backends_for(Some(OsStr::new("vulkan"))), Backends::VULKAN);
        assert_eq!(
            backends_for(Some(OsStr::new("GL, DX12"))),
            Backends::GL | Backends::DX12
        );
        assert_eq!(backends_for(Some(OsStr::new("metal"))), Backends::METAL);
    }

    #[test]
    fn invalid_overrides_fall_back_to_the_default_without_panicking() {
        for bad in ["", "banana", " , ", "dx11"] {
            assert_eq!(
                backends_for(Some(OsStr::new(bad))),
                DEFAULT_BACKENDS,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn exit_code_is_two_only_for_failed_or_timed_out_screenshots() {
        use std::process::ExitCode;
        assert_eq!(
            format!("{:?}", exit_code(None)),
            format!("{:?}", ExitCode::SUCCESS)
        );
        // No-op fallback exit: a test must never arm the real `process::exit(2)` watchdog.
        let driver = ScreenshotDriver::with_watchdog(
            std::path::PathBuf::from("unused.png"),
            1,
            Duration::from_secs(3600),
            Duration::from_millis(10),
            || {},
        );
        let status = driver.status();
        assert_eq!(
            format!("{:?}", exit_code(Some(&status))),
            format!("{:?}", ExitCode::SUCCESS),
            "a pending screenshot is not a failure"
        );
        // A watchdog that fired (no window attached, no-op fallback exit) means exit code 2.
        let timed_out = ScreenshotDriver::with_watchdog(
            std::path::PathBuf::from("unused.png"),
            1,
            Duration::from_millis(10),
            Duration::from_millis(10),
            || {},
        )
        .status();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !timed_out.is_timed_out() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            format!("{:?}", exit_code(Some(&timed_out))),
            format!("{:?}", ExitCode::from(2))
        );
    }

    #[test]
    fn window_icon_png_decodes() {
        let icon = window_icon().expect("icon decodes");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
