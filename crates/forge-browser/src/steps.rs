//! Bounded browser step log. Steps are small durable facts; frames and network payloads never
//! enter this log.

use std::collections::VecDeque;

use forge_core::browser::{BrowserStep, StepOutcome, TabId};
use forge_core::{SessionId, now_ms};

const STEP_CAP: usize = 1_000;

/// One bounded service-wide step log.
#[derive(Debug, Default)]
pub(crate) struct StepLog {
    entries: VecDeque<BrowserStep>,
    next_seq: u64,
}

impl StepLog {
    /// Append one step and return it.
    pub(crate) fn record(
        &mut self,
        session: SessionId,
        tab: TabId,
        tool: impl Into<String>,
        what: impl Into<String>,
        outcome: StepOutcome,
    ) -> BrowserStep {
        self.next_seq = self.next_seq.saturating_add(1);
        let step = BrowserStep {
            seq: self.next_seq,
            at_ms: now_ms(),
            session,
            tab,
            tool: tool.into(),
            what: what.into(),
            outcome,
        };
        self.entries.push_back(step.clone());
        while self.entries.len() > STEP_CAP {
            self.entries.pop_front();
        }
        step
    }

    /// Newest-first-independent tail in sequence order.
    pub(crate) fn tail(&self, count: usize) -> Vec<BrowserStep> {
        self.entries
            .iter()
            .rev()
            .take(count)
            .rev()
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]
    use super::*;

    #[test]
    fn step_log_is_bounded_and_keeps_order() {
        let mut log = StepLog::default();
        for n in 0..1_100 {
            log.record(
                SessionId(1),
                TabId(1),
                "tool",
                format!("step {n}"),
                StepOutcome::Ok,
            );
        }
        let tail = log.tail(3);
        assert_eq!(tail.len(), 3);
        assert!(tail[0].seq < tail[1].seq);
        assert_eq!(tail[2].what, "step 1099");
    }
}
