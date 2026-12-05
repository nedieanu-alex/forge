#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::future::Future;
use std::pin::pin;
use std::sync::mpsc;
use std::task::{Context as TaskCx, Poll, Waker};
use std::time::Duration;

use eframe::egui_wgpu::capture::CaptureState;
use eframe::egui_wgpu::{self, Renderer, RendererOptions, ScreenDescriptor};
use eframe::wgpu;
use egui::{Align2, Color32, Pos2, RawInput, Rect, ScreenshotCallback, ViewportId, vec2};
use forge_ui::theme::{Theme, font_medium};

const DX12_FORMATS: [wgpu::TextureFormat; 6] = [
    wgpu::TextureFormat::Bgra8UnormSrgb,
    wgpu::TextureFormat::Bgra8Unorm,
    wgpu::TextureFormat::Rgba8UnormSrgb,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgb10a2Unorm,
    wgpu::TextureFormat::Rgba16Float,
];
const METAL_FORMATS: [wgpu::TextureFormat; 3] = [
    wgpu::TextureFormat::Bgra8Unorm,
    wgpu::TextureFormat::Bgra8UnormSrgb,
    wgpu::TextureFormat::Rgba16Float,
];
const SIZE: egui::Vec2 = vec2(200.0, 40.0);

fn block_on<F: Future>(f: F) -> F::Output {
    let mut cx = TaskCx::from_waker(Waker::noop());
    let mut f = pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::yield_now();
    }
}

struct Gpu {
    device: wgpu::Device,
    queue: wgpu::Queue,
}

fn gpu() -> Option<Gpu> {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = if cfg!(windows) {
        wgpu::Backends::DX12
    } else if cfg!(target_os = "macos") {
        wgpu::Backends::METAL
    } else {
        wgpu::Backends::PRIMARY
    };
    let instance = wgpu::Instance::new(desc);
    let adapter = match block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
    {
        Ok(adapter) => adapter,
        Err(err) => {
            eprintln!("skipped: no GPU adapter ({err})");
            return None;
        }
    };
    match block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) {
        Ok((device, queue)) => Some(Gpu { device, queue }),
        Err(err) => {
            eprintln!("skipped: no GPU device ({err})");
            None
        }
    }
}

struct Frame {
    width: u32,
    height: u32,
    rgba: Vec<[u8; 4]>,
}

impl Frame {
    fn at(&self, x: u32, y: u32) -> Color32 {
        let [r, g, b, a] = self.rgba[(y * self.width + x) as usize];
        Color32::from_rgba_premultiplied(r, g, b, a)
    }

    fn ink(&self, fill: Color32) -> f64 {
        let level = |c: Color32| (f64::from(c.r()) + f64::from(c.g()) + f64::from(c.b())) / 765.0;
        let base = level(fill);
        (0..self.height)
            .flat_map(|y| (0..self.width).map(move |x| (x, y)))
            .map(|(x, y)| (level(self.at(x, y)) - base).abs())
            .sum()
    }
}

fn to_rgba(format: wgpu::TextureFormat, px: &[u8]) -> [u8; 4] {
    match format {
        wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb => {
            [px[2], px[1], px[0], px[3]]
        }
        _ => [px[0], px[1], px[2], px[3]],
    }
}

struct Scene {
    prims: Vec<egui::ClippedPrimitive>,
    textures: Vec<egui::TexturesDelta>,
}

impl Drop for Scene {
    fn drop(&mut self) {
        for delta in &mut self.textures {
            delta.clear();
        }
    }
}

fn scene(theme: &Theme, fill: Color32, text: Color32) -> Scene {
    let ctx = egui::Context::default();
    Theme::install_fonts(&ctx);
    theme.apply(&ctx);
    let mut textures = Vec::new();
    let mut prims = Vec::new();
    for i in 0..4 {
        let mut raw = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SIZE)),
            time: Some(f64::from(i) / 60.0),
            ..Default::default()
        };
        raw.viewports
            .entry(ViewportId::ROOT)
            .or_default()
            .native_pixels_per_point = Some(1.0);
        let out = ctx.run_ui(raw, |ui| {
            let rect = ui.max_rect().expand(8.0);
            ui.painter().rect_filled(rect, 0.0, fill);
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "New session",
                font_medium(theme.text.dense),
                text,
            );
        });
        textures.push(out.textures_delta);
        prims = ctx.tessellate(out.shapes, out.pixels_per_point);
    }
    Scene { prims, textures }
}

fn encode_scene(
    gpu: &Gpu,
    format: wgpu::TextureFormat,
    scene: &Scene,
    target: &wgpu::Texture,
    clear: [f32; 4],
) -> (wgpu::CommandEncoder, Vec<wgpu::CommandBuffer>) {
    let mut renderer = Renderer::new(&gpu.device, format, RendererOptions::default());
    for delta in &scene.textures {
        for (id, images) in &delta.set {
            for image in images {
                renderer.update_texture(&gpu.device, &gpu.queue, *id, image);
            }
        }
    }
    let size = target.size();
    let screen = ScreenDescriptor {
        size_in_pixels: [size.width, size.height],
        pixels_per_point: 1.0,
    };
    let view = target.create_view(&wgpu::TextureViewDescriptor::default());
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
    let extra = renderer.update_buffers(&gpu.device, &gpu.queue, &mut enc, &scene.prims, &screen);
    {
        let pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: None,
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: f64::from(clear[0]),
                        g: f64::from(clear[1]),
                        b: f64::from(clear[2]),
                        a: f64::from(clear[3]),
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        let mut pass = pass.forget_lifetime();
        renderer.render(&mut pass, &scene.prims, &screen);
    }
    (enc, extra)
}

fn extent() -> wgpu::Extent3d {
    wgpu::Extent3d {
        width: SIZE.x as u32,
        height: SIZE.y as u32,
        depth_or_array_layers: 1,
    }
}

fn render(gpu: &Gpu, format: wgpu::TextureFormat, scene: &Scene, clear: [f32; 4]) -> Frame {
    let size = extent();
    let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let (mut enc, extra) = encode_scene(gpu, format, scene, &tex, clear);
    let row = (size.width * 4).div_ceil(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
        * wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: None,
        size: u64::from(row * size.height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    enc.copy_texture_to_buffer(
        tex.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(size.height),
            },
        },
        size,
    );
    gpu.queue
        .submit(extra.into_iter().chain(std::iter::once(enc.finish())));
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let data = slice.get_mapped_range().expect("range");
    let mut rgba = Vec::with_capacity((size.width * size.height) as usize);
    for y in 0..size.height {
        let start = (y * row) as usize;
        for px in data[start..start + (size.width * 4) as usize].chunks(4) {
            rgba.push(to_rgba(format, px));
        }
    }
    Frame {
        width: size.width,
        height: size.height,
        rgba,
    }
}

fn capture(gpu: &Gpu, format: wgpu::TextureFormat, scene: &Scene, clear: [f32; 4]) -> Frame {
    let mut state = CaptureState::new(&gpu.device, extent(), format);
    let (mut enc, extra) = encode_scene(gpu, format, scene, &state.texture, clear);
    let buffer = state.copy_textures(&gpu.device, None, &mut enc);
    gpu.queue
        .submit(extra.into_iter().chain(std::iter::once(enc.finish())));
    let (tx, rx) = mpsc::channel();
    state.read_screen_rgba(
        buffer,
        vec![ScreenshotCallback::new(move |image| {
            let _ = tx.send(image);
        })],
    );
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("poll");
    let image = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("the capture path returned no screenshot for this surface format");
    Frame {
        width: image.resolution()[0] as u32,
        height: image.resolution()[1] as u32,
        rgba: image.pixels().iter().map(|c| c.to_array()).collect(),
    }
}

#[test]
fn surface_format_preference_is_srgb_on_dx12_and_metal() {
    assert_eq!(
        egui_wgpu::preferred_framebuffer_format(&DX12_FORMATS).ok(),
        Some(wgpu::TextureFormat::Bgra8UnormSrgb)
    );
    assert_eq!(
        egui_wgpu::preferred_framebuffer_format(&METAL_FORMATS).ok(),
        Some(wgpu::TextureFormat::Bgra8UnormSrgb)
    );
}

#[test]
fn new_session_text_loses_its_extra_ink_light_text_keeps_its_weight_and_tokens_read_back_exactly() {
    let Some(gpu) = gpu() else { return };
    let theme = Theme::forge_dark();
    let c = theme.colors;
    let format = egui_wgpu::preferred_framebuffer_format(&METAL_FORMATS).expect("format");
    let clear = theme.clear_color(format.is_srgb());
    let gamma = wgpu::TextureFormat::Bgra8Unorm;

    let on_light = scene(&theme, c.primary_bg, c.primary_text);
    let on_dark = scene(&theme, c.primary_text, c.primary_bg);

    let app_light = render(&gpu, format, &on_light, clear);
    let app_dark = render(&gpu, format, &on_dark, clear);
    let old_light = render(&gpu, gamma, &on_light, theme.clear_color(false));
    let old_dark = render(&gpu, gamma, &on_dark, theme.clear_color(false));

    let button = app_light.ink(c.primary_bg);
    let button_old = old_light.ink(c.primary_bg);
    let body = app_dark.ink(c.primary_text);
    let body_old = old_dark.ink(c.primary_text);
    eprintln!(
        "format {format:?}: New session ink {button:.1} (gamma path {button_old:.1}), \
         light text ink {body:.1} (gamma path {body_old:.1})"
    );
    assert!(
        button < button_old * 0.9,
        "New session text is not lighter than on the gamma-blended path: {button:.1} vs {button_old:.1}"
    );
    assert!(
        (body / body_old - 1.0).abs() < 0.03,
        "light text changed weight: {body:.1} vs {body_old:.1}"
    );
    assert!(
        button < body,
        "dark text on the light fill is heavier than light text on the dark fill: {button:.1} vs {body:.1}"
    );

    assert_eq!(app_light.at(2, 2), c.primary_bg);
    assert_eq!(app_dark.at(2, 2), c.primary_text);

    let empty = Scene {
        prims: Vec::new(),
        textures: Vec::new(),
    };
    let cleared = render(&gpu, format, &empty, clear);
    assert_eq!(cleared.at(0, 0), c.bg);
    assert_eq!(cleared.at(cleared.width - 1, cleared.height - 1), c.bg);
}

#[test]
fn screenshot_capture_reads_the_srgb_surface_without_double_conversion() {
    let Some(gpu) = gpu() else { return };
    let theme = Theme::forge_dark();
    let c = theme.colors;
    let format = wgpu::TextureFormat::Bgra8UnormSrgb;
    let clear = theme.clear_color(format.is_srgb());
    let on_light = scene(&theme, c.primary_bg, c.primary_text);

    let direct = render(&gpu, format, &on_light, clear);
    let shot = capture(&gpu, format, &on_light, clear);

    assert_eq!(shot.at(2, 2), c.primary_bg);
    assert_eq!(shot.rgba, direct.rgba);
}
