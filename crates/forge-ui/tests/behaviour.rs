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
    // then "Open folderâ€¦" (now enabled) ~30 px: +120 lands in the still-disabled "Clone" row.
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
