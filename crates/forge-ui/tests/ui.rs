//! Headless tests for the theme, the title bar and the shipped copy. No GPU: egui runs
//! `Context::run_ui` with hand-made input.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use egui::load::{ImagePoll, SizeHint};
use egui::{
    Color32, Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2,
};
use forge_ui::agent::{AgentPort, DRAIN_MAX_EVENTS, FakePort, PortEvent};
use forge_ui::chrome::{self, ChromeLayout, ChromeRegion, WindowButton};
use forge_ui::theme::{font_regular, font_semibold};
use forge_ui::{AppKind, Shell, ShellOutput, Theme, copy, icons, project_menu};

const DESIGN_MD: &str = include_str!("../../../docs/DESIGN.md");
const TOKENS_CSS: &str = include_str!("../../../design/tokens.css");

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

fn css_hex(color: Color32) -> String {
    assert_eq!(color.a(), 255, "token colours are opaque");
    format!("#{:02X}{:02X}{:02X}", color.r(), color.g(), color.b())
}

fn css_number(value: f32) -> String {
    let mut s = format!("{value:.3}");
    while s.contains('.') && s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    s
}

fn css_tokens() -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in TOKENS_CSS.lines() {
        let line = line.split("/*").next().unwrap_or_default().trim();
        if !line.starts_with("--") {
            continue;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim_start_matches("--").to_owned();
        if ["color-", "syntax-", "radius-", "space-", "size-", "text-"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            out.insert(name, value.trim().trim_end_matches(';').trim().to_owned());
        }
    }
    out
}

#[test]
fn tokens_css_matches_theme() {
    let theme = Theme::forge_dark();
    let c = theme.colors;
    let s = theme.syntax;
    let mut expected = BTreeMap::new();
    macro_rules! color {
        ($name:literal, $value:expr) => {
            expected.insert($name.to_owned(), css_hex($value));
        };
    }
    macro_rules! number {
        ($name:literal, $value:expr, $unit:literal) => {
            expected.insert(
                $name.to_owned(),
                format!("{}{}", css_number($value as f32), $unit),
            );
        };
    }

    color!("color-bg", c.bg);
    color!("color-panel", c.panel);
    color!("color-surface", c.surface);
    color!("color-surface-2", c.surface_2);
    color!("color-hover", c.hover);
    color!("color-selected", c.selected);
    color!("color-border", c.border);
    color!("color-border-strong", c.border_strong);
    color!("color-border-focus", c.border_focus);
    color!("color-text", c.text);
    color!("color-text-2", c.text_2);
    color!("color-text-muted", c.text_muted);
    color!("color-ok", c.ok);
    color!("color-warn", c.warn);
    color!("color-error", c.error);
    color!("color-review", c.review);
    color!("color-primary-bg", c.primary_bg);
    color!("color-primary-text", c.primary_text);
    color!("color-ember", c.ember);
    color!("color-ember-light", c.ember_light);
    color!("color-bone", c.bone);
    color!("color-seg-bg", c.seg_bg);
    color!("color-text-strong", c.text_strong);
    color!("color-hover-strong", c.hover_strong);
    color!("color-text-disabled", c.text_disabled);
    expected.insert("color-shadow".to_owned(), "rgba(0, 0, 0, 0.5)".to_owned());
    color!("color-dot-idle", c.dot_idle);
    color!("color-engine-claude", c.engine_claude);
    color!("color-thinking", c.thinking);
    expected.insert(
        "color-line-highlight".to_owned(),
        "rgba(255, 255, 255, 0.05)".to_owned(),
    );
    color!("color-line-number", c.line_number);
    color!("color-live-bg", c.live_bg);
    color!("color-live-text", c.live_text);
    color!("color-step-info", c.step_info);

    color!("syntax-keyword", s.keyword);
    color!("syntax-string", s.string);
    color!("syntax-function", s.function);
    color!("syntax-text", s.text);
    color!("syntax-comment", s.comment);
    color!("syntax-number", s.number);

    number!("radius-6", theme.radii.r6, "px");
    number!("radius-7", theme.radii.r7, "px");
    number!("radius-8", theme.radii.r8, "px");
    number!("radius-9", theme.radii.r9, "px");
    number!("radius-10", theme.radii.r10, "px");
    number!("radius-12", theme.radii.r12, "px");
    number!("space-2", theme.space.s2, "px");
    number!("space-4", theme.space.s4, "px");
    number!("space-6", theme.space.s6, "px");
    number!("space-8", theme.space.s8, "px");
    number!("space-10", theme.space.s10, "px");
    number!("space-12", theme.space.s12, "px");
    number!("space-14", theme.space.s14, "px");
    number!("space-16", theme.space.s16, "px");
    number!("space-18", theme.space.s18, "px");
    number!("space-22", theme.space.s22, "px");

    number!("size-title-bar", theme.sizes.title_bar, "px");
    number!("size-activity-bar", theme.sizes.activity_bar, "px");
    number!("size-status-bar", theme.sizes.status_bar, "px");
    number!("size-button", theme.sizes.button, "px");
    number!("size-icon-button", theme.sizes.icon_button, "px");
    number!("size-icon-small", theme.sizes.icon_small, "px");
    number!("size-sidebar-action", theme.sizes.sidebar_action, "px");
    number!("size-tree-expander", theme.sizes.tree_expander, "px");
    number!("size-sidebar", theme.sizes.sidebar, "px");
    number!("size-right-panel", theme.sizes.right_panel, "px");
    number!(
        "size-composer-max-width",
        theme.sizes.composer_max_width,
        "px"
    );
    number!(
        "size-transcript-max-width",
        theme.sizes.transcript_max_width,
        "px"
    );
    number!("size-bubble-max-width", theme.sizes.bubble_max_width, "px");
    number!("size-title-button-width", theme.sizes.title_btn_w, "px");
    number!("size-context-ring", theme.sizes.ring, "px");
    number!("size-send-button", theme.sizes.send_btn, "px");
    number!("size-small-button", theme.sizes.small_btn, "px");
    number!("size-chip-dot-small", theme.sizes.chip_dot_small, "px");
    number!("size-chip-dot", theme.sizes.chip_dot, "px");
    number!("size-chip-dot-large", theme.sizes.chip_dot_large, "px");
    number!("size-explorer", theme.sizes.explorer, "px");
    number!("size-ide-right-panel", theme.sizes.ide_right_panel, "px");
    number!("size-tab-bar", theme.sizes.tab_bar, "px");
    number!("size-breadcrumb", theme.sizes.breadcrumb, "px");
    number!("size-bottom-panel", theme.sizes.bottom_panel, "px");
    number!("size-gutter", theme.sizes.gutter, "px");
    number!("size-line-number-col", theme.sizes.line_number_col, "px");

    number!("text-base", theme.text.base, "px");
    number!("text-dense", theme.text.dense, "px");
    number!("text-small", theme.text.small, "px");
    number!("text-meta", theme.text.meta, "px");
    number!("text-session-title", theme.text.session_title, "px");
    number!("text-page-title", theme.text.page_title, "px");
    number!("text-mono", theme.text.mono, "px");
    number!("text-micro", theme.text.micro, "px");
    number!("text-line", theme.text.line, "");
    number!("text-chip", theme.text.chip, "px");
    number!("text-chip-small", theme.text.chip_small, "px");
    number!("text-editor", theme.text.editor, "px");
    number!("text-editor-line", theme.text.editor_line, "px");
    number!("text-terminal", theme.text.terminal, "px");
    number!("size-browser-panel", theme.sizes.browser_panel, "px");
    number!("size-browser-devtools", theme.sizes.browser_devtools, "px");
    number!("size-browser-steer", theme.sizes.browser_steer, "px");
    number!("size-browser-badge", theme.sizes.browser_badge, "px");
    number!("size-browser-address", theme.sizes.browser_address, "px");
    number!("text-terminal-line", theme.text.terminal_line, "px");

    let css = css_tokens();
    assert_eq!(
        css.len(),
        103,
        "token count changed; update the Rust comparison"
    );
    assert_eq!(css, expected);
}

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

struct Harness {
    ctx: Context,
    shell: Shell,
    time: f64,
}

impl Harness {
    fn new() -> Self {
        Self::with_shell(Shell::new)
    }

    fn sample() -> Self {
        Self::with_shell(Shell::new_sample)
    }

    fn with_shell(make: fn(&Context) -> Shell) -> Self {
        let ctx = Context::default();
        let shell = make(&ctx);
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
fn title_bar_is_40px_with_all_canvas_controls() {
    let mut h = Harness::sample();
    h.frame(vec![]);
    let out = h.frame(vec![]);
    let bar = out.title_bar;
    assert_eq!(bar.rect.height(), 40.0, "title bar height");
    assert_eq!(bar.rect.width(), 1440.0);
    assert_eq!(out.app, AppKind::Code);

    let mut controls = vec![
        bar.project_button,
        bar.branch_chip,
        bar.search,
        bar.agents_chip,
        bar.browser,
        bar.settings,
    ];
    controls.extend(bar.app_rects);
    controls.extend(bar.mode_rects);
    controls.extend(bar.layout_rects);
    controls.extend(bar.window_buttons);
    for rect in controls {
        assert!(
            rect.is_finite() && rect.width() > 0.0 && rect.height() > 0.0,
            "bad control {rect:?}"
        );
        assert!(
            bar.rect.contains_rect(rect),
            "control outside the bar: {rect:?}"
        );
    }

    let apps = bar.app_rects;
    assert!(apps[0].right() <= apps[1].left() + 0.01 && apps[1].right() <= apps[2].left() + 0.01);
    assert!(bar.mode_rects[0].right() <= bar.mode_rects[1].left() + 0.01);
    assert_eq!(bar.window_buttons.map(|r| r.width()), [46.0, 46.0, 46.0]);
    assert!(bar.window_buttons[0].right() <= bar.window_buttons[1].left() + 0.01);
    assert!(bar.window_buttons[1].right() <= bar.window_buttons[2].left() + 0.01);
    assert_eq!(bar.window_buttons[2].right(), bar.rect.right());

    assert_eq!(h.click(apps[1].center()).app, AppKind::Code);
    assert_eq!(h.click(apps[2].center()).app, AppKind::Code);
}

#[test]
fn region_at_resize_drag_and_buttons() {
    use egui::ResizeDirection as R;
    let window = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0));
    let title_bar = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 40.0));
    let buttons = [
        Rect::from_min_size(pos2(1302.0, 0.0), vec2(46.0, 40.0)),
        Rect::from_min_size(pos2(1348.0, 0.0), vec2(46.0, 40.0)),
        Rect::from_min_size(pos2(1394.0, 0.0), vec2(46.0, 40.0)),
    ];
    let control = Rect::from_min_size(pos2(200.0, 7.0), vec2(80.0, 26.0));
    let layout = ChromeLayout {
        window,
        title_bar,
        window_buttons: buttons,
        controls: &[control],
    };
    let region = |x, y| chrome::region_at(pos2(x, y), &layout, false);
    assert_eq!(region(700.0, 20.0), ChromeRegion::Drag);
    assert_eq!(region(210.0, 20.0), ChromeRegion::Content);
    assert_eq!(region(700.0, 100.0), ChromeRegion::Content);
    assert_eq!(
        region(1320.0, 20.0),
        ChromeRegion::WindowButton(WindowButton::Minimize)
    );
    assert_eq!(
        region(1370.0, 20.0),
        ChromeRegion::WindowButton(WindowButton::Maximize)
    );
    assert_eq!(
        region(1410.0, 20.0),
        ChromeRegion::WindowButton(WindowButton::Close)
    );
    assert_eq!(region(2.0, 2.0), ChromeRegion::Resize(R::NorthWest));
    assert_eq!(
        chrome::resize_direction_at(pos2(1438.0, 2.0), window, false),
        Some(R::NorthEast)
    );
    assert_eq!(region(2.0, 8.0), ChromeRegion::Resize(R::NorthWest));
    assert_eq!(region(2.0, 898.0), ChromeRegion::Resize(R::SouthWest));
    assert_eq!(region(1438.0, 898.0), ChromeRegion::Resize(R::SouthEast));
    assert_eq!(region(700.0, 2.0), ChromeRegion::Resize(R::North));
    assert_eq!(region(700.0, 898.0), ChromeRegion::Resize(R::South));
    assert_eq!(region(2.0, 400.0), ChromeRegion::Resize(R::West));
    assert_eq!(region(1438.0, 400.0), ChromeRegion::Resize(R::East));
}

#[test]
fn maximized_hides_resize_border() {
    let window = Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0));
    for pos in [
        pos2(2.0, 2.0),
        pos2(700.0, 2.0),
        pos2(2.0, 400.0),
        pos2(1438.0, 400.0),
        pos2(1438.0, 898.0),
    ] {
        assert_eq!(chrome::resize_direction_at(pos, window, true), None);
        assert!(chrome::resize_direction_at(pos, window, false).is_some());
    }
}

#[test]
fn fake_port_drains_in_budget() {
    let mut port = FakePort::new();
    for _ in 0..(DRAIN_MAX_EVENTS + 44) {
        port.push_event(PortEvent::Connection(
            forge_ui::agent::PortConnection::Connecting,
        ));
    }
    let drained = port.drain_events(Duration::from_millis(50));
    assert_eq!(drained.len(), DRAIN_MAX_EVENTS);
    assert_eq!(port.pending_events(), 44);
}

#[test]
fn project_menu_items_are_disabled_except_no_project_and_open_folder() {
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
        } else if *label == copy::MENU_OPEN_FOLDER {
            assert_eq!(*state, ItemState::Enabled, "Open folder works in M3");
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
            for font in [font_regular(12.0), font_semibold(12.0)] {
                assert!(
                    fonts.has_glyphs(&font, text),
                    "{text:?} has a glyph that {:?} lacks",
                    font.family
                );
            }
        }
    });
}

#[test]
fn ide_editor_icon_glyphs_are_covered_or_shaped() {
    // Scan the IDE/editor/composer sources so a newly introduced icon glyph cannot silently
    // become tofu. Icons outside Inter and JetBrains Mono must be painted as egui shapes.
    fn source_files(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("source directory") {
            let path = entry.expect("source entry").path();
            if path.is_dir() {
                source_files(&path, out);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                out.push(path);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    for dir in ["ide", "editor", "composer"] {
        source_files(&root.join(dir), &mut files);
    }
    let mut glyphs = std::collections::BTreeSet::new();
    for file in files {
        for glyph in fs::read_to_string(file).expect("source file").chars() {
            if !glyph.is_ascii() {
                glyphs.insert(glyph);
            }
        }
    }

    let h = Harness::new();
    h.ctx.fonts_mut(|fonts| {
        let mut missing = Vec::new();
        for glyph in glyphs {
            let text = glyph.to_string();
            let covered = [
                font_regular(12.0),
                font_semibold(12.0),
                egui::FontId::monospace(12.0),
            ]
            .iter()
            .any(|font| fonts.has_glyphs(font, &text));
            if !covered {
                missing.push(format!("U+{:04X}", glyph as u32));
            }
        }
        assert!(
            missing.is_empty(),
            "uncovered glyphs: {}",
            missing.join(", ")
        );
    });
}

#[test]
fn agent_count_label_uses_singular_for_one() {
    use forge_ui::title_bar::agent_count_label;
    assert_eq!(agent_count_label(1), "1 agent running");
    assert_eq!(agent_count_label(2), "2 agents running");
}

#[test]
fn effort_levels_match_the_selected_engine() {
    use forge_core::engine::EngineKind;
    use forge_core::ipc::EngineInfo;
    use forge_ui::agent::state::effort_levels;

    let mut info = EngineInfo {
        kind: EngineKind::Claude,
        command: "claude".to_owned(),
        installed: true,
        version: None,
        capabilities: forge_core::engine::Capabilities {
            streaming_text: true,
            thinking: true,
            tool_calls: true,
            usage: true,
            exact_cost: true,
            resume: true,
            plan_usage: false,
            effort: true,
        },
        models: Vec::new(),
        models_source: None,
        model_choices: vec![],
        acp: None,
    };
    assert_eq!(
        effort_levels(Some(&info)),
        ["low", "medium", "high", "xhigh", "max"]
    );
    info.kind = EngineKind::Codex;
    assert_eq!(
        effort_levels(Some(&info)),
        ["low", "medium", "high", "xhigh"]
    );
    info.capabilities.effort = false;
    assert!(effort_levels(Some(&info)).is_empty());
    assert!(effort_levels(None).is_empty());
}

#[test]
fn rename_enter_commits_trimmed_title_and_escape_cancels() {
    use forge_ui::sessions::{RenameResolution, resolve_rename};
    assert_eq!(
        resolve_rename("  New name  ", true, false),
        RenameResolution::Commit("New name".to_owned())
    );
    assert_eq!(
        resolve_rename("New name", false, true),
        RenameResolution::Cancel
    );
    assert_eq!(
        resolve_rename("   ", true, false),
        RenameResolution::Cancel,
        "an empty rename does not erase the title"
    );
    assert_eq!(
        resolve_rename("New name", false, false),
        RenameResolution::Editing
    );
}

#[test]
fn failed_start_keeps_draft_and_errors_on_sending_session() {
    use forge_core::agent::{SessionRow, SessionSettings, SessionStatus};
    use forge_core::{ProjectId, Session, SessionId};
    use forge_ui::agent::port::{PortCommandId, PortEvent, PortOperation};
    use forge_ui::agent::state::AgentState;

    let now = forge_core::now_ms();
    let row = |id: i64| SessionRow {
        session: Session {
            id: SessionId(id),
            project: ProjectId(1),
            title: format!("s{id}"),
            created_at_ms: now,
        },
        status: SessionStatus::Idle,
        last_active_ms: now,
        checkpoint: None,
        settings: SessionSettings::default(),
    };
    let mut state = AgentState {
        sessions: vec![row(1), row(2)],
        selected: Some(SessionId(2)),
        ..AgentState::default()
    };
    {
        let ui = state.ui_for(SessionId(1));
        ui.draft = "fix the bug".to_owned();
        ui.attachments.push(std::path::PathBuf::from("src/lib.rs"));
    }
    state.track_send(PortCommandId(9), SessionId(1));
    assert!(state.session_ui[&SessionId(1)].sending);

    state.apply(&PortEvent::Command {
        id: PortCommandId(9),
        operation: PortOperation::StartTurn,
        result: Err("daemon busy".to_owned()),
    });

    let sender = &state.session_ui[&SessionId(1)];
    assert_eq!(
        sender.draft, "fix the bug",
        "a failed start keeps the draft"
    );
    assert_eq!(
        sender.attachments,
        vec![std::path::PathBuf::from("src/lib.rs")],
        "a failed start keeps the attachments"
    );
    assert!(!sender.sending, "the error reply re-enables Send");
    assert_eq!(sender.last_error.as_deref(), Some("daemon busy"));
    let bystander_error = state
        .session_ui
        .get(&SessionId(2))
        .and_then(|ui| ui.last_error.as_deref());
    assert_eq!(
        bystander_error, None,
        "the error belongs to the sending session, not the selected one"
    );
}

#[test]
fn turn_started_clears_draft_after_accepted_send() {
    use forge_core::agent::AgentMode;
    use forge_core::agent::{AgentEvent, SessionRow, SessionSettings, SessionStatus, TurnId};
    use forge_core::engine::EngineKind;
    use forge_core::{Event, EventSeq, Project, ProjectId, Session, SessionId, Topic};
    use forge_ui::agent::port::{PortCommandId, PortEvent, PortOperation, PortOutcome};
    use forge_ui::agent::state::AgentState;

    let now = forge_core::now_ms();
    let mut state = AgentState {
        project: Some(Project {
            id: ProjectId(1),
            root: std::path::PathBuf::from("p"),
            name: "p".to_owned(),
            created_at_ms: now,
        }),
        sessions: vec![SessionRow {
            session: Session {
                id: SessionId(1),
                project: ProjectId(1),
                title: "s1".to_owned(),
                created_at_ms: now,
            },
            status: SessionStatus::Idle,
            last_active_ms: now,
            checkpoint: None,
            settings: SessionSettings::default(),
        }],
        selected: Some(SessionId(1)),
        ..AgentState::default()
    };
    state.ui_for(SessionId(1)).transcript_load = forge_ui::agent::state::TranscriptLoad::Loaded;
    state.ui_for(SessionId(1)).draft = "fix the bug".to_owned();
    state.track_send(PortCommandId(9), SessionId(1));
    state.apply(&PortEvent::Command {
        id: PortCommandId(9),
        operation: PortOperation::StartTurn,
        result: Ok(PortOutcome::TurnStarted { turn: TurnId(1) }),
    });
    let started = AgentEvent::TurnStarted {
        turn: TurnId(1),
        n: 1,
        mode: AgentMode::Build,
        engine: EngineKind::Claude,
        model: None,
        effort: None,
        prompt: "fix the bug".to_owned(),
        attachments: vec![],
        approves_plan: None,
        agent: None,
    };
    state.apply(&PortEvent::Daemon(Event {
        seq: EventSeq(1),
        at_ms: now,
        topic: Topic::session(SessionId(1)),
        kind: started.store_kind().to_owned(),
        payload: serde_json::to_value(&started).expect("json"),
    }));
    let ui = &state.session_ui[&SessionId(1)];
    assert!(ui.draft.is_empty(), "TurnStarted clears the sent draft");
    assert!(!ui.sending, "TurnStarted ends the sending state");
}

fn replay_project_and_row(
    id: i64,
    project: i64,
) -> (forge_core::Project, forge_core::agent::SessionRow) {
    use forge_core::agent::{SessionRow, SessionSettings, SessionStatus};
    use forge_core::{Project, ProjectId, Session, SessionId};
    let now = forge_core::now_ms();
    let row = SessionRow {
        session: Session {
            id: SessionId(id),
            project: ProjectId(project),
            title: format!("s{id}"),
            created_at_ms: now,
        },
        status: SessionStatus::Idle,
        last_active_ms: now,
        checkpoint: None,
        settings: SessionSettings::default(),
    };
    let project = Project {
        id: ProjectId(project),
        root: std::path::PathBuf::from("p"),
        name: "p".to_owned(),
        created_at_ms: now,
    };
    (project, row)
}

fn session_text_events(session: forge_core::SessionId) -> Vec<forge_core::Event> {
    use forge_core::agent::{AgentEvent, AgentMode, TurnId};
    use forge_core::engine::{EngineEvent, EngineKind};
    use forge_core::{Event, EventSeq, Topic};
    let now = forge_core::now_ms();
    let started = AgentEvent::TurnStarted {
        turn: TurnId(1),
        n: 1,
        mode: AgentMode::Build,
        engine: EngineKind::Claude,
        model: None,
        effort: None,
        prompt: "p".to_owned(),
        attachments: vec![],
        approves_plan: None,
        agent: None,
    };
    let delta = EngineEvent::TextDelta {
        text: "hello".to_owned(),
    };
    vec![
        Event {
            seq: EventSeq(1),
            at_ms: now,
            topic: Topic::session(session),
            kind: started.store_kind().to_owned(),
            payload: serde_json::to_value(&started).expect("json"),
        },
        Event {
            seq: EventSeq(2),
            at_ms: now,
            topic: Topic::session(session),
            kind: delta.store_kind().to_owned(),
            payload: serde_json::to_value(&delta).expect("json"),
        },
    ]
}

#[test]
fn reconnect_does_not_duplicate_blocks() {
    use forge_core::SessionId;
    use forge_ui::agent::port::PortEvent;
    use forge_ui::agent::state::AgentState;

    let (project, row) = replay_project_and_row(1, 1);
    let mut state = AgentState {
        project: Some(project),
        sessions: vec![row],
        selected: Some(SessionId(1)),
        ..AgentState::default()
    };
    state.ui_for(SessionId(1)).transcript_load = forge_ui::agent::state::TranscriptLoad::Loaded;
    let events = session_text_events(SessionId(1));
    for event in &events {
        state.apply(&PortEvent::Daemon(event.clone()));
    }
    let ui_blocks = |state: &mut AgentState| state.ui_for(SessionId(1)).model.len();
    let after_first = ui_blocks(&mut state);
    assert!(after_first > 0);
    // A reconnect overlap replays the same seqs; they must fold exactly once.
    for event in &events {
        state.apply(&PortEvent::Daemon(event.clone()));
    }
    assert_eq!(
        ui_blocks(&mut state),
        after_first,
        "replayed seqs must not duplicate transcript blocks"
    );
    let text_len = state
        .session_ui
        .get(&SessionId(1))
        .map(|ui| ui.model.blocks().len())
        .unwrap_or(0);
    assert_eq!(text_len, after_first);
}

#[test]
fn replayed_update_does_not_resurrect_deleted_or_foreign_session() {
    use forge_core::agent::AgentEvent;
    use forge_core::{Event, EventSeq, ProjectId, SessionId, Topic};
    use forge_ui::agent::port::{PortEvent, PortOperation, PortOutcome};
    use forge_ui::agent::state::AgentState;

    let (project, row) = replay_project_and_row(1, 1);
    let mut state = AgentState {
        project: Some(project),
        sessions: vec![row.clone()],
        selected: Some(SessionId(1)),
        ..AgentState::default()
    };
    // Delete the session, then replay its last session.updated: it stays deleted.
    state.apply(&PortEvent::Command {
        id: forge_ui::agent::port::PortCommandId(1),
        operation: PortOperation::DeleteSession,
        result: Ok(PortOutcome::SessionDeleted {
            session: SessionId(1),
        }),
    });
    assert!(state.sessions.is_empty());
    let update = AgentEvent::SessionUpdated(row.clone());
    state.apply(&PortEvent::Daemon(Event {
        seq: EventSeq(3),
        at_ms: forge_core::now_ms(),
        topic: Topic::project(ProjectId(1)),
        kind: "session.updated".to_owned(),
        payload: serde_json::to_value(&update).expect("json"),
    }));
    assert!(
        state.sessions.is_empty(),
        "a replayed update must not resurrect a deleted session"
    );
    // A row of another project never enters the sidebar.
    let (_, foreign) = replay_project_and_row(7, 2);
    let update = AgentEvent::SessionUpdated(foreign);
    state.apply(&PortEvent::Daemon(Event {
        seq: EventSeq(4),
        at_ms: forge_core::now_ms(),
        topic: Topic::project(ProjectId(2)),
        kind: "session.updated".to_owned(),
        payload: serde_json::to_value(&update).expect("json"),
    }));
    assert!(
        state.sessions.is_empty(),
        "another project's sessions stay out of the sidebar"
    );
}

#[test]
fn created_session_announced_before_its_reply_takes_the_later_title() {
    use forge_core::agent::AgentEvent;
    use forge_core::{Event, EventSeq, ProjectId, Topic};
    use forge_ui::agent::port::{PortCommandId, PortEvent, PortOperation, PortOutcome};
    use forge_ui::agent::state::AgentState;

    let (project, mut row) = replay_project_and_row(3, 1);
    row.session.title = "New session".to_owned();
    let mut state = AgentState {
        project: Some(project),
        ..AgentState::default()
    };
    let updated = |seq: u64, row: &forge_core::agent::SessionRow| {
        PortEvent::Daemon(Event {
            seq: EventSeq(seq),
            at_ms: forge_core::now_ms(),
            topic: Topic::project(ProjectId(1)),
            kind: "session.updated".to_owned(),
            payload: serde_json::to_value(AgentEvent::SessionUpdated(row.clone())).expect("json"),
        })
    };
    // The daemon publishes the new row on the event connection before it answers the
    // create on the command connection, so the event can win the race.
    state.apply(&updated(1, &row));
    state.apply(&PortEvent::Command {
        id: PortCommandId(1),
        operation: PortOperation::CreateSession,
        result: Ok(PortOutcome::SessionCreated {
            session: row.clone(),
        }),
    });
    let mut titled = row.clone();
    titled.session.title = "Salam alekum brother".to_owned();
    state.apply(&updated(2, &titled));

    let titles: Vec<&str> = state
        .sessions
        .iter()
        .map(|row| row.session.title.as_str())
        .collect();
    assert_eq!(titles, ["Salam alekum brother"]);
}

#[test]
fn send_becomes_stop_while_running() {
    use forge_core::agent::TurnId;
    use forge_ui::agent::state::SessionUi;
    use forge_ui::composer::send_button_is_stop;
    let mut ui_state = SessionUi::default();
    assert!(!send_button_is_stop(&ui_state));
    ui_state.running_turn = Some(TurnId(7));
    assert!(send_button_is_stop(&ui_state));
    ui_state.running_turn = None;
    assert!(!send_button_is_stop(&ui_state));
}

#[test]
fn composer_footer_collapses_before_ide_width_overlap() {
    use forge_ui::composer::composer_footer_layout;

    let narrow = composer_footer_layout(380.0);
    assert!(narrow.compact);
    assert!(!narrow.show_agent);

    let wide = composer_footer_layout(620.0);
    assert!(!wide.compact);
    assert!(wide.show_agent);
}

#[test]
fn enter_sends_shift_enter_newlines() {
    use forge_ui::composer::{EnterAction, enter_action};
    assert_eq!(enter_action(false), EnterAction::Send);
    assert_eq!(enter_action(true), EnterAction::Newline);
}

#[test]
fn mode_and_engine_persist_per_session() {
    use forge_core::agent::{
        AgentMode, ModelId, SessionPatch, SessionRow, SessionSettings, SessionStatus,
    };
    use forge_core::engine::EngineKind;
    use forge_core::{ProjectId, Session, SessionId};
    use forge_ui::agent::port::{AgentPort, FakePort, PortEvent, PortOperation, PortOutcome};
    use forge_ui::agent::state::AgentState;

    let now = forge_core::now_ms();
    let make = |id: i64, mode: AgentMode| SessionRow {
        session: Session {
            id: SessionId(id),
            project: ProjectId(1),
            title: format!("s{id}"),
            created_at_ms: now,
        },
        status: SessionStatus::Idle,
        last_active_ms: now,
        checkpoint: None,
        settings: SessionSettings {
            mode,
            engine: EngineKind::Claude,
            ..SessionSettings::default()
        },
    };
    let mut state = AgentState {
        sessions: vec![make(1, AgentMode::Build), make(2, AgentMode::Plan)],
        selected: Some(SessionId(1)),
        ..AgentState::default()
    };
    // Settings ride the session row: switching sessions restores each session's mode/engine.
    assert_eq!(
        state.selected_row().map(|r| r.settings.mode),
        Some(AgentMode::Build)
    );
    state.selected = Some(SessionId(2));
    assert_eq!(
        state.selected_row().map(|r| r.settings.mode),
        Some(AgentMode::Plan)
    );
    // An update patch changes only that session's settings.
    let mut port = FakePort::new();
    let mut settings = state.selected_row().expect("row").settings.clone();
    settings.mode = AgentMode::Ask;
    settings.model = ModelId::try_from("opus".to_owned()).ok();
    port.update_session(
        SessionId(2),
        SessionPatch {
            title: None,
            settings: Some(settings),
        },
    );
    for event in port.drain_events(std::time::Duration::from_millis(2)) {
        assert!(matches!(
            event,
            PortEvent::Command {
                operation: PortOperation::UpdateSession,
                result: Ok(PortOutcome::SessionUpdated { .. }),
                ..
            }
        ));
        state.apply(&event);
    }
    assert_eq!(
        state.selected_row().map(|r| r.settings.mode),
        Some(AgentMode::Ask)
    );
    state.selected = Some(SessionId(1));
    assert_eq!(
        state.selected_row().map(|r| r.settings.mode),
        Some(AgentMode::Build),
        "session 1 keeps its own mode"
    );
}

#[test]
fn rewind_dialog_confirm_sends_rewind() {
    use forge_core::SessionId;
    use forge_ui::popups::{DialogChoice, rewind_dialog_resolves};
    let session = SessionId(3);
    assert_eq!(
        rewind_dialog_resolves(DialogChoice::Confirmed, session, 2),
        Some((session, 2)),
        "confirm sends rewind for the dialog's checkpoint"
    );
    assert_eq!(
        rewind_dialog_resolves(DialogChoice::Cancelled, session, 2),
        None
    );
    assert_eq!(
        rewind_dialog_resolves(DialogChoice::Pending, session, 2),
        None
    );
}

#[test]
fn heads_panel_is_empty_state() {
    use forge_ui::heads_panel::HEADS_EMPTY_TITLE;
    assert_eq!(HEADS_EMPTY_TITLE, "No heads yet.");
    let ctx = egui::Context::default();
    let theme = forge_ui::Theme::forge_dark();
    let mut texts = Vec::new();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(430.0, 600.0),
        )),
        ..Default::default()
    };
    let mut state = forge_ui::agent::state::AgentState::default();
    let mut full = ctx.run_ui(input, |ui| {
        forge_ui::heads_panel::show_heads_panel(ui, &theme, &mut state);
    });
    full.textures_delta.clear();
    fn collect(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
        match shape {
            egui::epaint::Shape::Text(t) => out.push(t.galley.text().to_owned()),
            egui::epaint::Shape::Vec(v) => v.iter().for_each(|s| collect(s, out)),
            _ => {}
        }
    }
    for clipped in &full.shapes {
        collect(&clipped.shape, &mut texts);
    }
    assert!(
        texts.iter().any(|t| t.contains("No heads yet")),
        "{texts:?}"
    );
}
