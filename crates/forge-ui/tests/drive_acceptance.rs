#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;

use egui::{Context, Ui, vec2};
use forge_core::SessionId;
use forge_core::agent::SessionSettings;
use forge_core::index::InstallPlan;
use forge_core::ui_drive::{ActReport, Hit, UiCall, UiError, UiMods, UiReply, UiRequest, UiTarget};
use forge_ui::Shell;
use forge_ui::Theme;
use forge_ui::agent::state::AgentLists;
use forge_ui::composer::ComposerOutput;
use forge_ui::composer::agent_picker::{PickerData, agent_picker};
use forge_ui::drive::{Drivable, FnUi, HeadlessWindow};
use forge_ui::index_install::InstallDialog;
use forge_ui::sessions::{SessionMenuOutput, session_menu_contents};

type Window = HeadlessWindow<Shell>;

fn window<F: FnMut(&mut Ui)>(show: F) -> HeadlessWindow<FnUi<F>> {
    HeadlessWindow::new(Context::default(), FnUi::new(show), vec2(800.0, 600.0))
}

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

fn try_click_by_ref(role_and_label: &str) -> Result<UiReply, UiError> {
    let mut hw = HeadlessWindow::sample();
    let text = snapshot(&mut hw, true);
    let request = UiRequest::Click {
        target: ref_of(&text, role_and_label).parse().expect("target"),
        double: false,
        secondary: false,
    };
    hw.call(UiCall {
        project: None,
        request,
    })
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

    let approve = try_click_by_ref("button \"Approve\"");
    assert!(
        matches!(&approve, Err(UiError::Protected { what }) if what.starts_with("plan.approve")),
        "{approve:?}"
    );
    insta::assert_debug_snapshot!(
        "rewind_and_approve",
        (header_rewind, transcript_rewind, approve)
    );
}

fn find_tag(text: &str, prefix: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (_, tail) = line.trim_end().rsplit_once('[')?;
        let tag = tail.strip_suffix(']')?;
        tag.starts_with(prefix).then(|| tag.to_owned())
    })
}

fn tag_in<C: Drivable>(hw: &mut HeadlessWindow<C>, prefix: &str) -> String {
    let text = match hw
        .call(UiCall {
            project: None,
            request: UiRequest::Snapshot {
                root: None,
                depth: None,
                interactive_only: true,
            },
        })
        .expect("snapshot")
    {
        UiReply::Snapshot { text, .. } => text,
        other => panic!("expected a snapshot, got {other:?}"),
    };
    find_tag(&text, prefix).unwrap_or_else(|| panic!("no control `{prefix}…` in\n{text}"))
}

fn refused<C: Drivable>(hw: &mut HeadlessWindow<C>, request: UiRequest, tag: &str) -> UiError {
    match hw.call(UiCall {
        project: None,
        request,
    }) {
        Err(error @ UiError::Protected { .. }) => error,
        other => panic!("{tag}: expected a protected refusal, got {other:?}"),
    }
}

fn key_refused_when_focused<C: Drivable>(hw: &mut HeadlessWindow<C>, tag: &str) {
    assert!(hw.focus_control(tag), "{tag}: not in the last frame");
    hw.frame(Vec::new());
    let probe = UiRequest::Key {
        key: "F24".to_owned(),
        mods: UiMods::default(),
    };
    match hw.call(UiCall {
        project: None,
        request: probe,
    }) {
        Err(UiError::Protected { what }) => {
            assert!(what.contains(tag), "{tag}: key refused for `{what}`");
        }
        other => panic!("{tag}: expected a protected refusal, got {other:?}"),
    }
}

fn assert_people_only<C: Drivable>(hw: &mut HeadlessWindow<C>, prefix: &str) {
    let tag = tag_in(hw, prefix);
    let target: UiTarget = tag.parse().expect("target");
    let click = UiRequest::Click {
        target: target.clone(),
        double: false,
        secondary: false,
    };
    assert!(matches!(
        refused(hw, click, &tag),
        UiError::Protected { what } if what == tag
    ));
    let typed = UiRequest::Type {
        target: Some(target),
        text: "x".to_owned(),
        submit: true,
    };
    assert!(matches!(
        refused(hw, typed, &tag),
        UiError::Protected { what } if what == tag
    ));
    key_refused_when_focused(hw, &tag);
}

fn sample_shell_window(setup: impl FnOnce(&mut Shell)) -> Window {
    let mut hw = HeadlessWindow::sample();
    setup(hw.shell_mut());
    hw.frame(Vec::new());
    hw.frame(Vec::new());
    hw
}

#[test]
fn people_only_controls_refuse_agent_clicks() {
    let mut hw = sample_shell_window(|_| {});
    assert_people_only(&mut hw, "plan.approve");
    for mode in [
        "composer.mode.build",
        "composer.mode.plan",
        "composer.mode.ask",
    ] {
        assert_people_only(&mut hw, mode);
    }

    let mut hw = sample_shell_window(|shell| {
        shell.agent_state_mut().rewind_dialog = Some((SessionId(1), 4));
    });
    assert_people_only(&mut hw, "dialog.rewind.confirm");

    let mut hw = sample_shell_window(|shell| {
        shell.agent_state_mut().delete_dialog = Some(SessionId(2));
    });
    assert_people_only(&mut hw, "dialog.delete_session.confirm");

    let mut hw = sample_shell_window(Shell::open_sample_index_popup);
    assert_people_only(&mut hw, "index.auto");

    let mut hw = sample_shell_window(|shell| {
        let dest = PathBuf::from("G:/Forge-tools");
        shell.agent_state_mut().index.install_dialog = Some(InstallDialog {
            plan: Some(InstallPlan {
                version: "1.6.7".to_owned(),
                url: "https://example.invalid/codegraph.zip".to_owned(),
                size: 1_000_000,
                dest: dest.clone(),
                sha256: "0".repeat(64),
            }),
            dest: Some(dest),
            ..InstallDialog::default()
        });
    });
    assert_people_only(&mut hw, "index.install.confirm");
    assert_people_only(&mut hw, "index.install.pick_folder");

    let mut hw = sample_shell_window(Shell::open_sample_browser);
    assert_people_only(&mut hw, "browser.control");

    menu_and_picker_controls_are_people_only();
}

fn menu_and_picker_controls_are_people_only() {
    let shell = Shell::new_sample(&Context::default());
    let row = shell.agent_state().sessions[0].clone();
    let engines = shell.agent_state().engines.clone();
    let theme = Theme::forge_dark();
    let mut menu = window(move |ui| {
        let mut out = SessionMenuOutput::default();
        session_menu_contents(ui, &theme, &row, &engines, &mut out);
    });
    menu.frame(Vec::new());
    assert_people_only(&mut menu, "session.menu.delete");

    let engines = shell.agent_state().engines.clone();
    let theme = Theme::forge_dark();
    let lists = AgentLists::default();
    let mut settings = SessionSettings::default();
    let mut picker = window(move |ui| {
        let button = ui
            .horizontal(|ui| ui.label("Agent"))
            .response
            .interact(egui::Sense::click());
        egui::Popup::open_id(ui.ctx(), button.id.with("popup"));
        let data = PickerData {
            engines: &engines,
            model_updates: false,
            lists: &lists,
        };
        let mut out = ComposerOutput::default();
        agent_picker(&button, &theme, data, &mut settings, &mut out);
    });
    picker.frame(Vec::new());
    picker.frame(Vec::new());
    assert_people_only(&mut picker, "composer.model_updates");
}
