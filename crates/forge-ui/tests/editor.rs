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
fn find_matches_not_recomputed_without_change() {
    let mut editor = Editor::from_text("find.txt", "one two one\n");
    editor.find.open = true;
    editor.find.query = "one".to_owned();
    let ctx = Context::default();
    Theme::install_fonts(&ctx);
    Theme::forge_dark().apply(&ctx);
    editor_frame(&ctx, &mut editor, 0.0, Vec::new());
    editor_frame(&ctx, &mut editor, 0.016, Vec::new());
    assert_eq!(
        editor.find.recomputations(),
        1,
        "unchanged frames must reuse the cached match set"
    );
    editor.set_cursor(editor.document().len_chars(), false);
    editor.insert_text("one\n").expect("edit");
    editor_frame(&ctx, &mut editor, 0.032, Vec::new());
    assert_eq!(editor.find.recomputations(), 2);
    editor.find.options.case_sensitive = true;
    editor_frame(&ctx, &mut editor, 0.048, Vec::new());
    assert_eq!(editor.find.recomputations(), 3);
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
fn click_focuses_editor_and_text_input_edits() {
    let ctx = Context::default();
    let path = temp_file("click-focus.rs", b"fn main() {}\n");
    let mut editor = Editor::open(&path).expect("open editor");
    editor_frame(&ctx, &mut editor, 0.0, vec![]);
    let pos = Pos2::new(120.0, 20.0);
    editor_frame(&ctx, &mut editor, 0.05, vec![Event::PointerMoved(pos)]);
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    editor_frame(&ctx, &mut editor, 0.1, vec![button(true)]);
    editor_frame(&ctx, &mut editor, 0.15, vec![button(false)]);
    editor_frame(
        &ctx,
        &mut editor,
        0.2,
        vec![Event::Text("// typed".to_owned())],
    );
    assert!(
        editor.document().is_dirty(),
        "clicking the editor must focus it so text input edits the buffer"
    );
    cleanup(&path);
}

#[test]
fn save_unedited_mixed_endings_is_byte_identical() {
    let original = b"one\r\ntwo\nthree\r\n";
    let path = temp_file("mixed-endings.txt", original);
    let mut editor = Editor::open(&path).expect("open");
    assert_eq!(
        editor.document().read_only(),
        Some(forge_ui::editor::ReadOnlyReason::MixedLineEndings),
        "mixed-ending files must be protected instead of silently rewritten"
    );
    assert_eq!(editor.save().expect("save result"), SaveOutcome::ReadOnly);
    assert_eq!(fs::read(&path).expect("read saved"), original);
    cleanup(&path);
}

#[test]
fn lone_cr_is_preserved() {
    let original = b"let text = \"a\rb\";\n";
    let path = temp_file("lone-cr.rs", original);
    let mut editor = Editor::open(&path).expect("open");
    editor.set_cursor(editor.document().len_chars(), false);
    editor.insert_text("// edit\n").expect("edit");
    assert_eq!(editor.save().expect("save result"), SaveOutcome::Saved);
    let mut expected = original.to_vec();
    expected.extend_from_slice(b"// edit\n");
    assert_eq!(fs::read(&path).expect("read saved"), expected);
    cleanup(&path);
}

#[test]
fn touch_without_change_is_not_a_conflict() {
    let path = temp_file("touch.txt", b"same\n");
    let mut editor = Editor::open(&path).expect("open");
    editor.insert_text("mine\n").expect("edit");
    let file = fs::OpenOptions::new()
        .write(true)
        .open(&path)
        .expect("open for touch");
    file.set_modified(SystemTime::now() + Duration::from_secs(2))
        .expect("touch mtime");
    drop(file);
    assert_eq!(editor.save().expect("save result"), SaveOutcome::Saved);
    cleanup(&path);
}

#[test]
fn save_read_only_file_errors_before_writing() {
    let path = temp_file("readonly.txt", b"original\n");
    let mut editor = Editor::open(&path).expect("open");
    editor.insert_text("mine\n").expect("edit");
    let original_permissions = fs::metadata(&path).expect("metadata").permissions();
    let mut permissions = original_permissions.clone();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).expect("make read-only");
    let err = editor.save().expect_err("read-only target must error");
    assert!(
        err.to_string().contains("read-only"),
        "expected a clear read-only error, got {err}"
    );
    assert_eq!(fs::read(&path).expect("read target"), b"original\n");
    let _ = fs::set_permissions(&path, original_permissions);
    cleanup(&path);
}

#[cfg(unix)]
#[test]
fn save_keeps_exec_bit() {
    use std::os::unix::fs::PermissionsExt;

    let path = temp_file("executable.sh", b"#!/bin/sh\necho hi\n");
    let mut permissions = fs::metadata(&path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    fs::set_permissions(&path, permissions).expect("chmod executable");
    let mut editor = Editor::open(&path).expect("open");
    editor.insert_text("# edit\n").expect("edit");
    assert_eq!(editor.save().expect("save result"), SaveOutcome::Saved);
    let mode = fs::metadata(&path)
        .expect("metadata after save")
        .permissions()
        .mode();
    assert_eq!(mode & 0o111, 0o111, "mode after save: {mode:o}");
    cleanup(&path);
}

#[cfg(unix)]
#[test]
fn save_through_symlink_keeps_symlink() {
    use std::os::unix::fs::symlink;

    let target = temp_file("symlink-target.txt", b"original\n");
    let link = target.with_file_name("symlink-link.txt");
    symlink(&target, &link).expect("create symlink");
    let mut editor = Editor::open(&link).expect("open symlink");
    editor.insert_text("mine\n").expect("edit");
    assert_eq!(editor.save().expect("save result"), SaveOutcome::Saved);
    assert!(
        fs::symlink_metadata(&link)
            .expect("link metadata")
            .file_type()
            .is_symlink(),
        "save replaced the symlink with a regular file"
    );
    assert_eq!(fs::read(&target).expect("read target"), b"mine\noriginal\n");
    let _ = fs::remove_file(&link);
    cleanup(&target);
}

#[test]
fn save_preserves_hard_links() {
    let target = temp_file("hardlink-target.txt", b"original\n");
    let link = target.with_file_name("hardlink-link.txt");
    fs::hard_link(&target, &link).expect("create hard link");
    let mut editor = Editor::open(&target).expect("open");
    editor.insert_text("mine\n").expect("edit");
    assert_eq!(editor.save().expect("save result"), SaveOutcome::Saved);
    assert_eq!(
        fs::read(&link).expect("read link"),
        b"mine\noriginal\n",
        "save broke the hard link: the second name still has the old bytes"
    );
    let _ = fs::remove_file(&link);
    cleanup(&target);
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

    // Absent from HEAD and both checkpoints, but present now: the latest turn did not
    // create it, so the new file is a user edit rather than an all-green agent file.
    let marks = compute_gutter_marks(Some(""), Some(""), Some(""), "user new\n");
    assert_eq!(marks.at(0), Some(GutterMark::User), "{marks:?}");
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
