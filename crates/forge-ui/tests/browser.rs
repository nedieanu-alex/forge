//! Focused tests for the M7 browser view's pure state tables and latest-wins input paths.

use egui::{Color32, ColorImage, Pos2, Rect, pos2, vec2};
use forge_core::SessionId;
use forge_core::browser::{Control, ControlCmd, DevicePreset, TabId};
use forge_core::ipc_browser::{HistoryStep, ViewportHint};
use forge_ui::browser::{
    BrowserAction, BrowserPane, BrowserPortEvent, BrowserPortOperation, RecordedBrowserCommand,
    control_buttons, steer_status, tab_segment_counts as count_segments,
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

    fn history(&mut self, tab: TabId, step: HistoryStep) -> forge_ui::browser::BrowserCommandId {
        self.record(RecordedBrowserCommand::History { tab, step });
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
fn vanished_selected_tab_unsubscribes_stale_subscription() {
    use egui::{Context, RawInput};
    use forge_core::browser::{BrowserPhase, BrowserView};
    use forge_ui::browser::show_browser;
    use forge_ui::theme::Theme;

    let mut pane = BrowserPane::new();
    pane.apply_events(vec![BrowserPortEvent::View(BrowserView {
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
    let close = texts
        .iter()
        .filter(|(text, pos, _)| text == "×" && pos.x > last_tab.1.x && pos.x < plus.1.x)
        .min_by(|a, b| a.1.x.total_cmp(&b.1.x))
        .expect("the last tab's close control");
    let gap = plus.1.x - (close.1.x + close.2.x);
    assert!(
        gap < 32.0,
        "plus is {gap}px after the last tab's ×; canvas geometry expects about 29px"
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

#[test]
fn plus_shows_its_tab_row_at_once_and_lands_on_the_new_tab() {
    use egui::{Context, Event, PointerButton, RawInput};
    use forge_core::browser::{BrowserPhase, BrowserTabView, BrowserView, TabOwner};
    use forge_core::ipc_browser::BrowserServiceReply;
    use forge_ui::browser::{BrowserTabSegment, show_browser};
    use forge_ui::theme::Theme;

    let ctx = Context::default();
    let theme = Theme::forge_dark();
    let mut pane = BrowserPane::new();
    let frame = |pane: &mut BrowserPane, events: Vec<Event>| {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
            events,
            ..Default::default()
        };
        let mut actions = Vec::new();
        let mut full = ctx.run_ui(input, |ui| {
            actions = show_browser(ui, &theme, pane).actions;
        });
        full.textures_delta.clear();
        let mut texts = Vec::new();
        for clipped in &full.shapes {
            collect_text_positions(&clipped.shape, &mut texts);
        }
        (actions, texts)
    };
    let user_tab = |id: u64, url: &str, title: &str| BrowserTabView {
        id: TabId(id),
        owner: TabOwner::User,
        url: url.into(),
        title: title.into(),
        control: Control::User,
        device: DevicePreset::Desktop,
    };
    let docs = user_tab(5, "https://docs.example/", "Docs");
    pane.apply_events(vec![BrowserPortEvent::View(BrowserView {
        phase: BrowserPhase::Running { tabs: 1 },
        tabs: vec![docs.clone()],
        steps: Vec::new(),
    })]);
    pane.segment = BrowserTabSegment::User;
    let (_, texts) = frame(&mut pane, Vec::new());
    let (_, plus_pos, plus_size) = texts
        .iter()
        .find(|(text, pos, _)| text == "+" && pos.y < 60.0)
        .expect("tab strip plus");
    let at = *plus_pos + *plus_size / 2.0;
    let press = |pressed| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let (actions, _) = frame(
        &mut pane,
        vec![Event::PointerMoved(at), press(true), press(false)],
    );
    assert!(actions.contains(&BrowserAction::OpenUserTab), "{actions:?}");

    let (_, texts) = frame(&mut pane, Vec::new());
    assert!(
        texts
            .iter()
            .any(|(text, pos, _)| text == "New tab" && pos.y < 60.0),
        "the strip shows the new tab before the daemon answers"
    );
    assert_eq!(
        pane.native_page.map(|page| page.tab),
        None,
        "the old tab's page does not come back while the new one opens"
    );

    pane.apply_events(vec![BrowserPortEvent::Command {
        id: forge_ui::browser::BrowserCommandId(1),
        operation: BrowserPortOperation::OpenUserTab,
        result: Ok(BrowserServiceReply::Tab { tab: TabId(7) }),
    }]);
    let (_, texts) = frame(&mut pane, Vec::new());
    assert_eq!(
        pane.selected,
        Some(TabId(7)),
        "a frame before the view lists the tab keeps it selected"
    );
    assert!(
        texts
            .iter()
            .any(|(text, pos, _)| text == "New tab" && pos.y < 60.0)
    );

    pane.apply_events(vec![BrowserPortEvent::View(BrowserView {
        phase: BrowserPhase::Running { tabs: 2 },
        tabs: vec![docs, user_tab(7, "about:blank#forge-tab-7", "")],
        steps: Vec::new(),
    })]);
    frame(&mut pane, Vec::new());
    assert!(!pane.new_tab_pending());
    assert_eq!(pane.native_page.map(|page| page.tab), Some(TabId(7)));
}

#[test]
fn native_view_places_the_selected_tab_and_hides_it_for_problems() {
    use egui::{Context, RawInput};
    use forge_core::browser::{BrowserPhase, BrowserTabView, BrowserView, TabOwner};
    use forge_ui::browser::show_browser;
    use forge_ui::theme::Theme;

    let ctx = Context::default();
    let theme = Theme::forge_dark();
    let mut pane = BrowserPane::new();
    let frame = |pane: &mut BrowserPane, pointer: Option<Pos2>| {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
            ..Default::default()
        };
        if let Some(pos) = pointer {
            input.events.push(egui::Event::PointerMoved(pos));
        }
        let mut actions = Vec::new();
        let mut full = ctx.run_ui(input, |ui| {
            actions = show_browser(ui, &theme, pane).actions;
        });
        full.textures_delta.clear();
        actions
    };
    frame(&mut pane, None);
    assert_eq!(pane.native_page, None, "no tab, no web view");

    let tab = |id: u64, owner: TabOwner| BrowserTabView {
        id: TabId(id),
        owner,
        url: "https://example.com".into(),
        title: "Example".into(),
        control: Control::Agent,
        device: DevicePreset::Desktop,
    };
    pane.apply_events(vec![BrowserPortEvent::View(BrowserView {
        phase: BrowserPhase::Running { tabs: 2 },
        tabs: vec![
            tab(
                4,
                TabOwner::Agent {
                    session: SessionId(1),
                },
            ),
            tab(5, TabOwner::User),
        ],
        steps: Vec::new(),
    })]);
    let actions = frame(&mut pane, None);
    let page = pane
        .native_page
        .expect("the selected tab gets the page rect");
    assert_eq!(page.tab, TabId(4));
    assert!(
        page.rect.width() > 100.0 && page.rect.height() > 100.0,
        "{page:?}"
    );
    assert!(
        page.rect.max.x <= 1200.0 && page.rect.max.y <= 800.0,
        "{page:?}"
    );
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, BrowserAction::Subscribe { tab: TabId(4), .. })),
        "the selected tab is followed for its address and console: {actions:?}"
    );

    let actions = frame(&mut pane, Some(pos2(5.0, 5.0)));
    assert!(
        !actions
            .iter()
            .any(|action| matches!(action, BrowserAction::Subscribe { .. })),
        "an unchanged selection subscribes once: {actions:?}"
    );
    assert!(
        actions.contains(&BrowserAction::Still { tab: TabId(4) }),
        "moving in Forge outside the page asks for a still frame: {actions:?}"
    );

    pane.native_covered = true;
    let actions = frame(&mut pane, Some(pos2(9.0, 9.0)));
    assert!(pane.native_page.is_some(), "a covered page keeps its place");
    assert!(!actions.contains(&BrowserAction::Still { tab: TabId(4) }));

    pane.native_covered = false;
    pane.native_problem = Some("WebView2 is missing".into());
    frame(&mut pane, None);
    assert_eq!(
        pane.native_page, None,
        "a missing WebView2 shows words, not a view"
    );

    pane.native_problem = None;
    pane.project_open = false;
    frame(&mut pane, None);
    assert_eq!(pane.native_page, None, "no project, no web view");
}

fn render_pane(
    pane: &mut BrowserPane,
    size: egui::Vec2,
) -> (Vec<BrowserAction>, Vec<(String, Pos2, egui::Vec2)>) {
    use egui::{Context, RawInput};
    use forge_ui::browser::show_browser;
    use forge_ui::theme::Theme;

    let ctx = Context::default();
    let theme = Theme::forge_dark();
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        ..Default::default()
    };
    let mut actions = Vec::new();
    let mut full = ctx.run_ui(input, |ui| {
        actions = show_browser(ui, &theme, pane).actions;
    });
    full.textures_delta.clear();
    let mut texts = Vec::new();
    for clipped in &full.shapes {
        collect_text_positions(&clipped.shape, &mut texts);
    }
    (actions, texts)
}

fn view_tab(
    id: u64,
    owner: forge_core::browser::TabOwner,
    url: &str,
    title: &str,
    control: Control,
) -> forge_core::browser::BrowserTabView {
    forge_core::browser::BrowserTabView {
        id: TabId(id),
        owner,
        url: url.into(),
        title: title.into(),
        control,
        device: DevicePreset::Desktop,
    }
}

fn pane_with(
    tabs: Vec<forge_core::browser::BrowserTabView>,
    steps: Vec<forge_core::browser::BrowserStep>,
) -> BrowserPane {
    use forge_core::browser::{BrowserPhase, BrowserView};

    let mut pane = BrowserPane::new();
    pane.project_open = true;
    pane.apply_events(vec![BrowserPortEvent::View(BrowserView {
        phase: BrowserPhase::Running {
            tabs: tabs.len() as u32,
        },
        tabs,
        steps,
    })]);
    pane
}

#[test]
fn the_users_own_steps_are_labelled_you_not_the_agents() {
    use forge_core::browser::{BrowserStep, StepOutcome, TabOwner};
    use forge_ui::browser::{StepAuthor, step_author};

    let agent_step = BrowserStep {
        seq: 1,
        at_ms: 1_000,
        session: SessionId(1),
        tab: TabId(4),
        tool: "browser_click".into(),
        what: "Clicked Sign in".into(),
        outcome: StepOutcome::Ok,
    };
    let user_step = BrowserStep {
        seq: 2,
        at_ms: 2_000,
        session: SessionId(0),
        tab: TabId(5),
        tool: "browser_navigate".into(),
        what: "Navigate to https://mine.example".into(),
        outcome: StepOutcome::User,
    };
    assert_eq!(step_author(&agent_step), StepAuthor::Agent);
    assert_eq!(step_author(&user_step), StepAuthor::You);
    let mut pane = pane_with(
        vec![
            view_tab(
                4,
                TabOwner::Agent {
                    session: SessionId(1),
                },
                "https://example.com/login",
                "Login",
                Control::Agent,
            ),
            view_tab(
                5,
                TabOwner::User,
                "https://mine.example",
                "Mine",
                Control::User,
            ),
        ],
        vec![agent_step, user_step],
    );
    let (_, texts) = render_pane(&mut pane, vec2(1200.0, 800.0));
    let has = |wanted: &str| texts.iter().any(|(text, _, _)| text == wanted);
    assert!(has("WHAT THE AGENT IS DOING"));
    assert!(has("You"), "the user's step carries a You label");
    assert!(has("Navigate to https://mine.example"));
    assert!(
        !has("browser_navigate Navigate to https://mine.example"),
        "the user's step is never listed as an agent tool call"
    );
    assert!(has("browser_click Clicked Sign in"));
    assert!(
        has("Clicked Sign in"),
        "the heading's current line is the agent's latest step, not the user's"
    );
}

#[test]
fn a_typed_address_without_a_scheme_still_opens() {
    use forge_ui::browser::typed_address;

    let opened = |text: &str| typed_address(text).map(|url| url.as_str().to_owned());
    assert_eq!(
        opened("example.com").as_deref(),
        Some("https://example.com")
    );
    assert_eq!(
        opened("  localhost:3000/a ").as_deref(),
        Some("http://localhost:3000/a")
    );
    assert_eq!(
        opened("127.0.0.1:8080").as_deref(),
        Some("http://127.0.0.1:8080")
    );
    assert_eq!(
        opened("http://example.com").as_deref(),
        Some("http://example.com")
    );
    assert_eq!(opened("file:///C:/secret.txt"), None);
    assert_eq!(opened("two words"), None);
    assert_eq!(opened(""), None);
}

#[test]
fn the_address_bar_shows_the_page_url_and_hides_the_tab_marker() {
    use forge_core::browser::TabOwner;
    use forge_ui::browser::{BrowserTabSegment, display_url, tab_label};

    assert_eq!(display_url("about:blank#forge-tab-3"), "");
    assert_eq!(
        display_url("https://example.com/a"),
        "https://example.com/a"
    );
    assert_eq!(tab_label("", "about:blank#forge-tab-3"), "New tab");
    assert_eq!(
        tab_label("about:blank#forge-tab-3", "about:blank#forge-tab-3"),
        "New tab"
    );
    assert_eq!(tab_label("", "https://a.example"), "https://a.example");
    assert_eq!(tab_label("Docs", "https://a.example"), "Docs");

    let mut pane = pane_with(
        vec![view_tab(
            3,
            TabOwner::User,
            "about:blank#forge-tab-3",
            "",
            Control::User,
        )],
        Vec::new(),
    );
    pane.segment = BrowserTabSegment::User;
    let (_, texts) = render_pane(&mut pane, vec2(1200.0, 800.0));
    assert!(
        !texts.iter().any(|(text, _, _)| text.contains("forge-tab")),
        "the marker URL never shows: {texts:?}"
    );
    assert!(texts.iter().any(|(text, _, _)| text == "Type an address"));
    assert!(texts.iter().any(|(text, _, _)| text == "New tab"));

    pane.apply_events(vec![BrowserPortEvent::Page {
        tab: TabId(3),
        url: "https://docs.example/start".into(),
        title: "Start".into(),
        can_back: true,
    }]);
    let (_, texts) = render_pane(&mut pane, vec2(1200.0, 800.0));
    assert!(
        texts
            .iter()
            .any(|(text, _, _)| text == "https://docs.example/start"),
        "a page the user reached natively shows its real URL: {texts:?}"
    );
}

#[test]
fn back_forward_and_reload_drive_the_users_tab() {
    use egui::{Context, Event, RawInput};
    use forge_ui::Shell;
    use forge_ui::browser::BrowserTabSegment;
    use forge_ui::theme::Theme;

    let theme = Theme::forge_dark();
    let ctx = Context::default();
    let mut shell = Shell::new_sample(&ctx);
    shell.open_sample_browser();
    let user_tab = shell
        .browser_pane_mut()
        .and_then(|pane| {
            pane.segment = BrowserTabSegment::User;
            pane.view
                .tabs
                .iter()
                .find(|tab| tab.control == Control::User)
                .map(|tab| tab.id)
        })
        .expect("sample user tab");
    if let Some(pane) = shell.browser_pane_mut() {
        pane.selected = Some(user_tab);
    }
    let commands = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    shell.set_browser_port(Box::new(RecordingBrowserPort {
        commands: commands.clone(),
        next: 0,
    }));
    let mut time = 0.0;
    let mut run = |shell: &mut Shell, events: Vec<Event>| {
        time += 0.05;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            time: Some(time),
            events,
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
    };
    let texts = run(&mut shell, Vec::new());
    let address = texts
        .iter()
        .find(|(text, _, _)| text == "https://example.com")
        .cloned()
        .expect("the user tab's address");
    let y = address.1.y + address.2.y / 2.0;
    let stride = theme.sizes.icon_button + ctx.global_style().spacing.item_spacing.x;
    let first_x = address.1.x - theme.space.s12 - theme.space.s8 - stride * 3.0
        + theme.sizes.icon_button / 2.0;
    for index in 0..3 {
        let pos = pos2(first_x + stride * index as f32, y);
        let button = |pressed| Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(&mut shell, vec![Event::PointerMoved(pos)]);
        run(&mut shell, vec![button(true)]);
        run(&mut shell, vec![button(false)]);
    }

    let recorded = commands
        .lock()
        .unwrap_or_else(|err| panic!("recording lock: {err}"));
    let steps = recorded
        .iter()
        .filter_map(|command| match command {
            RecordedBrowserCommand::History { tab, step } if *tab == user_tab => Some(*step),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        steps,
        vec![HistoryStep::Back, HistoryStep::Forward, HistoryStep::Reload],
        "{:?}",
        *recorded
    );
}

#[test]
fn the_agent_banner_sits_above_the_page_and_shrinks_it() {
    use forge_core::browser::TabOwner;
    use forge_ui::browser::BrowserTabSegment;

    let mut pane = pane_with(
        vec![
            view_tab(
                4,
                TabOwner::Agent {
                    session: SessionId(1),
                },
                "https://example.com",
                "Example",
                Control::Agent,
            ),
            view_tab(
                5,
                TabOwner::User,
                "https://mine.example",
                "Mine",
                Control::User,
            ),
        ],
        Vec::new(),
    );
    let (_, texts) = render_pane(&mut pane, vec2(1200.0, 800.0));
    let agent_page = pane.native_page.expect("agent tab page").rect;
    for label in ["Take over", "Stop", "❚❚ Pause", "Agent is driving"] {
        let (_, pos, size) = texts
            .iter()
            .find(|(text, _, _)| text == label)
            .unwrap_or_else(|| panic!("missing {label}: {texts:?}"));
        assert!(
            pos.y + size.y <= agent_page.top(),
            "{label} must sit above the native page, not on it"
        );
    }

    pane.segment = BrowserTabSegment::User;
    let (_, texts) = render_pane(&mut pane, vec2(1200.0, 800.0));
    let user_page = pane.native_page.expect("user tab page").rect;
    assert!(!texts.iter().any(|(text, _, _)| text == "Take over"));
    assert!(
        user_page.top() < agent_page.top(),
        "without a banner the page starts higher: {user_page:?} vs {agent_page:?}"
    );
}

#[test]
fn my_tabs_segment_switches_on_click() {
    use egui::{Context, Event, PointerButton, RawInput};
    use forge_ui::browser::BrowserTabSegment;
    use forge_ui::ide::LayoutMode;
    use forge_ui::ide::dev::DevButtonState;
    use forge_ui::shell::AppKind;
    use forge_ui::theme::Theme;
    use forge_ui::{TitleBarInput, title_bar};

    let ctx = Context::default();
    let theme = Theme::forge_dark();
    let mut app = AppKind::Code;
    let (mut left, mut bottom, mut right) = (true, true, true);
    let mut mode = LayoutMode::default();
    let mut segment = BrowserTabSegment::Agent;
    let mut target = None;
    for step in 0..4 {
        let mut input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1456.0, 819.0))),
            ..Default::default()
        };
        if let Some(pos) = target {
            input.events.push(Event::PointerMoved(pos));
            if step == 2 {
                input.events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                });
            }
            if step == 3 {
                input.events.push(Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                });
            }
        }
        let mut full = ctx.run_ui(input, |ui| {
            let mut bar = TitleBarInput {
                app: &mut app,
                project_name: Some("Forge"),
                recent_projects: &[],
                branch: Some("main"),
                agents_running: 0,
                left_visible: &mut left,
                bottom_visible: &mut bottom,
                right_visible: &mut right,
                mode: &mut mode,
                dev_state: DevButtonState::Idle,
                browser_open: true,
                browser_counts: (1, 0),
                browser_segment: &mut segment,
            };
            let out = title_bar(ui, &theme, &mut bar);
            target = Some(out.browser_segment_rects[1].center());
        });
        full.textures_delta.clear();
    }
    assert_eq!(segment, BrowserTabSegment::User);
}

#[test]
fn a_person_can_close_the_agents_tab_in_every_control_state() {
    use egui::{Context, Event, PointerButton, RawInput};
    use forge_core::browser::TabOwner;
    use forge_ui::browser::show_browser;
    use forge_ui::theme::Theme;

    for control in [
        Control::Agent,
        Control::Paused,
        Control::User,
        Control::Stopped,
    ] {
        let mut pane = pane_with(
            vec![view_tab(
                4,
                TabOwner::Agent {
                    session: SessionId(1),
                },
                "https://example.com",
                "Example",
                control,
            )],
            Vec::new(),
        );
        let ctx = Context::default();
        let theme = Theme::forge_dark();
        let mut time = 0.0;
        let mut frame = |pane: &mut BrowserPane, events: Vec<Event>| {
            time += 0.05;
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1200.0, 800.0))),
                time: Some(time),
                events,
                ..Default::default()
            };
            let mut actions = Vec::new();
            let mut full = ctx.run_ui(input, |ui| {
                actions = show_browser(ui, &theme, pane).actions;
            });
            full.textures_delta.clear();
            let mut texts = Vec::new();
            for clipped in &full.shapes {
                collect_text_positions(&clipped.shape, &mut texts);
            }
            (actions, texts)
        };
        let (_, texts) = frame(&mut pane, Vec::new());
        let (_, pos, size) = texts
            .iter()
            .find(|(text, _, _)| text == "×")
            .cloned()
            .unwrap_or_else(|| panic!("{control:?}: the agent's tab has no close control"));
        let at = pos + size / 2.0;
        let press = |pressed| Event::PointerButton {
            pos: at,
            button: PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let mut actions = Vec::new();
        for events in [
            vec![Event::PointerMoved(at)],
            vec![press(true)],
            vec![press(false)],
        ] {
            actions.extend(frame(&mut pane, events).0);
        }
        assert!(
            actions.iter().any(
                |action| matches!(action, BrowserAction::CloseTab { tab } if *tab == TabId(4))
            ),
            "{control:?}: clicking × closes the agent's tab: {actions:?}"
        );
    }
}
