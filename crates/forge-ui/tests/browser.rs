//! Focused tests for the M7 browser view's pure state tables and latest-wins input paths.

use egui::{Color32, ColorImage, Pos2, Rect, pos2, vec2};
use forge_core::SessionId;
use forge_core::browser::{BrowserInput, Control, ControlCmd, DevicePreset, TabId};
use forge_core::ipc_browser::ViewportHint;
use forge_ui::browser::install::{BrowserInstallState, phase_to_install_state};
use forge_ui::browser::{
    BrowserPane, BrowserPortEvent, MoveCoalescer, control_buttons, device_letterbox, map_to_page,
    may_forward_input, steer_status, tab_segment_counts as count_segments,
};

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
