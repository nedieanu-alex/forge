//! Transcript engine: event folding, markdown, highlighting and virtualized layout.

pub mod blocks;
pub mod highlight;
pub mod markdown;
pub mod model;
pub mod tool_kind;
pub mod virtual_list;

use egui::{ScrollArea, Ui, vec2};

use crate::theme::Theme;
use crate::transcript::blocks::{block_gap, content_padding, show_block, transcript_column_width};
pub use blocks::TranscriptAction;

pub use blocks::{Block, NoticeKind, PlanStep, ToolCallRow, ToolGroup};
pub use highlight::{HighlightSpan, HighlightedCode, HighlightedLine, SyntaxToken, highlight};
pub use markdown::{MdBlock, MdDoc, MdInline, is_clickable_link, render_markdown};
pub use model::{TranscriptEventError, TranscriptModel, split_plan_steps};
pub use tool_kind::ToolKind;
pub use virtual_list::{ScrollAnchor, VirtualList, VisibleRange};

/// What one transcript frame produced.
#[derive(Debug, Clone, Default)]
pub struct TranscriptOutput {
    /// User actions emitted by visible blocks.
    pub actions: Vec<TranscriptAction>,
    /// Number of blocks egui laid out this frame.
    pub laid_out_blocks: usize,
}

/// Draw the transcript using `list` as its virtual-layout cache. Only visible blocks
/// are passed to egui; unmeasured off-screen blocks contribute estimated heights.
pub fn show_transcript(
    ui: &mut Ui,
    model: &mut TranscriptModel,
    list: &mut VirtualList,
    theme: &Theme,
) -> TranscriptOutput {
    // Streaming deltas only mark their block dirty; this is the one parse per frame.
    model.sync_dirty();
    list.set_len(model.len());
    let padding = content_padding(theme);
    let viewport_height = ui.available_height();
    let width = (ui.available_width() - 2.0 * padding.x)
        .max(1.0)
        .min(transcript_column_width(theme));
    let gap = block_gap(theme);
    let sticky = list.stick_to_bottom();
    let previous_scroll = if sticky {
        list.max_scroll(width, viewport_height)
    } else {
        list.scroll_offset()
    };
    let anchor = (!sticky).then(|| list.anchor_at(width, previous_scroll));
    let mut output = TranscriptOutput::default();
    let scroll = ScrollArea::vertical()
        .vertical_scroll_offset(previous_scroll)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            let range = list.visible_range(width, previous_scroll, viewport_height);
            let mut virtual_bottom = range.start_y;
            for index in range.start..range.end {
                virtual_bottom += list.height_at(width, index);
            }
            ui.add_space(range.start_y);
            let mut measurements = Vec::with_capacity(range.end - range.start);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - width).max(0.0) / 2.0);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    for index in range.start..range.end {
                        if let Some(block) = model.blocks_mut().get_mut(index) {
                            let height = show_block(ui, block, theme, &mut output.actions) + gap;
                            measurements.push((index, height));
                            output.laid_out_blocks += 1;
                            if index + 1 < range.end {
                                ui.add_space(gap);
                            }
                        }
                    }
                });
            });
            ui.add_space((range.total_height - virtual_bottom).max(0.0));
            list.measure_many(width, &measurements);
        });
    let reported_scroll = scroll.state.clamped_offset().y;
    let mut final_scroll = reported_scroll;
    if let Some(anchor) = anchor {
        // Correct for measured height changes above the viewport while preserving any
        // scrolling the user did during this frame.
        let anchored_scroll = list.scroll_for_anchor(width, anchor);
        let user_delta = reported_scroll - previous_scroll;
        final_scroll =
            (anchored_scroll + user_delta).clamp(0.0, list.max_scroll(width, viewport_height));
    }
    list.set_scroll_offset(final_scroll);
    list.update_stickiness(width, viewport_height);
    output
}
