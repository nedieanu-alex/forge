//! The `forge` binary: wiring only.
//! On Windows a GUI-subsystem program; which commands attach to a console is D23.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod agent_link;
mod browser_link;
mod cli;
mod daemon_link;
mod data_folder;
mod doctor;
mod index_cli;
mod logging;
mod mcp_serve;
mod perf;
mod screenshot;
#[cfg(feature = "dev-ui-drive")]
mod ui_link;
mod webviews;

use std::ffi::OsStr;
use std::process::ExitCode;
use std::time::Instant;

use anyhow::Context as _;
use clap::Parser as _;
use forge_paths::DataDir;
use forge_ui::Shell;
use tracing::level_filters::LevelFilter;

use crate::cli::{Cli, Command};
use crate::screenshot::{ScreenshotDriver, ScreenshotStatus};

const WINDOW_ICON_PNG: &[u8] = include_bytes!("../../../design/logo/forge-256.png");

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
    picker: Option<std::sync::mpsc::Receiver<PickerResult>>,
    perf: perf::PerfMeter,
    webviews: webviews::WebViews,
    views: Option<browser_link::ViewChannel>,
    native_state: (bool, bool),
    srgb_target: bool,
    #[cfg(feature = "dev-ui-drive")]
    ui_drive: Option<(ui_link::UiLink, ui_link::UiPump)>,
}

/// What a background native picker thread resolved to. `None` means cancelled.
enum PickerResult {
    Folder(Option<std::path::PathBuf>),
    File(Option<std::path::PathBuf>),
    IndexDest(Option<std::path::PathBuf>),
}

/// A native dialog owned by the Forge window, so Windows and macOS keep it in front of the
/// app and modal to it. Without an owner the dialog can open behind the window, which looks
/// exactly like a button that does nothing.
fn owned_dialog(frame: &eframe::Frame, start: Option<std::path::PathBuf>) -> rfd::FileDialog {
    let mut dialog = rfd::FileDialog::new().set_parent(frame);
    if let Some(start) = start
        && start.is_dir()
    {
        dialog = dialog.set_directory(start);
    }
    dialog
}

/// What a picker is choosing, for the log.
#[derive(Clone, Copy, Debug)]
enum PickerKind {
    ProjectFolder,
    AttachFile,
    IndexDest,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerClick {
    OpenDialog,
    /// A dialog is already open: the click must still visibly do something, never nothing.
    FocusOpenDialog,
}

fn picker_click(dialog_open: bool) -> PickerClick {
    if dialog_open {
        PickerClick::FocusOpenDialog
    } else {
        PickerClick::OpenDialog
    }
}

/// Native pickers block; they run on a background thread and report through a channel. The
/// dialog is built on the UI thread so it can take the window as its owner.
fn spawn_picker(
    dialog: rfd::FileDialog,
    kind: PickerKind,
) -> std::sync::mpsc::Receiver<PickerResult> {
    let (tx, rx) = std::sync::mpsc::channel();
    tracing::info!(?kind, "native picker opening");
    let spawned = std::thread::Builder::new()
        .name("forge-picker".into())
        .spawn(move || {
            let picked = match kind {
                PickerKind::AttachFile => dialog.pick_file(),
                _ => dialog.pick_folder(),
            };
            // rfd reports a failed dialog the same way as a cancel, so log both plainly.
            match &picked {
                Some(path) => tracing::info!(?kind, path = %path.display(), "native picker chose"),
                None => tracing::info!(?kind, "native picker closed without a choice"),
            }
            let result = match kind {
                PickerKind::ProjectFolder => PickerResult::Folder(picked),
                PickerKind::AttachFile => PickerResult::File(picked),
                PickerKind::IndexDest => PickerResult::IndexDest(picked),
            };
            let _ = tx.send(result);
        });
    if let Err(error) = spawned {
        tracing::warn!(?kind, %error, "could not start the native picker thread");
    }
    rx
}

impl ForgeApp {
    fn sync_webviews(&mut self, ui: &egui::Ui, frame: &eframe::Frame) {
        let Some(views) = &self.views else {
            return;
        };
        for (tab, message) in self.webviews.apply(frame, views.take()) {
            views.report_failure(tab, message);
        }
        let ctx = ui.ctx();
        let page = self.shell.browser_native_page();
        let covered = page.is_some_and(|page| forge_ui::browser::overlay_covers(ctx, page.rect));
        let press = ui.input(|input| {
            input
                .pointer
                .any_pressed()
                .then(|| input.pointer.press_origin())
                .flatten()
        });
        self.webviews.sync(
            page.filter(|_| !covered).map(|page| (page.tab, page.rect)),
            ctx.pixels_per_point(),
            press,
        );
        let problem = self.webviews.problem();
        let state = (covered, problem.is_some());
        if state != self.native_state {
            ctx.request_repaint();
        }
        self.native_state = state;
        self.shell.set_browser_native_state(covered, problem);
        webviews::open_requested_download(ctx);
    }
}

impl eframe::App for ForgeApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.shell.theme().clear_color(self.srgb_target)
    }

    #[cfg(feature = "dev-ui-drive")]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some((_, pump)) = &mut self.ui_drive {
            pump.before_pass(ctx, raw);
        }
    }

    #[cfg(feature = "dev-ui-drive")]
    fn output_hook(&mut self, ctx: &egui::Context, out: &mut egui::FullOutput) {
        if let Some((_, pump)) = &mut self.ui_drive {
            pump.after_pass(ctx, out, &self.shell.drive_context());
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        frame.set_traffic_lights_position(ui.ctx(), egui::Rangef::new(0.0, 40.0), 9.0);
        if self.frames == 0 {
            // Dark native window theme (winit), set on the first frame. On macOS this keeps the
            // hidden title bar's traffic lights dark as well.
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
        self.perf.begin(ui.ctx());
        self.shell.show(ui);
        self.sync_webviews(ui, frame);
        // Native pickers never run on the UI thread: kicks and results go through channels.
        let requests = [
            (
                self.shell.take_open_folder_click(),
                PickerKind::ProjectFolder,
            ),
            (self.shell.take_attach_click(), PickerKind::AttachFile),
            (self.shell.take_index_dest_click(), PickerKind::IndexDest),
        ];
        for (clicked, kind) in requests {
            if !clicked {
                continue;
            }
            if picker_click(self.picker.is_some()) == PickerClick::FocusOpenDialog {
                // One dialog at a time; it is modal to this window, so bring both forward.
                tracing::info!(?kind, "picker already open; focusing the window");
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                continue;
            }
            let start = match kind {
                PickerKind::IndexDest => self.shell.index_picker_start(),
                PickerKind::ProjectFolder | PickerKind::AttachFile => None,
            };
            self.picker = Some(spawn_picker(owned_dialog(frame, start), kind));
        }
        if let Some(rx) = &self.picker {
            match rx.try_recv() {
                Ok(PickerResult::Folder(Some(root))) => {
                    // open_project issues both the store-kv save and the daemon open
                    // through the port; the UI thread never touches SQLite.
                    self.shell.open_project(root.clone());
                    self.picker = None;
                    ui.ctx().request_repaint();
                }
                Ok(PickerResult::File(Some(path))) => {
                    self.shell.attach_file(path);
                    self.picker = None;
                    ui.ctx().request_repaint();
                }
                Ok(PickerResult::IndexDest(Some(dest))) => {
                    self.shell.set_index_dest(dest);
                    self.picker = None;
                    ui.ctx().request_repaint();
                }
                Ok(PickerResult::Folder(None))
                | Ok(PickerResult::File(None))
                | Ok(PickerResult::IndexDest(None)) => {
                    self.picker = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(100));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.picker = None,
            }
        }
        if let Some(driver) = &mut self.screenshot {
            // Screenshot mode only: render back to back so N frames cost N frames of work, not N
            // repaint intervals. Normal mode never repaints in a loop (idle CPU stays near 0).
            ui.ctx().request_repaint();
            driver.on_frame(ui.ctx());
        }
        let view = match self.shell.layout_mode() {
            forge_ui::ide::LayoutMode::Ide => "ide",
            _ => "agentic",
        };
        self.perf.end(ui.ctx(), view);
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
        surface_format = ?state.target_format,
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
            eprintln!("forge: {err:#}");
            ExitCode::FAILURE
        }
    }
}

fn viewport_builder(screenshot_run: bool) -> egui::ViewportBuilder {
    let viewport = egui::ViewportBuilder::default()
        .with_title("Forge")
        // Windows is fully frameless. macOS keeps a hidden native title bar so its traffic
        // lights still exist; our bar leaves the left padding for them.
        .with_decorations(cfg!(target_os = "macos"))
        .with_visible(!screenshot_run)
        .with_inner_size([1440.0, 900.0])
        .with_min_inner_size([960.0, 600.0]);
    #[cfg(target_os = "macos")]
    let viewport = viewport
        .with_fullsize_content_view(true)
        .with_titlebar_shown(false);
    viewport
}

/// Everything `main` does. The log guard lives in here, so it is dropped (and the log file
/// flushed) before the process exit code is returned.
fn run() -> anyhow::Result<ExitCode> {
    let started = Instant::now();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(err) => {
            // --help, --version and parse errors print; the GUI exe has no console of its own.
            forge_paths::os::attach_parent_console_for_cli();
            err.exit()
        }
    };
    let level: LevelFilter = cli
        .log_level
        .parse()
        .map_err(|_| anyhow::anyhow!("invalid --log-level {:?}", cli.log_level))?;
    if let Some(command) = &cli.command {
        return run_command(&cli, command, level);
    }
    // A screenshot run never asks questions and never starts the daemon: only `--data-dir`.
    let screenshot_run = cli.screenshot.is_some();
    let data = if screenshot_run {
        cli.data_dir
            .as_deref()
            .map(DataDir::from_flag)
            .transpose()
            .context("invalid --data-dir")?
    } else {
        Some(data_folder::resolve_for_ui(cli.data_dir.as_deref())?)
    };
    let _log = logging::init(data.as_ref(), level, "forge")?;
    // Connect to (or start) the daemon in the background; the first frame never waits for it.
    let _link = match (&data, screenshot_run) {
        (Some(data), false) => match std::env::current_exe() {
            Ok(exe) => Some(daemon_link::start_link(data, exe)),
            Err(err) => {
                tracing::warn!("no daemon link: cannot find forge.exe: {err}");
                None
            }
        },
        _ => None,
    };
    let mut agent_link = match (&data, screenshot_run) {
        (Some(data), false) => Some(agent_link::AgentLink::connect(data)),
        _ => None,
    };
    let mut browser_link = match (&data, screenshot_run) {
        (Some(data), false) => Some(browser_link::BrowserLink::connect(data)),
        _ => None,
    };

    let mut viewport = viewport_builder(screenshot_run);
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
            // Screenshot runs use the sample session, except FORGE_SHOT_EMPTY=1 which captures
            // the no-project empty state. Neither ever starts the daemon or shows a window.
            let empty_shot = screenshot_run && std::env::var_os("FORGE_SHOT_EMPTY").is_some();
            let mut shell = if screenshot_run && !empty_shot {
                Shell::new_sample(&cc.egui_ctx)
            } else {
                Shell::new(&cc.egui_ctx)
            };
            if screenshot_run && std::env::var_os("FORGE_SHOT_IDE").is_some() {
                shell.set_layout_mode(forge_ui::ide::LayoutMode::Ide);
            }
            if screenshot_run && std::env::var_os("FORGE_SHOT_HEADS_DIFF").is_some() {
                shell.open_sample_heads_diff();
            }
            if screenshot_run && std::env::var_os("FORGE_SHOT_INDEX").is_some() {
                shell.open_sample_index_popup();
            }
            if screenshot_run && std::env::var_os("FORGE_SHOT_SCM").is_some() {
                shell.set_layout_mode(forge_ui::ide::LayoutMode::Ide);
                shell.show_source_control();
            }
            if screenshot_run && std::env::var_os("FORGE_SHOT_BROWSER").is_some() {
                shell.open_sample_browser();
                shell.set_browser_port(Box::new(forge_ui::browser::FakeBrowserPort::sample()));
            }
            if let Some(link) = agent_link.take() {
                link.set_repaint_context(cc.egui_ctx.clone());
                shell.set_port(Box::new(link));
            }
            let mut views = None;
            if let Some(link) = browser_link.take() {
                link.set_repaint_context(cc.egui_ctx.clone());
                views = Some(link.view_channel());
                shell.set_browser_port(Box::new(link));
            }
            tracing::info!(ms = started.elapsed().as_millis() as u64, "shell created");
            if let Some(driver) = &screenshot {
                driver.attach(&cc.egui_ctx);
            }
            Ok(Box::new(ForgeApp {
                shell,
                started,
                frames: 0,
                screenshot: screenshot.take(),
                picker: None,
                perf: perf::PerfMeter::default(),
                webviews: webviews::WebViews::default(),
                views,
                native_state: (false, false),
                srgb_target: cc
                    .wgpu_render_state
                    .as_ref()
                    .is_some_and(|state| state.target_format.is_srgb()),
                #[cfg(feature = "dev-ui-drive")]
                ui_drive: match (&data, screenshot_run, forge_daemon::ui_wire::env_value()) {
                    (Some(data), false, Some(_)) => Some(ui_link::start(data, cc.egui_ctx.clone())),
                    _ => None,
                },
            }))
        }),
    )
    .map_err(|err| {
        tracing::error!("window failed: {err}");
        anyhow::anyhow!("window failed: {err}")
    })?;

    if status.as_ref().is_some_and(ScreenshotStatus::is_timed_out) {
        tracing::error!("exiting with code 2: the screenshot watchdog fired");
    }
    Ok(exit_code(status.as_ref()))
}

/// The data folder for a headless command: `--data-dir`, the saved pointer, or the default.
fn headless_data(cli: &Cli) -> anyhow::Result<DataDir> {
    let exe = forge_paths::resolve::exe_dir().context("cannot find the folder of forge.exe")?;
    forge_paths::resolve::resolve(cli.data_dir.as_deref(), &exe)
        .context("cannot resolve the data folder")
        .map(|found| found.dir)
}

/// `forge daemon|doctor|ping`: no window, no questions. Everything except the daemon itself
/// prints to the parent console.
fn run_command(cli: &Cli, command: &Command, level: LevelFilter) -> anyhow::Result<ExitCode> {
    match command {
        Command::Daemon { stop: false } => {
            // The daemon never attaches to a console: closing a terminal must not kill it.
            let data = headless_data(cli)?;
            let _log = logging::init(Some(&data), level, "daemon")?;
            daemon_link::run_daemon(&data)
        }
        Command::Daemon { stop: true } => {
            forge_paths::os::attach_parent_console_for_cli();
            let _log = logging::init(None, level, "forge")?;
            daemon_link::stop_daemon(&headless_data(cli)?)
        }
        Command::Doctor { json } => {
            forge_paths::os::attach_parent_console_for_cli();
            let _log = logging::init(None, level, "forge")?;
            doctor::run_doctor(cli.data_dir.as_deref(), *json)
        }
        Command::Ping { spawn, publish } => {
            forge_paths::os::attach_parent_console_for_cli();
            let _log = logging::init(None, level, "forge")?;
            daemon_link::ping_main(&headless_data(cli)?, *spawn, publish.clone())
        }
        Command::Index { command } => {
            forge_paths::os::attach_parent_console_for_cli();
            let _log = logging::init(None, level, "forge")?;
            index_cli::run_index(&headless_data(cli)?, command)
        }
        Command::McpServe {
            cap,
            tool_groups,
            max_wait_s,
        } => {
            // Never attach here: stdout is the MCP transport and this process belongs to
            // the engine's hidden process tree.
            let data = headless_data(cli)?;
            let _log = logging::init(Some(&data), level, "mcp-serve")?;
            let scope = mcp_serve::parse_tool_groups(tool_groups)?;
            mcp_serve::run_mcp_serve(&data, cap, scope, *max_wait_s)
        }
    }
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
    fn viewport_is_frameless_on_windows_with_a_minimum_size() {
        let viewport = viewport_builder(false);
        #[cfg(windows)]
        assert_eq!(viewport.decorations, Some(false));
        #[cfg(target_os = "macos")]
        assert_eq!(viewport.decorations, Some(true));
        assert_eq!(viewport.visible, Some(true));
        assert_eq!(viewport.inner_size, Some(egui::vec2(1440.0, 900.0)));
        assert_eq!(viewport.min_inner_size, Some(egui::vec2(960.0, 600.0)));
    }

    #[test]
    fn a_picker_click_while_a_dialog_is_open_focuses_it_instead_of_doing_nothing() {
        assert_eq!(picker_click(false), PickerClick::OpenDialog);
        assert_eq!(picker_click(true), PickerClick::FocusOpenDialog);
    }

    #[test]
    fn window_icon_png_decodes() {
        let icon = window_icon().expect("icon decodes");
        assert_eq!((icon.width, icon.height), (256, 256));
        assert_eq!(icon.rgba.len(), 256 * 256 * 4);
    }
}
