#![allow(clippy::expect_used, clippy::unwrap_used)]

use egui::accesskit::Role;
use egui::{Context, Id, Pos2, RawInput, Rect, Sense, TextEdit, Ui, vec2};
use forge_core::ui_drive::{UiCall, UiError, UiRegion, UiReply, UiRequest, UiTarget};
use forge_ui::drive::{
    AgentControl, DEFAULT_MAX_BYTES, DriveContext, HeadlessWindow, Refs, SnapshotArgs, Tree,
    agent_list, agent_region, marks, snapshot, view_only,
};

fn input() -> RawInput {
    RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
        ..Default::default()
    }
}

fn pass(ctx: &Context, mut add: impl FnMut(&mut Ui)) -> Tree {
    ctx.enable_accesskit();
    let mut out = ctx.run_ui(input(), |ui| add(ui));
    out.textures_delta.clear();
    Tree::capture(ctx, &out).expect("accesskit tree")
}

fn dctx() -> DriveContext {
    DriveContext {
        project: None,
        title: "Forge — Demo".to_owned(),
        web_views: Vec::new(),
    }
}

fn snap(tree: &Tree, refs: &mut Refs, args: &SnapshotArgs) -> String {
    snapshot(tree, &dctx(), refs, args).expect("snapshot").0
}

fn target(s: &str) -> UiTarget {
    s.parse().expect("target")
}

fn small_ui(ui: &mut Ui, send_label: &str) {
    ui.scope(|ui| {
        agent_region(ui, UiRegion::TitleBar);
        ui.horizontal(|ui| {
            let code = ui.selectable_label(true, "Code");
            AgentControl::switch("title.app.code", "Code")
                .selected(true)
                .attach(ui, &code);
            let seo = ui.selectable_label(false, "SEO");
            AgentControl::switch("title.app.seo", "SEO")
                .disabled("arrives in M11")
                .attach(ui, &seo);
            let close = ui.button("x");
            AgentControl::button("title.window.close", "Close")
                .protected()
                .attach(ui, &close);
        });
    });
    ui.scope(|ui| {
        agent_region(ui, UiRegion::Sessions);
        agent_list(ui, ui.unique_id(), 14, 1, 9);
        let row = ui.selectable_label(true, "Fix terminal focus");
        AgentControl::row("session.row:42", "Fix terminal focus")
            .selected(true)
            .attach(ui, &row);
        let _ = ui.button("⋯");
    });
    ui.scope(|ui| {
        agent_region(ui, UiRegion::Composer);
        ui.label("Draft");
        let mut text = "hello".to_owned();
        let input = ui.add(TextEdit::singleline(&mut text).hint_text("Describe the change"));
        AgentControl::text_input("composer.input", "Message").attach(ui, &input);
        let mut plan = true;
        ui.checkbox(&mut plan, "Plan first");
        let send = ui.button(send_label);
        AgentControl::button("composer.send", send_label)
            .action("session.send")
            .attach(ui, &send);
    });
}

#[test]
fn accesskit_off_by_default() {
    let ctx = Context::default();
    let mut out = ctx.run_ui(input(), |ui| small_ui(ui, "Send"));
    out.textures_delta.clear();
    assert!(out.platform_output.accesskit_update.is_none());
    assert!(Tree::capture(&ctx, &out).is_none());
    assert!(marks(&ctx).is_empty());
}

#[test]
fn named_control_has_author_id_role_and_disabled_reason() {
    let ctx = Context::default();
    let tree = pass(&ctx, |ui| small_ui(ui, "Send"));

    let seo = tree.find_author("title.app.seo").expect("seo node");
    let node = tree.node(seo).unwrap();
    assert_eq!(node.role(), Role::Switch);
    assert!(node.is_disabled());
    assert_eq!(node.description(), Some("arrives in M11"));
    assert_eq!(tree.label(seo), "SEO");

    let code = tree.find_author("title.app.code").unwrap();
    assert_eq!(tree.node(code).unwrap().is_selected(), Some(true));
    assert!(!tree.node(code).unwrap().is_disabled());

    let close = tree.find_author("title.window.close").unwrap();
    assert!(tree.mark(close).protected);
    let send = tree.find_author("composer.send").unwrap();
    assert_eq!(tree.mark(send).action, Some("session.send"));
    assert_eq!(tree.node(send).unwrap().role(), Role::Button);
}

#[test]
fn unnamed_interactive_node_gets_a_short_ref() {
    let ctx = Context::default();
    let tree = pass(&ctx, |ui| {
        ui.label("Hello");
        let _ = ui.button("Plain");
    });
    let mut refs = Refs::new();
    let text = snap(&tree, &mut refs, &SnapshotArgs::default());
    assert!(text.contains("  button \"Plain\" [n1]\n"), "{text}");
    assert!(text.contains("  text \"Hello\"\n"), "{text}");
    let node = refs.resolve(&tree, &target("n1")).unwrap();
    assert_eq!(tree.label(node), "Plain");
}

#[test]
fn painted_only_control_appears_once_named() {
    let ctx = Context::default();
    let paint = |ui: &mut Ui, name: bool| {
        let rect = Rect::from_min_size(Pos2::new(10.0, 10.0), vec2(120.0, 20.0));
        ui.painter()
            .rect_filled(rect, 4.0, egui::Color32::DARK_GRAY);
        let response = ui.interact(rect, Id::unique("search-box"), Sense::hover());
        if name {
            AgentControl::button("title.search", "Search (Ctrl+K)")
                .disabled("arrives in S5")
                .attach(ui, &response);
        }
    };

    let bare = pass(&ctx, |ui| paint(ui, false));
    let text = snap(&bare, &mut Refs::new(), &SnapshotArgs::default());
    assert!(!text.contains("Search"), "{text}");

    let named = pass(&ctx, |ui| {
        paint(ui, true);
        paint(ui, true);
    });
    let text = snap(&named, &mut Refs::new(), &SnapshotArgs::default());
    assert_eq!(text.matches("[title.search]").count(), 1, "{text}");
    assert!(
        text.contains("button \"Search (Ctrl+K)\" disabled: \"arrives in S5\" [title.search]"),
        "{text}"
    );
}

#[test]
fn snapshot_respects_root_depth_interactive_only_and_byte_cap() {
    let ctx = Context::default();
    let tree = pass(&ctx, |ui| small_ui(ui, "Send"));
    let mut refs = Refs::new();

    let composer = snap(
        &tree,
        &mut refs,
        &SnapshotArgs {
            root: Some(target("composer")),
            ..Default::default()
        },
    );
    assert!(composer.contains("  composer\n"), "{composer}");
    assert!(composer.contains("[composer.send]"), "{composer}");
    assert!(!composer.contains("title_bar"), "{composer}");
    assert!(!composer.contains("session.row"), "{composer}");

    let shallow = snap(
        &tree,
        &mut refs,
        &SnapshotArgs {
            depth: 1,
            ..Default::default()
        },
    );
    assert_eq!(shallow.lines().count(), 4, "{shallow}");
    assert!(shallow.contains("\n  title_bar\n"), "{shallow}");
    assert!(!shallow.contains("    "), "{shallow}");

    let interactive = snap(
        &tree,
        &mut refs,
        &SnapshotArgs {
            interactive_only: true,
            ..Default::default()
        },
    );
    assert!(!interactive.contains("text \"Draft\""), "{interactive}");
    assert!(interactive.contains("[composer.input]"), "{interactive}");

    let crowded = pass(&ctx, |ui| {
        egui::ScrollArea::vertical().show(ui, |ui| {
            for i in 0..400 {
                let _ = ui.button(format!("Button number {i}"));
            }
        });
    });
    let capped = snap(&crowded, &mut refs, &SnapshotArgs::default());
    assert!(capped.len() <= DEFAULT_MAX_BYTES, "{}", capped.len());
    let last = capped.lines().last().unwrap();
    assert!(last.starts_with("… "), "{last}");
    assert!(
        last.ends_with(" more nodes; narrow with root=<region|id> or depth"),
        "{last}"
    );
}

#[test]
fn agent_list_says_rows_showing() {
    let ctx = Context::default();
    let tree = pass(&ctx, |ui| {
        small_ui(ui, "Send");
        ui.scope(|ui| {
            agent_list(ui, ui.unique_id(), 3, 1, 3);
            ui.label("one");
        });
    });
    let text = snap(&tree, &mut Refs::new(), &SnapshotArgs::default());
    assert!(
        text.contains("\n  sessions (14 rows, showing 1–9)\n"),
        "{text}"
    );
    assert!(text.contains("\n  list (3 rows)\n"), "{text}");
}

#[test]
fn web_view_named_in_snapshot() {
    let ctx = Context::default();
    let tree = pass(&ctx, |ui| small_ui(ui, "Send"));
    let mut dctx = dctx();
    dctx.web_views.push((
        "browser tab 3".to_owned(),
        Rect::from_min_size(Pos2::new(400.0, 100.0), vec2(300.0, 300.0)),
    ));
    let (text, _) = snapshot(&tree, &dctx, &mut Refs::new(), &SnapshotArgs::default()).unwrap();
    assert!(
        text.ends_with("  web view: browser tab 3 → use browser_snapshot\n"),
        "{text}"
    );
}

#[test]
fn stale_ref_after_new_generation_or_changed_label() {
    let ctx = Context::default();
    let tree = pass(&ctx, |ui| small_ui(ui, "Send"));
    let mut refs = Refs::new();
    let (first, gen1) = snapshot(&tree, &dctx(), &mut refs, &SnapshotArgs::default()).unwrap();
    assert!(first.contains("button \"⋯\" [n1]"), "{first}");
    refs.resolve(&tree, &target("n1")).unwrap();

    let (second, gen2) = snapshot(&tree, &dctx(), &mut refs, &SnapshotArgs::default()).unwrap();
    assert_eq!(gen2, gen1 + 1);
    assert!(matches!(
        refs.resolve(&tree, &target("n1")),
        Err(UiError::StaleRef { reference }) if reference == "n1"
    ));
    assert!(second.contains("button \"⋯\" [n3]"), "{second}");
    let fresh = refs.ref_for(refs.resolve(&tree, &target("n3")).unwrap());
    assert_eq!(fresh.as_deref(), Some("n3"));

    let changed = pass(&ctx, |ui| {
        ui.scope(|ui| {
            agent_region(ui, UiRegion::TitleBar);
            ui.horizontal(|ui| {
                let _ = ui.selectable_label(true, "Code");
                let _ = ui.selectable_label(false, "SEO");
                let _ = ui.button("x");
            });
        });
        ui.scope(|ui| {
            agent_region(ui, UiRegion::Sessions);
            let _ = ui.selectable_label(true, "Fix terminal focus");
            let _ = ui.button("…");
        });
    });
    assert!(matches!(
        refs.resolve(&changed, &target("n3")),
        Err(UiError::StaleRef { .. })
    ));

    let renamed = pass(&ctx, |ui| small_ui(ui, "Send now"));
    refs.resolve(&renamed, &target("composer.send")).unwrap();
    match refs.resolve(&renamed, &target("composer.sned")) {
        Err(UiError::NotFound { target, near }) => {
            assert_eq!(target, "composer.sned");
            assert_eq!(near.first().map(String::as_str), Some("composer.send"));
            assert!(near.len() <= 3);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn focused_text_input_is_marked_focused() {
    let ctx = Context::default();
    let mut ui_fn = |ui: &mut Ui| {
        let mut text = String::new();
        let input = ui.add(TextEdit::singleline(&mut text).hint_text("Describe the change"));
        if !input.has_focus() {
            input.request_focus();
        }
    };
    pass(&ctx, &mut ui_fn);
    let tree = pass(&ctx, &mut ui_fn);
    let text = snap(&tree, &mut Refs::new(), &SnapshotArgs::default());
    assert!(
        text.contains("text_input \"Describe the change\" focused [n1]"),
        "{text}"
    );
}

#[test]
fn snapshot_of_small_ui() {
    let ctx = Context::default();
    let tree = pass(&ctx, |ui| small_ui(ui, "Send"));
    let text = snap(&tree, &mut Refs::new(), &SnapshotArgs::default());
    insta::assert_snapshot!(text);
}

#[test]
fn shell_drive_context_has_title_and_no_web_view_by_default() {
    let ctx = Context::default();
    let shell = forge_ui::Shell::new(&ctx);
    let dctx = shell.drive_context();
    assert_eq!(dctx.project, None);
    assert_eq!(dctx.title, "Forge");
    assert!(dctx.web_views.is_empty());
}

fn popup_ui(ui: &mut Ui) {
    ui.scope(|ui| {
        agent_region(ui, UiRegion::Composer);
        let button = ui.button("Agent");
        AgentControl::button("composer.agent", "Agent").attach(ui, &button);
        egui::Popup::open_id(ui.ctx(), button.id.with("popup"));
        egui::Popup::menu(&button).show(|ui| {
            ui.label("Pick one");
            let claude = ui.button("Claude Code");
            AgentControl::menu_item("composer.agent.claude", "Claude Code")
                .selected(true)
                .attach(ui, &claude);
            let codex = ui.button("Codex");
            AgentControl::menu_item("composer.agent.codex", "Codex")
                .disabled("not installed")
                .attach(ui, &codex);
        });
    });
}

#[test]
fn popup_items_are_listed_under_their_button() {
    let ctx = Context::default();
    pass(&ctx, popup_ui);
    let tree = pass(&ctx, popup_ui);
    let text = snap(&tree, &mut Refs::new(), &SnapshotArgs::default());
    let lines: Vec<&str> = text.lines().collect();
    let at = |needle: &str| lines.iter().position(|line| line.contains(needle)).unwrap();
    let indent = |index: usize| lines[index].len() - lines[index].trim_start().len();
    let button = at("[composer.agent]");
    assert!(
        indent(at("[composer.agent.claude]")) > indent(button),
        "{text}"
    );
    assert!(
        indent(at("[composer.agent.codex]")) > indent(button),
        "{text}"
    );
    assert!(text.contains("menu_item \"Codex\" disabled: \"not installed\""));
    assert_eq!(text.matches("\"Agent\"").count(), 1, "{text}");
}

#[test]
fn repeated_view_only_siblings_collapse() {
    let ctx = Context::default();
    let tree = pass(&ctx, |ui| {
        ui.scope(|ui| {
            agent_region(ui, UiRegion::TitleBar);
            for index in 0..8 {
                let rect =
                    Rect::from_min_size(Pos2::new(index as f32 * 20.0, 0.0), vec2(10.0, 10.0));
                let edge = ui.interact(rect, Id::unique(("edge", index)), Sense::drag());
                view_only(ui, &edge, "window edge");
            }
            let other = ui.interact(
                Rect::from_min_size(Pos2::new(0.0, 40.0), vec2(10.0, 10.0)),
                Id::unique("gutter"),
                Sense::drag(),
            );
            view_only(ui, &other, "gutter");
        });
    });
    let text = snap(&tree, &mut Refs::new(), &SnapshotArgs::default());
    assert_eq!(text.matches("window edge").count(), 1, "{text}");
    assert!(text.contains("    view \"window edge\" ×8\n"), "{text}");
    assert!(text.contains("    view \"gutter\" [n"), "{text}");
}

#[test]
fn agent_picker_items_show_after_clicking_composer_agent() {
    let mut window = HeadlessWindow::sample();
    click(&mut window, "composer.agent");
    let hydra = composer_snapshot(&mut window);
    assert_under_chip(
        &hydra,
        &["composer.agent.tab.single", "composer.agent.tab.hydra"],
    );
    assert!(hydra.contains("[composer.pair."), "{hydra}");

    click(&mut window, "composer.agent.tab.single");
    let single = composer_snapshot(&mut window);
    assert_under_chip(
        &single,
        &[
            "composer.agent.claude",
            "composer.agent.more",
            "composer.model.default",
        ],
    );
    assert!(single.contains("[composer.effort."), "{single}");

    click(&mut window, "composer.agent.more");
    let more = composer_snapshot(&mut window);
    assert_under_chip(&more, &["composer.agent.add.open"]);
}

fn click(window: &mut HeadlessWindow, id: &str) {
    let request = UiRequest::Click {
        target: target(id),
        double: false,
        secondary: false,
    };
    let reply = window.call(UiCall {
        project: None,
        request,
    });
    assert!(matches!(reply, Ok(UiReply::Acted(_))), "{id}: {reply:?}");
}

fn composer_snapshot(window: &mut HeadlessWindow) -> String {
    let request = UiRequest::Snapshot {
        root: Some(target("composer")),
        depth: None,
        interactive_only: true,
    };
    match window.call(UiCall {
        project: None,
        request,
    }) {
        Ok(UiReply::Snapshot { text, .. }) => text,
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

fn assert_under_chip(text: &str, ids: &[&str]) {
    let lines: Vec<&str> = text.lines().collect();
    let indent = |line: &str| line.len() - line.trim_start().len();
    let chip = lines
        .iter()
        .find(|line| line.ends_with("[composer.agent]"))
        .unwrap_or_else(|| panic!("no agent chip in\n{text}"));
    for id in ids {
        let line = lines
            .iter()
            .find(|line| line.ends_with(&format!("[{id}]")))
            .unwrap_or_else(|| panic!("missing {id} in\n{text}"));
        assert!(
            indent(line) > indent(chip),
            "{id} is not under the chip\n{text}"
        );
    }
}

#[test]
fn plan_approve_is_protected() {
    let mut window = HeadlessWindow::sample();
    let UiReply::Snapshot { text, .. } = window
        .call(UiCall {
            project: None,
            request: UiRequest::Snapshot {
                root: None,
                depth: None,
                interactive_only: true,
            },
        })
        .expect("snapshot")
    else {
        panic!("expected a snapshot");
    };
    let line = text
        .lines()
        .find(|line| line.contains("[plan.approve:"))
        .unwrap_or_else(|| panic!("no plan card in\n{text}"));
    assert!(line.contains(" protected "), "{line}");
    let tag = line.rsplit_once('[').unwrap().1.trim_end_matches(']');
    let refused = window.call(UiCall {
        project: None,
        request: UiRequest::Click {
            target: target(tag),
            double: false,
            secondary: false,
        },
    });
    assert!(
        matches!(&refused, Err(UiError::Protected { what }) if what == tag),
        "{refused:?}"
    );
}
