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

use std::time::Instant;

use anyhow::Context as _;
use clap::Parser as _;
use forge_paths::DataDir;
use forge_ui::Shell;
use tracing::level_filters::LevelFilter;

use crate::cli::Cli;
use crate::screenshot::ScreenshotDriver;

/// Frames rendered before a `--screenshot` is taken, unless `--exit-after-frames` says otherwise.
const DEFAULT_SCREENSHOT_FRAMES: u32 = 30;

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
            // Dark native title bar (winit window theme). The window starts hidden and is shown
            // after the first painted frame, and the system theme is already dark here.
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
const NATIVE_BACKEND: Option<eframe::wgpu::Backends> = Some(eframe::wgpu::Backends::DX12);
#[cfg(target_os = "macos")]
const NATIVE_BACKEND: Option<eframe::wgpu::Backends> = Some(eframe::wgpu::Backends::METAL);
#[cfg(not(any(windows, target_os = "macos")))]
const NATIVE_BACKEND: Option<eframe::wgpu::Backends> = None;

/// wgpu setup: the OS's native backend unless `WGPU_BACKEND` says otherwise.
fn wgpu_configuration() -> eframe::egui_wgpu::WgpuConfiguration {
    let mut config = eframe::egui_wgpu::WgpuConfiguration::default();
    if let (Some(backends), true) = (NATIVE_BACKEND, std::env::var_os("WGPU_BACKEND").is_none())
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut config.wgpu_setup
    {
        setup.instance_descriptor.backends = backends;
    }
    config
}

fn main() -> anyhow::Result<()> {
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

    let screenshot = cli.screenshot.map(|path| {
        ScreenshotDriver::new(
            path,
            cli.exit_after_frames.unwrap_or(DEFAULT_SCREENSHOT_FRAMES),
        )
    });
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
            tracing::debug!(
                ms = started.elapsed().as_millis() as u64,
                "window and GPU ready"
            );
            log_adapter(cc);
            let shell = Shell::new(&cc.egui_ctx);
            tracing::debug!(ms = started.elapsed().as_millis() as u64, "shell created");
            Ok(Box::new(ForgeApp {
                shell,
                started,
                frames: 0,
                screenshot: screenshot.take(),
            }))
        }),
    )
    .map_err(|err| anyhow::anyhow!("window failed: {err}"))?;

    if status.is_some_and(|s| s.is_failed()) {
        std::process::exit(2);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::window_icon;

    /// The attribute is compiled out under `cfg(test)`, so check the source line itself...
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

    /// ...and, when a built `forge.exe` sits next to the test binary's `deps` folder, its PE
    /// header: Subsystem 2 is WINDOWS_GUI, 3 would be a console program.
    #[test]
    #[cfg(windows)]
    fn built_forge_exe_is_a_gui_subsystem_program() {
        let Some(exe) = std::env::current_exe()
            .ok()
            .and_then(|p| Some(p.parent()?.parent()?.join("forge.exe")))
            .filter(|p| p.is_file())
        else {
            return; // not built in this run; the source check above still applies
        };
        let bytes = std::fs::read(&exe).expect("read forge.exe");
        let word = |at: usize| u32::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
        let pe = u32::from_le_bytes([bytes[0x3c], bytes[0x3d], bytes[0x3e], bytes[0x3f]]) as usize;
        assert_eq!(&bytes[pe..pe + 4], b"PE\0\0");
        // COFF header is 20 bytes after the signature; Subsystem is at offset 68 of the
        // optional header (same for PE32 and PE32+).
        assert_eq!(
            word(pe + 4 + 20 + 68),
            2,
            "{} is not WINDOWS_GUI",
            exe.display()
        );
    }

    #[test]
    fn window_icon_png_decodes() {
        let icon = window_icon().expect("icon decodes");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
