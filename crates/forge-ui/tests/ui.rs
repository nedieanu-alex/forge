//! Headless tests for the theme, the title bar and the shipped copy. No GPU: egui runs
//! `Context::run_ui` with hand-made input.

use std::fs;
use std::path::{Path, PathBuf};

use egui::load::{ImagePoll, SizeHint};
use egui::{Color32, Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use forge_ui::theme::{font_medium, font_regular, font_semibold};
use forge_ui::{AppKind, Shell, ShellOutput, Theme, copy, icons, project_menu};

const DESIGN_MD: &str = include_str!("../../../docs/DESIGN.md");

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

// ---------------------------------------------------------------- theme

/// Hex values (`#RRGGBB`) found in one table cell, in order.
fn hexes(cell: &str) -> Vec<u32> {
    let bytes = cell.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 7 <= bytes.len() {
        if bytes[i] == b'#'
            && let Some(Ok(v)) = cell.get(i + 1..i + 7).map(|h| u32::from_str_radix(h, 16))
        {
            out.push(v);
            i += 7;
            continue;
        }
        i += 1;
    }
    out
}

#[test]
fn forge_dark_matches_design_md() {
    let c = Theme::forge_dark().colors;
    let mut checked = 0;
    for line in DESIGN_MD
        .lines()
        .filter(|l| l.trim_start().starts_with('|'))
    {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() < 3 {
            continue;
        }
        let values = hexes(cells[2]);
        if values.is_empty() {
            continue;
        }
        let name: String = cells[1].replace(['*', '`'], "");
        let name = name.trim().trim_start_matches("brand").trim().to_owned();
        let expected: Vec<Color32> = match name.as_str() {
            "bg" => vec![c.bg],
            "panel" => vec![c.panel],
            "surface" => vec![c.surface],
            "surface-2" => vec![c.surface_2],
            "hover" => vec![c.hover],
            "selected" => vec![c.selected],
            "border" => vec![c.border],
            "border-strong" => vec![c.border_strong],
            "border-focus" => vec![c.border_focus],
            "text" => vec![c.text],
            "text-2" => vec![c.text_2],
            "text-muted" => vec![c.text_muted],
            "ok" => vec![c.ok],
            "warn" => vec![c.warn],
            "error" => vec![c.error],
            "review" => vec![c.review],
            "primary-btn" => vec![c.primary_bg, c.primary_text],
            "ember" => vec![c.ember],
            "ember-light" => vec![c.ember_light],
            "bone" => vec![c.bone],
            other => panic!("DESIGN.md has a colour token the theme does not know: {other:?}"),
        };
        let wanted: Vec<Color32> = values.into_iter().map(rgb).collect();
        assert_eq!(expected, wanted, "token {name:?} differs from DESIGN.md");
        checked += 1;
    }
    assert_eq!(checked, 20, "expected 20 colour rows in DESIGN.md");
}

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// True when `line` contains `#` followed by six hex digits.
fn has_hex_colour(line: &str) -> bool {
    let b = line.as_bytes();
    (0..b.len()).any(|i| {
        b[i] == b'#' && b.len() >= i + 7 && b[i + 1..i + 7].iter().all(u8::is_ascii_hexdigit)
    })
}

#[test]
fn no_hardcoded_colours_outside_theme() {
    let ui_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let app_src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../forge-app/src");
    let mut files = Vec::new();
    rust_files(&ui_src, &mut files);
    rust_files(&app_src, &mut files);
    assert!(files.len() >= 8, "scan found too few files: {files:?}");
    let mut offences = Vec::new();
    for file in files {
        if file.file_name().is_some_and(|n| n == "theme.rs") {
            continue;
        }
        let text = fs::read_to_string(&file).unwrap_or_default();
        for (n, line) in text.lines().enumerate() {
            let mut bad = has_hex_colour(line);
            let mut rest = line;
            while let Some(i) = rest.find("Color32::") {
                rest = &rest[i + "Color32::".len()..];
                if !rest.starts_with("TRANSPARENT") {
                    bad = true;
                }
            }
            if bad {
                offences.push(format!("{}:{}: {}", file.display(), n + 1, line.trim()));
            }
        }
    }
    assert!(
        offences.is_empty(),
        "hard-coded colours:\n{}",
        offences.join("\n")
    );
}

// ---------------------------------------------------------------- harness

struct Harness {
    ctx: Context,
    shell: Shell,
    time: f64,
}

impl Harness {
    fn new() -> Self {
        let ctx = Context::default();
        let shell = Shell::new(&ctx);
        Self {
            ctx,
            shell,
            time: 0.0,
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> ShellOutput {
        self.time += 0.05;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let Harness { ctx, shell, .. } = self;
        let mut full = ctx.run_ui(input, |ui| out = Some(shell.show(ui)));
        // No renderer here, so the texture uploads are dropped on purpose.
        full.textures_delta.clear();
        let Some(out) = out else {
            panic!("shell.show did not run");
        };
        out
    }

    fn click(&mut self, pos: Pos2) -> ShellOutput {
        self.frame(vec![Event::PointerMoved(pos)]);
        let button = |pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![button(true)]);
        let out = self.frame(vec![button(false)]);
        // One more frame so popups see the click and settle.
        self.frame(vec![]);
        out
    }
}

#[test]
fn title_bar_is_40px_with_three_apps() {
    let mut h = Harness::new();
    h.frame(vec![]);
    let out = h.frame(vec![]);
    assert_eq!(out.title_bar.rect.height(), 40.0, "title bar height");
    assert_eq!(out.title_bar.rect.width(), 1440.0);
    assert_eq!(out.app, AppKind::Code);
    for (rect, kind) in out.title_bar.app_rects.iter().zip(AppKind::ALL) {
        assert!(
            rect.is_finite() && rect.width() > 40.0,
            "{kind:?} rect {rect:?}"
        );
        assert!(
            out.title_bar.rect.contains_rect(*rect),
            "{kind:?} outside the bar"
        );
    }
    // Left to right: Code, SEO, Automations, no overlaps.
    let r = out.title_bar.app_rects;
    assert!(r[0].right() <= r[1].left() + 0.01 && r[1].right() <= r[2].left() + 0.01);

    let seo = h.click(r[1].center());
    assert_eq!(seo.app, AppKind::Seo, "clicking SEO switches the app");
    let auto = h.click(r[2].center());
    assert_eq!(auto.app, AppKind::Automations);
    let code = h.click(r[0].center());
    assert_eq!(code.app, AppKind::Code);
}

#[test]
fn project_menu_items_are_disabled_except_no_project() {
    use project_menu::{ENTRIES, Entry, ItemState};
    let items: Vec<_> = ENTRIES
        .iter()
        .filter_map(|e| match e {
            Entry::Item { label, state, .. } => Some((*label, *state)),
            _ => None,
        })
        .collect();
    assert_eq!(items.len(), 5);
    for (label, state) in &items {
        if *label == copy::PROJECT_NONE {
            assert_eq!(*state, ItemState::Active);
        } else {
            assert_eq!(*state, ItemState::Disabled, "{label} must be disabled");
        }
    }
    assert!(matches!(ENTRIES[0], Entry::Header(copy::MENU_HEADER)));
}

#[test]
fn project_menu_opens_on_click_and_closes_on_escape_and_outside_click() {
    let mut h = Harness::new();
    h.frame(vec![]);
    let button = h.frame(vec![]).title_bar.project_button;
    assert!(!egui::Popup::is_any_open(&h.ctx));

    h.click(button.center());
    assert!(egui::Popup::is_any_open(&h.ctx), "click opens the menu");
    let key = |pressed| Event::Key {
        key: Key::Escape,
        physical_key: Some(Key::Escape),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![key(true)]);
    h.frame(vec![key(false)]);
    assert!(!egui::Popup::is_any_open(&h.ctx), "Escape closes the menu");

    h.click(button.center());
    assert!(egui::Popup::is_any_open(&h.ctx));
    h.click(Pos2::new(700.0, 500.0));
    assert!(!egui::Popup::is_any_open(&h.ctx), "click outside closes it");
}

// ---------------------------------------------------------------- assets and copy

#[test]
fn logo_svg_loads() {
    let ctx = Context::default();
    egui_extras::install_image_loaders(&ctx);
    for icon in [
        icons::LOGO,
        icons::CODE,
        icons::SEO,
        icons::AUTOMATIONS,
        icons::CHEVRON_DOWN,
    ] {
        ctx.include_bytes(icon.uri(), icon.bytes());
        let hint = SizeHint::Size {
            width: 20,
            height: 20,
            maintain_aspect_ratio: false,
        };
        match ctx.try_load_image(icon.uri(), hint) {
            Ok(ImagePoll::Ready { image }) => {
                assert_eq!(image.resolution(), [20, 20], "{}", icon.uri());
                assert!(
                    image.pixels().iter().any(|p| p.a() > 0),
                    "{} rendered fully transparent",
                    icon.uri()
                );
            }
            Ok(_) => panic!("{} is not ready (loader pending)", icon.uri()),
            Err(err) => panic!("{} did not load: {err}", icon.uri()),
        }
    }
}

#[test]
fn ui_copy_has_no_glyphs_missing_from_inter() {
    let h = Harness::new();
    h.ctx.fonts_mut(|fonts| {
        for text in copy::ALL {
            for font in [font_regular(12.0), font_medium(12.0), font_semibold(12.0)] {
                assert!(
                    fonts.has_glyphs(&font, text),
                    "{text:?} has a glyph that {:?} lacks",
                    font.family
                );
            }
        }
    });
}
