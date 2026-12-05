#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use egui::accesskit::Role;
use egui::{
    Button, Context, Event, Id, Key, Modifiers, PointerButton, Rect, Sense, TextEdit, Ui,
    ViewportCommand, pos2, vec2,
};
use forge_core::ProjectId;
use forge_core::ui_drive::{
    ActReport, Hit, UiCall, UiCondition, UiError, UiMods, UiReply, UiRequest, UiTarget,
};
use forge_ui::drive::driver::is_window_command;
use forge_ui::drive::{AgentControl, FnUi, HeadlessWindow, view_only};

fn window<F: FnMut(&mut Ui)>(show: F) -> HeadlessWindow<FnUi<F>> {
    HeadlessWindow::new(Context::default(), FnUi::new(show), vec2(800.0, 600.0))
}

fn target(s: &str) -> UiTarget {
    s.parse().expect("target")
}

fn call(request: UiRequest) -> UiCall {
    UiCall {
        project: None,
        request,
    }
}

fn click(t: &str) -> UiCall {
    call(UiRequest::Click {
        target: target(t),
        double: false,
        secondary: false,
    })
}

fn type_into(t: Option<&str>, text: &str, submit: bool) -> UiCall {
    call(UiRequest::Type {
        target: t.map(target),
        text: text.to_owned(),
        submit,
    })
}

fn key(name: &str) -> UiCall {
    call(UiRequest::Key {
        key: name.to_owned(),
        mods: UiMods::default(),
    })
}

fn acted(result: Result<UiReply, UiError>) -> ActReport {
    match result {
        Ok(UiReply::Acted(report)) => report,
        other => panic!("expected an act report, got {other:?}"),
    }
}

fn counted_button(ui: &mut Ui, id: &'static str, label: &'static str, count: &Cell<u32>) {
    let response = ui.button(label);
    AgentControl::button(id, label).attach(ui, &response);
    if response.clicked() {
        count.set(count.get() + 1);
    }
}

#[test]
fn click_by_agent_id_is_a_real_pointer_click() {
    let clicks = Rc::new(Cell::new(0));
    let seen = Rc::new(Cell::new(0));
    let (c, s) = (clicks.clone(), seen.clone());
    let mut hw = window(move |ui| {
        if ui.input(|i| i.pointer.any_released()) {
            s.set(s.get() + 1);
        }
        counted_button(ui, "demo.go", "Go", &c);
    });

    let report = acted(hw.call(click("demo.go")));
    assert_eq!(report.hit, Hit::Target);
    assert!(report.settled);
    assert_eq!(clicks.get(), 1);
    assert_eq!(seen.get(), 1);

    let report = acted(hw.call(call(UiRequest::Click {
        target: target("demo.go"),
        double: true,
        secondary: false,
    })));
    assert_eq!(report.hit, Hit::Target);
    assert_eq!(clicks.get(), 3);

    let mut out = hw.ctx().run_ui(Default::default(), |_| {});
    out.textures_delta.clear();
    assert!(out.platform_output.accesskit_update.is_none());
}

#[test]
fn click_on_the_sample_shell_by_ref() {
    let mut hw = HeadlessWindow::sample();
    hw.shell_mut()
        .set_layout_mode(forge_ui::ide::LayoutMode::Ide);
    hw.frame(Vec::new());
    hw.frame(Vec::new());
    let text = match hw.call(call(UiRequest::Snapshot {
        root: None,
        depth: None,
        interactive_only: true,
    })) {
        Ok(UiReply::Snapshot { text, generation }) => {
            assert_eq!(generation, 1);
            text
        }
        other => panic!("{other:?}"),
    };
    let line = text
        .lines()
        .find(|line| {
            let line = line.trim_start();
            (line.starts_with("button ") || line.starts_with("link ")) && line.contains("[n")
        })
        .unwrap_or_else(|| panic!("no unnamed button in\n{text}"));
    let reference = line
        .rsplit_once('[')
        .and_then(|(_, tail)| tail.strip_suffix(']'))
        .unwrap();
    let report = acted(hw.call(click(reference)));
    assert!(
        matches!(report.hit, Hit::Target | Hit::Other { .. }),
        "{report:?}"
    );
    assert!(report.ran.is_empty());
}

#[test]
fn click_reports_the_node_that_was_hit() {
    let covers = Rc::new(Cell::new(0));
    let c = covers.clone();
    let mut hw = window(move |ui| {
        let cover = ui.put(
            Rect::from_min_size(pos2(100.0, 100.0), vec2(200.0, 60.0)),
            Button::new("Cover"),
        );
        if cover.clicked() {
            c.set(c.get() + 1);
        }
        let painted = Rect::from_min_size(pos2(150.0, 110.0), vec2(80.0, 30.0));
        let response = ui.interact(painted, Id::unique("painted"), Sense::hover());
        AgentControl::button("demo.painted", "Painted").attach(ui, &response);
        let empty = Rect::from_min_size(pos2(500.0, 400.0), vec2(80.0, 30.0));
        let response = ui.interact(empty, Id::unique("empty"), Sense::hover());
        AgentControl::button("demo.empty", "Empty").attach(ui, &response);
    });

    let report = acted(hw.call(click("demo.painted")));
    match &report.hit {
        Hit::Other { wanted, got } => {
            assert_eq!(wanted, "[demo.painted] \"Painted\"");
            assert!(got.ends_with("\"Cover\""), "{got}");
            assert!(got.starts_with("[n"), "{got}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(covers.get(), 1);

    let report = acted(hw.call(click("demo.empty")));
    assert_eq!(
        report.hit,
        Hit::Nothing {
            wanted: "[demo.empty] \"Empty\"".to_owned()
        }
    );
}

fn title_bar(ui: &mut Ui, drag_sense: Sense, tabs: &Cell<u32>) {
    let bar = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 40.0));
    let drag = ui.interact(bar, Id::unique("title_bar_drag"), drag_sense);
    view_only(ui, &drag, "title bar drag area");
    if drag.drag_started() {
        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
    }
    if drag.double_clicked() {
        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(true));
    }
    let rect = Rect::from_min_size(pos2(100.0, 10.0), vec2(80.0, 20.0));
    if drag_sense.senses_drag() && !drag_sense.senses_click() {
        let response = ui.put(rect, Button::new("My tabs"));
        AgentControl::button("demo.tabs", "My tabs").attach(ui, &response);
        if response.clicked() {
            tabs.set(tabs.get() + 1);
        }
    } else {
        let response = ui.interact(rect, Id::unique("tabs_painted"), Sense::hover());
        AgentControl::button("demo.tabs", "My tabs").attach(ui, &response);
    }
}

#[test]
fn drag_area_under_a_control_is_reported() {
    let tabs = Rc::new(Cell::new(0));
    let t = tabs.clone();
    let mut hw = window(move |ui| title_bar(ui, Sense::drag(), &t));
    let report = acted(hw.call(click("demo.tabs")));
    match &report.hit {
        Hit::Dragged { wanted, by } => {
            assert_eq!(wanted, "[demo.tabs] \"My tabs\"");
            assert!(by.ends_with("\"title bar drag area\""), "{by}");
        }
        other => panic!("{other:?}"),
    }
    assert!(
        !hw.take_commands()
            .iter()
            .any(|c| matches!(c, ViewportCommand::StartDrag)),
        "StartDrag must not reach the window during a job"
    );

    let t = Rc::new(Cell::new(0));
    let mut hw = window(move |ui| title_bar(ui, Sense::click_and_drag(), &t));
    let report = acted(hw.call(click("demo.tabs")));
    match &report.hit {
        Hit::Other { got, .. } => assert!(got.ends_with("\"title bar drag area\""), "{got}"),
        other => panic!("{other:?}"),
    }
    let commands = hw.take_commands();
    assert!(!commands.iter().any(is_window_command), "{commands:?}");
}

#[test]
fn protected_control_refuses_click_type_and_key() {
    let clicks = Rc::new(Cell::new(0));
    let secret = Rc::new(RefCell::new(String::new()));
    let (c, s) = (clicks.clone(), secret.clone());
    let mut first = true;
    let mut hw = window(move |ui| {
        let close = ui.button("x");
        AgentControl::button("title.window.close", "Close")
            .protected()
            .attach(ui, &close);
        if close.clicked() {
            c.set(c.get() + 1);
        }
        let mut text = s.borrow_mut();
        let input = ui.add(TextEdit::singleline(&mut *text));
        AgentControl::text_input("vault.secret", "Secret")
            .protected()
            .attach(ui, &input);
        if first {
            input.request_focus();
            first = false;
        }
        let panel = Rect::from_min_size(pos2(300.0, 300.0), vec2(200.0, 100.0));
        let vault = ui.interact(panel, Id::unique("vault_panel"), Sense::click());
        AgentControl::button("vault.panel", "Vault")
            .protected()
            .attach(ui, &vault);
        let inner = ui.put(
            Rect::from_center_size(panel.center(), vec2(60.0, 20.0)),
            Button::new("Inner"),
        );
        AgentControl::button("demo.inner", "Inner").attach(ui, &inner);
        if inner.clicked() {
            c.set(c.get() + 1);
        }
    });
    hw.frame(Vec::new());
    hw.frame(Vec::new());

    let protected = |result: Result<UiReply, UiError>| match result {
        Err(UiError::Protected { what }) => what,
        other => panic!("expected protected, got {other:?}"),
    };
    assert_eq!(
        protected(hw.call(click("title.window.close"))),
        "title.window.close"
    );
    assert_eq!(protected(hw.call(click("demo.inner"))), "demo.inner");
    assert_eq!(
        protected(hw.call(type_into(Some("vault.secret"), "hunter2", false))),
        "vault.secret"
    );
    assert!(protected(hw.call(key("Enter"))).starts_with("[vault.secret]"));
    assert!(protected(hw.call(type_into(None, "hunter2", true))).starts_with("[vault.secret]"));
    assert_eq!(clicks.get(), 0);
    assert!(secret.borrow().is_empty());
}

#[test]
fn disabled_control_reports_reason_without_clicking() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut hw = window(move |ui| {
        let response = ui.button("SEO");
        AgentControl::switch("title.app.seo", "SEO")
            .disabled("arrives in M11")
            .attach(ui, &response);
        if response.clicked() {
            c.set(c.get() + 1);
        }
    });
    assert_eq!(
        hw.call(click("title.app.seo")),
        Err(UiError::Disabled {
            what: "title.app.seo".to_owned(),
            reason: Some("arrives in M11".to_owned()),
        })
    );
    assert_eq!(clicks.get(), 0);
}

#[test]
fn click_inside_web_view_rect_is_refused() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut ui_fn = FnUi::new(move |ui: &mut Ui| {
        let response = ui.put(
            Rect::from_min_size(pos2(400.0, 200.0), vec2(80.0, 24.0)),
            Button::new("Hidden"),
        );
        AgentControl::button("demo.hidden", "Hidden").attach(ui, &response);
        if response.clicked() {
            c.set(c.get() + 1);
        }
    });
    ui_fn.context.web_views.push((
        "browser tab 3".to_owned(),
        Rect::from_min_size(pos2(300.0, 100.0), vec2(400.0, 400.0)),
    ));
    let mut hw = HeadlessWindow::new(Context::default(), ui_fn, vec2(800.0, 600.0));
    assert_eq!(
        hw.call(click("demo.hidden")),
        Err(UiError::CoveredByWebView {
            what: "demo.hidden".to_owned()
        })
    );
    assert!(matches!(
        hw.call(call(UiRequest::Scroll {
            target: Some(target("demo.hidden")),
            lines: 3,
        })),
        Err(UiError::CoveredByWebView { .. })
    ));
    assert_eq!(clicks.get(), 0);
}

#[test]
fn type_focuses_inserts_and_submits() {
    let text = Rc::new(RefCell::new("hi ".to_owned()));
    let sent = Rc::new(RefCell::new(Vec::<String>::new()));
    let (t, s) = (text.clone(), sent.clone());
    let mut hw = window(move |ui| {
        let mut draft = t.borrow_mut();
        let response = ui.add(TextEdit::singleline(&mut *draft));
        AgentControl::text_input("composer.input", "Message").attach(ui, &response);
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            s.borrow_mut().push(draft.clone());
            draft.clear();
        }
    });
    hw.set_focused(false);

    let report = acted(hw.call(type_into(Some("composer.input"), "there", false)));
    assert_eq!(report.hit, Hit::Target);
    assert_eq!(
        report.focus.as_deref(),
        Some("[composer.input] \"Message\"")
    );
    assert_eq!(*text.borrow(), "hi there");
    assert!(
        report.changes.iter().any(|c| c.contains("hi there")),
        "{:?}",
        report.changes
    );

    let report = acted(hw.call(type_into(None, "!", true)));
    assert_eq!(*sent.borrow(), vec!["hi there!".to_owned()]);
    assert!(text.borrow().is_empty());
    assert_eq!(report.focus, None);

    acted(hw.call(type_into(Some("composer.input"), "x", false)));
    acted(hw.call(key("Backspace")));
    assert!(text.borrow().is_empty());
}

#[test]
fn report_has_diff_focus_and_notices_after_settle() {
    let saved = Rc::new(Cell::new(None::<f64>));
    let s = saved.clone();
    let mut hw = window(move |ui| {
        let now = ui.input(|i| i.time);
        let response = ui.button("Save");
        AgentControl::button("doc.save", "Save")
            .action("doc.save")
            .attach(ui, &response);
        if response.clicked() {
            s.set(Some(now));
        }
        if let Some(at) = s.get() {
            let notice = ui.label("Saved");
            ui.ctx().accesskit_node_builder(notice.id, |node| {
                node.set_role(Role::Status);
                node.set_label("Saved");
                node.set_author_id("notice.saved");
            });
            if now - at > 0.1 {
                ui.label("Synced");
            }
        }
    });

    let report = acted(hw.call(click("doc.save")));
    assert_eq!(report.hit, Hit::Target);
    assert_eq!(report.declared.as_deref(), Some("doc.save"));
    assert!(report.settled);
    assert!(report.settled_ms >= 150, "{}", report.settled_ms);
    assert_eq!(report.notices, vec!["[notice.saved] \"Saved\"".to_owned()]);
    assert!(
        report
            .changes
            .contains(&"+ status \"Saved\" = \"Saved\" [notice.saved]".to_owned()),
        "{:?}",
        report.changes
    );
    assert!(
        report.changes.contains(&"+ text \"Synced\"".to_owned()),
        "{:?}",
        report.changes
    );
    assert_eq!(report.more_changes, 0);
    assert!(report.ran.is_empty());
}

fn assert_capped(text: &str) {
    let start = text.find('"').expect("quoted label");
    let end = text.rfind('"').expect("quoted label");
    let label = &text[start + 1..end];
    assert_eq!(label.chars().count(), 60, "{text}");
    assert!(label.ends_with('…'), "{text}");
}

#[test]
fn report_labels_are_capped() {
    let long = "a long transcript message that keeps going ".repeat(20);
    let label = long.clone();
    let mut typed = String::new();
    let mut shown = false;
    let mut hw = window(move |ui| {
        let input = ui.add(TextEdit::singleline(&mut typed));
        AgentControl::text_input("demo.input", label.as_str()).attach(ui, &input);
        let go = ui.button("Go");
        AgentControl::button("demo.go", "Go").attach(ui, &go);
        if go.clicked() {
            shown = true;
        }
        if shown {
            let notice = ui.label("notice");
            ui.ctx().accesskit_node_builder(notice.id, |node| {
                node.set_role(Role::Status);
                node.set_label(label.as_str());
                node.set_author_id("notice.long");
            });
        }
    });

    let after_type = acted(hw.call(type_into(Some("demo.input"), "hi", false)));
    assert_capped(&after_type.focus.expect("focus"));

    let clicked = acted(hw.call(click("demo.go")));
    assert_eq!(clicked.notices.len(), 1, "{:?}", clicked.notices);
    assert_capped(&clicked.notices[0]);

    let asserted = hw.call(call(UiRequest::Assert {
        condition: UiCondition::Exists(target("demo.input")),
    }));
    match asserted {
        Ok(UiReply::Asserted { actual, .. }) => assert_capped(&actual),
        other => panic!("expected an assert answer, got {other:?}"),
    }
}

#[test]
fn real_input_during_job_ends_it_taken_over() {
    let clicks = Rc::new(Cell::new(0));
    let c = clicks.clone();
    let mut hw = window(move |ui| counted_button(ui, "demo.go", "Go", &c));
    let id = hw.submit(click("demo.go")).unwrap();
    assert_eq!(hw.frame(Vec::new()), None);
    let real = Event::Key {
        key: Key::A,
        physical_key: Some(Key::A),
        pressed: true,
        repeat: false,
        modifiers: Modifiers::NONE,
    };
    assert_eq!(hw.frame(vec![real]), Some((id, Err(UiError::TakenOver))));
    for _ in 0..5 {
        assert_eq!(hw.frame(Vec::new()), None);
    }
    assert_eq!(clicks.get(), 0);

    let id = hw.submit(click("demo.go")).unwrap();
    hw.frame(Vec::new());
    hw.frame(vec![Event::PointerMoved(pos2(700.0, 500.0))]);
    assert_eq!(
        hw.finish(id).map(|r| matches!(r, UiReply::Acted(_))),
        Ok(true)
    );
    assert_eq!(clicks.get(), 1);
}

#[test]
fn window_commands_are_dropped_during_jobs() {
    let at = Rc::new(Cell::new(pos2(0.0, 0.0)));
    let a = at.clone();
    let mut hw = window(move |ui| {
        let quit = ui.button("Quit");
        a.set(quit.rect.center());
        AgentControl::button("demo.quit", "Quit").attach(ui, &quit);
        if quit.clicked() {
            ui.ctx().send_viewport_cmd(ViewportCommand::Close);
            ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::Title("still sent".into()));
        }
    });
    hw.frame(Vec::new());
    let centre = at.get();
    hw.take_commands();
    let button = |pressed| Event::PointerButton {
        pos: centre,
        button: PointerButton::Primary,
        pressed,
        modifiers: Modifiers::NONE,
    };
    hw.frame(vec![Event::PointerMoved(centre)]);
    hw.frame(vec![button(true)]);
    hw.frame(vec![button(false)]);
    hw.frame(Vec::new());
    let by_person = hw.take_commands();
    assert!(
        by_person
            .iter()
            .any(|c| matches!(c, ViewportCommand::Close))
    );

    acted(hw.call(click("demo.quit")));
    let by_agent = hw.take_commands();
    assert!(
        !by_agent
            .iter()
            .any(|c| matches!(c, ViewportCommand::Close | ViewportCommand::Minimized(_))),
        "{by_agent:?}"
    );
    assert!(
        by_agent
            .iter()
            .any(|c| matches!(c, ViewportCommand::Title(t) if t == "still sent"))
    );
}

#[test]
fn wait_for_and_assert() {
    let mut hw = window(move |ui| {
        if ui.input(|i| i.time) >= 0.5 {
            ui.label("Ready");
        }
        let response = ui.button("Go");
        AgentControl::button("demo.go", "Go")
            .disabled("needs a project")
            .attach(ui, &response);
    });
    let assert =
        |hw: &mut HeadlessWindow<_>, condition| hw.call(call(UiRequest::Assert { condition }));
    let wait = |hw: &mut HeadlessWindow<_>, condition, timeout_s| {
        hw.call(call(UiRequest::WaitFor {
            condition,
            timeout_s,
        }))
    };

    assert_eq!(
        assert(&mut hw, UiCondition::TextVisible("Ready".into())),
        Ok(UiReply::Asserted {
            passed: false,
            actual: "no visible text contains `Ready`".into()
        })
    );
    assert_eq!(
        wait(&mut hw, UiCondition::TextVisible("Ready".into()), 5),
        Ok(UiReply::Waited {
            met: true,
            observed: "text `Ready` is visible".into()
        })
    );
    assert!(hw.time() >= 0.5);
    assert_eq!(
        assert(&mut hw, UiCondition::Disabled(target("demo.go"))),
        Ok(UiReply::Asserted {
            passed: true,
            actual: "[demo.go] \"Go\" is disabled: needs a project".into()
        })
    );
    assert!(matches!(
        assert(&mut hw, UiCondition::Enabled(target("demo.go"))),
        Ok(UiReply::Asserted { passed: false, .. })
    ));
    let before = hw.time();
    match wait(&mut hw, UiCondition::Exists(target("demo.never")), 1) {
        Ok(UiReply::Waited { met, observed }) => {
            assert!(!met);
            assert!(
                observed.starts_with("demo.never is not on screen (waited "),
                "{observed}"
            );
        }
        other => panic!("{other:?}"),
    }
    assert!(hw.time() - before >= 1.0);
    assert!(matches!(
        assert(&mut hw, UiCondition::Gone(target("demo.never"))),
        Ok(UiReply::Asserted { passed: true, .. })
    ));
    assert_eq!(
        assert(&mut hw, UiCondition::Exists(target("n999"))),
        Err(UiError::StaleRef {
            reference: "n999".into()
        })
    );
}

#[test]
fn other_project_is_refused() {
    let mut ui_fn = FnUi::new(|ui: &mut Ui| {
        let _ = ui.button("Go");
    });
    ui_fn.context.project = Some(ProjectId(7));
    let mut hw = HeadlessWindow::new(Context::default(), ui_fn, vec2(800.0, 600.0));
    let mut request = click("demo.go");
    request.project = Some(ProjectId(8));
    assert_eq!(
        hw.call(request),
        Err(UiError::OtherProject {
            window: Some(ProjectId(7))
        })
    );
    let mut request = call(UiRequest::Snapshot {
        root: None,
        depth: None,
        interactive_only: false,
    });
    request.project = Some(ProjectId(7));
    assert!(matches!(hw.call(request), Ok(UiReply::Snapshot { .. })));
}

#[test]
fn unanswered_screenshot_times_out_and_frees_the_driver() {
    let mut hw = window(|ui| {
        let _ = ui.button("Go");
    })
    .with_screenshots();
    let id = hw
        .submit(call(UiRequest::Screenshot { region: None }))
        .expect("submitted");
    let answer = hw.finish(id);
    assert!(
        matches!(&answer, Err(UiError::Unavailable(why)) if why.contains("screenshot")),
        "{answer:?}"
    );
    assert!(
        hw.time() < 10.0,
        "answered after {} s of window time",
        hw.time()
    );
    assert!(matches!(
        hw.call(call(UiRequest::Snapshot {
            root: None,
            depth: None,
            interactive_only: false,
        })),
        Ok(UiReply::Snapshot { .. })
    ));
}

#[test]
fn screenshot_headless_is_unavailable() {
    let mut hw = window(|ui| {
        let _ = ui.button("Go");
    });
    assert_eq!(
        hw.call(call(UiRequest::Screenshot { region: None })),
        Err(UiError::Unavailable(
            "screenshots need the Forge window; use forge_ui_snapshot".into()
        ))
    );
}
