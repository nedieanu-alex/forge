//! The `forge` binary: wiring only.

mod cli;
mod logging;
mod screenshot;

use anyhow::Context as _;
use clap::Parser as _;
use forge_paths::DataDir;
use forge_ui::Shell;
use tracing::level_filters::LevelFilter;

use crate::cli::Cli;
use crate::screenshot::ScreenshotDriver;

/// Frames rendered before a `--screenshot` is taken, unless `--exit-after-frames` says otherwise.
const DEFAULT_SCREENSHOT_FRAMES: u32 = 30;

struct ForgeApp {
    shell: Shell,
    theme_sent: bool,
    screenshot: Option<ScreenshotDriver>,
}

impl eframe::App for ForgeApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if !self.theme_sent {
            // Dark native title bar (winit window theme).
            ui.ctx()
                .send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
            self.theme_sent = true;
        }
        self.shell.show(ui);
        if let Some(driver) = &mut self.screenshot {
            driver.on_frame(ui.ctx());
        }
    }
}

fn main() -> anyhow::Result<()> {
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

    let icon =
        eframe::icon_data::from_png_bytes(include_bytes!("../../../design/logo/forge-256.png"))
            .context("window icon is not a valid PNG")?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Forge")
            .with_inner_size([1440.0, 900.0])
            .with_min_inner_size([960.0, 600.0])
            .with_icon(icon),
        ..Default::default()
    };

    let screenshot = cli.screenshot.map(|path| {
        ScreenshotDriver::new(
            path,
            cli.exit_after_frames.unwrap_or(DEFAULT_SCREENSHOT_FRAMES),
        )
    });
    let status = screenshot.as_ref().map(ScreenshotDriver::status);
    let mut screenshot = screenshot;

    eframe::run_native(
        "Forge",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ForgeApp {
                shell: Shell::new(&cc.egui_ctx),
                theme_sent: false,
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
