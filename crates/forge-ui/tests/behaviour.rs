//! Headless behaviour tests for the shell: state across frames, disabled menu items, Escape,
//! title-bar height at several scale factors and the empty-state text per app.

use egui::epaint::Shape;
use egui::{Context, Event, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, vec2};
use forge_ui::agent::FakePort;
use forge_ui::ide::LayoutMode;
use forge_ui::{AppKind, Shell, ShellOutput, copy};

struct Harness {
    ctx: Context,
    shell: Shell,
    time: f64,
    size: egui::Vec2,
    texts: Vec<String>,
}

fn collect_text(shape: &Shape, out: &mut Vec<String>) {
    match shape {
        Shape::Text(t) => out.push(t.galley.text().to_owned()),
        Shape::Vec(v) => v.iter().for_each(|s| collect_text(s, out)),
        _ => {}
    }
}

impl Harness {
    fn new(ppp: f32) -> Self {
        Self::new_sized(ppp, vec2(1440.0, 900.0))
    }

    fn new_sized(ppp: f32, size: egui::Vec2) -> Self {
        let ctx = Context::default();
        ctx.set_pixels_per_point(ppp);
        let shell = Shell::new(&ctx);
        Self {
            ctx,
            shell,
            time: 0.0,
            size,
            texts: Vec::new(),
        }
    }

    fn frame(&mut self, events: Vec<Event>) -> ShellOutput {
        self.time += 0.05;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.size)),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let mut out = None;
        let Harness { ctx, shell, .. } = self;
        let mut full = ctx.run_ui(input, |ui| out = Some(shell.show(ui)));
        full.textures_delta.clear();
        self.texts.clear();
        for clipped in &full.shapes {
            collect_text(&clipped.shape, &mut self.texts);
        }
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
        self.frame(vec![]);
        out
    }

    fn escape(&mut self) {
        let key = |pressed| Event::Key {
            key: Key::Escape,
            physical_key: Some(Key::Escape),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![key(true)]);
        self.frame(vec![key(false)]);
    }

    fn has_text(&self, needle: &str) -> bool {
        self.texts.iter().any(|t| t == needle)
    }
}

#[test]
fn ide_switch_persists_per_project() {
    let ctx = Context::default();
    let mut shell = Shell::new(&ctx);
    shell.set_port(Box::new(FakePort::new()));
    let root_a = std::path::PathBuf::from("project-a");
    let root_b = std::path::PathBuf::from("project-b");
    let frame = |shell: &mut Shell| {
        let mut full = ctx.run_ui(RawInput::default(), |ui| {
            shell.show(ui);
        });
        full.textures_delta.clear();
    };

    shell.open_project(root_a.clone());
    frame(&mut shell);
    frame(&mut shell);
    shell.set_layout_mode(LayoutMode::Ide);

    shell.open_project(root_b.clone());
    frame(&mut shell);
    frame(&mut shell);
    assert_eq!(shell.layout_mode(), LayoutMode::Agentic);

    shell.open_project(root_a);
    frame(&mut shell);
    frame(&mut shell);
    assert_eq!(shell.layout_mode(), LayoutMode::Ide);
}

#[test]
fn ide_sample_uses_real_editor_buffer() {
    let ctx = Context::default();
    let mut shell = Shell::new_sample(&ctx);
    shell.set_layout_mode(LayoutMode::Ide);
    let mut texts = Vec::new();
    for frame in 0..4 {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            time: Some(frame as f64 * 0.05),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| {
            shell.show(ui);
        });
        full.textures_delta.clear();
        texts.clear();
        for clipped in &full.shapes {
            collect_text(&clipped.shape, &mut texts);
        }
    }
    assert!(texts.iter().any(|text| text == "page.tsx"), "{texts:?}");
    assert!(
        texts.iter().any(|text| text.contains("getPosts")),
        "sample source should be painted by the real editor: {texts:?}"
    );
    assert!(
        !texts.iter().any(|text| text.starts_with("Editor slot")),
        "placeholder must be gone: {texts:?}"
    );
}

#[test]
fn disabled_app_destinations_render_but_do_not_switch() {
    let mut h = Harness::new(1.0);
    h.frame(vec![]);
    let rects = h.frame(vec![]).title_bar.app_rects;
    for rect in [rects[1], rects[2]] {
        assert_eq!(h.click(rect.center()).app, AppKind::Code);
    }
    for _ in 0..20 {
        assert_eq!(h.frame(vec![]).app, AppKind::Code, "idle frames keep Code");
    }
    // Moving the pointer without clicking does not switch either.
    h.frame(vec![Event::PointerMoved(rects[2].center())]);
    assert_eq!(h.frame(vec![]).app, AppKind::Code);
}

#[test]
fn clicks_below_the_title_bar_do_not_switch_the_app() {
    let mut h = Harness::new(1.0);
    h.frame(vec![]);
    let out = h.frame(vec![]);
    let below = Pos2::new(out.title_bar.app_rects[1].center().x, 300.0);
    assert_eq!(h.click(below).app, AppKind::Code);
}

#[test]
fn disabled_menu_items_do_not_close_the_menu_or_change_anything() {
    let mut h = Harness::new(1.0);
    h.frame(vec![]);
    let button = h.frame(vec![]).title_bar.project_button;
    h.click(button.center());
    assert!(egui::Popup::is_any_open(&h.ctx));
    // Layout: popup top ~ button bottom + 4; header ~22 px, "No project" ~30 px, divider ~13 px,
    // then "Open folder…" (now enabled) ~30 px: +120 lands in the still-disabled "Clone" row.
    let probe = Pos2::new(button.left() + 40.0, button.bottom() + 4.0 + 120.0);
    let layer = h.ctx.layer_id_at(probe).expect("a layer under the probe");
    assert_ne!(
        layer.order,
        egui::Order::Background,
        "probe must hit the popup, not the body: {layer:?}"
    );
    for _ in 0..3 {
        let out = h.click(probe);
        assert!(
            egui::Popup::is_any_open(&h.ctx),
            "clicking a disabled item keeps the menu open"
        );
        assert_eq!(out.app, AppKind::Code);
    }
}

#[test]
fn escape_with_menu_closed_does_nothing() {
    let mut h = Harness::new(1.0);
    h.frame(vec![]);
    let rects = h.frame(vec![]).title_bar.app_rects;
    h.click(rects[2].center());
    assert!(!egui::Popup::is_any_open(&h.ctx));
    h.escape();
    assert!(!egui::Popup::is_any_open(&h.ctx));
    let out = h.frame(vec![]);
    assert_eq!(out.app, AppKind::Code, "Escape must not reset the app");
    assert_eq!(out.title_bar.rect.height(), 40.0);
}

#[test]
fn escape_closes_menu_and_menu_can_reopen() {
    let mut h = Harness::new(1.0);
    h.frame(vec![]);
    let button = h.frame(vec![]).title_bar.project_button;
    for _ in 0..3 {
        h.click(button.center());
        assert!(egui::Popup::is_any_open(&h.ctx));
        h.escape();
        assert!(!egui::Popup::is_any_open(&h.ctx));
    }
}

#[test]
fn title_bar_is_40_points_at_every_scale_factor() {
    for ppp in [1.0_f32, 1.25, 1.5, 2.0] {
        let mut h = Harness::new(ppp);
        h.frame(vec![]);
        let out = h.frame(vec![]);
        assert_eq!(out.title_bar.rect.height(), 40.0, "ppp {ppp}");
        assert_eq!(out.title_bar.rect.min.y, 0.0, "ppp {ppp}");
        let physical = out.title_bar.rect.height() * ppp;
        assert_eq!(physical, physical.round(), "whole physical pixels at {ppp}");
        for r in out.title_bar.app_rects {
            assert!(out.title_bar.rect.contains_rect(r), "ppp {ppp}: {r:?}");
        }
        assert!(
            out.title_bar
                .rect
                .contains_rect(out.title_bar.project_button)
        );
    }
}

#[test]
fn body_shows_the_code_empty_state_and_layout_toggles_hide_panes() {
    assert_eq!(AppKind::Code.empty_state(), copy::EMPTY_CODE);
    assert_eq!(copy::EMPTY_CODE, "Open a folder to start.");
    assert_eq!(AppKind::Seo.empty_state(), copy::EMPTY_SEO);
    assert_eq!(AppKind::Automations.empty_state(), copy::EMPTY_AUTOMATIONS);

    let mut h = Harness::new(1.0);
    h.frame(vec![]);
    let out = h.frame(vec![]);
    assert!(h.has_text(copy::EMPTY_CODE), "{:?}", h.texts);
    assert!(out.left.is_some());
    assert!(out.right.is_some());
    assert_eq!(out.status_bar.height(), 24.0);

    let out = h.click(out.title_bar.layout_rects[0].center());
    assert!(out.left.is_none(), "left toggle hides the sessions pane");
    assert!(out.right.is_some());
    let out = h.click(out.title_bar.layout_rects[2].center());
    assert!(out.right.is_none(), "right toggle hides the Heads pane");
    // The bottom panel is a later milestone: its button renders but does nothing yet.
    let out = h.click(out.title_bar.layout_rects[1].center());
    assert!(out.left.is_none());
    assert!(out.right.is_none());
}

#[test]
fn narrow_window_collapses_heads_and_keeps_the_workspace_wide_enough() {
    let mut narrow = Harness::new_sized(1.0, vec2(960.0, 630.0));
    let out = narrow.frame(vec![]);
    assert!(out.left.is_some());
    assert!(out.right.is_none(), "the Heads pane collapses at 960 px");
    assert!(
        out.center.width() >= 650.0,
        "the workspace keeps the width the fixed Heads pane took: {:?}",
        out.center
    );

    let mut wide = Harness::new(1.0);
    let out = wide.frame(vec![]);
    assert!(out.right.is_some(), "wide windows keep the Heads pane");
}

#[test]
fn narrow_window_collapses_ide_right_panel() {
    let mut narrow = Harness::new_sized(1.0, vec2(960.0, 630.0));
    narrow.shell.set_layout_mode(LayoutMode::Ide);
    narrow.frame(vec![]);
    assert!(!narrow.has_text("Agent"), "the IDE Agent tab collapses");
    assert!(!narrow.has_text("Heads"), "the IDE Heads tab collapses");

    let mut wide = Harness::new(1.0);
    wide.shell.set_layout_mode(LayoutMode::Ide);
    wide.frame(vec![]);
    assert!(
        wide.has_text("Agent"),
        "wide IDE windows keep the Agent tab"
    );
    assert!(
        wide.has_text("Heads"),
        "wide IDE windows keep the Heads tab"
    );
}

#[test]
fn app_kind_labels_and_order() {
    assert_eq!(AppKind::default(), AppKind::Code);
    let labels: Vec<_> = AppKind::ALL.iter().map(|k| k.label()).collect();
    assert_eq!(labels, ["Code", "SEO", "Automations"]);
}

#[test]
fn inline_rename_enter_commits_the_title() {
    use forge_core::agent::{SessionRow, SessionSettings, SessionStatus};
    use forge_core::{Project, ProjectId, Session, SessionId};

    let mut h = Harness::new(1.0);
    let now = forge_core::now_ms();
    let session = SessionId(1);
    let row = SessionRow {
        session: Session {
            id: session,
            project: ProjectId(1),
            title: "Old title".to_owned(),
            created_at_ms: now,
        },
        status: SessionStatus::Idle,
        last_active_ms: now,
        checkpoint: None,
        settings: SessionSettings::default(),
    };
    {
        let state = h.shell.agent_state_mut();
        state.project = Some(Project {
            id: ProjectId(1),
            root: std::path::PathBuf::from("project"),
            name: "project".to_owned(),
            created_at_ms: now,
        });
        state.sessions = vec![row];
        state.selected = Some(session);
        state.ui_for(session).rename = Some("New title".to_owned());
    }
    h.frame(vec![]);
    h.frame(vec![]);
    let key = |pressed| Event::Key {
        key: Key::Enter,
        physical_key: Some(Key::Enter),
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    h.frame(vec![key(true)]);
    h.frame(vec![key(false)]);
    assert!(
        h.shell.agent_state().session_ui[&session].rename.is_none(),
        "Enter must finish the inline rename"
    );
}
