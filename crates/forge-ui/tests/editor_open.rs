//! `editor.open` hub events: the window reveals the file in the IDE, once, only when the
//! event is live and for the project it shows.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use egui::epaint::Shape;
use egui::{Context, Pos2, RawInput, Rect, vec2};
use forge_core::{Event, EventSeq, Project, ProjectId, Topic};
use forge_ui::Shell;
use forge_ui::agent::FakePort;
use forge_ui::agent::port::PortEvent;
use forge_ui::agent::state::AgentState;
use forge_ui::editor::{Editor, EditorView};
use forge_ui::ide::LayoutMode;
use forge_ui::theme::Theme;

fn project_dir(name: &str) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "forge-editor-open-{name}-{}-{unique}",
        std::process::id()
    ));
    std::fs::create_dir_all(root.join("src")).expect("project dir");
    let text: String = (1..=300)
        .map(|n| format!("let marker_{n:03} = {n};\n"))
        .collect();
    std::fs::write(root.join("src").join("lib.rs"), text).expect("source file");
    root
}

fn project(root: &Path) -> Project {
    Project {
        id: ProjectId(4),
        root: root.to_path_buf(),
        name: "editor-open".to_owned(),
        created_at_ms: forge_core::now_ms(),
    }
}

fn open_event(seq: u64, at_ms: i64, project: i64, path: &str, line: u32) -> Event {
    Event {
        seq: EventSeq(seq),
        at_ms,
        topic: Topic::project(ProjectId(project)),
        kind: "editor.open".to_owned(),
        payload: serde_json::json!({"project": project, "path": path, "line": line}),
    }
}

fn collect_text(shape: &Shape, out: &mut String) {
    match shape {
        Shape::Text(t) => {
            out.push_str(t.galley.text());
            out.push(' ');
        }
        Shape::Vec(v) => v.iter().for_each(|s| collect_text(s, out)),
        _ => {}
    }
}

fn input() -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
        ..Default::default()
    }
}

fn frame(ctx: &Context, shell: &mut Shell) {
    let mut full = ctx.run_ui(input(), |ui| {
        shell.show(ui);
    });
    full.textures_delta.clear();
}

fn shell_with(root: &Path, events: Vec<Event>) -> (Context, Shell) {
    let ctx = Context::default();
    let mut shell = Shell::new(&ctx);
    let mut port = FakePort::new();
    for event in events {
        port.push_event(PortEvent::Daemon(event));
    }
    shell.set_port(Box::new(port));
    shell.agent_state_mut().project = Some(project(root));
    (ctx, shell)
}

#[test]
fn live_editor_open_event_reveals_the_line_in_ide() {
    let root = project_dir("live");
    let (ctx, mut shell) = shell_with(&root, Vec::new());
    for _ in 0..3 {
        frame(&ctx, &mut shell);
    }
    assert_eq!(shell.layout_mode(), LayoutMode::Agentic);
    let event = open_event(5, forge_core::now_ms(), 4, "src/lib.rs", 120);
    shell.agent_state_mut().apply(&PortEvent::Daemon(event));
    for _ in 0..3 {
        frame(&ctx, &mut shell);
    }
    assert_eq!(shell.layout_mode(), LayoutMode::Ide);
    let (path, line) = shell.active_ide_cursor_for_test().expect("a file is open");
    assert_eq!(path, root.join("src").join("lib.rs"));
    assert_eq!(line, 120);
    assert!(shell.agent_state().pending_reveal.is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn stale_or_other_project_editor_open_is_ignored() {
    let root = project_dir("ignored");
    let now = forge_core::now_ms();
    let mut state = AgentState {
        project: Some(project(&root)),
        ..AgentState::default()
    };
    let apply = |state: &mut AgentState, event: Event| state.apply(&PortEvent::Daemon(event));

    apply(&mut state, open_event(1, now - 31_000, 4, "src/lib.rs", 3));
    assert!(state.pending_reveal.is_none(), "older than 30 s");
    apply(&mut state, open_event(2, now, 9, "src/lib.rs", 3));
    assert!(state.pending_reveal.is_none(), "another project");
    for (seq, bad) in [
        (3, "../x.rs"),
        (4, "/etc/passwd"),
        (5, "a/../../b"),
        (6, ""),
    ] {
        apply(&mut state, open_event(seq, now, 4, bad, 3));
        assert!(state.pending_reveal.is_none(), "{bad:?}");
    }
    apply(&mut state, open_event(7, now - 5_000, 4, "src/lib.rs", 3));
    let request = state.pending_reveal.take().expect("a live event is kept");
    assert_eq!(request.path, root.join("src").join("lib.rs"));
    assert_eq!(request.line, Some(3));
    apply(&mut state, open_event(7, now, 4, "src/lib.rs", 8));
    assert!(state.pending_reveal.is_none(), "a replayed seq is dropped");

    let stale = open_event(7, now - 60_000, 4, "src/lib.rs", 9);
    let (ctx, mut shell) = shell_with(&root, vec![stale]);
    for _ in 0..3 {
        frame(&ctx, &mut shell);
    }
    assert_eq!(shell.layout_mode(), LayoutMode::Agentic);
    assert!(shell.active_ide_cursor_for_test().is_none());
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn revealing_a_line_scrolls_it_into_view_without_changing_the_file() {
    let root = project_dir("scroll");
    let file = root.join("src").join("lib.rs");
    let before = std::fs::read(&file).expect("read");
    let mut editor = Editor::open(&file).expect("open");
    editor.reveal_line(200);
    let (line, _) = editor.document().line_col(editor.cursor());
    assert_eq!(line, 199);
    let ctx = Context::default();
    let theme = Theme::forge_dark();
    let mut painted = String::new();
    for step in 0..40 {
        let mut raw = input();
        raw.time = Some(f64::from(step) * 0.05);
        let mut full = ctx.run_ui(raw, |ui| {
            EditorView::show(ui, &mut editor, &theme);
        });
        painted.clear();
        for clipped in &full.shapes {
            collect_text(&clipped.shape, &mut painted);
        }
        full.textures_delta.clear();
    }
    assert!(
        painted.contains("marker_200"),
        "line 200 is on screen: {}",
        &painted[..painted.len().min(400)]
    );
    assert!(!painted.contains("marker_001"), "the top is scrolled away");
    assert!(!editor.document().is_dirty());
    assert_eq!(std::fs::read(&file).expect("read"), before);
    let _ = std::fs::remove_dir_all(&root);
}
