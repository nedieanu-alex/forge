#![allow(clippy::expect_used, clippy::unwrap_used)]

use forge_core::ui_drive::{ActReport, Hit, UiCall, UiReply, UiRequest};
use forge_ui::Shell;
use forge_ui::drive::HeadlessWindow;

type Window = HeadlessWindow<Shell>;

fn call(hw: &mut Window, request: UiRequest) -> UiReply {
    hw.call(UiCall {
        project: None,
        request,
    })
    .expect("reply")
}

fn snapshot(hw: &mut Window, interactive_only: bool) -> String {
    match call(
        hw,
        UiRequest::Snapshot {
            root: None,
            depth: None,
            interactive_only,
        },
    ) {
        UiReply::Snapshot { text, .. } => text,
        other => panic!("expected a snapshot, got {other:?}"),
    }
}

fn click(hw: &mut Window, target: &str) -> ActReport {
    let request = UiRequest::Click {
        target: target.parse().expect("target"),
        double: false,
        secondary: false,
    };
    match call(hw, request) {
        UiReply::Acted(mut report) => {
            report.settled_ms = 0;
            report
        }
        other => panic!("expected an act report, got {other:?}"),
    }
}

fn ref_of(text: &str, role_and_label: &str) -> String {
    let line = text
        .lines()
        .find(|line| line.trim_start().starts_with(role_and_label))
        .unwrap_or_else(|| panic!("no {role_and_label} in\n{text}"));
    let (_, tail) = line.rsplit_once('[').expect("id");
    tail.trim_end_matches(']').to_owned()
}

fn click_by_ref(role_and_label: &str) -> ActReport {
    let mut hw = HeadlessWindow::sample();
    let text = snapshot(&mut hw, true);
    click(&mut hw, &ref_of(&text, role_and_label))
}

#[test]
fn agent_lists_every_disabled_control_on_the_agentic_screen() {
    let mut hw = HeadlessWindow::sample();
    let text = snapshot(&mut hw, true);
    let disabled: Vec<&str> = text
        .lines()
        .filter(|line| line.contains("disabled:"))
        .map(str::trim)
        .collect();
    assert!(
        disabled.iter().all(|line| line.contains("disabled: \"")),
        "every disabled control states a reason: {disabled:?}"
    );
    insta::assert_snapshot!(disabled.join("\n"));
}

#[test]
fn my_tabs_click_is_reproduced_or_explained() {
    let mut hw = HeadlessWindow::sample();
    hw.shell_mut().open_sample_browser();
    let before = snapshot(&mut hw, true);
    assert!(
        before.contains("tab \"Agent tabs · 2\" selected [title.browser.agent]"),
        "{before}"
    );

    let report = click(&mut hw, "title.browser.mine");
    assert_eq!(report.hit, Hit::Target);

    let after = snapshot(&mut hw, true);
    assert!(
        after.contains("tab \"My tabs · 1\" selected [title.browser.mine]"),
        "{after}"
    );
    insta::assert_debug_snapshot!(report);
}

#[test]
fn rewind_and_approve_buttons_do_something_or_are_reported() {
    let header_rewind = click_by_ref("button \"Rewind\"");
    assert_eq!(header_rewind.hit, Hit::Target);
    assert!(
        header_rewind
            .changes
            .iter()
            .any(|line| line.contains("Rewind files to checkpoint")),
        "{header_rewind:?}"
    );

    let transcript_rewind = click_by_ref("link \"Rewind\"");
    assert_eq!(transcript_rewind.hit, Hit::Target);
    assert_eq!(transcript_rewind.changes, header_rewind.changes);

    let approve = click_by_ref("button \"Approve\"");
    assert_eq!(approve.hit, Hit::Target);
    insta::assert_debug_snapshot!(
        "rewind_and_approve",
        (header_rewind, transcript_rewind, approve)
    );
}
