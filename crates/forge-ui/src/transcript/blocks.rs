//! Display blocks produced by the transcript fold, plus their egui rendering.

use std::collections::BTreeMap;

use egui::{CornerRadius, Frame, Margin, RichText, Sense, Stroke, Ui, vec2};
use forge_core::engine::{EngineKind, TokenUsage};

use crate::theme::{Theme, font_semibold};
use crate::transcript::markdown::{MdDoc, estimate_height, render_markdown};
use crate::transcript::tool_kind::{ToolKind, ordered_kinds};

/// One tool call inside a grouped tool line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCallRow {
    /// Engine tool call id.
    pub id: String,
    /// Engine-reported tool name.
    pub name: String,
    /// Classified kind.
    pub kind: ToolKind,
    /// Bounded input summary.
    pub input: String,
    /// Bounded output summary when the call ended with one.
    pub output: Option<String>,
    /// Whether the tool reported an error.
    pub is_error: bool,
    /// Event timestamp when the call started.
    pub started_ms: i64,
    /// Event timestamp when the call ended.
    pub ended_ms: Option<i64>,
}

/// A group of consecutive tool calls.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolGroup {
    /// Calls in arrival order.
    pub calls: Vec<ToolCallRow>,
    /// Whether the user expanded the group.
    pub expanded: bool,
}

impl ToolGroup {
    /// Count calls per kind in stable display order.
    pub fn counts(&self) -> BTreeMap<ToolKind, usize> {
        let mut counts = BTreeMap::new();
        for call in &self.calls {
            *counts.entry(call.kind).or_insert(0) += 1;
        }
        counts
    }

    /// Elapsed milliseconds across the grouped calls, or zero when timestamps are absent.
    pub fn duration_ms(&self) -> i64 {
        let Some(start) = self.calls.iter().map(|c| c.started_ms).min() else {
            return 0;
        };
        let end = self
            .calls
            .iter()
            .filter_map(|c| c.ended_ms)
            .max()
            .unwrap_or(start);
        end.saturating_sub(start).max(0)
    }

    /// The muted one-line summary shown in the transcript.
    pub fn summary(&self) -> String {
        let counts = self.counts();
        let total = self.calls.len();
        let edits = counts.get(&ToolKind::Edit).copied().unwrap_or(0);
        let commands = counts.get(&ToolKind::Command).copied().unwrap_or(0);
        let exploration = counts
            .iter()
            .filter(|(kind, _)| kind.is_exploration())
            .map(|(_, count)| *count)
            .sum::<usize>();
        let title = if edits == total && total > 0 {
            format!("Edited {}", plural(edits, "file", "files"))
        } else if commands == total && total > 0 {
            format!("Ran {}", plural(commands, "command", "commands"))
        } else if exploration == total && total > 0 {
            "Explored the code".to_owned()
        } else {
            format!("Used {}", plural(total, "tool", "tools"))
        };
        let parts = ordered_kinds()
            .into_iter()
            .filter_map(|kind| {
                let count = counts.get(&kind).copied().unwrap_or(0);
                (count > 0).then(|| {
                    let noun = kind.noun();
                    let plural = if noun.ends_with('h') || noun.ends_with('y') {
                        match noun {
                            "index query" => "index queries",
                            "search" => "searches",
                            _ => noun,
                        }
                    } else {
                        match noun {
                            "file read" => "file reads",
                            "file edit" => "file edits",
                            "command" => "commands",
                            "tool call" => "tool calls",
                            other => other,
                        }
                    };
                    format_count(count, noun, plural)
                })
            })
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "{title} · {parts} · {:.1} s",
            self.duration_ms() as f32 / 1000.0
        )
    }
}

fn plural(count: usize, one: &'static str, many: &'static str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

fn format_count(count: usize, one: &'static str, many: &'static str) -> String {
    if count == 1 {
        format!("1 {one}")
    } else {
        format!("{count} {many}")
    }
}

/// One step in a plan card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanStep {
    /// Step text without its list marker.
    pub text: String,
    /// Whether the step is ticked. M3 ticks are all-or-nothing.
    pub done: bool,
}

/// Severity of an inline turn notice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoticeKind {
    /// Informational muted notice.
    Info,
    /// Error notice.
    Error,
}

/// A transcript display block.
#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    /// A user prompt.
    User {
        /// Prompt text.
        text: String,
        /// Whether a later rewind made this turn inactive.
        rewound: bool,
    },
    /// Assistant markdown.
    Assistant {
        /// Parsed markdown document.
        doc: MdDoc,
        /// Whether a later rewind made this turn inactive.
        rewound: bool,
    },
    /// Collapsed thinking text.
    Thinking {
        /// Thinking text.
        text: String,
        /// Whether a later rewind made this turn inactive.
        rewound: bool,
    },
    /// Consecutive tool calls grouped into one summary.
    ToolGroup {
        /// The group.
        group: ToolGroup,
        /// Whether a later rewind made this turn inactive.
        rewound: bool,
    },
    /// A Plan-mode plan card.
    PlanCard {
        /// Per-session plan turn number.
        turn_n: u32,
        /// Parsed steps.
        steps: Vec<PlanStep>,
        /// Whether the user approved it.
        approved: bool,
        /// Whether a later rewind made this turn inactive.
        rewound: bool,
    },
    /// A checkpoint row. Activating Rewind emits an action; no IPC happens here.
    CheckpointRow {
        /// Checkpoint number.
        n: u32,
        /// Whether the project is git-tracked.
        tracked: bool,
    },
    /// The cost/usage footer under an Ask answer.
    AskFooter {
        /// Engine that answered.
        engine: EngineKind,
        /// Model text when reported or chosen.
        model: Option<String>,
        /// Final usage.
        usage: TokenUsage,
        /// Whether a later rewind made this turn inactive.
        rewound: bool,
    },
    /// Inline turn notice.
    Notice {
        /// Severity.
        kind: NoticeKind,
        /// Short notice text.
        text: String,
    },
}

impl Block {
    /// Mark every turn-owned variant as rewound. Checkpoint rows and notices are factual
    /// history and stay unmarked.
    pub fn mark_rewound(&mut self) {
        match self {
            Block::User { rewound, .. }
            | Block::Assistant { rewound, .. }
            | Block::Thinking { rewound, .. }
            | Block::ToolGroup { rewound, .. }
            | Block::PlanCard { rewound, .. }
            | Block::AskFooter { rewound, .. } => *rewound = true,
            Block::CheckpointRow { .. } | Block::Notice { .. } => {}
        }
    }
}

/// An interaction the transcript reports to its caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranscriptAction {
    /// Rewind files to a checkpoint.
    Rewind {
        /// Checkpoint number.
        checkpoint: u32,
    },
    /// Approve a plan turn.
    ApprovePlan {
        /// Per-session plan turn number.
        turn: u32,
    },
}

fn muted(text: &str, theme: &Theme, size: f32) -> RichText {
    RichText::new(text)
        .size(size)
        .color(theme.colors.text_muted)
}

fn user_block(ui: &mut Ui, text: &str, rewound: bool, theme: &Theme) {
    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
        let width = ui.available_width().min(user_bubble_max_width(theme));
        Frame::new()
            .fill(theme.colors.hover_strong)
            .corner_radius(CornerRadius::same(theme.radii.r10))
            .inner_margin(Margin::symmetric(
                theme.space.s12 as i8,
                theme.space.s8 as i8,
            ))
            .show(ui, |ui| {
                ui.set_max_width(width - 2.0 * theme.space.s12);
                let colour = if rewound {
                    theme.colors.text_muted
                } else {
                    theme.colors.text
                };
                ui.scope_builder(
                    egui::UiBuilder::new().layout(egui::Layout::top_down(egui::Align::Min)),
                    |ui| {
                        ui.label(RichText::new(text).size(theme.text.base).color(colour));
                    },
                );
            });
    });
}

fn tool_group_block(ui: &mut Ui, group: &mut ToolGroup, rewound: bool, theme: &Theme) {
    let arrow = if group.expanded { "▾" } else { "▸" };
    let text = format!("{arrow} {}", group.summary());
    let colour = if rewound {
        theme.colors.text_disabled
    } else {
        theme.colors.text_muted
    };
    let response = ui.add(
        egui::Label::new(RichText::new(text).size(theme.text.small).color(colour))
            .sense(Sense::click()),
    );
    if response.clicked() {
        group.expanded = !group.expanded;
    }
    if group.expanded {
        for call in &group.calls {
            ui.horizontal(|ui| {
                ui.add_space(theme.space.s18);
                let state = if call.is_error { "failed" } else { "done" };
                ui.label(muted(&call.name, theme, theme.text.small));
                ui.label(muted(state, theme, theme.text.meta));
            });
            if !call.input.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(theme.space.s22);
                    ui.label(
                        RichText::new(&call.input)
                            .monospace()
                            .size(theme.text.meta)
                            .color(theme.colors.text_muted),
                    );
                });
            }
        }
    }
}

fn plan_card_block(
    ui: &mut Ui,
    turn_n: u32,
    steps: &mut [PlanStep],
    approved: bool,
    rewound: bool,
    theme: &Theme,
    actions: &mut Vec<TranscriptAction>,
) {
    Frame::new()
        .fill(theme.colors.seg_bg)
        .stroke(Stroke::new(1.0, theme.colors.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r9))
        .inner_margin(Margin::same(theme.space.s12 as i8))
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = theme.space.s6;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("Plan · {} steps", steps.len()))
                        .font(font_semibold(theme.text.dense))
                        .color(theme.colors.text),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if approved {
                        ui.label(muted("approved by you", theme, theme.text.meta));
                    } else if ui.button("Approve").clicked() {
                        actions.push(TranscriptAction::ApprovePlan { turn: turn_n });
                    }
                });
            });
            for step in steps {
                let colour = if rewound {
                    theme.colors.text_disabled
                } else if step.done {
                    theme.colors.text
                } else {
                    theme.colors.text_muted
                };
                let mark = if step.done { "✓" } else { "○" };
                let mark_colour = if step.done {
                    theme.colors.ok
                } else {
                    theme.colors.text_muted
                };
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = theme.space.s6;
                    ui.label(
                        RichText::new(mark)
                            .size(theme.text.dense)
                            .color(mark_colour),
                    );
                    ui.label(
                        RichText::new(&step.text)
                            .size(theme.text.dense)
                            .color(colour),
                    );
                });
            }
            if !approved {
                ui.label(muted(
                    "Approve to run it, or type the changes you want.",
                    theme,
                    theme.text.meta,
                ));
            }
        });
}

/// Render one block and return the height egui allocated for it.
pub fn show_block(
    ui: &mut Ui,
    block: &mut Block,
    theme: &Theme,
    actions: &mut Vec<TranscriptAction>,
) -> f32 {
    let top = ui.cursor().top();
    match block {
        Block::User { text, rewound } => user_block(ui, text, *rewound, theme),
        Block::Assistant { doc, rewound } => {
            if *rewound {
                ui.visuals_mut().override_text_color = Some(theme.colors.text_muted);
            }
            render_markdown(ui, doc, theme);
            if *rewound {
                ui.visuals_mut().override_text_color = None;
            }
        }
        Block::Thinking { text, rewound } => {
            let colour = if *rewound {
                theme.colors.text_disabled
            } else {
                theme.colors.text_muted
            };
            ui.label(
                RichText::new(format!(
                    "▸ Thought for a moment · {} chars",
                    text.chars().count()
                ))
                .size(theme.text.small)
                .color(colour),
            );
        }
        Block::ToolGroup { group, rewound } => tool_group_block(ui, group, *rewound, theme),
        Block::PlanCard {
            turn_n,
            steps,
            approved,
            rewound,
        } => plan_card_block(ui, *turn_n, steps, *approved, *rewound, theme, actions),
        Block::CheckpointRow { n, tracked } => {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = theme.space.s4;
                if *tracked {
                    ui.label(muted(&format!("Checkpoint {n} ·"), theme, theme.text.meta));
                    if ui.link(muted("Rewind", theme, theme.text.meta)).clicked() {
                        actions.push(TranscriptAction::Rewind { checkpoint: *n });
                    }
                } else {
                    ui.label(muted(
                        &format!("Checkpoint {n} · files not tracked"),
                        theme,
                        theme.text.meta,
                    ));
                }
            });
        }
        Block::AskFooter {
            engine,
            model,
            usage,
            rewound,
        } => {
            let mut parts = vec![format!("Ask · {}", engine_name(*engine))];
            if let Some(model) = model {
                parts.push(model.clone());
            }
            if let Some(input) = usage.input_tokens {
                parts.push(format_tokens(input, "in"));
            }
            if let Some(output) = usage.output_tokens {
                parts.push(format_tokens(output, "out"));
            }
            if let Some(cost) = usage.cost_usd_micros {
                parts.push(format!("${:.4}", cost as f64 / 1_000_000.0));
            } else {
                parts.push(format!("cost not reported by {}", engine_display(*engine)));
            }
            let colour = if *rewound {
                theme.colors.text_disabled
            } else {
                theme.colors.text_muted
            };
            ui.label(
                RichText::new(parts.join(" · "))
                    .size(theme.text.meta)
                    .color(colour),
            );
        }
        Block::Notice { kind, text } => {
            let colour = match kind {
                NoticeKind::Info => theme.colors.text_muted,
                NoticeKind::Error => theme.colors.error,
            };
            ui.label(
                RichText::new(text.as_str())
                    .size(theme.text.small)
                    .color(colour),
            );
        }
    }
    (ui.cursor().top() - top).max(theme.text.base * theme.text.line)
}

fn engine_name(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Claude => "claude",
        EngineKind::Codex => "codex",
        EngineKind::CursorAgent => "cursor-agent",
        EngineKind::Opencode => "opencode",
        EngineKind::AnthropicApi => "anthropic",
        EngineKind::OpenAiApi => "openai",
        EngineKind::Ollama => "ollama",
    }
}

fn engine_display(engine: EngineKind) -> &'static str {
    match engine {
        EngineKind::Claude => "Claude",
        EngineKind::Codex => "Codex",
        EngineKind::CursorAgent => "Cursor",
        EngineKind::Opencode => "opencode",
        EngineKind::AnthropicApi => "Anthropic API",
        EngineKind::OpenAiApi => "OpenAI API",
        EngineKind::Ollama => "Ollama",
    }
}

fn format_tokens(tokens: u64, suffix: &str) -> String {
    if tokens >= 1000 {
        format!("{:.1}k {suffix}", tokens as f64 / 1000.0)
    } else {
        format!("{tokens} {suffix}")
    }
}

/// Conservative measured-height estimate before a block has been laid out once.
pub fn estimate_block_height(block: &Block, width: f32, theme: &Theme) -> f32 {
    let line = theme.text.base * theme.text.line;
    match block {
        Block::User { text, .. } => {
            let chars = text.chars().count();
            let lines = (chars as f32 / 70.0).ceil().max(1.0);
            lines * line + 2.0 * theme.space.s8
        }
        Block::Assistant { doc, .. } => estimate_height(doc, width, theme),
        Block::Thinking { .. } | Block::CheckpointRow { .. } | Block::AskFooter { .. } => line,
        Block::ToolGroup { group, .. } => {
            line + if group.expanded {
                group
                    .calls
                    .iter()
                    .map(|call| line + usize::from(!call.input.is_empty()) as f32 * line)
                    .sum::<f32>()
            } else {
                0.0
            }
        }
        Block::PlanCard { steps, .. } => {
            (steps.len() + 2) as f32 * theme.text.dense * theme.text.line + 2.0 * theme.space.s12
        }
        Block::Notice { .. } => line,
    }
}

/// Width of the canvas's centre column.
pub fn transcript_column_width(theme: &Theme) -> f32 {
    theme.sizes.transcript_max_width
}

/// Maximum width of a user bubble from the approved canvas.
fn user_bubble_max_width(theme: &Theme) -> f32 {
    theme.sizes.bubble_max_width
}

/// The canvas's vertical gap between blocks.
pub fn block_gap(theme: &Theme) -> f32 {
    theme.space.s14
}

/// Allocate spacing constants consistently in one place for the transcript view.
pub fn content_padding(theme: &Theme) -> egui::Vec2 {
    vec2(theme.space.s18, theme.space.s18)
}
