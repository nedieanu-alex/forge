//! UI-side Hydra head state. Daemon events are folded here; egui never appears.

use std::collections::BTreeMap;

use forge_core::hydra::{HeadEvent, HeadId, HeadPhase, HeadRow, HeadsView, PairView, ROLES};
use forge_core::{SessionId, engine::EngineEvent};

use crate::heads::lines::{HeadLineKind, HeadLines, activity_for_event};

/// One head card's row, stream tail and transient message composer state.
#[derive(Clone, Debug)]
pub struct HeadUi {
    pub row: HeadRow,
    pub lines: HeadLines,
    pub message_open: bool,
    pub message_draft: String,
}

impl HeadUi {
    fn new(row: HeadRow) -> Self {
        Self {
            row,
            lines: HeadLines::default(),
            message_open: false,
            message_draft: String::new(),
        }
    }
}

/// Heads of one lead session. Rows are keyed by id, which is also creation order.
#[derive(Clone, Debug, Default)]
pub struct HeadsModel {
    pair: Option<PairView>,
    heads: BTreeMap<HeadId, HeadUi>,
}

impl HeadsModel {
    /// The pair view last listed by the daemon.
    pub fn pair(&self) -> Option<&PairView> {
        self.pair.as_ref()
    }

    /// Set the pair view (used by sample data and tests).
    pub fn set_pair(&mut self, pair: Option<PairView>) {
        self.pair = pair;
    }

    /// Rows in creation order.
    pub fn rows(&self) -> impl Iterator<Item = &HeadUi> {
        self.heads.values()
    }

    /// Mutable rows in creation order.
    pub fn rows_mut(&mut self) -> impl Iterator<Item = &mut HeadUi> {
        self.heads.values_mut()
    }

    /// One head by id.
    pub fn head(&self, id: HeadId) -> Option<&HeadUi> {
        self.heads.get(&id)
    }

    /// One mutable head by id.
    pub fn head_mut(&mut self, id: HeadId) -> Option<&mut HeadUi> {
        self.heads.get_mut(&id)
    }

    /// Number of running heads.
    pub fn running_count(&self) -> usize {
        self.rows()
            .filter(|head| head.row.phase == HeadPhase::Running)
            .count()
    }

    /// Number of paused heads, shown as waiting in the compact panel header.
    pub fn waiting_count(&self) -> usize {
        self.rows()
            .filter(|head| head.row.phase == HeadPhase::Paused)
            .count()
    }

    /// Live heads that interrupt-all should pause.
    pub fn running_ids(&self) -> Vec<HeadId> {
        self.rows()
            .filter(|head| head.row.phase == HeadPhase::Running)
            .map(|head| head.row.id)
            .collect()
    }

    /// Replace the listed snapshot while preserving stream lines keyed by head id. This is
    /// the reconnect path: a replayed snapshot refreshes rows without duplicating cards.
    pub fn apply_list(&mut self, view: HeadsView) {
        self.pair = view.pair;
        let mut seen = BTreeMap::new();
        for row in view.heads {
            let id = row.id;
            let entry = self
                .heads
                .entry(id)
                .or_insert_with(|| HeadUi::new(row.clone()));
            entry.row = row;
            seen.insert(id, ());
        }
        self.heads.retain(|id, _| seen.contains_key(id));
    }

    /// Fold one daemon head event.
    pub fn apply_event(&mut self, event: &HeadEvent) {
        match event {
            HeadEvent::Created { head } => {
                let id = head.id;
                let is_new = !self.heads.contains_key(&id);
                let entry = self
                    .heads
                    .entry(id)
                    .or_insert_with(|| HeadUi::new(head.clone()));
                entry.row = head.clone();
                if is_new {
                    entry.lines.push(
                        HeadLineKind::Notice,
                        format!("created as {}", head.slug.as_str()),
                    );
                }
            }
            HeadEvent::Phase { head, phase } => {
                if let Some(entry) = self.heads.get_mut(head) {
                    entry.row.phase = *phase;
                    entry.lines.push(
                        HeadLineKind::Notice,
                        format!("phase: {}", phase_label(*phase)),
                    );
                }
            }
            HeadEvent::Stats {
                head,
                added,
                removed,
                commits,
            } => {
                if let Some(entry) = self.heads.get_mut(head) {
                    entry.row.added = *added;
                    entry.row.removed = *removed;
                    entry.row.commits = *commits;
                }
            }
            HeadEvent::Merged { head, .. } => {
                if let Some(entry) = self.heads.get_mut(head) {
                    entry.row.merged = true;
                    entry.row.phase = HeadPhase::Done;
                    entry.lines.push(HeadLineKind::Notice, "merged by the lead");
                }
            }
            HeadEvent::Notice { notice } => {
                if let Some(entry) = self.heads.get_mut(&notice.head) {
                    entry.lines.push(HeadLineKind::Notice, notice.text.clone());
                }
            }
            HeadEvent::Closed { head } => {
                if let Some(entry) = self.heads.get_mut(head) {
                    entry.row.phase = HeadPhase::Closed;
                    entry.lines.push(HeadLineKind::Notice, "closed");
                }
            }
            HeadEvent::Escape { head, reason } => {
                if let Some(entry) = self.heads.get_mut(head) {
                    entry.row.phase = HeadPhase::Escaped;
                    entry
                        .lines
                        .push(HeadLineKind::Error, format!("escaped: {reason}"));
                }
            }
        }
    }

    /// Fold one engine event for the head session it belongs to. Returns true when a head
    /// consumed it, so transcript state can avoid treating hidden head sessions as foreign.
    pub fn apply_engine_event(&mut self, session: SessionId, event: &EngineEvent) -> bool {
        let Some(head) = self
            .heads
            .values_mut()
            .find(|head| head.row.session == session)
        else {
            return false;
        };
        if let Some(activity) = activity_for_event(event) {
            head.row.now = Some(activity);
        }
        head.lines.apply_engine_event(event)
    }
}

fn phase_label(phase: HeadPhase) -> &'static str {
    match phase {
        HeadPhase::Running => "running",
        HeadPhase::Paused => "paused",
        HeadPhase::Done => "done",
        HeadPhase::Failed => "failed",
        HeadPhase::Escaped => "escaped",
        HeadPhase::Closed => "closed",
    }
}

/// Human-facing card name. The role appears separately in its chip.
pub fn head_display_name(row: &HeadRow) -> String {
    format!("Head {}", row.id.0)
}

/// Present-tense role verb for compact status text.
pub fn role_verb<'a>(model: &'a HeadsModel, row: &HeadRow) -> &'a str {
    match row.phase {
        HeadPhase::Running => model
            .pair
            .as_ref()
            .and_then(|pair| pair.roles.iter().find(|role| role.id == row.role))
            .map(|role| role.verb.as_str())
            .or_else(|| {
                ROLES
                    .iter()
                    .find(|role| role.id == row.role)
                    .map(|role| role.verb)
            })
            .unwrap_or("working"),
        HeadPhase::Paused => "waiting",
        HeadPhase::Done => "done",
        HeadPhase::Failed => "failed",
        HeadPhase::Escaped => "escaped",
        HeadPhase::Closed => "closed",
    }
}
