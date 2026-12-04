//! Focused tests for the M7 browser view's pure state tables and latest-wins input paths.

use egui::{Color32, ColorImage, Pos2, Rect, pos2, vec2};
use forge_core::SessionId;
use forge_core::browser::{BrowserInput, Control, ControlCmd, DevicePreset, TabId};
use forge_core::ipc_browser::ViewportHint;
use forge_ui::browser::install::{BrowserInstallState, phase_to_install_state};
use forge_ui::browser::{
    BrowserAction, BrowserPane, BrowserPortEvent, BrowserPortOperation, MoveCoalescer,
    RecordedBrowserCommand, control_buttons, device_letterbox, map_to_page, may_forward_input,
    steer_status, tab_segment_counts as count_segments,
};

#[derive(Default)]
struct RecordingBrowserPort {
    commands: std::sync::Arc<std::sync::Mutex<Vec<RecordedBrowserCommand>>>,
    next: u64,
}

impl RecordingBrowserPort {
    fn record(&mut self, command: RecordedBrowserCommand) {
        self.commands
            .lock()
            .unwrap_or_else(|err| panic!("recording lock: {err}"))
            .push(command);
    }

    fn id(&mut self) -> forge_ui::browser::BrowserCommandId {
        self.next += 1;
        forge_ui::browser::BrowserCommandId(self.next)
    }
}

impl forge_ui::browser::BrowserPort for RecordingBrowserPort {
    fn view(&mut self, project: forge_core::ProjectId) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::View { project });
        self.id()
    }

    fn control(&mut self, tab: TabId, cmd: ControlCmd) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::Control { tab, cmd });
        self.id()
    }

    fn input(&mut self, tab: TabId, input: BrowserInput) {
        self.record(RecordedBrowserCommand::Input { tab, input });
    }

    fn steer(
        &mut self,
        session: forge_core::SessionId,
        text: String,
    ) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::Steer { session, text });
        self.id()
    }

    fn open_user_tab(
        &mut self,
        project: forge_core::ProjectId,
        url: Option<forge_core::browser::HttpUrl>,
    ) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::OpenUserTab { project, url });
        self.id()
    }

    fn close_tab(&mut self, tab: TabId) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::CloseTab { tab });
        self.id()
    }

    fn navigate(
        &mut self,
        tab: TabId,
        url: forge_core::browser::HttpUrl,
    ) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::Navigate { tab, url });
        self.id()
    }

    fn set_device(
        &mut self,
        tab: TabId,
        preset: DevicePreset,
    ) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::SetDevice { tab, preset });
        self.id()
    }

    fn install_plan(&mut self, dest: std::path::PathBuf) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::InstallPlan { dest });
        self.id()
    }

    fn install(
        &mut self,
        dest: std::path::PathBuf,
        version: String,
        c_confirmed: bool,
    ) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::Install {
            dest,
            version,
            c_confirmed,
        });
        self.id()
    }

    fn subscribe(&mut self, tab: TabId, hint: ViewportHint) {
        self.record(RecordedBrowserCommand::Subscribe { tab, hint });
    }

    fn unsubscribe(&mut self, tab: TabId) {
        self.record(RecordedBrowserCommand::Unsubscribe { tab });
    }

    fn drain_events(&mut self, _budget: std::time::Duration) -> Vec<BrowserPortEvent> {
        Vec::new()
    }
}

fn image() -> ColorImage {
    ColorImage::filled([8, 8], Color32::TRANSPARENT)
}

#[test]
fn map_to_page_roundtrip_per_preset() {
    for preset in DevicePreset::ALL {
        let spec = preset.spec();
        let viewport = ViewportHint {
            width: spec.width,
            height: spec.height,
        };
        let rect = Rect::from_min_size(pos2(20.0, 10.0), vec2(400.0, 200.0));
        assert_eq!(
            map_to_page(rect, viewport, rect.left_top()),
            Some((0, 0)),
            "{preset:?} top-left"
        );
        assert_eq!(
            map_to_page(rect, viewport, rect.right_bottom()),
            Some((spec.width as i32, spec.height as i32)),
            "{preset:?} bottom-right"
        );
        let centre = map_to_page(rect, viewport, rect.center());
        assert_eq!(
            centre,
            Some((spec.width as i32 / 2, spec.height as i32 / 2)),
            "{preset:?} centre"
        );
        assert_eq!(map_to_page(rect, viewport, pos2(0.0, 0.0)), None);
    }
}

#[test]
fn device_letterbox_for_every_preset() {
    let area = Rect::from_min_size(Pos2::ZERO, vec2(1_000.0, 600.0));
    for preset in DevicePreset::ALL {
        let spec = preset.spec();
        let rect = device_letterbox(area, preset);
        assert!(area.contains_rect(rect), "{preset:?} stays inside");
        let expected = spec.width as f32 / spec.height as f32;
        let actual = rect.width() / rect.height();
        assert!(
            (actual - expected).abs() < 0.01,
            "{preset:?}: {actual} vs {expected}"
        );
        assert_eq!(rect.center(), area.center(), "{preset:?} is centred");
    }
}

#[test]
fn control_buttons_for_every_control() {
    let agent = control_buttons(Control::Agent);
    assert_eq!(agent.pause_resume, Some(("❚❚ Pause", ControlCmd::Pause)));
    assert_eq!(
        agent.takeover_handback,
        Some(("Take over", ControlCmd::TakeOver))
    );
    assert!(agent.stop);

    let paused = control_buttons(Control::Paused);
    assert_eq!(paused.pause_resume, Some(("▶ Resume", ControlCmd::Resume)));
    assert_eq!(
        paused.takeover_handback,
        Some(("Take over", ControlCmd::TakeOver))
    );

    let user = control_buttons(Control::User);
    assert_eq!(user.pause_resume, None);
    assert_eq!(
        user.takeover_handback,
        Some(("Hand back", ControlCmd::HandBack))
    );
    assert!(user.stop);

    let stopped = control_buttons(Control::Stopped);
    assert_eq!(stopped.pause_resume, None);
    assert_eq!(stopped.takeover_handback, None);
    assert!(!stopped.stop);
    assert!(stopped.restart);
}

#[test]
fn input_not_forwarded_unless_taken_over() {
    assert!(!may_forward_input(Control::Agent));
    assert!(!may_forward_input(Control::Paused));
    assert!(may_forward_input(Control::User));
    assert!(!may_forward_input(Control::Stopped));
}

#[test]
fn mouse_move_coalesced_to_latest() {
    let mut coalescer = MoveCoalescer::default();
    assert_eq!(
        coalescer.push(1, 1, 1_000),
        Some(BrowserInput::Move { x: 1, y: 1 })
    );
    assert_eq!(coalescer.push(2, 2, 1_005), None);
    assert_eq!(coalescer.push(9, 8, 1_010), None);
    assert_eq!(
        coalescer.push(10, 10, 1_016),
        Some(BrowserInput::Move { x: 10, y: 10 })
    );
    assert_eq!(
        coalescer.push(10, 10, 1_032),
        None,
        "an unchanged hover position is not a new mouse move"
    );
}

#[test]
fn steer_box_states() {
    assert_eq!(steer_status(None), "not read yet");
    let at = (17 * 3_600 + 2 * 60 + 3) * 1_000;
    assert_eq!(steer_status(Some(at)), "read 17:02:03");

    let mut pane = BrowserPane::new();
    pane.apply_events(vec![
        BrowserPortEvent::Steer {
            session: SessionId(1),
            read_at: Some(at),
        },
        BrowserPortEvent::Steer {
            session: SessionId(2),
            read_at: Some(at + 1_000),
        },
    ]);
    assert_eq!(pane.steer_reads.get(&SessionId(1)).copied(), Some(at));
    assert_eq!(
        pane.steer_reads.get(&SessionId(2)).copied(),
        Some(at + 1_000)
    );
    pane.apply_events(vec![BrowserPortEvent::Steer {
        session: SessionId(1),
        read_at: None,
    }]);
    assert_eq!(pane.steer_reads.get(&SessionId(1)), None);
    assert_eq!(
        pane.steer_reads.get(&SessionId(2)).copied(),
        Some(at + 1_000)
    );
}

#[test]
fn tab_segment_counts() {
    let pane = BrowserPane::sample();
    assert_eq!(count_segments(&pane.view), (2, 1));
}

#[test]
fn latest_frame_replaces_older_and_repaints_once() {
    let tab = TabId(7);
    let mut pane = BrowserPane::new();
    let repaint = pane.apply_events(vec![
        BrowserPortEvent::Frame {
            tab,
            seq: 1,
            image: image(),
        },
        BrowserPortEvent::Frame {
            tab,
            seq: 2,
            image: image(),
        },
    ]);
    assert!(repaint, "one dirty bit covers the whole two-frame batch");
    assert_eq!(pane.frames.get(tab).map(|frame| frame.seq), Some(2));

    let repaint = pane.apply_events(vec![BrowserPortEvent::Frame {
        tab,
        seq: 1,
        image: image(),
    }]);
    assert!(!repaint, "a stale frame neither replaces nor repaints");
    assert_eq!(pane.frames.get(tab).map(|frame| frame.seq), Some(2));
}

#[test]
fn phase_to_install_state_table() {
    use forge_core::browser::BrowserPhase;
    assert_eq!(
        phase_to_install_state(&BrowserPhase::NotInstalled),
        BrowserInstallState::NotInstalled
    );
    assert_eq!(
        phase_to_install_state(&BrowserPhase::Installing { pct: 42 }),
        BrowserInstallState::Installing { pct: 42 }
    );
    for phase in [
        BrowserPhase::Ready,
        BrowserPhase::Starting,
        BrowserPhase::Running { tabs: 2 },
    ] {
        assert_eq!(
            phase_to_install_state(&phase),
            BrowserInstallState::Installed
        );
    }
    assert_eq!(
        phase_to_install_state(&BrowserPhase::Crashed {
            message: "gone".to_owned()
        }),
        BrowserInstallState::Crashed {
            message: "gone".to_owned()
        }
    );
}

#[test]
fn install_command_outcomes_update_dialog() {
    use forge_core::ipc_browser::{BrowserAdminReply, BrowserServiceReply};
    use forge_ui::browser::BrowserCommandId;

    let mut pane = BrowserPane::new();
    pane.install_open = true;
    pane.install.installing = true;
    pane.apply_events(vec![BrowserPortEvent::Command {
        id: BrowserCommandId(1),
        operation: BrowserPortOperation::Install,
        result: Err("hash mismatch".to_owned()),
    }]);
    assert!(!pane.install.installing);
    assert_eq!(pane.install.error.as_deref(), Some("hash mismatch"));

    let dest = std::path::PathBuf::from("G:/Forge/.tools/chrome");
    pane.apply_events(vec![BrowserPortEvent::Command {
        id: BrowserCommandId(2),
        operation: BrowserPortOperation::InstallPlan,
        result: Ok(BrowserServiceReply::Admin {
            reply: BrowserAdminReply::Plan {
                version: "158.0.8127.107".to_owned(),
                url: "https://storage.googleapis.com/chrome-for-testing-public/158.0.8127.107/win64/chrome-win64.zip".to_owned(),
                size: 150 * 1024 * 1024,
                dest: dest.clone(),
                sha256: Some("abc".to_owned()),
            },
        }),
    }]);
    assert_eq!(pane.install.error, None);
    assert_eq!(
        pane.install.plan.as_ref().map(|plan| plan.version.as_str()),
        Some("158.0.8127.107")
    );

    pane.install.installing = true;
    pane.apply_events(vec![BrowserPortEvent::Command {
        id: BrowserCommandId(3),
        operation: BrowserPortOperation::Install,
        result: Ok(BrowserServiceReply::Admin {
            reply: BrowserAdminReply::Installed {
                version: "158.0.8127.107".to_owned(),
                binary: dest.join("chrome.exe"),
            },
        }),
    }]);
    assert!(!pane.install.installing);
    assert!(!pane.install_open);
}

#[test]
fn vanished_selected_tab_unsubscribes_stale_subscription() {
    use egui::{Context, RawInput};
    use forge_core::browser::{BrowserPhase, BrowserView};
    use forge_ui::browser::show_browser;
    use forge_ui::theme::Theme;

    let mut pane = BrowserPane::new();
    pane.apply_events(vec![BrowserPortEvent::View(BrowserView {
        installed_version: Some("158.0.8127.107".into()),
        phase: BrowserPhase::Running { tabs: 0 },
        tabs: Vec::new(),
        steps: Vec::new(),
    })]);
    pane.subscribed_tab = Some(TabId(9));
    let ctx = Context::default();
    let theme = Theme::forge_dark();
    let mut actions = Vec::new();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 600.0))),
        ..Default::default()
    };
    let mut full = ctx.run_ui(input, |ui| {
        actions = show_browser(ui, &theme, &mut pane).actions;
    });
    full.textures_delta.clear();
    assert!(
        actions.contains(&BrowserAction::Unsubscribe { tab: TabId(9) }),
        "the stale subscription must be withdrawn: {actions:?}"
    );
    assert_eq!(pane.subscribed_tab, None);
}

#[test]
fn input_queue_error_becomes_a_visible_banner() {
    use forge_ui::browser::BrowserCommandId;

    let mut pane = BrowserPane::new();
    pane.apply_events(vec![BrowserPortEvent::Command {
        id: BrowserCommandId(0),
        operation: BrowserPortOperation::Input,
        result: Err("browser input was not sent".into()),
    }]);
    assert_eq!(
        pane.blocked_notice.as_deref(),
        Some("browser input was not sent")
    );
}

#[test]
fn sample_browser_renders_canvas_copy_headlessly() {
    use egui::{Context, RawInput};
    use forge_ui::Shell;

    fn collect(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
        match shape {
            egui::epaint::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            egui::epaint::Shape::Vec(shapes) => {
                for shape in shapes {
                    collect(shape, out);
                }
            }
            _ => {}
        }
    }

    let ctx = Context::default();
    let mut shell = Shell::new_sample(&ctx);
    shell.open_sample_browser();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
        ..Default::default()
    };
    let mut full = ctx.run_ui(input, |ui| {
        shell.show(ui);
    });
    full.textures_delta.clear();
    let mut texts = Vec::new();
    for clipped in &full.shapes {
        collect(&clipped.shape, &mut texts);
    }
    for expected in [
        "Agent browser",
        "Agent tabs · 2",
        "My tabs · 1",
        "● LIVE",
        "Agent is driving",
        "❚❚ Pause",
        "Take over",
        "Stop",
        "Console",
        "Network",
        "Elements",
        "Recording",
        "WHAT THE AGENT IS DOING",
        "Saved sign-ins: none yet",
    ] {
        assert!(
            texts.iter().any(|text| text == expected),
            "missing {expected}"
        );
    }
}

#[test]
fn page_input_reaches_the_port_after_takeover() {
    use egui::{Context, Event, Pos2, RawInput, Rect, vec2};
    use forge_ui::Shell;

    let ctx = Context::default();
    let mut shell = Shell::new_sample(&ctx);
    shell.open_sample_browser();
    let tab = TabId(1);
    if let Some(pane) = shell.browser_pane_mut() {
        pane.view.tabs[0].control = Control::User;
        pane.selected = Some(tab);
    }
    let commands = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    shell.set_browser_port(Box::new(RecordingBrowserPort {
        commands: commands.clone(),
        next: 0,
    }));

    let pos = pos2(500.0, 450.0);
    let button = |pressed| Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let key = |pressed| Event::Key {
        key: egui::Key::A,
        physical_key: Some(egui::Key::A),
        pressed,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    let frames = [
        vec![Event::PointerMoved(pos)],
        Vec::new(),
        vec![button(true)],
        vec![button(false)],
        vec![key(true)],
        vec![key(false)],
    ];
    for (index, events) in frames.into_iter().enumerate() {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            time: Some(0.05 + index as f64 * 0.05),
            events,
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| {
            shell.show(ui);
        });
        full.textures_delta.clear();
    }

    let recorded = commands
        .lock()
        .unwrap_or_else(|err| panic!("recording lock: {err}"));
    for expected in ["move", "mouse down", "mouse up", "key down"] {
        let found = recorded.iter().any(|command| match command {
            RecordedBrowserCommand::Input {
                tab: recorded_tab,
                input,
            } if *recorded_tab == tab => matches!(
                (expected, input),
                ("move", BrowserInput::Move { .. })
                    | ("mouse down", BrowserInput::Down { .. })
                    | ("mouse up", BrowserInput::Up { .. })
                    | ("key down", BrowserInput::Key { down: true, .. })
            ),
            _ => false,
        });
        assert!(found, "missing {expected}, got {:?}", *recorded);
    }
    assert!(
        recorded.iter().any(|command| matches!(
            command,
            RecordedBrowserCommand::Input {
                tab: recorded_tab,
                input: BrowserInput::Key {
                    down: true,
                    key,
                    code,
                    ..
                },
            } if *recorded_tab == tab && key == "a" && code == "KeyA"
        )),
        "keyboard input uses DOM key and code names, got {:?}",
        *recorded
    );
}

fn collect_text_positions(shape: &egui::epaint::Shape, out: &mut Vec<(String, Pos2, egui::Vec2)>) {
    match shape {
        egui::epaint::Shape::Text(text) => {
            out.push((text.galley.text().to_owned(), text.pos, text.galley.size()))
        }
        egui::epaint::Shape::Vec(shapes) => {
            for shape in shapes {
                collect_text_positions(shape, out);
            }
        }
        _ => {}
    }
}

fn sample_browser_text_positions() -> Vec<(String, Pos2, egui::Vec2)> {
    use egui::{Context, RawInput};
    use forge_ui::Shell;

    let ctx = Context::default();
    let mut shell = Shell::new_sample(&ctx);
    shell.open_sample_browser();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
        ..Default::default()
    };
    let mut full = ctx.run_ui(input, |ui| {
        shell.show(ui);
    });
    full.textures_delta.clear();
    let mut texts = Vec::new();
    for clipped in &full.shapes {
        collect_text_positions(&clipped.shape, &mut texts);
    }
    texts
}

#[test]
fn devtools_lines_start_below_the_tab_row() {
    let texts = sample_browser_text_positions();
    let tab_bottom = ["Console", "Network", "Elements", "Recording"]
        .into_iter()
        .filter_map(|label| {
            texts
                .iter()
                .filter(|(text, _, _)| text == label)
                .map(|(_, pos, size)| pos.y + size.y)
                .max_by(f32::total_cmp)
        })
        .max_by(f32::total_cmp)
        .expect("devtools tab labels");
    let first_line = texts
        .iter()
        .find(|(text, _, _)| text == "GET /blog?page=2 → 200 · 182 ms")
        .expect("first console line");
    assert!(
        first_line.1.y >= tab_bottom,
        "first line {:?} overlaps tab row bottom {tab_bottom}",
        first_line
    );
}

#[test]
fn browser_title_bar_text_does_not_overlap_at_screenshot_width() {
    let texts = sample_browser_text_positions();
    let search = texts
        .iter()
        .find(|(text, _, _)| text == "Search files, run commands…")
        .expect("search text");
    let agents = texts.iter().find(|(text, _, _)| text == "3 agents running");
    if let Some(agents) = agents {
        assert!(
            search.1.x + search.2.x <= agents.1.x,
            "search text {:?} overlaps agents text {:?}",
            search,
            agents
        );
    }
}

#[test]
fn tab_strip_plus_stays_close_to_the_last_tab() {
    let texts = sample_browser_text_positions();
    let last_tab = texts
        .iter()
        .find(|(text, _, _)| text == "SEO bot · nedware.ro")
        .expect("last sample tab");
    let plus = texts
        .iter()
        .find(|(text, pos, _)| text == "+" && pos.y < 90.0)
        .expect("tab strip plus");
    let gap = plus.1.x - (last_tab.1.x + last_tab.2.x);
    assert!(
        gap < 32.0,
        "plus is {gap}px after the tab label; canvas geometry expects about 29px"
    );
}

#[test]
fn saved_sign_ins_fits_above_the_status_bar() {
    let texts = sample_browser_text_positions();
    let saved = texts
        .iter()
        .find(|(text, _, _)| text == "Saved sign-ins: none yet")
        .expect("saved sign-ins line");
    let bottom = saved.1.y + saved.2.y;
    assert!(
        bottom <= 876.0,
        "saved sign-ins bottom {bottom} reaches the 24 px status bar"
    );
}

/// The pane never waits forever. A failed view shows the reason with Retry, a silent
/// daemon times out into Retry, and with no project the pane says so.
#[test]
fn waiting_pane_fails_loudly_and_retries() {
    use forge_ui::browser::{VIEW_TIMEOUT_S, WaitingState, waiting_state};

    let mut pane = BrowserPane::new();
    pane.project_open = false;
    assert_eq!(waiting_state(&mut pane, 0.0), WaitingState::NoProject);

    pane.project_open = true;
    assert!(pane.take_view_needed());
    assert!(matches!(
        waiting_state(&mut pane, 1.0),
        WaitingState::Connecting { .. }
    ));
    assert_eq!(
        waiting_state(&mut pane, 1.0 + VIEW_TIMEOUT_S),
        WaitingState::TimedOut
    );

    pane.apply_events(vec![BrowserPortEvent::Command {
        id: forge_ui::browser::BrowserCommandId(1),
        operation: BrowserPortOperation::View,
        result: Err("request timed out".into()),
    }]);
    assert_eq!(
        waiting_state(&mut pane, 20.0),
        WaitingState::Failed("request timed out".into())
    );
    assert!(!pane.take_view_needed(), "no new request until Retry");
    pane.refresh_view();
    assert!(pane.take_view_needed(), "Retry asks again");
    assert!(matches!(
        waiting_state(&mut pane, 30.0),
        WaitingState::Connecting { .. }
    ));
}

/// `+` shows the tab it opened, and a failure says why instead of doing nothing.
#[test]
fn plus_selects_the_new_tab_or_explains_the_failure() {
    use forge_core::ipc_browser::BrowserServiceReply;
    use forge_ui::browser::BrowserTabSegment;

    let mut pane = BrowserPane::new();
    pane.apply_events(vec![BrowserPortEvent::Command {
        id: forge_ui::browser::BrowserCommandId(1),
        operation: BrowserPortOperation::OpenUserTab,
        result: Err("browser backend: CDP error".into()),
    }]);
    assert_eq!(
        pane.blocked_notice.as_deref(),
        Some("Couldn't open a tab: browser backend: CDP error")
    );

    pane.apply_events(vec![BrowserPortEvent::Command {
        id: forge_ui::browser::BrowserCommandId(2),
        operation: BrowserPortOperation::OpenUserTab,
        result: Ok(BrowserServiceReply::Tab { tab: TabId(7) }),
    }]);
    assert_eq!(pane.segment, BrowserTabSegment::User);
    assert_eq!(pane.selected, Some(TabId(7)));
    assert_eq!(pane.blocked_notice, None);
}
