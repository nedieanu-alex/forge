# Forge patch of egui-wgpu 0.38.0

This folder is egui-wgpu 0.38.0 (MIT OR Apache-2.0, by the egui authors) as published on crates.io (`path_in_vcs` `crates/egui-wgpu`, commit `21a8dcf42b84f2e8cbdcfd8b2b414488535d0d67`, see `.cargo_vcs_info.json`). The workspace `Cargo.toml` uses it through `[patch.crates-io]`, and `exclude`s `vendor` so it is not a workspace member (it is not formatted or linted as Forge code).

Why: Proposal B of `design/canvases/font-rendering.html`, decision D170. egui-wgpu 0.38 always picks a non-sRGB surface format, so egui blends in gamma space and dark text on light fills (the "New session" button) is drawn too heavy. eframe 0.38 has no option, configuration field or callback to choose the surface format.

## What was changed (nothing else)

1. `src/lib.rs`, `preferred_framebuffer_format`: prefer `Rgba8UnormSrgb` / `Bgra8UnormSrgb` first, then `Rgba8Unorm` / `Bgra8Unorm` as before, then the first format as before. With an sRGB target the existing renderer picks its `fs_main_linear_framebuffer` shader and the GPU blends in linear light.
2. `src/capture.rs`, `CaptureState::read_screen_rgba`: accept `Rgba8UnormSrgb` / `Bgra8UnormSrgb` with the same channel order as their Unorm twins. Without this, screenshots (`ViewportCommand::Screenshot`, used by `--screenshot` and `forge_ui_screenshot`) fail on an sRGB surface. The bytes copied out of an sRGB texture are already the displayed sRGB values, so no conversion is added.

Added files: `LICENSE-MIT`, `LICENSE-APACHE` (the published crate ships none; these are the standard texts with the egui copyright line), and this file. `.cargo-ok` (a registry marker) was removed. The unmodified copy is its own commit, so `git diff` against it shows the whole patch.

## Dropping the patch

When an egui-wgpu release lets the app choose the surface format (or prefers sRGB itself) and its screenshot capture accepts sRGB formats:

1. Bump `eframe`/`egui` in the workspace `Cargo.toml` to that release and select the sRGB format through the new option in `wgpu_configuration()` (`crates/forge-app/src/main.rs`).
2. Delete `[patch.crates-io]` and `"vendor"` from `exclude` in the workspace `Cargo.toml`, delete `vendor/egui-wgpu`, and remove its entry from `THIRD-PARTY-NOTICES.md`.
3. `cargo nextest run -p forge-app --test srgb_render` must still pass.
