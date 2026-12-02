# M0 API notes: eframe / egui 0.38.0

Read from the registry source on 2026-12-02. `R` = `G:\Forge\.toolchain\cargo\registry\src\index.crates.io-1949cf8c6b5b557f\`. Paths below are relative to `R`. Slices B and C rely on this; nothing here is from memory.

## Feature choices (what is on, what is off)

- Workspace dep: `eframe = { version = "=0.38.0", default-features = false, features = ["wgpu", "accesskit", "clipboard"] }`.
- `wgpu` = `egui-wgpu/default` (`egui-wgpu-0.38.0/Cargo.toml` features: `wgpu/default`, `wgpu/webgl`, `macos-window-resize-jitter-fix` = `wgpu/metal`). That gives DX12 on Windows and Metal on macOS. `winit` is pulled with only `rwh_06` (`eframe-0.38.0/Cargo.toml`, winit dependency, `default-features = false`), which is all Windows and macOS need (`x11`/`wayland` are Linux only).
- `clipboard` added on top of the brief: without it `egui-winit` has no `arboard`, so copy/paste in text fields does nothing. It is small and works on both OSes.
- Left off: `default_fonts` (we embed Inter and JetBrains Mono), `system_fonts`, `persistence` (writes to AppData), `links` (pulls `webbrowser`; add it only when we open links on purpose), `wayland`, `x11`, `web_screen_reader`, `glow`.
- `egui = "=0.38.0"` has `default = []` (`egui-0.38.0/Cargo.toml`), so depending on it directly does not turn `default_fonts` back on. Without any font installed egui has no glyphs, so `Theme::install_fonts` runs in `Shell::new`.
- `egui_extras` with `default-features = false, features = ["svg"]`: no `file`, `http`, `image` loaders; the svg loader handles `bytes://...svg` URIs.

## App trait (`eframe-0.38.0/src/epi.rs`)

- `epi.rs:164` `pub trait App`.
- `epi.rs:182` `fn logic(&mut self, ctx: &egui::Context, frame: &mut Frame)` (optional, no painting).
- `epi.rs:197` `fn ui(&mut self, ui: &mut egui::Ui, frame: &mut Frame)` (**required**; `update` no longer exists). The `Ui` has no margin or background; wrap in a `Panel` / `CentralPanel`.
- `epi.rs:49` `pub type AppCreator<'app> = Box<dyn 'app + FnOnce(&CreationContext<'_>) -> Result<Box<dyn 'app + App>, DynError>>`; `CreationContext.egui_ctx: egui::Context` (`epi.rs:58`).
- `eframe-0.38.0/src/lib.rs:293` `pub fn run_native(app_name: &str, native_options: NativeOptions, app_creator: AppCreator<'_>) -> Result` (`eframe::Result<T = (), E = eframe::Error>`, `lib.rs:622`). `eframe::Error` is not guaranteed `Send + Sync`; `main.rs` maps it with `anyhow!("{err}")`.

## NativeOptions and ViewportBuilder

- `epi.rs:325` `pub struct NativeOptions`; `epi.rs:332` `pub viewport: egui::ViewportBuilder`; `epi.rs:404` `pub wgpu_options: egui_wgpu::WgpuConfiguration` (only with the wgpu feature); `epi.rs:408` `persist_window` and `epi.rs:421` `persistence_path` only act with `persistence` (off).
- `egui-0.38.0/src/viewport.rs`: `with_title` :361, `with_decorations` :372, `with_resizable` :406, `with_icon(impl Into<Arc<IconData>>)` :440, `with_visible` :466, `with_inner_size(impl Into<Vec2>)` :537, `with_min_inner_size` :550, `with_app_id` :651.
- Icon: `egui::IconData { rgba: Vec<u8>, width: u32, height: u32 }` (`viewport.rs:189`). PNG helper: `eframe::icon_data::from_png_bytes(&[u8]) -> Result<IconData, image::ImageError>` (`eframe-0.38.0/src/icon_data.rs:24`; module is public, `lib.rs:215`). Without an icon eframe shows egui's own, so always set one.
- There is **no `ViewportBuilder::with_theme`** (grep for `theme` in `viewport.rs` finds only `SystemTheme` and `SetTheme`).

## Dark native title bar on Windows

- `egui-0.38.0/src/viewport.rs:1042` `pub enum SystemTheme { SystemDefault, Light, Dark }`; `viewport.rs:1188` `ViewportCommand::SetTheme(SystemTheme)`.
- `egui-winit-0.38.0/src/lib.rs:2142` maps it to `window.set_theme(Some(winit::window::Theme::Dark))`.
- winit 0.30.13 `src/platform_impl/windows/window.rs:962` `set_theme` calls `dark_mode::try_theme(hwnd, theme)`, which switches the DWM/uxtheme dark mode for that window (title bar, caption buttons).
- So: send `ctx.send_viewport_cmd(ViewportCommand::SetTheme(SystemTheme::Dark))` once, on the first frame (`ForgeApp::ui`). Because there is no builder option, the bar may flash light for one frame at start. **To verify visually in slice C** (not checked here: no window was opened). macOS follows the same command through winit.
- egui's own theme is separate: `Context::set_theme(egui::Theme::Dark)` (`context.rs:2613`, takes `impl Into<ThemePreference>`) plus `set_visuals_of(Theme::Dark, visuals)` (`context.rs:2710`).

## Screenshots

- There is **no `Event::Screenshot`**. A screenshot is a callback.
- `egui-0.38.0/src/viewport.rs:1205` `ViewportCommand::Screenshot(ScreenshotCallback)`: "take a screenshot of the next frame after this and pass it to a callback".
- `egui-0.38.0/src/data/screenshot_callback.rs:25` `ScreenshotCallback::new(impl FnOnce(Arc<ColorImage>) + Send + 'static)`; "does not request a new frame when the data arrives. Call `ctx.request_repaint` if needed."
- Convenience: `egui-0.38.0/src/context.rs:4593` `Context::request_screenshot(&self, callback: impl FnOnce(Arc<ColorImage>) + Send + 'static)`.
- `ColorImage` (`epaint-0.38.0/src/image.rs`): `resolution() -> [usize; 2]` :241 (**`size()` is deprecated**, and `-D warnings` rejects it), `as_raw() -> &[u8]` :184 (RGBA8), `from_rgba_unmultiplied` :120.
- Our approach (`crates/forge-app/src/screenshot.rs`): the callback sends the image over an `mpsc` channel; `on_frame` polls it, writes the PNG with `image::save_buffer(..., ExtendedColorType::Rgba8)`, then sends `ViewportCommand::Close`. A watchdog thread calls `process::exit(2)` after 20 s of wall-clock if nothing arrived.

## wgpu configuration (`egui-wgpu-0.38.0/src/`)

- `lib.rs:327` `pub struct WgpuConfiguration { surface: SurfaceConfig, wgpu_setup: WgpuSetup, on_surface_status: Arc<dyn Fn(&wgpu::CurrentSurfaceTexture) -> SurfaceErrorAction + Send + Sync> }`.
- `lib.rs:69` `SurfaceConfig { present_mode: wgpu::PresentMode, desired_maximum_frame_latency: Option<u32> }` with consts `LOW_LATENCY` (:85) and `HIGH_THROUGHPUT` (the default).
- `setup.rs:43` `enum WgpuSetup { CreateNew(WgpuSetupCreateNew), Existing(..) }`.
- `setup.rs:172` `WgpuSetupCreateNew { instance_descriptor: wgpu::InstanceDescriptor, display_handle: Option<Box<dyn EguiDisplayHandle>>, power_preference: wgpu::PowerPreference, native_adapter_selector: Option<NativeAdapterSelectorMethod>, device_descriptor: Arc<dyn Fn(&wgpu::Adapter) -> wgpu::DeviceDescriptor<'static> + Send + Sync> }`.
- **Fallback adapter:** `WgpuSetupCreateNew` has no `force_fallback_adapter` field (the only hit is a hard-coded `false` in `lib.rs:148`, in a helper). To prefer WARP / a software adapter, set `native_adapter_selector` (`setup.rs:154`: `Arc<dyn Fn(&[wgpu::Adapter], Option<&wgpu::Surface<'_>>) -> Result<wgpu::Adapter, String> + Send + Sync>`) and pick the adapter whose `get_info().device_type` is `Cpu`. Backends are filtered by `instance_descriptor.backends`. Env overrides listed at `setup.rs:48-57`: `WGPU_BACKEND` (`vulkan`, `dx12`, `metal`, `opengl`), `WGPU_POWER_PREF`.
- Plan impact: plan section 6 "Fallback 1" (allow the fallback adapter) is done through `native_adapter_selector`, not a bool.

## Images and SVG

- `egui_extras-0.38.0/src/loaders.rs:67` `pub fn install_image_loaders(ctx: &egui::Context)`; with our features it installs the svg loader (the `file`/`http`/`image` loaders are compiled out). Call it once (`Shell::new`).
- `egui-0.38.0/src/widgets/image.rs:111` `Image::from_bytes(uri: impl Into<Cow<'static, str>>, bytes: impl Into<Bytes>) -> Self` (use a `bytes://name.svg` URI; the extension picks the loader; `&'static [u8]` converts into `Bytes`); `:181` `fit_to_exact_size(Vec2)`; `:228` `tint(impl Into<Color32>)` multiplies the colour (works on SVG output: the plan's white-stroke icons + tint scheme holds).

## Fonts with `default_fonts` off

- `epaint-0.38.0/src/text/font_data.rs:31` `FontData::from_static(&'static [u8])`, `:35` `from_owned(Vec<u8>)`.
- `epaint-0.38.0/src/text/font_definitions.rs:47` `FontDefinitions { font_data: BTreeMap<String, Arc<FontData>>, families: BTreeMap<FontFamily, Vec<String>> }`; `:197` `FontDefinitions::empty()` (Proportional and Monospace with no fonts). `FontDefinitions::default()` and `builtin_font_names()` exist only with `default_fonts`.
- `epaint-0.38.0/src/text/font_id.rs:59` `FontFamily { Proportional, Monospace, Name(Arc<str>) }`. A named family needs an entry in `families`; we register `"Inter-SemiBold"` that way (Inter-Medium was dropped as unused), so a 600 label is `RichText::new(..).family(FontFamily::Name("Inter-SemiBold".into()))`.
- Install with `ctx.set_fonts(defs)` (`context.rs:2524`).
- A glyph missing from every font of a family draws a tofu box by default (`Context::set_missing_glyph_policy`, `context.rs:923`; `MissingGlyphPolicy::Panic` is for tests). Inter has no emoji or arrows, so avoid those characters in copy.

## Panels (changed since 0.3x)

- `egui::TopBottomPanel` and `SidePanel` are replaced by `egui::Panel` (`egui-0.38.0/src/containers/panel.rs:207`): `Panel::top(id)` :268, `left` :252, `right` :259, `bottom` :277; `exact_size(f32)` :408, `default_size` :372, `frame(Frame)` :416, `show_separator_line(bool)` :365, `resizable` :325.
- `Panel::show(self, ui: &mut Ui, ..)` :425 (shows inside a `Ui`; `show_inside` is deprecated). `CentralPanel::no_frame()` :1351, `default_margins()` :1358, `.frame(..)` :1364, `.show(ui, ..)` :1370.
- Headless frame for tests: `Context::run_ui(RawInput, impl FnMut(&mut Ui)) -> FullOutput` (`context.rs:978`), no GPU needed.

## Changes to the plan

1. `Shell::show` takes `&mut egui::Ui`, not `&egui::Context` (plan section 4): `App::ui` hands us a `Ui`, and `Panel::show` needs one. `ShellOutput` is unchanged. For tests use `ctx.run_ui(..)`.
2. Wgpu fallback adapter goes through `native_adapter_selector` (see above).
3. `ColorImage::size()` is deprecated; use `resolution()`.
4. `eframe` needs `clipboard` on top of `wgpu` and `accesskit` (else no copy/paste).
5. The initial window may flash a light native title bar until the first-frame `SetTheme(Dark)` lands; check in slice C.
