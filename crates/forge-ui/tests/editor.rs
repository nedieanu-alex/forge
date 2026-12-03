//! Focused editor tests: document behaviour, virtual painting, gutter marks and
//! background highlighting. Headless egui only; no GPU or window is started.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use egui::{
    Context, Event, MouseWheelSource, MouseWheelUnit, Pos2, RawInput, Rect, TouchPhase, vec2,
};
use forge_ui::editor::{
    Document, Editor, EditorView, GutterMark, OpenError, SaveOutcome, compute_gutter_marks,
    replace_all,
};
use forge_ui::theme::Theme;

fn temp_file(name: &str, bytes: &[u8]) -> PathBuf {
    let unique = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let root = std::env::temp_dir().join(format!(
        "forge-ui-editor-test-{}-{unique}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("create test dir");
    let path = root.join(name);
    fs::write(&path, bytes).expect("write test file");
    path
}

fn cleanup(path: &PathBuf) {
    let _ = fs::remove_file(path);
    if let Some(parent) = path.parent() {
        let _ = fs::remove_dir(parent);
    }
}

fn editor_frame(ctx: &Context, editor: &mut Editor, time: f64, events: Vec<Event>) -> usize {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
        time: Some(time),
        events,
        ..Default::default()
    };
    let theme = Theme::forge_dark();
    let mut laid_out = None;
    let mut full = ctx.run_ui(input, |ui| {
        laid_out = Some(EditorView::show(ui, editor, &theme).laid_out_lines);
    });
    let pixels_per_point = full.pixels_per_point;
    let primitives = ctx.tessellate(full.shapes, pixels_per_point);
    full.textures_delta.clear();
    drop(primitives);
    laid_out.expect("editor frame")
}

fn generated_rust(lines: usize) -> String {
    let mut out = String::with_capacity(lines * 34);
    for line in 0..lines {
        out.push_str(&format!(
            "pub const VALUE_{line}: usize = {line}; // generated fixture\n"
        ));
    }
    out
}

#[test]
fn open_50k_lines_lays_out_only_visible() {
    let path = temp_file("large.rs", generated_rust(50_000).as_bytes());
    let mut editor = Editor::open(&path).expect("open editor");
    assert_eq!(editor.document().len_lines(), 50_001);
    let ctx = Context::default();
    Theme::install_fonts(&ctx);
    Theme::forge_dark().apply(&ctx);
    let laid_out = editor_frame(&ctx, &mut editor, 0.0, Vec::new());
    assert!(laid_out > 0, "nothing was painted");
    assert!(
        laid_out <= 70,
        "50k-line file laid out {laid_out} lines in one 900px frame"
    );
    cleanup(&path);
}

#[test]
fn typing_and_undo_redo() {
    let mut editor = Editor::from_text("test.rs", "start");
    editor.set_cursor(editor.document().len_chars(), false);
    editor.insert_text("abc").expect("insert abc");
    editor.insert_text("def").expect("insert coalesced def");
    assert_eq!(editor.document().text(), "startabcdef");
    editor.undo();
    assert_eq!(editor.document().text(), "start");
    editor.redo();
    assert_eq!(editor.document().text(), "startabcdef");
    editor.move_left(true);
    assert_eq!(editor.selected_text(), "f");
    editor.backspace().expect("delete selection");
    assert_eq!(editor.document().text(), "startabcde");
}

#[test]
fn find_replace_all() {
    let mut document = Document::from_text("test.txt", "one two one\nOne\n");
    let count = replace_all(&mut document, "one", "three", Default::default()).expect("replace");
    assert_eq!(count, 3);
    assert_eq!(document.text(), "three two three\nthree\n");
    document.undo();
    assert_eq!(document.text(), "one two one\nOne\n");
}

#[test]
fn save_detects_external_change() {
    let path = temp_file("conflict.txt", b"original\n");
    let mut editor = Editor::open(&path).expect("open");
    editor.insert_text("mine\n").expect("edit");
    fs::write(&path, b"external\n").expect("external write");
    let outcome = editor.save().expect("save result");
    assert_eq!(outcome, SaveOutcome::Conflict);
    assert_eq!(fs::read_to_string(&path).expect("read disk"), "external\n");
    cleanup(&path);
}

#[test]
fn explicit_reload_discards_dirty_conflict_buffer() {
    let path = temp_file("reload.txt", b"original\n");
    let mut editor = Editor::open(&path).expect("open");
    editor.insert_text("mine\n").expect("edit");
    fs::write(&path, b"external\n").expect("external write");
    assert_eq!(editor.save().expect("save result"), SaveOutcome::Conflict);
    editor
        .reload_discarding_changes()
        .expect("explicit discard reload");
    assert_eq!(editor.document().text(), "external\n");
    assert!(!editor.document().is_dirty());
    cleanup(&path);
}

#[test]
fn save_preserves_crlf() {
    let path = temp_file("crlf.txt", b"one\r\ntwo\r\n");
    let mut editor = Editor::open(&path).expect("open");
    editor.set_cursor(editor.document().len_chars(), false);
    editor.insert_text("three\n").expect("edit");
    let outcome = editor.save().expect("save result");
    assert_eq!(outcome, SaveOutcome::Saved);
    let bytes = fs::read(&path).expect("read saved");
    assert_eq!(bytes, b"one\r\ntwo\r\nthree\r\n");
    cleanup(&path);
}

#[test]
fn binary_file_is_refused() {
    let path = temp_file("binary.bin", &[0x66, 0x00, 0x69, 0x6c]);
    let err = Editor::open(&path).err().expect("binary must error");
    assert!(matches!(err, OpenError::Binary { .. }), "{err:?}");
    cleanup(&path);
}

#[test]
fn gutter_marks_agent_vs_user_vs_deleted() {
    let user_base = "same\nold\nkeep\ndelete\nend\n";
    let agent_before = "same\nold\nkeep\ndelete\nend\n";
    let agent_after = "same\nagent\nkeep\nend\n";
    let current = "same\nagent\nuser\nend\n";
    let marks = compute_gutter_marks(
        Some(agent_before),
        Some(agent_after),
        Some(user_base),
        current,
    );
    assert_eq!(marks.at(1), Some(GutterMark::Agent), "{marks:?}");
    assert_eq!(marks.at(2), Some(GutterMark::User), "{marks:?}");
    assert_eq!(marks.at(3), Some(GutterMark::Deleted), "{marks:?}");

    let head = "a\nb\nc\nend\n";
    let before = "a\nuser-before\nc\nend\n";
    let after = "a\nuser-before\nagent\nend\n";
    let marks = compute_gutter_marks(Some(before), Some(after), Some(head), after);
    assert_eq!(marks.at(1), Some(GutterMark::User), "{marks:?}");
    assert_eq!(marks.at(2), Some(GutterMark::Agent), "{marks:?}");

    let running_current = "a\nagent-live\nend\n";
    let before_running = "a\nold\nend\n";
    let marks = compute_gutter_marks(Some(before_running), None, Some(head), running_current);
    assert_eq!(marks.at(1), Some(GutterMark::Agent), "{marks:?}");
}
#[test]
fn highlight_is_budgeted_per_frame() {
    let mut editor = Editor::from_text("large.rs", &generated_rust(500));
    editor.sync_background();
    assert!(
        editor.highlight_pending(),
        "the first highlight request left the UI thread"
    );
    assert!(
        editor.highlighted().is_none(),
        "500-line highlighting completed synchronously in the first UI pass"
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while editor.highlighted().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        editor.sync_background();
    }
    assert!(
        editor.highlighted().is_some(),
        "background highlight did not arrive"
    );
}

#[test]
#[ignore = "performance acceptance test: cargo nextest run -p forge-ui --release editor_50k_frame_budget --run-ignored only"]
fn editor_50k_frame_budget() {
    let mut editor = Editor::from_text("large.rs", &generated_rust(50_000));
    let ctx = Context::default();
    Theme::install_fonts(&ctx);
    Theme::forge_dark().apply(&ctx);
    for frame in 0..5 {
        editor_frame(&ctx, &mut editor, frame as f64 * 0.016, Vec::new());
    }
    std::thread::sleep(Duration::from_millis(700));
    let mut samples = Vec::new();
    for round in 0..240 {
        let events = if round % 4 == 0 {
            vec![Event::MouseWheel {
                unit: MouseWheelUnit::Line,
                delta: vec2(0.0, if round % 8 == 0 { -30.0 } else { 30.0 }),
                phase: TouchPhase::Move,
                source: MouseWheelSource::Unknown,
                modifiers: Default::default(),
            }]
        } else {
            Vec::new()
        };
        let start = Instant::now();
        let laid_out = editor_frame(&ctx, &mut editor, round as f64 * 0.016, events);
        assert!(laid_out <= 70, "frame laid out {laid_out} lines");
        samples.push(start.elapsed());
    }
    samples.sort();
    let percentile = |p: usize| samples[samples.len() * p / 100];
    let p95 = percentile(95);
    let p99 = percentile(99);
    eprintln!(
        "editor 50k headless frame+tessellation while scrolling: p95={p95:?} p99={p99:?} samples=240"
    );
    assert!(p99 <= Duration::from_millis(16), "p99 {p99:?}");
    assert!(p95 <= Duration::from_millis(16), "p95 {p95:?}");
}
