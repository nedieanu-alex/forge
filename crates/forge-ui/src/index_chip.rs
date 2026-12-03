//! The status-bar code-index chip: phase-driven label and colour, plus its popup with
//! Sync now / Re-index / Auto-index / Install CodeGraph…. Built in the canvas's style for
//! states the canvas does not draw (M6 plan §6).

use egui::{Color32, Frame, Margin, RichText, Stroke, Ui, vec2};

use forge_core::index::IndexPhase;
use forge_core::{ProjectId, now_ms};

use crate::agent::state::IndexState;
use crate::theme::{Theme, font_medium, font_regular};

/// What the chip shows; one per row of the M6 plan's state list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChipState {
    /// No backend installed: muted, offers the install entry point.
    OffInstall,
    /// Backend installed but automatic indexing is off.
    Off,
    /// An install is in flight. `pct` is reserved for a future progress wire; the daemon
    /// currently reports none, so the chip always shows the indeterminate label.
    Installing {
        /// Percent complete when a future daemon wire reports one.
        pct: Option<u8>,
    },
    /// A build is queued or running.
    Indexing {
        /// Percent complete when the backend reports one.
        pct: Option<u8>,
    },
    /// An incremental sync is running.
    Syncing,
    /// The index is ready. `auto` appends the "· auto" suffix of the canvas copy.
    Synced {
        /// Whether automatic indexing is enabled.
        auto: bool,
    },
    /// Files changed since the last successful sync.
    Stale,
    /// The last build or sync failed.
    Failed,
}

/// Derive the chip state from the folded index state and the open project.
pub fn chip_state(index: &IndexState, project: Option<ProjectId>) -> ChipState {
    if index.installing {
        return ChipState::Installing { pct: None };
    }
    match index.phase(project) {
        IndexPhase::NotInstalled => ChipState::OffInstall,
        IndexPhase::Off => ChipState::Off,
        IndexPhase::Queued => ChipState::Indexing { pct: None },
        IndexPhase::Building { pct } => ChipState::Indexing { pct },
        IndexPhase::Ready { .. } => ChipState::Synced { auto: index.auto },
        IndexPhase::Syncing { .. } => ChipState::Syncing,
        IndexPhase::Stale { .. } => ChipState::Stale,
        IndexPhase::Failed { .. } => ChipState::Failed,
    }
}

impl ChipState {
    /// The chip label in the canvas copy's shape.
    pub fn label(&self) -> String {
        match self {
            ChipState::OffInstall => "Index off · Install".to_owned(),
            ChipState::Off => "Index off".to_owned(),
            ChipState::Installing { pct } => match pct {
                Some(pct) => format!("Installing {pct}%"),
                None => "Installing…".to_owned(),
            },
            ChipState::Indexing { pct } => match pct {
                Some(pct) => format!("Indexing {pct}%"),
                None => "Indexing…".to_owned(),
            },
            ChipState::Syncing => "Index syncing".to_owned(),
            ChipState::Synced { auto } => {
                if *auto {
                    "Index synced · auto".to_owned()
                } else {
                    "Index synced".to_owned()
                }
            }
            ChipState::Stale => "Index stale".to_owned(),
            ChipState::Failed => "Index failed".to_owned(),
        }
    }

    /// Dot and label colour per state: muted off, warn while working or stale, ok when
    /// synced, error when failed.
    pub fn colour(&self, theme: &Theme) -> Color32 {
        let c = theme.colors;
        match self {
            ChipState::OffInstall | ChipState::Off => c.text_muted,
            ChipState::Installing { .. } | ChipState::Indexing { .. } | ChipState::Syncing => {
                c.warn
            }
            ChipState::Synced { .. } => c.ok,
            ChipState::Stale => c.warn,
            ChipState::Failed => c.error,
        }
    }
}

/// One action the chip popup asks the shell to run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum IndexAction {
    /// Open the install dialog.
    OpenInstall,
    /// Incremental sync of the open project.
    SyncNow,
    /// Full rebuild of the open project.
    Reindex,
    /// Turn automatic indexing on or off.
    SetAuto(bool),
}

/// One status line for the popup: counts and last-sync time when ready, else the phase copy.
pub fn popup_status_line(index: &IndexState, project: Option<ProjectId>) -> String {
    match index.phase(project) {
        IndexPhase::Ready {
            files,
            symbols,
            synced_ms,
        } => {
            let elapsed = (now_ms() as i64 - synced_ms).max(0) as u64 / 60_000;
            let ago = if elapsed < 1 {
                "just now".to_owned()
            } else if elapsed < 60 {
                format!("{elapsed}m ago")
            } else {
                format!("{}h ago", elapsed / 60)
            };
            format!("{files} files · {symbols} symbols · synced {ago}")
        }
        IndexPhase::NotInstalled => "CodeGraph is not installed.".to_owned(),
        IndexPhase::Off => "Automatic indexing is off.".to_owned(),
        IndexPhase::Queued => "Indexing starts when the worker is free.".to_owned(),
        IndexPhase::Building { pct } => match pct {
            Some(pct) => format!("Building the index… {pct}%"),
            None => "Building the index…".to_owned(),
        },
        IndexPhase::Syncing { files } => format!("Syncing {files} files…"),
        IndexPhase::Stale { .. } => "Files changed since the last sync.".to_owned(),
        IndexPhase::Failed { message } => format!("Indexing failed: {message}"),
    }
}

fn popup_row(ui: &mut Ui, theme: &Theme, label: &str, enabled: bool) -> bool {
    let c = theme.colors;
    let response = ui.add_enabled(
        enabled,
        egui::Button::new(
            RichText::new(label)
                .font(font_regular(theme.text.dense))
                .color(if enabled { c.text_2 } else { c.text_disabled }),
        )
        .fill(Color32::TRANSPARENT)
        .stroke(Stroke::NONE),
    );
    response.clicked()
}

/// The chip button plus its popup. Returns at most one action per frame.
pub fn show_index_chip(
    ui: &mut Ui,
    theme: &Theme,
    index: &IndexState,
    project: Option<ProjectId>,
    force_popup_open: bool,
) -> Option<IndexAction> {
    let c = theme.colors;
    let state = chip_state(index, project);
    let colour = state.colour(theme);
    let mut action = None;
    let button = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 0.0);
            let (dot_rect, _) = ui.allocate_exact_size(vec2(6.0, 6.0), egui::Sense::hover());
            ui.painter().circle_filled(dot_rect.center(), 3.0, colour);
            ui.label(
                RichText::new(state.label())
                    .font(font_regular(theme.text.meta))
                    .color(colour),
            )
        })
        .response
        .interact(egui::Sense::click());

    if force_popup_open {
        egui::Popup::open_id(ui.ctx(), button.id.with("popup"));
    }
    let frame = Frame::new()
        .fill(c.surface_2)
        .stroke(Stroke::new(1.0, c.border_strong))
        .corner_radius(egui::CornerRadius::same(theme.radii.r10))
        .inner_margin(Margin::same(theme.space.s6 as i8));
    egui::Popup::menu(&button)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(theme.space.s4)
        .frame(frame)
        .width(230.0)
        .show(|ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 3.0);
            ui.label(
                RichText::new(popup_status_line(index, project))
                    .font(font_regular(theme.text.meta))
                    .color(c.text_muted),
            );
            ui.add_space(theme.space.s4);
            let installed = state != ChipState::OffInstall;
            if popup_row(ui, theme, "Sync now", installed && project.is_some()) {
                action = Some(IndexAction::SyncNow);
                egui::Popup::close_all(ui.ctx());
            }
            if popup_row(ui, theme, "Re-index", installed && project.is_some()) {
                action = Some(IndexAction::Reindex);
                egui::Popup::close_all(ui.ctx());
            }
            let auto_label = if index.auto {
                "✓ Auto-index"
            } else {
                "Auto-index"
            };
            if popup_row(ui, theme, auto_label, installed) {
                action = Some(IndexAction::SetAuto(!index.auto));
                egui::Popup::close_all(ui.ctx());
            }
            if !installed {
                ui.add_space(theme.space.s2);
                let response = ui.add(
                    egui::Button::new(
                        RichText::new("Install CodeGraph…")
                            .font(font_medium(theme.text.dense))
                            .color(c.text),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE),
                );
                if response.clicked() {
                    action = Some(IndexAction::OpenInstall);
                    egui::Popup::close_all(ui.ctx());
                }
                ui.label(
                    RichText::new("Downloads from GitHub once you confirm.")
                        .font(font_regular(theme.text.meta))
                        .color(c.text_disabled),
                );
            }
            ui.add_space(theme.space.s4);
            ui.label(
                RichText::new("Index settings in Settings (M8)")
                    .font(font_regular(theme.text.meta))
                    .color(c.text_disabled),
            );
        });
    action
}

/// Chip states for tests and the screenshot seed: the full row of the plan's state list.
pub fn every_chip_state() -> Vec<ChipState> {
    vec![
        ChipState::OffInstall,
        ChipState::Off,
        ChipState::Installing { pct: Some(34) },
        ChipState::Indexing { pct: Some(41) },
        ChipState::Syncing,
        ChipState::Synced { auto: true },
        ChipState::Synced { auto: false },
        ChipState::Stale,
        ChipState::Failed,
    ]
}
