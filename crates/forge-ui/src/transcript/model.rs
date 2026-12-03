//! Incremental fold from engine/agent events into transcript display blocks.
//!
//! The model is append-only at the event boundary: a new event mutates the current
//! turn's blocks and never re-folds earlier history.

use std::collections::{HashMap, HashSet};

use forge_core::agent::{AgentEvent, AgentMode, TurnId};
use forge_core::engine::{
    EngineErrorKind, EngineEvent, EngineKind, TimeoutKind, TokenUsage, TurnEnd,
};
use forge_core::{Event, UnixMs};

use crate::transcript::blocks::{Block, NoticeKind, PlanStep, ToolCallRow, ToolGroup};
use crate::transcript::markdown::MdDoc;
use crate::transcript::tool_kind::ToolKind;

/// An event payload could not be decoded at the transcript boundary.
#[derive(Debug, thiserror::Error)]
pub enum TranscriptEventError {
    /// JSON payload did not match the event kind.
    #[error("invalid {kind} payload: {message}")]
    InvalidPayload {
        /// Store event kind.
        kind: String,
        /// Serde error.
        message: String,
    },
}

#[derive(Debug)]
struct TurnFold {
    n: u32,
    mode: AgentMode,
    engine: EngineKind,
    model: Option<String>,
    block_indices: Vec<usize>,
    current_text: Option<usize>,
    current_thinking: Option<usize>,
    active_tool_group: Option<usize>,
    usage: TokenUsage,
    checkpoint: Option<u32>,
    plan_card_made: bool,
}

impl TurnFold {
    fn new(
        n: u32,
        mode: AgentMode,
        engine: EngineKind,
        model: Option<String>,
        user_index: usize,
    ) -> Self {
        Self {
            n,
            mode,
            engine,
            model,
            block_indices: vec![user_index],
            current_text: None,
            current_thinking: None,
            active_tool_group: None,
            usage: TokenUsage::default(),
            checkpoint: None,
            plan_card_made: false,
        }
    }
}

/// The folded transcript. Blocks are display-ready and stable; streaming events only
/// update the block they belong to.
#[derive(Debug, Default)]
pub struct TranscriptModel {
    blocks: Vec<Block>,
    turns: HashMap<TurnId, TurnFold>,
    current_turn: Option<TurnId>,
    approving_turns: HashMap<TurnId, u32>,
}

impl TranscriptModel {
    /// Blocks in display order.
    pub fn blocks(&self) -> &[Block] {
        &self.blocks
    }

    /// Mutable blocks in display order, for expansion state and rendering.
    pub fn blocks_mut(&mut self) -> &mut [Block] {
        &mut self.blocks
    }

    /// Number of folded blocks.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }

    /// Whether the transcript is empty.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }

    /// Reparse every dirty markdown block. The render path calls this once per frame,
    /// so streaming deltas cost at most one parse per frame no matter how many arrived.
    /// Returns the number of blocks reparsed.
    pub fn sync_dirty(&mut self) -> usize {
        let mut parsed = 0;
        for block in &mut self.blocks {
            if let Block::Assistant { doc, .. } = block
                && doc.sync()
            {
                parsed += 1;
            }
        }
        parsed
    }

    /// Apply one stored event. Returns `Ok(false)` for events the transcript does not display.
    pub fn apply(&mut self, event: &Event) -> Result<bool, TranscriptEventError> {
        if event.kind == "turn.notice" {
            let message = event
                .payload
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("turn notice");
            self.push_notice(NoticeKind::Info, message.to_owned());
            return Ok(true);
        }
        if event.kind.starts_with("engine.") {
            let engine_event: EngineEvent =
                serde_json::from_value(event.payload.clone()).map_err(|err| {
                    TranscriptEventError::InvalidPayload {
                        kind: event.kind.clone(),
                        message: err.to_string(),
                    }
                })?;
            return Ok(self.apply_engine_at(&engine_event, event.at_ms));
        }
        if matches!(
            event.kind.as_str(),
            "turn.started"
                | "turn.ended"
                | "checkpoint.created"
                | "session.rewound"
                | "session.updated"
        ) {
            let agent_event: AgentEvent =
                serde_json::from_value(event.payload.clone()).map_err(|err| {
                    TranscriptEventError::InvalidPayload {
                        kind: event.kind.clone(),
                        message: err.to_string(),
                    }
                })?;
            return Ok(self.apply_agent(&agent_event));
        }
        Ok(false)
    }

    /// Apply one agent lifecycle event.
    pub fn apply_agent(&mut self, event: &AgentEvent) -> bool {
        match event {
            AgentEvent::TurnStarted {
                turn,
                n,
                mode,
                engine,
                model,
                prompt,
                approves_plan,
                ..
            } => {
                let index = self.push_block(Block::User {
                    text: prompt.clone(),
                    rewound: false,
                });
                self.turns.insert(
                    *turn,
                    TurnFold::new(
                        *n,
                        *mode,
                        *engine,
                        model.as_ref().map(|m| m.as_str().to_owned()),
                        index,
                    ),
                );
                self.current_turn = Some(*turn);
                if let Some(plan_n) = approves_plan {
                    self.approving_turns.insert(*turn, *plan_n);
                    self.mark_plan_approved(*plan_n);
                }
                true
            }
            AgentEvent::TurnEnded { turn, end, usage } => {
                self.finish_turn(*turn, end, usage);
                true
            }
            AgentEvent::CheckpointCreated { n, tracked } => {
                if let Some(turn) = self.current_turn
                    && let Some(state) = self.turns.get_mut(&turn)
                {
                    state.checkpoint = Some(*n);
                }
                if *n > 0 {
                    self.push_block(Block::CheckpointRow {
                        n: *n,
                        tracked: *tracked,
                    });
                }
                true
            }
            AgentEvent::SessionRewound { to, restored } => {
                self.mark_rewound_after(*to);
                self.push_notice(
                    NoticeKind::Info,
                    format!("Rewound to checkpoint {to} · {} paths restored", restored),
                );
                true
            }
            AgentEvent::SessionUpdated(_) => false,
        }
    }

    /// Apply one engine event with no timestamp. Timed tool summaries read as zero.
    pub fn apply_engine(&mut self, event: &EngineEvent) -> bool {
        self.apply_engine_at(event, 0)
    }

    /// Apply one engine event at `at_ms`.
    pub fn apply_engine_at(&mut self, event: &EngineEvent, at_ms: UnixMs) -> bool {
        match event {
            EngineEvent::SessionStarted { model, .. } => {
                if let Some(turn) = self.current_turn
                    && let Some(state) = self.turns.get_mut(&turn)
                    && state.model.is_none()
                {
                    state.model = model.clone();
                }
                true
            }
            EngineEvent::TextDelta { text } => self.append_text(text, false),
            EngineEvent::TextFinal { text } => self.replace_text(text),
            EngineEvent::ThinkingDelta { text } => self.append_thinking(text),
            EngineEvent::ThinkingFinal { text } => self.replace_thinking(text),
            EngineEvent::ToolCallStarted {
                id,
                name,
                input_summary,
            } => self.start_tool(id, name, input_summary.as_str(), at_ms),
            EngineEvent::ToolCallEnded {
                id,
                is_error,
                output_summary,
            } => self.end_tool(
                id,
                *is_error,
                output_summary.as_ref().map(|s| s.as_str().to_owned()),
                at_ms,
            ),
            EngineEvent::Usage { usage } => {
                if let Some(turn) = self.current_turn
                    && let Some(state) = self.turns.get_mut(&turn)
                {
                    state.usage = *usage;
                }
                true
            }
            EngineEvent::PlanUsage { .. } => false,
            EngineEvent::Error { message, .. } => {
                self.push_notice(NoticeKind::Error, format!("Engine error · {message}"));
                true
            }
            EngineEvent::Exited { .. } => false,
        }
    }

    fn push_block(&mut self, block: Block) -> usize {
        self.blocks.push(block);
        self.blocks.len() - 1
    }

    fn push_turn_block(&mut self, turn: TurnId, block: Block) -> usize {
        let index = self.push_block(block);
        if let Some(state) = self.turns.get_mut(&turn) {
            state.block_indices.push(index);
        }
        index
    }

    fn push_notice(&mut self, kind: NoticeKind, text: String) {
        self.push_block(Block::Notice { kind, text });
    }

    fn append_text(&mut self, delta: &str, _final: bool) -> bool {
        let Some(turn) = self.current_turn else {
            return false;
        };
        let index = {
            let Some(state) = self.turns.get(&turn) else {
                return false;
            };
            state.current_text
        };
        let index = if let Some(index) = index {
            index
        } else {
            let index = self.push_turn_block(
                turn,
                Block::Assistant {
                    doc: MdDoc::parse(""),
                    rewound: false,
                },
            );
            if let Some(state) = self.turns.get_mut(&turn) {
                state.current_text = Some(index);
                state.active_tool_group = None;
            }
            index
        };
        if let Some(state) = self.turns.get_mut(&turn) {
            state.active_tool_group = None;
        }
        if let Some(Block::Assistant { doc, .. }) = self.blocks.get_mut(index) {
            doc.append_str(delta);
        }
        true
    }

    fn replace_text(&mut self, text: &str) -> bool {
        let Some(turn) = self.current_turn else {
            return false;
        };
        let index = self.turns.get(&turn).and_then(|state| state.current_text);
        let index = if let Some(index) = index {
            index
        } else {
            let index = self.push_turn_block(
                turn,
                Block::Assistant {
                    doc: MdDoc::parse(""),
                    rewound: false,
                },
            );
            if let Some(state) = self.turns.get_mut(&turn) {
                state.current_text = Some(index);
            }
            index
        };
        if let Some(Block::Assistant { doc, .. }) = self.blocks.get_mut(index) {
            doc.replace_source(text);
        }
        true
    }

    fn append_thinking(&mut self, delta: &str) -> bool {
        let Some(turn) = self.current_turn else {
            return false;
        };
        let index = self
            .turns
            .get(&turn)
            .and_then(|state| state.current_thinking);
        let index = if let Some(index) = index {
            index
        } else {
            let index = self.push_turn_block(
                turn,
                Block::Thinking {
                    text: String::new(),
                    rewound: false,
                },
            );
            if let Some(state) = self.turns.get_mut(&turn) {
                state.current_thinking = Some(index);
                state.current_text = None;
                state.active_tool_group = None;
            }
            index
        };
        if let Some(Block::Thinking { text, .. }) = self.blocks.get_mut(index) {
            text.push_str(delta);
        }
        true
    }

    fn replace_thinking(&mut self, value: &str) -> bool {
        let Some(turn) = self.current_turn else {
            return false;
        };
        let index = self
            .turns
            .get(&turn)
            .and_then(|state| state.current_thinking);
        let index = if let Some(index) = index {
            index
        } else {
            let index = self.push_turn_block(
                turn,
                Block::Thinking {
                    text: String::new(),
                    rewound: false,
                },
            );
            if let Some(state) = self.turns.get_mut(&turn) {
                state.current_thinking = Some(index);
            }
            index
        };
        if let Some(Block::Thinking { text, .. }) = self.blocks.get_mut(index) {
            *text = value.to_owned();
        }
        true
    }

    fn start_tool(&mut self, id: &str, name: &str, input: &str, at_ms: UnixMs) -> bool {
        let Some(turn) = self.current_turn else {
            return false;
        };
        let row = ToolCallRow {
            id: id.to_owned(),
            name: name.to_owned(),
            kind: ToolKind::from_tool_name(name),
            input: input.to_owned(),
            output: None,
            is_error: false,
            started_ms: at_ms,
            ended_ms: None,
        };
        let group_index = self
            .turns
            .get(&turn)
            .and_then(|state| state.active_tool_group);
        let group_index = if let Some(index) = group_index {
            index
        } else {
            let index = self.push_turn_block(
                turn,
                Block::ToolGroup {
                    group: ToolGroup {
                        calls: Vec::new(),
                        expanded: false,
                    },
                    rewound: false,
                },
            );
            if let Some(state) = self.turns.get_mut(&turn) {
                state.active_tool_group = Some(index);
            }
            index
        };
        if let Some(Block::ToolGroup { group, .. }) = self.blocks.get_mut(group_index) {
            group.calls.push(row);
        }
        if let Some(state) = self.turns.get_mut(&turn) {
            state.current_text = None;
            state.current_thinking = None;
        }
        true
    }

    fn end_tool(
        &mut self,
        id: &str,
        is_error: bool,
        output: Option<String>,
        at_ms: UnixMs,
    ) -> bool {
        let Some(turn) = self.current_turn else {
            return false;
        };
        let Some(group_index) = self
            .turns
            .get(&turn)
            .and_then(|state| state.active_tool_group)
        else {
            return false;
        };
        if let Some(Block::ToolGroup { group, .. }) = self.blocks.get_mut(group_index)
            && let Some(call) = group.calls.iter_mut().find(|call| call.id == id)
        {
            call.is_error = is_error;
            call.output = output;
            call.ended_ms = Some(at_ms);
            return true;
        }
        false
    }

    fn finish_turn(&mut self, turn: TurnId, end: &TurnEnd, usage: &TokenUsage) {
        let Some(state) = self.turns.get_mut(&turn) else {
            return;
        };
        state.usage = *usage;
        let mode = state.mode;
        let engine = state.engine;
        let model = state.model.clone();
        if mode == AgentMode::Plan && matches!(end, TurnEnd::Completed { .. }) {
            self.make_plan_card(turn);
        }
        if mode == AgentMode::Ask && matches!(end, TurnEnd::Completed { .. }) {
            self.push_turn_block(
                turn,
                Block::AskFooter {
                    engine,
                    model,
                    usage: *usage,
                    rewound: false,
                },
            );
        }
        match end {
            TurnEnd::Completed { .. } => {}
            TurnEnd::Interrupted => {
                self.push_turn_block(
                    turn,
                    Block::Notice {
                        kind: NoticeKind::Info,
                        text: "Interrupted".to_owned(),
                    },
                );
            }
            TurnEnd::TimedOut { kind } => {
                let which = match kind {
                    TimeoutKind::Idle => "idle timeout",
                    TimeoutKind::Ceiling => "time limit",
                };
                self.push_turn_block(
                    turn,
                    Block::Notice {
                        kind: NoticeKind::Info,
                        text: format!("Timed out · {which}"),
                    },
                );
            }
            TurnEnd::Failed { kind } => {
                self.push_turn_block(
                    turn,
                    Block::Notice {
                        kind: NoticeKind::Error,
                        text: format!("Engine failed · {}", error_kind_name(*kind)),
                    },
                );
            }
        }
        if let Some(plan_n) = self.approving_turns.get(&turn).copied()
            && matches!(end, TurnEnd::Completed { .. })
        {
            self.complete_plan(plan_n);
        }
    }

    fn make_plan_card(&mut self, turn: TurnId) {
        let Some(state) = self.turns.get(&turn) else {
            return;
        };
        if state.plan_card_made {
            return;
        }
        let turn_n = state.n;
        let assistant_index = state
            .block_indices
            .iter()
            .rev()
            .copied()
            .find(|index| matches!(self.blocks.get(*index), Some(Block::Assistant { .. })));
        let Some(assistant_index) = assistant_index else {
            return;
        };
        let Some(Block::Assistant { doc, .. }) = self.blocks.get(assistant_index) else {
            return;
        };
        let source = doc.source.clone();
        let (prefix, steps) = split_plan_steps(&source);
        if steps.is_empty() {
            return;
        }
        let card = Block::PlanCard {
            turn_n,
            steps: steps
                .into_iter()
                .map(|text| PlanStep { text, done: false })
                .collect(),
            approved: false,
            rewound: false,
        };
        if prefix.trim().is_empty() {
            self.blocks[assistant_index] = card;
        } else {
            if let Some(Block::Assistant { doc, .. }) = self.blocks.get_mut(assistant_index) {
                *doc = MdDoc::parse(prefix.trim_end());
            }
            self.push_turn_block(turn, card);
        }
        if let Some(state) = self.turns.get_mut(&turn) {
            state.plan_card_made = true;
            if !state.block_indices.contains(&assistant_index) {
                state.block_indices.push(assistant_index);
            }
        }
    }

    fn mark_plan_approved(&mut self, plan_n: u32) {
        for block in &mut self.blocks {
            if let Block::PlanCard {
                turn_n, approved, ..
            } = block
                && *turn_n == plan_n
            {
                *approved = true;
            }
        }
    }

    fn complete_plan(&mut self, plan_n: u32) {
        for block in &mut self.blocks {
            if let Block::PlanCard { turn_n, steps, .. } = block
                && *turn_n == plan_n
            {
                for step in steps {
                    step.done = true;
                }
            }
        }
    }

    fn mark_rewound_after(&mut self, checkpoint: u32) {
        let mut indices = HashSet::new();
        for state in self.turns.values() {
            if state.checkpoint.is_some_and(|n| n > checkpoint) {
                indices.extend(state.block_indices.iter().copied());
            }
        }
        for index in indices {
            if let Some(block) = self.blocks.get_mut(index) {
                block.mark_rewound();
            }
        }
    }

    /// Stable text description of the fold for snapshot tests and diagnostics.
    pub fn snapshot_lines(&self) -> String {
        let mut out = String::new();
        for block in &self.blocks {
            match block {
                Block::User { text, rewound } => {
                    out.push_str(&format!("user{}: {}\n", mark(*rewound), one_line(text)));
                }
                Block::Assistant { doc, rewound } => {
                    out.push_str(&format!(
                        "assistant{}: {}\n",
                        mark(*rewound),
                        one_line(&doc.source)
                    ));
                }
                Block::Thinking { text, rewound } => {
                    out.push_str(&format!("thinking{}: {}\n", mark(*rewound), one_line(text)));
                }
                Block::ToolGroup { group, rewound } => {
                    out.push_str(&format!("tools{}: {}\n", mark(*rewound), group.summary()));
                    for call in &group.calls {
                        out.push_str(&format!(
                            "  tool {} [{}] error={}\n",
                            call.name,
                            call.kind.noun(),
                            call.is_error
                        ));
                    }
                }
                Block::PlanCard {
                    turn_n,
                    steps,
                    approved,
                    rewound,
                } => {
                    out.push_str(&format!(
                        "plan{}: turn={} steps={} approved={}\n",
                        mark(*rewound),
                        turn_n,
                        steps.len(),
                        approved
                    ));
                    for step in steps {
                        out.push_str(&format!(
                            "  {} {}\n",
                            if step.done { "done" } else { "open" },
                            one_line(&step.text)
                        ));
                    }
                }
                Block::CheckpointRow { n, tracked } => {
                    out.push_str(&format!("checkpoint: n={} tracked={}\n", n, tracked));
                }
                Block::AskFooter {
                    engine,
                    model,
                    usage,
                    rewound,
                } => {
                    out.push_str(&format!(
                        "ask-footer{}: engine={:?} model={:?} in={:?} out={:?} cost={:?}\n",
                        mark(*rewound),
                        engine,
                        model,
                        usage.input_tokens,
                        usage.output_tokens,
                        usage.cost_usd_micros
                    ));
                }
                Block::Notice { kind, text } => {
                    out.push_str(&format!("notice.{:?}: {}\n", kind, one_line(text)));
                }
            }
        }
        out
    }
}

fn mark(rewound: bool) -> &'static str {
    if rewound { " (rewound)" } else { "" }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn error_kind_name(kind: EngineErrorKind) -> &'static str {
    match kind {
        EngineErrorKind::Spawn => "spawn failed",
        EngineErrorKind::Io => "I/O failed",
        EngineErrorKind::StreamMalformed => "malformed output",
        EngineErrorKind::StreamTooLarge => "output too large",
        EngineErrorKind::Process => "process failed",
        EngineErrorKind::Timeout => "timeout",
        EngineErrorKind::Interrupted => "interrupted",
        EngineErrorKind::Auth => "authentication failed",
        EngineErrorKind::RateLimited => "rate limited",
        EngineErrorKind::BackendUnavailable => "backend unavailable",
        EngineErrorKind::Unsupported => "unsupported",
        EngineErrorKind::Internal => "internal error",
    }
}

/// Split plan prose into the prefix before the first list and the list items.
pub fn split_plan_steps(text: &str) -> (&str, Vec<String>) {
    let mut first_offset = None;
    let mut offset = 0usize;
    for line in text.lines() {
        if parse_plan_line(line).is_some() {
            first_offset = Some(offset);
            break;
        }
        offset += line.len() + 1;
    }
    let Some(first_offset) = first_offset else {
        return (text, Vec::new());
    };
    let prefix = &text[..first_offset];
    let steps = text[first_offset..]
        .lines()
        .filter_map(parse_plan_line)
        .collect();
    (prefix, steps)
}

fn parse_plan_line(line: &str) -> Option<String> {
    let trimmed = line.trim_start();
    let body = if let Some(rest) = trimmed.strip_prefix("- ") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("* ") {
        rest
    } else {
        let digits = trimmed.chars().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let after_digits = &trimmed[digits..];
        after_digits
            .strip_prefix(". ")
            .or_else(|| after_digits.strip_prefix(") "))?
    };
    let body = body
        .strip_prefix("[ ] ")
        .or_else(|| body.strip_prefix("[x] "))
        .or_else(|| body.strip_prefix("[X] "))
        .unwrap_or(body)
        .trim();
    (!body.is_empty()).then(|| body.to_owned())
}
