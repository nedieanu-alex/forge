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
    /// Every painted text with its screen rect, for clicking widgets by their label.
    text_rects: Vec<(String, Rect)>,
    repaint_delay: std::time::Duration,
}

fn collect_text_rects(shape: &Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        Shape::Text(t) => out.push((
            t.galley.text().to_owned(),
            t.galley.rect.translate(t.pos.to_vec2()),
        )),
        Shape::Vec(v) => v.iter().for_each(|s| collect_text_rects(s, out)),
        _ => {}
    }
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
            text_rects: Vec::new(),
            repaint_delay: std::time::Duration::MAX,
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
        self.repaint_delay = full
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map(|output| output.repaint_delay)
            .unwrap_or(std::time::Duration::MAX);
        full.textures_delta.clear();
        self.texts.clear();
        self.text_rects.clear();
        for clipped in &full.shapes {
            collect_text(&clipped.shape, &mut self.texts);
            collect_text_rects(&clipped.shape, &mut self.text_rects);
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

    /// Centres of every painted text equal to `needle`, in paint order.
    fn text_centers(&self, needle: &str) -> Vec<Pos2> {
        self.text_rects
            .iter()
            .filter(|(text, _)| text == needle)
            .map(|(_, rect)| rect.center())
            .collect()
    }

    fn key(&mut self, key: Key) {
        let event = |pressed| Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        self.frame(vec![event(true)]);
        self.frame(vec![event(false)]);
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
fn ctrl_s_through_shell_saves_dirty_editor() {
    use forge_core::{Project, ProjectId};

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "forge-shell-save-test-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("create project fixture");
    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").expect("write source fixture");

    let mut h = Harness::new(1.0);
    h.shell.agent_state_mut().project = Some(Project {
        id: ProjectId(1),
        root: root.clone(),
        name: "save-test".to_owned(),
        created_at_ms: forge_core::now_ms(),
    });
    h.shell.set_layout_mode(LayoutMode::Ide);
    h.frame(vec![]);
    h.frame(vec![]);
    h.shell
        .open_ide_file_for_test(file.clone())
        .expect("open editor fixture");
    let center = h.frame(vec![]).center;
    h.click(Pos2::new(center.center().x, center.top() + 90.0));
    h.frame(vec![Event::Text("// typed in the editor\n".to_owned())]);
    h.frame(vec![]);
    assert!(
        h.shell.ide_active_dirty_for_test(),
        "the real editor input path should mark the buffer dirty before saving"
    );

    let key = |pressed| Event::Key {
        key: Key::S,
        physical_key: Some(Key::S),
        pressed,
        repeat: false,
        modifiers: Modifiers::CTRL,
    };
    h.frame(vec![Event::ModifiersChanged(Modifiers::CTRL), key(true)]);
    h.frame(vec![key(false), Event::ModifiersChanged(Modifiers::NONE)]);
    h.frame(vec![]);

    let disk = std::fs::read_to_string(&file).expect("read saved fixture");
    assert!(
        disk.contains("// typed in the editor"),
        "Ctrl+S through the shell input path must save the editor buffer; disk: {disk:?}"
    );
    assert!(
        !h.shell.ide_active_dirty_for_test(),
        "the tab should be clean after Ctrl+S saves"
    );
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_dir(root);
}

#[test]
fn external_change_with_dirty_editor_shows_conflict_bar() {
    use forge_core::{Project, ProjectId};

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "forge-shell-external-test-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("create project fixture");
    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").expect("write source fixture");

    let mut h = Harness::new(1.0);
    h.shell.agent_state_mut().project = Some(Project {
        id: ProjectId(1),
        root: root.clone(),
        name: "external-test".to_owned(),
        created_at_ms: forge_core::now_ms(),
    });
    h.shell.set_layout_mode(LayoutMode::Ide);
    h.frame(vec![]);
    h.frame(vec![]);
    h.shell
        .open_ide_file_for_test(file.clone())
        .expect("open editor fixture");
    let center = h.frame(vec![]).center;
    h.click(Pos2::new(center.center().x, center.top() + 90.0));
    h.frame(vec![Event::Text("// unsaved local edit\n".to_owned())]);
    h.frame(vec![]);
    assert!(h.shell.ide_active_dirty_for_test());

    std::fs::write(&file, "fn main() {}\n// external change\n").expect("external write");
    let mut saw_conflict = false;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.frame(vec![]);
        if h.has_text("File changed on disk —") {
            saw_conflict = true;
            break;
        }
    }

    assert!(
        saw_conflict,
        "an external change while the buffer is dirty must show the conflict bar; texts: {:?}",
        h.texts
    );
    assert!(
        h.shell.ide_active_dirty_for_test(),
        "the dirty buffer must not be overwritten by the external change"
    );
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_dir(root);
}

#[test]
fn external_change_with_clean_editor_reloads_without_conflict() {
    use forge_core::{Project, ProjectId};

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "forge-shell-clean-reload-test-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("create project fixture");
    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").expect("write source fixture");

    let mut h = Harness::new(1.0);
    h.shell.agent_state_mut().project = Some(Project {
        id: ProjectId(1),
        root: root.clone(),
        name: "clean-reload-test".to_owned(),
        created_at_ms: forge_core::now_ms(),
    });
    h.shell.set_layout_mode(LayoutMode::Ide);
    h.frame(vec![]);
    h.frame(vec![]);
    h.shell
        .open_ide_file_for_test(file.clone())
        .expect("open editor fixture");
    h.frame(vec![]);

    std::fs::write(&file, "fn main() {}\n// external clean reload\n").expect("external write");
    let mut reloaded = false;
    for _ in 0..40 {
        std::thread::sleep(std::time::Duration::from_millis(50));
        h.frame(vec![]);
        if h.texts
            .iter()
            .any(|text| text == "// external clean reload")
        {
            reloaded = true;
            break;
        }
    }

    assert!(
        reloaded,
        "a clean buffer should reload external content silently; texts: {:?}",
        h.texts
    );
    assert!(
        !h.has_text("File changed on disk —"),
        "a clean reload must not show the conflict bar"
    );
    assert!(!h.shell.ide_active_dirty_for_test());
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_dir(root);
}

#[test]
fn ctrl_s_on_externally_changed_dirty_editor_shows_conflict() {
    let unique = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "forge-shell-save-conflict-test-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("create project fixture");
    let file = root.join("main.rs");
    std::fs::write(&file, "fn main() {}\n").expect("write source fixture");

    // No project is attached here, so the polling watcher is disabled and the first possible
    // conflict source is the real Ctrl+S input path itself.
    let mut h = Harness::new(1.0);
    h.shell.set_layout_mode(LayoutMode::Ide);
    h.frame(vec![]);
    h.shell
        .open_ide_file_for_test(file.clone())
        .expect("open editor fixture");
    let center = h.frame(vec![]).center;
    h.click(Pos2::new(center.center().x, center.top() + 90.0));
    h.frame(vec![Event::Text("// unsaved local edit\n".to_owned())]);
    h.frame(vec![]);
    assert!(h.shell.ide_active_dirty_for_test());
    std::fs::write(&file, "fn main() {}\n// external change\n").expect("external write");

    let key = |pressed| Event::Key {
        key: Key::S,
        physical_key: Some(Key::S),
        pressed,
        repeat: false,
        modifiers: Modifiers::CTRL,
    };
    h.frame(vec![Event::ModifiersChanged(Modifiers::CTRL), key(true)]);
    h.frame(vec![key(false), Event::ModifiersChanged(Modifiers::NONE)]);

    assert!(
        h.has_text("File changed on disk —"),
        "Ctrl+S must surface the disk conflict instead of overwriting; texts: {:?}",
        h.texts
    );
    let disk = std::fs::read_to_string(&file).expect("read conflict fixture");
    assert!(
        disk.contains("// external change") && !disk.contains("// unsaved local edit"),
        "the conflicting save must not overwrite the external version: {disk:?}"
    );
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_dir(root);
}

#[test]
fn gutter_bases_from_repo_replies_schedule_repaint_and_paint_marks() {
    use forge_core::agent::{SessionRow, SessionSettings, SessionStatus};
    use forge_core::ipc_repo::RepoBlobRef;
    use forge_core::{Project, ProjectId, Session, SessionId};
    use forge_ui::editor::GutterMark;

    let unique = std::time::SystemTime::now()
        .duration_since(std::time::SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "forge-shell-gutter-test-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).expect("create project fixture");
    let file = root.join("main.rs");
    let current = "fn main() {}\n// agent addition\n";
    std::fs::write(&file, current).expect("write source fixture");

    let project = ProjectId(1);
    let session = SessionId(7);
    let now = forge_core::now_ms();
    let mut port = FakePort::new();
    port.push_blob_reply(
        RepoBlobRef::Checkpoint {
            session,
            checkpoint: 1,
        },
        "main.rs",
        current.as_bytes(),
    );

    let mut h = Harness::new(1.0);
    h.shell.set_port(Box::new(port));
    {
        let state = h.shell.agent_state_mut();
        state.project = Some(Project {
            id: project,
            root: root.clone(),
            name: "gutter-test".to_owned(),
            created_at_ms: now,
        });
        state.selected = Some(session);
        state.sessions = vec![SessionRow {
            session: Session {
                id: session,
                project,
                title: "session".to_owned(),
                created_at_ms: now,
            },
            status: SessionStatus::Idle,
            last_active_ms: now,
            checkpoint: Some(1),
            settings: SessionSettings::default(),
        }];
    }
    h.shell.set_layout_mode(LayoutMode::Ide);
    h.frame(vec![]);
    h.frame(vec![]);
    h.shell
        .open_ide_file_for_test(file.clone())
        .expect("open editor fixture");

    h.frame(vec![]); // issues the blob requests
    h.frame(vec![]); // applies their replies and notices the base revision change
    assert!(
        h.repaint_delay < std::time::Duration::MAX,
        "a gutter-base change must schedule the frame that recomputes marks; delay: {:?}",
        h.repaint_delay
    );

    let mut mark = None;
    for _ in 0..12 {
        std::thread::sleep(std::time::Duration::from_millis(30));
        h.frame(vec![]);
        mark = h.shell.ide_active_gutter_mark_for_test(1);
        if mark.is_some() {
            break;
        }
    }
    assert_eq!(
        mark,
        Some(GutterMark::Agent),
        "the post-turn checkpoint blob should make the agent-added line green"
    );
    let _ = std::fs::remove_file(file);
    let _ = std::fs::remove_dir(root);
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

#[test]
fn no_project_buttons_open_the_folder_picker_instead_of_doing_nothing() {
    // Before the fix "+", "New session" and "Start a session" did nothing without a project,
    // and the Agentic empty state had no way to open one.
    let mut h = Harness::new(1.0);
    h.frame(vec![]);
    h.frame(vec![]);
    let buttons = h.text_centers(copy::MENU_OPEN_FOLDER);
    assert_eq!(
        buttons.len(),
        2,
        "sidebar and centre both offer it: {:?}",
        h.texts
    );
    for pos in buttons {
        h.click(pos);
        assert!(
            h.shell.take_open_folder_click(),
            "clicking {pos:?} opens the picker"
        );
    }

    h.shell.set_layout_mode(LayoutMode::Ide);
    h.frame(vec![]);
    h.frame(vec![]);
    let right = h
        .text_centers(copy::MENU_OPEN_FOLDER)
        .into_iter()
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap_or_else(|| panic!("IDE right panel offers Open folder: {:?}", h.texts));
    h.click(right);
    assert!(
        h.shell.take_open_folder_click(),
        "IDE right panel opens the picker"
    );
}

#[test]
fn draft_composer_send_creates_a_session_and_sends_the_prompt() {
    let mut h = Harness::new(1.0);
    h.shell.set_port(Box::new(FakePort::new()));
    h.shell
        .open_project(std::path::PathBuf::from("draft-project"));
    for _ in 0..3 {
        h.frame(vec![]);
    }
    assert!(h.shell.agent_state().project.is_some());
    assert!(h.shell.agent_state().selected.is_none());
    assert!(
        h.has_text("What should we work on?"),
        "a project with no session still shows the composer prompt: {:?}",
        h.texts
    );

    h.shell.agent_state_mut().focus_composer = true;
    h.frame(vec![]);
    h.frame(vec![Event::Text("Add a README".to_owned())]);
    h.key(Key::Enter);
    for _ in 0..4 {
        h.frame(vec![]);
    }

    let state = h.shell.agent_state();
    let session = state
        .selected
        .unwrap_or_else(|| panic!("the first send creates and selects a session"));
    assert_eq!(state.sessions.len(), 1);
    let ui = state
        .session_ui
        .get(&session)
        .unwrap_or_else(|| panic!("session ui"));
    assert_eq!(
        ui.draft.trim(),
        "Add a README",
        "the draft moved into the session"
    );
    assert!(
        ui.sending,
        "the prompt went out as a turn start (the draft clears on the turn-started event)"
    );
}

#[test]
fn project_menu_lists_recent_projects_and_opens_the_picked_one() {
    use forge_core::{Project, ProjectId};

    let mut h = Harness::new(1.0);
    h.shell.set_port(Box::new(FakePort::new()));
    let out = h.frame(vec![]);
    h.frame(vec![]);
    h.shell.agent_state_mut().recent_projects = vec![Project {
        id: ProjectId(7),
        root: std::path::PathBuf::from("beta"),
        name: "beta".to_owned(),
        created_at_ms: 0,
    }];
    h.click(out.title_bar.project_button.center());
    let beta = h
        .text_centers("beta")
        .into_iter()
        .next()
        .unwrap_or_else(|| panic!("the menu lists the recent project: {:?}", h.texts));
    h.click(beta);
    for _ in 0..2 {
        h.frame(vec![]);
    }
    let project = h
        .shell
        .agent_state()
        .project
        .clone()
        .unwrap_or_else(|| panic!("picking a recent project opens it"));
    assert_eq!(project.root, std::path::PathBuf::from("beta"));
}

fn test_engine(
    kind: forge_core::engine::EngineKind,
    installed: bool,
    version: &str,
) -> forge_core::ipc::EngineInfo {
    use forge_core::agent::{ModelChoice, ModelId};
    let model_choices = if kind == forge_core::engine::EngineKind::Claude {
        vec![
            ModelChoice::Default,
            ModelChoice::Model {
                model: ModelId::try_from("opus".to_owned())
                    .unwrap_or_else(|_| panic!("valid model id")),
            },
        ]
    } else {
        vec![ModelChoice::Default]
    };
    forge_core::ipc::EngineInfo {
        kind,
        command: format!("{kind:?}").to_lowercase(),
        installed,
        version: installed.then(|| version.to_owned()),
        capabilities: forge_core::engine::Capabilities {
            streaming_text: true,
            thinking: false,
            tool_calls: true,
            usage: true,
            exact_cost: false,
            resume: true,
            plan_usage: false,
            effort: kind == forge_core::engine::EngineKind::Claude,
        },
        models: if kind == forge_core::engine::EngineKind::Claude {
            vec![
                test_model("claude-opus-5-5", "Opus 5.5"),
                test_model("claude-sonnet-5-5", "Sonnet 5.5"),
            ]
        } else {
            Vec::new()
        },
        models_source: (kind == forge_core::engine::EngineKind::Claude).then(|| {
            forge_core::ipc::ModelSource::Catalogue {
                fetched_at_ms: forge_core::now_ms(),
            }
        }),
        model_choices,
        acp: None,
    }
}

fn test_model(id: &str, name: &str) -> forge_core::ipc::ModelInfo {
    forge_core::ipc::ModelInfo {
        id: forge_core::agent::ModelId::try_from(id.to_owned())
            .unwrap_or_else(|_| panic!("valid model id")),
        name: name.to_owned(),
        efforts: ["low", "medium", "high", "xhigh", "max"]
            .into_iter()
            .filter_map(|level| forge_core::agent::EffortLevel::try_from(level).ok())
            .collect(),
        default_effort: None,
        released: None,
    }
}

fn click_text(h: &mut Harness, needle: &str) {
    h.frame(vec![]);
    h.frame(vec![]);
    let at = h
        .text_centers(needle)
        .last()
        .copied()
        .unwrap_or_else(|| panic!("no `{needle}` on screen: {:?}", h.texts));
    h.click(at);
}

#[test]
fn agent_chip_switches_between_one_agent_and_hydra_and_back() {
    use forge_core::engine::EngineKind;

    let mut h = Harness::new(1.0);
    let engines = vec![
        test_engine(EngineKind::Claude, true, "2.1.280"),
        test_engine(EngineKind::Codex, true, "0.165.0"),
        test_engine(EngineKind::CursorAgent, false, ""),
    ];
    h.shell
        .set_port(Box::new(FakePort::new().with_engines(engines.clone())));
    h.shell
        .open_project(std::path::PathBuf::from("picker-project"));
    for _ in 0..3 {
        h.frame(vec![]);
    }
    h.shell.agent_state_mut().engines = engines;
    h.frame(vec![]);
    assert!(h.has_text("Claude ⌄"), "one agent chip: {:?}", h.texts);
    assert!(!h.has_text("Pair ⌄"), "the separate pair chip is gone");

    // Opens on Single agent: engines with versions, the missing one marked.
    click_text(&mut h, "Claude ⌄");
    for text in [
        "Single agent",
        "Hydra",
        "Claude Code",
        "2.1.280",
        "Codex",
        "not installed",
    ] {
        assert!(h.has_text(text), "`{text}` in the popup: {:?}", h.texts);
    }

    // Hydra tab: pick a pair; the chip says so.
    click_text(&mut h, "Hydra");
    assert!(h.has_text("Opus leads Codex ×2"), "{:?}", h.texts);
    click_text(&mut h, "Opus leads Codex ×2");
    assert!(
        h.has_text("Hydra · Opus leads Codex ×2 ⌄"),
        "chip names the pair: {:?}",
        h.texts
    );

    // Reopens on the Hydra tab; Single agent → Codex returns to one agent.
    click_text(&mut h, "Hydra · Opus leads Codex ×2 ⌄");
    assert!(h.has_text("Manage pairs…"), "opens on Hydra: {:?}", h.texts);
    click_text(&mut h, "Single agent");
    click_text(&mut h, "Codex");
    assert!(h.has_text("Codex ⌄"), "back to one agent: {:?}", h.texts);
    assert!(!h.has_text("Hydra · Opus leads Codex ×2 ⌄"));

    // Picking an engine keeps the popup open on its models (agent picker v2, canvas A).
    assert!(
        h.has_text("MODEL") && h.has_text("Codex list comes later"),
        "still open after the engine pick: {:?}",
        h.texts
    );
    click_text(&mut h, "Claude Code");
    // The popup grew upward: let it settle before clicking by position.
    h.frame(vec![]);
    for text in [
        "MODEL",
        "Default",
        "Opus 5.5",
        "claude-opus-5-5",
        "Sonnet 5.5",
        "EFFORT",
        "From models.dev · today",
        "Update model lists",
    ] {
        assert!(
            h.has_text(text),
            "`{text}` after picking Claude: {:?}",
            h.texts
        );
    }
    assert!(!h.has_text("high ⌄"), "the separate effort chip is gone");

    // A model pick keeps it open for the effort; the effort pick closes it.
    click_text(&mut h, "Opus 5.5");
    assert!(h.has_text("Claude · Opus 5.5 ⌄"), "{:?}", h.texts);
    assert!(
        h.has_text("EFFORT"),
        "still open for the effort: {:?}",
        h.texts
    );
    click_text(&mut h, "high");
    assert!(h.has_text("Claude · Opus 5.5 · high ⌄"), "{:?}", h.texts);
    assert!(!h.has_text("EFFORT"), "an effort pick closes the popup");

    // Search narrows the list.
    click_text(&mut h, "Claude · Opus 5.5 · high ⌄");
    click_text(&mut h, "Search");
    h.frame(vec![egui::Event::Text("sonnet".to_owned())]);
    h.frame(vec![]);
    assert!(h.has_text("Sonnet 5.5"), "{:?}", h.texts);
    assert!(!h.has_text("Opus 5.5"), "filtered out: {:?}", h.texts);

    // The switch turns list updates off and tells the daemon.
    let label = h
        .text_rects
        .iter()
        .find(|(text, _)| text == "Update model lists")
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("switch label: {:?}", h.texts));
    h.click(Pos2::new(label.right() + 23.0, label.center().y));
    assert!(!h.shell.agent_state_mut().model_updates, "switch is off");
    assert!(h.has_text("Kept list from today"), "{:?}", h.texts);
}

/// The title bar's branch chip opens source control, from the Agentic screen too.
#[test]
fn branch_chip_opens_source_control() {
    let mut h = Harness::new(1.0);
    h.shell.set_port(Box::new(FakePort::new()));
    h.shell
        .open_project(std::path::PathBuf::from("branch-project"));
    for _ in 0..3 {
        h.frame(vec![]);
    }
    h.shell.agent_state_mut().branch = Some("main".to_owned());
    h.frame(vec![]);
    assert!(!h.has_text("Commit"), "source control starts closed");
    click_text(&mut h, " main");
    h.frame(vec![]);
    assert_eq!(h.shell.layout_mode(), LayoutMode::Ide);
    assert!(
        h.has_text("Source control") && h.has_text("Commit"),
        "source control is open: {:?}",
        h.texts
    );
}

/// Picking Source control in the activity bar shows it even when the side panel was hidden;
/// before, the click changed the selection and nothing appeared.
#[test]
fn source_control_icon_reveals_a_hidden_side_panel() {
    let mut h = Harness::new(1.0);
    h.shell.set_port(Box::new(FakePort::new()));
    h.shell
        .open_project(std::path::PathBuf::from("scm-project"));
    for _ in 0..3 {
        h.frame(vec![]);
    }
    h.shell.set_layout_mode(LayoutMode::Ide);
    h.shell.set_left_panel_visible(false);
    h.frame(vec![]);
    assert!(!h.has_text("Source control"), "{:?}", h.texts);
    // Fourth activity item: 40 px title bar, 8 px inset, 30 px buttons 3 px apart.
    h.click(egui::pos2(23.0, 40.0 + 8.0 + 3.0 * 33.0 + 15.0));
    h.frame(vec![]);
    assert!(
        h.has_text("Source control") && h.has_text("Commit"),
        "source control is open: {:?}",
        h.texts
    );
}

fn acp_option(
    id: &str,
    name: &str,
    category: Option<&str>,
    current: &str,
    values: &[(&str, &str)],
) -> forge_core::acp::ConfigOption {
    forge_core::acp::ConfigOption {
        id: id.to_owned(),
        name: name.to_owned(),
        category: category.map(str::to_owned),
        current: current.to_owned(),
        values: values
            .iter()
            .map(|(value, name)| forge_core::acp::ConfigValue {
                value: (*value).to_owned(),
                name: (*name).to_owned(),
                description: None,
            })
            .collect(),
    }
}

fn acp_engine(
    id: &str,
    name: &str,
    state: forge_core::acp::AgentState,
    version: Option<&str>,
    options: Vec<forge_core::acp::ConfigOption>,
) -> forge_core::ipc::EngineInfo {
    use forge_core::acp::{AcpAgentInfo, AgentId, AgentOrigin, AgentState};
    let installed = !matches!(state, AgentState::NotInstalled { .. });
    let ready = state == AgentState::Ready;
    let by = |category: &str| {
        options
            .iter()
            .find(|option| option.category.as_deref() == Some(category))
    };
    let efforts: Vec<forge_core::agent::EffortLevel> = by("thought_level")
        .map(|option| {
            option
                .values
                .iter()
                .filter_map(|value| {
                    forge_core::agent::EffortLevel::try_from(value.value.as_str()).ok()
                })
                .collect()
        })
        .unwrap_or_default();
    let models: Vec<forge_core::ipc::ModelInfo> = by("model")
        .filter(|_| ready)
        .map(|option| {
            option
                .values
                .iter()
                .map(|value| forge_core::ipc::ModelInfo {
                    id: forge_core::agent::ModelId::try_from(value.value.as_str())
                        .unwrap_or_else(|_| panic!("valid model id")),
                    name: value.name.clone(),
                    efforts: efforts.clone(),
                    default_effort: None,
                    released: None,
                })
                .collect()
        })
        .unwrap_or_default();
    forge_core::ipc::EngineInfo {
        kind: forge_core::engine::EngineKind::Acp,
        command: id.to_owned(),
        installed,
        version: version.map(str::to_owned),
        capabilities: forge_core::engine::Capabilities {
            streaming_text: true,
            thinking: true,
            tool_calls: true,
            usage: true,
            exact_cost: false,
            resume: true,
            plan_usage: false,
            effort: true,
        },
        model_choices: Vec::new(),
        models_source: (!models.is_empty()).then_some(forge_core::ipc::ModelSource::Engine),
        models,
        acp: Some(AcpAgentInfo {
            agent: AgentId::try_from(id).unwrap_or_else(|_| panic!("valid agent id")),
            name: name.to_owned(),
            origin: AgentOrigin::Registry,
            state,
            options: if ready { options } else { Vec::new() },
            options_read_at_ms: ready.then(forge_core::now_ms),
            website: None,
        }),
    }
}

fn devin(state: forge_core::acp::AgentState) -> forge_core::ipc::EngineInfo {
    acp_engine(
        "devin",
        "Devin",
        state,
        Some("devin 3000.1.2"),
        vec![
            acp_option(
                "model",
                "Model",
                Some("model"),
                "adaptive",
                &[
                    ("adaptive", "Adaptive"),
                    ("claude-opus-5-5-medium", "Claude Opus 5.5"),
                    ("swe-2-1-medium", "SWE-2.1"),
                ],
            ),
            acp_option(
                "thought_level",
                "Thought level",
                Some("thought_level"),
                "high",
                &[("medium", "medium"), ("high", "high"), ("max", "max")],
            ),
            acp_option(
                "mode",
                "Mode",
                Some("mode"),
                "code",
                &[
                    ("code", "Code"),
                    ("smart", "Smart"),
                    ("ask", "Ask"),
                    ("plan", "Plan"),
                    ("bypass", "Bypass Permissions"),
                ],
            ),
            acp_option(
                "speed",
                "Speed",
                None,
                "standard",
                &[("standard", "Standard"), ("ultrafast", "Ultrafast")],
            ),
        ],
    )
}

fn opencode() -> forge_core::ipc::EngineInfo {
    acp_engine(
        "opencode",
        "OpenCode",
        forge_core::acp::AgentState::Ready,
        Some("opencode v2.2.5"),
        vec![
            acp_option(
                "model",
                "Model",
                Some("model"),
                "opencode-go/kimi-k3",
                &[
                    ("opencode-go/kimi-k3", "Kimi K3"),
                    ("opencode/big-pickle", "Big Pickle"),
                ],
            ),
            acp_option(
                "agent",
                "Agent",
                Some("mode"),
                "build",
                &[("build", "Build"), ("plan", "Plan")],
            ),
        ],
    )
}

fn picker_harness(port: FakePort, engines: Vec<forge_core::ipc::EngineInfo>) -> Harness {
    let mut h = Harness::new(1.0);
    h.shell
        .set_port(Box::new(port.with_engines(engines.clone())));
    h.shell
        .open_project(std::path::PathBuf::from("acp-project"));
    for _ in 0..3 {
        h.frame(vec![]);
    }
    h.shell.agent_state_mut().engines = engines;
    h.frame(vec![]);
    h
}

fn assert_texts(h: &Harness, texts: &[&str]) {
    for text in texts {
        assert!(h.has_text(text), "`{text}` on screen: {:?}", h.texts);
    }
}

#[test]
fn picker_lists_installed_acp_agents_with_their_models_and_efforts() {
    use forge_core::acp::AgentState;
    use forge_core::engine::EngineKind;

    let port = FakePort::new();
    let log = port.log();
    let mut h = picker_harness(
        port,
        vec![
            test_engine(EngineKind::Claude, true, "2.1.280"),
            test_engine(EngineKind::Codex, true, "0.165.0"),
            devin(AgentState::Ready),
            opencode(),
        ],
    );
    click_text(&mut h, "Claude ⌄");
    assert_texts(
        &h,
        &[
            "Claude Code",
            "Codex",
            "Devin",
            "3000.1.2 · ACP",
            "OpenCode",
            "2.2.5 · ACP",
        ],
    );

    click_text(&mut h, "Devin");
    h.frame(vec![]);
    assert_texts(
        &h,
        &[
            "Devin · default · high ⌄",
            "Claude Opus 5.5",
            "claude-opus-5-5-medium",
            "SWE-2.1",
            "THOUGHT LEVEL",
            "medium",
            "max",
            "SPEED",
            "Standard",
            "Ultrafast",
            "From Devin's own list · today",
            "Update model lists",
        ],
    );
    assert!(
        log.agent_calls().is_empty(),
        "a fresh list is not read again"
    );

    click_text(&mut h, "Claude Opus 5.5");
    click_text(&mut h, "max");
    assert!(
        h.has_text("Devin · Claude Opus 5.5 · max ⌄"),
        "{:?}",
        h.texts
    );
    assert!(
        !h.has_text("THOUGHT LEVEL"),
        "an effort pick closes the popup"
    );

    click_text(&mut h, "Devin · Claude Opus 5.5 · max ⌄");
    click_text(&mut h, "OpenCode");
    h.frame(vec![]);
    assert_texts(
        &h,
        &["Kimi K3", "Big Pickle", "From OpenCode's own list · today"],
    );
    assert!(!h.has_text("SPEED"), "OpenCode has no extra selects");
}

#[test]
fn unread_agent_options_are_requested_and_failure_offers_retry() {
    use forge_core::acp::{AgentId, AgentState};
    use forge_core::engine::EngineKind;
    use forge_ui::agent::FakeAgentCall;

    let port = FakePort::new().with_agent_read_failure("devin exited before initialize");
    let log = port.log();
    let mut h = picker_harness(
        port,
        vec![
            test_engine(EngineKind::Claude, true, "2.1.280"),
            devin(AgentState::Unread),
        ],
    );
    let devin_id = AgentId::try_from("devin").unwrap_or_else(|_| panic!("agent id"));
    let read = FakeAgentCall::Read {
        agent: devin_id,
        project: Some(forge_core::ProjectId(1)),
    };

    click_text(&mut h, "Claude ⌄");
    click_text(&mut h, "Devin");
    h.frame(vec![]);
    assert_eq!(
        log.agent_calls(),
        vec![read.clone()],
        "picking reads the list"
    );
    assert_texts(
        &h,
        &[
            "Couldn't read Devin's list: devin exited before initialize",
            "Retry",
        ],
    );

    click_text(&mut h, "Retry");
    h.frame(vec![]);
    assert_eq!(
        log.agent_calls(),
        vec![read.clone(), read],
        "Retry reads again"
    );
}

#[test]
fn picking_an_agent_mode_is_kept_in_settings_and_sent_with_the_turn() {
    use forge_core::acp::AgentState;
    use forge_core::agent::AgentMode;
    use forge_core::engine::EngineKind;

    let port = FakePort::new();
    let log = port.log();
    let mut h = picker_harness(
        port,
        vec![
            test_engine(EngineKind::Claude, true, "2.1.280"),
            devin(AgentState::Ready),
            opencode(),
        ],
    );
    assert_texts(&h, &["Build", "Plan", "Ask"]);

    click_text(&mut h, "Claude ⌄");
    click_text(&mut h, "OpenCode");
    h.escape();
    h.frame(vec![]);
    assert_texts(&h, &["Build", "Plan"]);
    assert!(!h.has_text("Ask"), "OpenCode's own modes: {:?}", h.texts);

    click_text(&mut h, "OpenCode ⌄");
    click_text(&mut h, "Devin");
    h.escape();
    h.frame(vec![]);
    assert_texts(&h, &["Code", "Smart", "Ask", "Plan", "Bypass"]);
    assert!(!h.has_text("Build"), "Devin's own modes: {:?}", h.texts);

    click_text(&mut h, "Smart");
    click_text(&mut h, "Plan");
    h.shell.agent_state_mut().focus_composer = true;
    h.frame(vec![]);
    h.frame(vec![Event::Text("Plan the README".to_owned())]);
    h.key(Key::Enter);
    for _ in 0..4 {
        h.frame(vec![]);
    }

    let turns = log.started_turns();
    let turn = turns
        .last()
        .unwrap_or_else(|| panic!("the prompt went out as a turn"));
    assert_eq!(turn.engine, EngineKind::Acp);
    assert_eq!(turn.mode, AgentMode::Plan, "Plan stays read-only in Forge");
    let acp = turn
        .acp
        .as_ref()
        .unwrap_or_else(|| panic!("the turn names its agent"));
    assert_eq!(acp.agent.as_str(), "devin");
    assert_eq!(acp.options.get("mode").map(String::as_str), Some("plan"));
    let row = h
        .shell
        .agent_state()
        .selected_row()
        .unwrap_or_else(|| panic!("the session exists"));
    assert_eq!(
        row.settings
            .acp
            .as_ref()
            .and_then(|acp| acp.options.get("mode"))
            .map(String::as_str),
        Some("plan"),
        "the pick is kept in the session's settings"
    );
}

#[test]
fn added_agent_appears_and_can_be_removed() {
    use forge_core::acp::{AgentId, UserAgent};
    use forge_core::engine::EngineKind;
    use forge_ui::agent::FakeAgentCall;

    let port = FakePort::new();
    let log = port.log();
    let mut h = picker_harness(port, vec![test_engine(EngineKind::Claude, true, "2.1.280")]);
    click_text(&mut h, "Claude ⌄");
    click_text(&mut h, "More agents");
    click_text(&mut h, "Add agent by command…");
    for (field, text) in [
        ("Name", "My Agent"),
        ("Command", "my-agent"),
        ("Args", "acp --fast"),
    ] {
        click_text(&mut h, field);
        h.frame(vec![Event::Text(text.to_owned())]);
        h.frame(vec![]);
    }
    click_text(&mut h, "Add");
    h.frame(vec![]);
    assert_eq!(
        log.agent_calls(),
        vec![FakeAgentCall::Add(UserAgent {
            name: "My Agent".to_owned(),
            command: "my-agent".to_owned(),
            args: vec!["acp".to_owned(), "--fast".to_owned()],
        })]
    );
    assert_texts(&h, &["My Agent", "ACP"]);

    click_text(&mut h, "\u{d7}");
    h.frame(vec![]);
    let id = AgentId::try_from("user-my-agent").unwrap_or_else(|_| panic!("agent id"));
    assert_eq!(log.agent_calls().last(), Some(&FakeAgentCall::Remove(id)));
    assert!(!h.has_text("My Agent"), "removed: {:?}", h.texts);
}

#[test]
fn not_installed_and_signed_out_rows_say_why() {
    use forge_core::acp::AgentState;
    use forge_core::engine::EngineKind;

    let mut h = picker_harness(
        FakePort::new(),
        vec![
            test_engine(EngineKind::Claude, true, "2.1.280"),
            acp_engine(
                "gemini",
                "Gemini CLI",
                AgentState::NotInstalled {
                    runner: Some("npx".to_owned()),
                },
                None,
                Vec::new(),
            ),
            acp_engine(
                "goose",
                "Goose",
                AgentState::NotInstalled { runner: None },
                None,
                Vec::new(),
            ),
            acp_engine(
                "kiro",
                "Kiro",
                AgentState::NotSignedIn {
                    methods: vec!["kiro login".to_owned()],
                },
                None,
                Vec::new(),
            ),
            acp_engine(
                "qwen-code",
                "Qwen Code",
                AgentState::Failed {
                    message: "timed out after 20 s".to_owned(),
                },
                None,
                Vec::new(),
            ),
        ],
    );
    click_text(&mut h, "Claude ⌄");
    assert!(h.has_text("More agents (ACP registry, 4)"), "{:?}", h.texts);
    assert!(!h.has_text("Gemini CLI"), "collapsed by default");

    click_text(&mut h, "More agents (ACP registry, 4)");
    assert_texts(
        &h,
        &[
            "Gemini CLI",
            "needs Node (npx)",
            "Goose",
            "not installed",
            "Kiro",
            "not signed in",
            "Qwen Code",
            "couldn't read: timed out after 20 s",
        ],
    );

    click_text(&mut h, "Kiro");
    h.frame(vec![]);
    assert_texts(&h, &["Kiro is not signed in (kiro login)", "Retry"]);
}

fn text_rect(h: &Harness, needle: &str) -> Rect {
    h.text_rects
        .iter()
        .rev()
        .find(|(text, _)| text == needle)
        .map(|(_, rect)| *rect)
        .unwrap_or_else(|| panic!("no `{needle}` on screen: {:?}", h.texts))
}

#[test]
fn long_model_names_never_run_under_their_ids() {
    use forge_core::engine::EngineKind;

    let name = "opencode/DeepSeek V4 Flash Free";
    let id = "opencode/deepseek-v4.1-flash-free";
    let mut h = picker_harness(
        FakePort::new(),
        vec![
            test_engine(EngineKind::Claude, true, "2.1.280"),
            acp_engine(
                "opencode",
                "OpenCode",
                forge_core::acp::AgentState::Ready,
                Some("opencode v2.2.5"),
                vec![acp_option(
                    "model",
                    "Model",
                    Some("model"),
                    id,
                    &[(id, name), ("opencode/big-pickle", "Big Pickle")],
                )],
            ),
        ],
    );
    click_text(&mut h, "Claude ⌄");
    click_text(&mut h, "OpenCode");
    h.frame(vec![]);
    let name_rect = text_rect(&h, name);
    let id_rect = text_rect(&h, id);
    assert!(
        name_rect.right() < id_rect.left(),
        "the name {name_rect:?} stops before the id {id_rect:?}"
    );
}

#[test]
fn narrow_agent_panel_keeps_send_visible_and_modes_pickable() {
    use forge_core::acp::AgentState;
    use forge_core::engine::EngineKind;

    let mut h = picker_harness(
        FakePort::new(),
        vec![
            test_engine(EngineKind::Claude, true, "2.1.280"),
            devin(AgentState::Ready),
        ],
    );
    click_text(&mut h, "Claude ⌄");
    click_text(&mut h, "Devin");
    h.escape();
    h.shell.agent_state_mut().focus_composer = true;
    h.frame(vec![]);
    h.frame(vec![Event::Text("List the files".to_owned())]);
    h.key(Key::Enter);
    h.shell.set_layout_mode(LayoutMode::Ide);
    for _ in 0..3 {
        h.frame(vec![]);
    }
    let send = text_rect(&h, "↑");
    let plus = text_rect(&h, "+");
    let screen = Rect::from_min_size(Pos2::ZERO, h.size);
    assert!(
        screen.contains_rect(send) && screen.contains_rect(plus),
        "Send {send:?} and + {plus:?} stay inside the window {screen:?}"
    );
    assert!(
        !h.text_rects
            .iter()
            .any(|(_, rect)| rect.left() < send.left()
                && rect.right() > send.left()
                && rect.top() < send.bottom()
                && rect.bottom() > send.top()),
        "nothing runs under Send: {:?}",
        h.text_rects
    );

    click_text(&mut h, "Code ⌄");
    click_text(&mut h, "Plan");
    h.frame(vec![]);
    let row = h
        .shell
        .agent_state()
        .selected_row()
        .unwrap_or_else(|| panic!("the session exists"));
    assert_eq!(
        row.settings
            .acp
            .as_ref()
            .and_then(|acp| acp.options.get("mode"))
            .map(String::as_str),
        Some("plan"),
        "a mode is still picked from the narrow composer"
    );
    assert!(h.has_text("Plan ⌄"), "{:?}", h.texts);
}
