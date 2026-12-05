//! Markdown parsing and egui rendering for assistant messages.
//!
//! `MdDoc` is a cached, theme-independent document. Rendering reads the active theme
//! every frame; parsing and syntax highlighting happen once per assistant block.

use egui::{CornerRadius, Frame, Margin, RichText, Stroke, Ui, vec2};
use std::sync::atomic::{AtomicU64, Ordering};

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

use crate::theme::{Theme, font_semibold};
use crate::transcript::highlight::{HighlightedCode, SyntaxToken, highlight};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MdInline {
    pub text: String,
    pub strong: bool,
    pub emphasis: bool,
    pub code: bool,
    /// Link destination. Only http/https links are clickable when rendered.
    pub link: Option<String>,
}

impl MdInline {
    fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            strong: false,
            emphasis: false,
            code: false,
            link: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct MdListItem {
    pub blocks: Vec<MdBlock>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MdTable {
    pub head: Vec<Vec<MdInline>>,
    pub rows: Vec<Vec<Vec<MdInline>>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum MdBlock {
    Paragraph(Vec<MdInline>),
    /// A heading, level 1-6.
    Heading {
        level: u8,
        inline: Vec<MdInline>,
    },
    /// A fenced or indented code block. Highlighting is computed at parse time.
    Code {
        language: Option<String>,
        code: String,
        highlighted: HighlightedCode,
    },
    List {
        /// First number for an ordered list.
        start: Option<u64>,
        items: Vec<MdListItem>,
    },
    Quote(Vec<MdBlock>),
    Table(MdTable),
    Rule,
}

/// A parsed markdown document.
///
/// Streaming deltas mutate `source` and only mark the document dirty; the blocks are
/// reparsed lazily by `sync`, at most once per frame from the render path.
#[derive(Debug, Clone)]
pub struct MdDoc {
    pub source: String,
    /// Parsed blocks. Stale while `dirty` is set; call `sync` before reading.
    pub blocks: Vec<MdBlock>,
    dirty: bool,
}

impl PartialEq for MdDoc {
    fn eq(&self, other: &Self) -> bool {
        // Dirtyness is a cache detail, not document content.
        self.source == other.source && self.blocks == other.blocks
    }
}

/// Total markdown parses ever run, for tests that count parse work.
#[doc(hidden)]
pub static PARSE_COUNT: AtomicU64 = AtomicU64::new(0);

impl MdDoc {
    /// Parse markdown with tables and strikethrough enabled.
    pub fn parse(source: &str) -> Self {
        let blocks = parse_markdown(source);
        MdDoc {
            source: source.to_owned(),
            blocks,
            dirty: false,
        }
    }

    /// Append streaming text without reparsing.
    pub fn append_str(&mut self, delta: &str) {
        self.source.push_str(delta);
        self.dirty = true;
    }

    /// Replace the whole text without reparsing.
    pub fn replace_source(&mut self, text: &str) {
        self.source.clear();
        self.source.push_str(text);
        self.dirty = true;
    }

    /// Reparse when dirty. Returns whether a parse ran.
    pub fn sync(&mut self) -> bool {
        if !self.dirty {
            return false;
        }
        self.blocks = parse_markdown(&self.source);
        self.dirty = false;
        true
    }
}

fn parse_markdown(source: &str) -> Vec<MdBlock> {
    PARSE_COUNT.fetch_add(1, Ordering::SeqCst);
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    let events: Vec<Event<'static>> = Parser::new_ext(source, options)
        .map(Event::into_static)
        .collect();
    let mut pos = 0usize;
    parse_blocks(&events, &mut pos, None)
}

fn parse_blocks(events: &[Event<'static>], pos: &mut usize, end: Option<TagEnd>) -> Vec<MdBlock> {
    let mut out = Vec::new();
    while *pos < events.len() {
        if let Event::End(tag) = &events[*pos]
            && Some(*tag) == end
        {
            *pos += 1;
            break;
        }
        match &events[*pos] {
            Event::Start(Tag::Paragraph) => {
                *pos += 1;
                out.push(MdBlock::Paragraph(parse_inlines(
                    events,
                    pos,
                    Some(TagEnd::Paragraph),
                )));
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let tag_level = *level;
                let level = heading_level(tag_level);
                *pos += 1;
                let inline = parse_inlines(events, pos, Some(TagEnd::Heading(tag_level)));
                out.push(MdBlock::Heading { level, inline });
            }
            Event::Start(Tag::BlockQuote(_)) => {
                *pos += 1;
                out.push(MdBlock::Quote(parse_blocks(
                    events,
                    pos,
                    Some(TagEnd::BlockQuote(None)),
                )));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(lang) if !lang.is_empty() => Some(lang.to_string()),
                    _ => None,
                };
                *pos += 1;
                let mut code = String::new();
                while *pos < events.len() {
                    match &events[*pos] {
                        Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                            code.push_str(text);
                            *pos += 1;
                        }
                        Event::End(TagEnd::CodeBlock) => {
                            *pos += 1;
                            break;
                        }
                        _ => *pos += 1,
                    }
                }
                let highlighted = highlight(language.as_deref().unwrap_or(""), &code);
                out.push(MdBlock::Code {
                    language,
                    code,
                    highlighted,
                });
            }
            Event::Start(Tag::List(start)) => {
                let start = *start;
                *pos += 1;
                let mut items = Vec::new();
                while *pos < events.len() {
                    match &events[*pos] {
                        Event::Start(Tag::Item) => {
                            *pos += 1;
                            items.push(MdListItem {
                                blocks: parse_blocks(events, pos, Some(TagEnd::Item)),
                            });
                        }
                        Event::End(TagEnd::List(_)) => {
                            *pos += 1;
                            break;
                        }
                        _ => *pos += 1,
                    }
                }
                out.push(MdBlock::List { start, items });
            }
            Event::Start(Tag::Table(_)) => {
                *pos += 1;
                out.push(parse_table(events, pos));
            }
            Event::Start(Tag::HtmlBlock) => {
                *pos += 1;
                let mut text = String::new();
                while *pos < events.len() {
                    match &events[*pos] {
                        Event::Html(html) => {
                            text.push_str(html);
                            *pos += 1;
                        }
                        Event::End(TagEnd::HtmlBlock) => {
                            *pos += 1;
                            break;
                        }
                        _ => *pos += 1,
                    }
                }
                if !text.trim().is_empty() {
                    out.push(MdBlock::Paragraph(vec![MdInline::plain(text.trim_end())]));
                }
            }
            event if is_inline(event) => {
                let inline = parse_inlines(events, pos, None);
                if inline.iter().any(|span| !span.text.trim().is_empty()) {
                    out.push(MdBlock::Paragraph(inline));
                }
            }
            Event::Start(_) => *pos += 1,
            Event::End(_) => *pos += 1,
            Event::Rule => {
                out.push(MdBlock::Rule);
                *pos += 1;
            }
            Event::Html(html) => {
                out.push(MdBlock::Paragraph(vec![MdInline::plain(html.to_string())]));
                *pos += 1;
            }
            _ => *pos += 1,
        }
    }
    out
}

fn parse_table(events: &[Event<'static>], pos: &mut usize) -> MdBlock {
    let mut head = Vec::new();
    let mut rows = Vec::new();
    while *pos < events.len() {
        match &events[*pos] {
            Event::Start(Tag::TableHead) => {
                *pos += 1;
                head = parse_table_row(events, pos, TagEnd::TableHead);
            }
            Event::Start(Tag::TableRow) => {
                *pos += 1;
                rows.push(parse_table_row(events, pos, TagEnd::TableRow));
            }
            Event::End(TagEnd::Table) => {
                *pos += 1;
                break;
            }
            _ => *pos += 1,
        }
    }
    MdBlock::Table(MdTable { head, rows })
}

fn parse_table_row(
    events: &[Event<'static>],
    pos: &mut usize,
    row_end: TagEnd,
) -> Vec<Vec<MdInline>> {
    let mut cells = Vec::new();
    while *pos < events.len() {
        match &events[*pos] {
            Event::Start(Tag::TableCell) => {
                *pos += 1;
                cells.push(parse_inlines(events, pos, Some(TagEnd::TableCell)));
            }
            Event::End(tag) if *tag == row_end => {
                *pos += 1;
                break;
            }
            _ => *pos += 1,
        }
    }
    cells
}

#[derive(Clone, Default)]
struct InlineStyle {
    strong: bool,
    emphasis: bool,
    link: Option<String>,
}

fn push_inline(out: &mut Vec<MdInline>, text: &str, style: &InlineStyle, code: bool) {
    if text.is_empty() {
        return;
    }
    let inline = MdInline {
        text: text.to_owned(),
        strong: style.strong,
        emphasis: style.emphasis,
        code,
        link: style.link.clone(),
    };
    if let Some(last) = out.last_mut()
        && last.strong == inline.strong
        && last.emphasis == inline.emphasis
        && last.code == inline.code
        && last.link == inline.link
    {
        last.text.push_str(&inline.text);
    } else {
        out.push(inline);
    }
}

fn is_inline(event: &Event<'_>) -> bool {
    matches!(
        event,
        Event::Text(_)
            | Event::Code(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::InlineHtml(_)
            | Event::Start(
                Tag::Strong
                    | Tag::Emphasis
                    | Tag::Strikethrough
                    | Tag::Link { .. }
                    | Tag::Image { .. }
            )
            | Event::End(
                TagEnd::Strong
                    | TagEnd::Emphasis
                    | TagEnd::Strikethrough
                    | TagEnd::Link
                    | TagEnd::Image
            )
    )
}

/// Collect inline spans up to `end`, or with `None` up to the first block-level event
/// (tight list items carry their text without a paragraph).
fn parse_inlines(events: &[Event<'static>], pos: &mut usize, end: Option<TagEnd>) -> Vec<MdInline> {
    let mut out = Vec::new();
    let mut style = InlineStyle::default();
    let mut stack = Vec::new();
    while *pos < events.len() {
        if end.is_none() && !is_inline(&events[*pos]) {
            break;
        }
        match &events[*pos] {
            Event::End(tag) if Some(*tag) == end => {
                *pos += 1;
                break;
            }
            Event::Start(Tag::Strong) => {
                stack.push(style.clone());
                style.strong = true;
                *pos += 1;
            }
            Event::Start(Tag::Emphasis) => {
                stack.push(style.clone());
                style.emphasis = true;
                *pos += 1;
            }
            Event::Start(Tag::Strikethrough) => {
                stack.push(style.clone());
                *pos += 1;
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                stack.push(style.clone());
                style.link = Some(dest_url.to_string());
                *pos += 1;
            }
            Event::Start(Tag::Image { .. }) => {
                stack.push(style.clone());
                *pos += 1;
            }
            Event::End(TagEnd::Strong)
            | Event::End(TagEnd::Emphasis)
            | Event::End(TagEnd::Strikethrough)
            | Event::End(TagEnd::Link)
            | Event::End(TagEnd::Image) => {
                style = stack.pop().unwrap_or_default();
                *pos += 1;
            }
            Event::Text(text) => {
                push_inline(&mut out, text, &style, false);
                *pos += 1;
            }
            Event::Code(code) => {
                push_inline(&mut out, code, &style, true);
                *pos += 1;
            }
            Event::SoftBreak | Event::HardBreak => {
                push_inline(&mut out, "\n", &style, false);
                *pos += 1;
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                push_inline(&mut out, html, &style, false);
                *pos += 1;
            }
            _ => *pos += 1,
        }
    }
    out
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

pub fn is_clickable_link(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

fn syntax_colour(token: SyntaxToken, theme: &Theme) -> egui::Color32 {
    let s = theme.syntax;
    match token {
        SyntaxToken::Keyword => s.keyword,
        SyntaxToken::String => s.string,
        SyntaxToken::Function => s.function,
        SyntaxToken::Comment => s.comment,
        SyntaxToken::Number => s.number,
        SyntaxToken::Text => s.text,
    }
}

fn render_inline(ui: &mut Ui, inline: &[MdInline], theme: &Theme, size: f32) {
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for span in inline {
            let mut text = RichText::new(span.text.clone()).size(size);
            if span.strong {
                text = text.font(font_semibold(size));
            }
            if span.emphasis {
                text = text.italics();
            }
            if span.code {
                text = text.monospace().size(theme.text.mono);
            }
            if let Some(url) = &span.link {
                if is_clickable_link(url) {
                    ui.hyperlink_to(text, url);
                } else {
                    ui.label(text.color(theme.colors.text));
                }
            } else if span.code {
                ui.label(text.color(theme.colors.text_2));
            } else {
                ui.label(text.color(theme.colors.text));
            }
        }
    });
}

fn render_code(ui: &mut Ui, code: &str, highlighted: &HighlightedCode, theme: &Theme) {
    Frame::new()
        .fill(theme.colors.surface)
        .stroke(Stroke::new(1.0, theme.colors.border_strong))
        .corner_radius(CornerRadius::same(theme.radii.r8))
        .inner_margin(Margin::symmetric(
            theme.space.s10 as i8,
            theme.space.s8 as i8,
        ))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
            for (line, spans) in code.lines().zip(&highlighted.lines) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for span in &spans.spans {
                        let text = line.get(span.start..span.end).unwrap_or("");
                        ui.label(
                            RichText::new(text)
                                .monospace()
                                .size(theme.text.mono)
                                .color(syntax_colour(span.token, theme)),
                        );
                    }
                    if line.is_empty() {
                        ui.label(" ");
                    }
                });
            }
        });
}

fn render_blocks(ui: &mut Ui, blocks: &[MdBlock], theme: &Theme) {
    for block in blocks {
        match block {
            MdBlock::Paragraph(inline) => {
                render_inline(ui, inline, theme, theme.text.base);
            }
            MdBlock::Heading { level, inline } => {
                let size = match level {
                    1 => theme.text.page_title,
                    2 => theme.text.session_title,
                    _ => theme.text.base,
                };
                ui.add_space(theme.space.s4);
                render_inline(ui, inline, theme, size);
            }
            MdBlock::Code {
                code, highlighted, ..
            } => {
                render_code(ui, code, highlighted, theme);
            }
            MdBlock::List { start, items } => {
                for (index, item) in items.iter().enumerate() {
                    ui.horizontal_top(|ui| {
                        ui.add_space(theme.space.s10);
                        let marker = start.map_or_else(
                            || "•".to_owned(),
                            |first| format!("{}.", first + index as u64),
                        );
                        ui.label(RichText::new(marker).color(theme.colors.text_muted));
                        ui.add_space(theme.space.s6);
                        ui.vertical(|ui| render_blocks(ui, &item.blocks, theme));
                    });
                }
            }
            MdBlock::Quote(blocks) => {
                Frame::new()
                    .stroke(Stroke::new(1.0, theme.colors.border_strong))
                    .inner_margin(Margin::symmetric(
                        theme.space.s8 as i8,
                        theme.space.s4 as i8,
                    ))
                    .show(ui, |ui| render_blocks(ui, blocks, theme));
            }
            MdBlock::Table(table) => {
                egui::Grid::new(ui.next_auto_id())
                    .num_columns(table.head.len().max(1))
                    .show(ui, |ui| {
                        for cell in &table.head {
                            render_inline(ui, cell, theme, theme.text.small);
                        }
                        ui.end_row();
                        for row in &table.rows {
                            for cell in row {
                                render_inline(ui, cell, theme, theme.text.small);
                            }
                            ui.end_row();
                        }
                    });
            }
            MdBlock::Rule => {
                ui.separator();
            }
        }
    }
}

pub fn render_markdown(ui: &mut Ui, doc: &MdDoc, theme: &Theme) {
    render_blocks(ui, &doc.blocks, theme);
}

fn inline_text(inline: &[MdInline]) -> usize {
    inline.iter().map(|span| span.text.chars().count()).sum()
}

fn estimated_lines(chars: usize, width: f32, theme: &Theme) -> f32 {
    let usable = width.max(1.0);
    let chars_per_line = (usable / (theme.text.base * 0.55)).max(1.0);
    (chars as f32 / chars_per_line).ceil().max(1.0)
}

/// Conservative height estimate used before egui has measured a block.
pub fn estimate_height(doc: &MdDoc, width: f32, theme: &Theme) -> f32 {
    let line_height = theme.text.base * theme.text.line;
    let mut height = 0.0;
    for block in &doc.blocks {
        height += match block {
            MdBlock::Paragraph(inline) => {
                estimated_lines(inline_text(inline), width, theme) * line_height
            }
            MdBlock::Heading { inline, .. } => {
                estimated_lines(inline_text(inline), width, theme) * line_height + theme.space.s4
            }
            MdBlock::Code { code, .. } => {
                code.lines().count().max(1) as f32 * theme.text.mono * theme.text.line
                    + 2.0 * theme.space.s8
            }
            MdBlock::List { items, .. } => items
                .iter()
                .map(|item| {
                    item.blocks
                        .iter()
                        .map(|nested| match nested {
                            MdBlock::Paragraph(inline) => {
                                estimated_lines(inline_text(inline), width, theme) * line_height
                            }
                            _ => line_height,
                        })
                        .sum::<f32>()
                })
                .sum(),
            MdBlock::Quote(blocks) => blocks.len().max(1) as f32 * line_height,
            MdBlock::Table(table) => (table.rows.len() + 1) as f32 * line_height,
            MdBlock::Rule => theme.space.s12,
        } + theme.space.s4;
    }
    height.max(line_height)
}
