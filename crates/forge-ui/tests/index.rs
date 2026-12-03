//! Focused tests for the M6 code-index chip, install dialog and transcript classification.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::PathBuf;
use std::time::Duration;

use forge_core::index::{IndexCall, IndexKind, IndexPhase, IndexView};
use forge_core::{Event, EventSeq, ProjectId, Topic};
use forge_ui::agent::port::{AgentPort, FakePort, PortEvent};
use forge_ui::agent::state::AgentState;
use forge_ui::index_chip::{ChipState, chip_state, every_chip_state};
use forge_ui::index_install::{InstallDialog, install_ready};
use forge_ui::transcript::tool_kind::ToolKind;

fn phase_event(seq: u64, project: ProjectId, phase: &IndexPhase) -> Event {
    Event {
        seq: EventSeq(seq),
        at_ms: 1_760_000_000_000,
        topic: Topic::project(project),
        kind: "index.phase".to_owned(),
        payload: serde_json::json!({ "project": project, "phase": phase }),
    }
}

fn drain(port: &mut FakePort, state: &mut AgentState) {
    for event in port.drain_events(Duration::from_millis(1)) {
        state.apply(&event);
    }
}

#[test]
fn index_chip_reflects_phase_events() {
    let project = ProjectId(1);
    let mut state = AgentState::default();
    let project_id = Some(project);

    // Baseline from a status reply: installed backend, no project phases yet.
    let view = IndexView {
        backend: IndexKind::CodeGraph,
        version: Some("1.6.7".to_owned()),
        auto: true,
        projects: vec![],
    };
    let mut port = FakePort::new().with_index_view(view);
    port.index_call(IndexCall::Status);
    drain(&mut port, &mut state);
    assert_eq!(state.index.backend, IndexKind::CodeGraph);

    for (seq, phase, expected) in [
        (1_u64, IndexPhase::Queued, ChipState::Indexing { pct: None }),
        (
            2,
            IndexPhase::Building { pct: Some(41) },
            ChipState::Indexing { pct: Some(41) },
        ),
        (
            3,
            IndexPhase::Ready {
                files: 100,
                symbols: 900,
                synced_ms: 1,
            },
            ChipState::Synced { auto: true },
        ),
        (4, IndexPhase::Syncing { files: 100 }, ChipState::Syncing),
        (5, IndexPhase::Stale { since_ms: 1 }, ChipState::Stale),
        (
            6,
            IndexPhase::Failed {
                message: "boom".to_owned(),
            },
            ChipState::Failed,
        ),
    ] {
        state.apply(&PortEvent::Daemon(phase_event(seq, project, &phase)));
        assert_eq!(
            chip_state(&state.index, project_id),
            expected,
            "phase {phase:?}"
        );
    }

    // The label text matches the canvas copy row for every state.
    let labels: Vec<String> = every_chip_state().iter().map(|s| s.label()).collect();
    for expected in [
        "Index off · Install",
        "Index off",
        "Installing 34%",
        "Indexing 41%",
        "Index syncing",
        "Index synced · auto",
        "Index synced",
        "Index stale",
        "Index failed",
    ] {
        assert!(labels.iter().any(|label| label == expected), "{expected}");
    }

    // An in-flight install wins over every phase.
    state.index.installing = true;
    assert_eq!(
        chip_state(&state.index, project_id),
        ChipState::Installing { pct: None }
    );
}

#[test]
fn install_dialog_requires_folder_and_confirms_c_drive() {
    let mut dialog = InstallDialog::default();
    assert!(
        !install_ready(&dialog),
        "install stays disabled without a chosen folder"
    );

    let safe = if cfg!(windows) {
        PathBuf::from("G:\\Forge\\tools")
    } else {
        PathBuf::from("/forge/tools")
    };
    dialog.dest = Some(safe.clone());
    assert!(
        !install_ready(&dialog),
        "install stays disabled until the plan for the folder arrives"
    );
    dialog.plan = Some(forge_core::index::InstallPlan {
        version: "1.6.7".to_owned(),
        url: "https://example".to_owned(),
        size: 1,
        dest: safe,
        sha256: "0".repeat(64),
    });
    assert!(
        install_ready(&dialog),
        "a non-system-drive folder with a plan needs no further confirm"
    );

    let system = if cfg!(windows) {
        PathBuf::from("C:\\tools")
    } else {
        // `is_on_system_drive` reads SystemDrive, which is unset off Windows; the
        // confirm path is exercised by the unit rule directly there.
        PathBuf::from("/")
    };
    dialog.dest = Some(system.clone());
    dialog.plan = Some(forge_core::index::InstallPlan {
        version: "1.6.7".to_owned(),
        url: "https://example".to_owned(),
        size: 1,
        dest: system.clone(),
        sha256: "0".repeat(64),
    });
    dialog.c_confirmed = false;
    if forge_ui::index_install::dest_needs_c_confirm(&system) {
        assert!(
            !install_ready(&dialog),
            "a system-drive folder needs the explicit confirm box"
        );
        dialog.c_confirmed = true;
        assert!(
            install_ready(&dialog),
            "the confirm box unlocks a system-drive install"
        );
    }

    dialog.installing = true;
    assert!(
        !install_ready(&dialog),
        "nothing is clickable while an install runs"
    );
}

#[test]
fn explore_tool_call_counts_as_index_query() {
    for name in [
        "mcp__forge__codegraph_explore",
        "codegraph_explore",
        "mcp__forge__codegraph_explore_tool_call",
    ] {
        assert_eq!(
            ToolKind::from_tool_name(name),
            ToolKind::IndexQuery,
            "{name}"
        );
        assert_eq!(ToolKind::IndexQuery.noun(), "index query");
    }
    assert_eq!(ToolKind::from_tool_name("Read"), ToolKind::FileRead);
}
