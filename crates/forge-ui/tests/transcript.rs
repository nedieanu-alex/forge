//! Focused transcript-engine tests: folding, grouping, markdown, highlighting and
//! virtual layout. No window or GPU is started.

#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::path::Path;
use std::time::{Duration, Instant};

use egui::{Context, Pos2, RawInput, Rect, vec2};
use forge_core::agent::{AgentEvent, AgentMode, TurnId};
use forge_core::engine::{
    EngineEvent, EngineKind, EngineSessionId, TokenUsage, ToolSummary, TurnEnd,
};
use forge_engines::parser::parser_for;
use forge_engines::stream_parser::StreamParser;
use forge_ui::Theme;
use forge_ui::transcript::model::TranscriptModel;
use forge_ui::transcript::{
    Block, MdBlock, SyntaxToken, ToolKind, VirtualList, highlight, is_clickable_link,
    show_transcript,
};

fn turn_started(turn: i64, n: u32, mode: AgentMode) -> AgentEvent {
    AgentEvent::TurnStarted {
        turn: TurnId(turn),
        n,
        mode,
        engine: EngineKind::Claude,
        model: None,
        effort: None,
        prompt: format!("prompt {n}"),
        attachments: Vec::new(),
        approves_plan: None,
        agent: None,
    }
}

fn completed(turn: i64) -> AgentEvent {
    AgentEvent::TurnEnded {
        turn: TurnId(turn),
        end: TurnEnd::Completed { exit_code: Some(0) },
        usage: TokenUsage::default(),
    }
}

fn parse_fixture(kind: EngineKind, relative: &str) -> Vec<EngineEvent> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../forge-engines/tests/fixtures")
        .join(relative);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|err| panic!("read {}: {err}", path.display()));
    let factory = parser_for(kind).expect("parser");
    let mut parser: Box<dyn StreamParser> = factory();
    let mut events = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        events.extend(parser.feed_line(line.as_bytes()).expect("parse line"));
    }
    events.extend(parser.finish().expect("finish parser"));
    events
}

fn fold_fixture(kind: EngineKind, relative: &str) -> TranscriptModel {
    let mut model = TranscriptModel::default();
    model.apply_agent(&turn_started(1, 1, AgentMode::Build));
    for (index, event) in parse_fixture(kind, relative).iter().enumerate() {
        model.apply_engine_at(event, (index as i64 + 1) * 10);
    }
    model.apply_agent(&completed(1));
    model.apply_agent(&AgentEvent::CheckpointCreated {
        n: 1,
        tracked: true,
    });
    model
}

fn fold_fixture_snapshot(kind: EngineKind, relative: &str) -> String {
    fold_fixture(kind, relative).snapshot_lines()
}

#[test]
fn fold_claude_fixture_blocks() {
    insta::assert_snapshot!(fold_fixture_snapshot(
        EngineKind::Claude,
        "claude/read-tool.ndjson"
    ));
}

#[test]
fn fold_codex_fixture_blocks() {
    insta::assert_snapshot!(fold_fixture_snapshot(
        EngineKind::Codex,
        "codex/read-tool.ndjson"
    ));
}

#[test]
fn tool_calls_group_and_summarise() {
    let mut model = TranscriptModel::default();
    model.apply_agent(&turn_started(1, 1, AgentMode::Build));
    for (id, name, start, end) in [
        ("a", "codegraph_search", 100, 220),
        ("b", "Read", 230, 340),
        ("c", "read_file", 350, 500),
    ] {
        assert!(model.apply_engine_at(
            &EngineEvent::ToolCallStarted {
                id: id.to_owned(),
                name: name.to_owned(),
                input_summary: ToolSummary::truncate("input"),
            },
            start,
        ));
        assert!(model.apply_engine_at(
            &EngineEvent::ToolCallEnded {
                id: id.to_owned(),
                is_error: false,
                output_summary: None,
            },
            end,
        ));
    }
    let groups = model
        .blocks()
        .iter()
        .filter_map(|block| match block {
            Block::ToolGroup { group, .. } => Some(group),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(groups.len(), 1, "consecutive calls share one group");
    assert_eq!(groups[0].calls.len(), 3);
    assert_eq!(groups[0].calls[0].kind, ToolKind::IndexQuery);
    assert_eq!(groups[0].calls[1].kind, ToolKind::FileRead);
    assert_eq!(
        groups[0].summary(),
        "Explored the code · 1 index query, 2 file reads · 0.4 s"
    );
}

#[test]
fn plan_text_becomes_plan_card() {
    let mut model = TranscriptModel::default();
    model.apply_agent(&turn_started(1, 1, AgentMode::Plan));
    model.apply_engine(&EngineEvent::TextFinal {
        text: "Here is the plan.\n\n1. Paged query and `?page=` param\n2. Pager component and tests\n3. Review, run checks, merge\n".to_owned(),
    });
    model.apply_agent(&completed(1));
    let card = model.blocks().iter().find_map(|block| match block {
        Block::PlanCard {
            turn_n,
            steps,
            approved,
            ..
        } => Some((*turn_n, steps.clone(), *approved)),
        _ => None,
    });
    let Some((turn_n, steps, approved)) = card else {
        panic!(
            "plan text did not become a card: {}",
            model.snapshot_lines()
        );
    };
    assert_eq!(turn_n, 1);
    assert_eq!(steps.len(), 3);
    assert!(!approved);
    assert!(steps.iter().all(|step| !step.done));
    assert_eq!(steps[0].text, "Paged query and `?page=` param");

    let mut approve = turn_started(2, 2, AgentMode::Build);
    if let AgentEvent::TurnStarted { approves_plan, .. } = &mut approve {
        *approves_plan = Some(1);
    }
    model.apply_agent(&approve);
    let approved_before_build = model.blocks().iter().any(|block| {
        matches!(
            block,
            Block::PlanCard { approved: true, steps, .. } if steps.iter().all(|step| !step.done)
        )
    });
    assert!(approved_before_build, "approval does not tick steps early");
    model.apply_engine(&EngineEvent::TextDelta {
        text: "done".to_owned(),
    });
    model.apply_agent(&completed(2));
    let completed = model.blocks().iter().any(|block| {
        matches!(
            block,
            Block::PlanCard { approved: true, steps, .. } if steps.iter().all(|step| step.done)
        )
    });
    assert!(completed, "completed approved build ticks every step");
}

#[test]
fn streaming_deltas_parse_once_per_frame() {
    use forge_ui::transcript::markdown::PARSE_COUNT;
    use std::sync::atomic::Ordering;

    let mut model = TranscriptModel::default();
    model.apply_agent(&turn_started(1, 1, AgentMode::Build));
    let before = PARSE_COUNT.load(Ordering::SeqCst);
    for i in 0..8 {
        model.apply_engine(&EngineEvent::TextDelta {
            text: format!("chunk {i} "),
        });
    }
    model.sync_dirty();
    let parsed = PARSE_COUNT.load(Ordering::SeqCst) - before;
    assert!(
        parsed <= 2,
        "eight deltas cost {parsed} markdown parses; want at most one frame parse"
    );
    let synced = PARSE_COUNT.load(Ordering::SeqCst);
    model.sync_dirty();
    assert_eq!(
        PARSE_COUNT.load(Ordering::SeqCst),
        synced,
        "a clean frame parses nothing"
    );
}

#[test]
fn ask_turn_gets_cost_footer() {
    let mut model = TranscriptModel::default();
    model.apply_agent(&turn_started(1, 1, AgentMode::Ask));
    model.apply_engine(&EngineEvent::SessionStarted {
        engine: EngineKind::Claude,
        session_id: EngineSessionId::new("session"),
        resume: None,
        model: Some("haiku".to_owned()),
    });
    model.apply_engine(&EngineEvent::TextFinal {
        text: "The answer.".to_owned(),
    });
    model.apply_agent(&AgentEvent::TurnEnded {
        turn: TurnId(1),
        end: TurnEnd::Completed { exit_code: Some(0) },
        usage: TokenUsage {
            input_tokens: Some(1200),
            output_tokens: Some(340),
            cost_usd_micros: Some(3100),
            ..TokenUsage::default()
        },
    });
    assert!(model.blocks().iter().any(|block| matches!(
        block,
        Block::AskFooter { model: Some(model), usage, .. }
            if model == "haiku" && usage.cost_usd_micros == Some(3100)
    )));
}

fn small_turn(model: &mut TranscriptModel, turn: i64, n: u32, checkpoint: u32) {
    model.apply_agent(&turn_started(turn, n, AgentMode::Build));
    model.apply_engine(&EngineEvent::TextFinal {
        text: format!("answer {n}"),
    });
    model.apply_agent(&completed(turn));
    model.apply_agent(&AgentEvent::CheckpointCreated {
        n: checkpoint,
        tracked: true,
    });
}

#[test]
fn rewound_turns_are_marked() {
    let mut model = TranscriptModel::default();
    small_turn(&mut model, 1, 1, 1);
    small_turn(&mut model, 2, 2, 2);
    model.apply_agent(&AgentEvent::SessionRewound { to: 1, restored: 3 });
    let mut first_rewound = None;
    let mut second_rewound = None;
    for block in model.blocks().iter().filter_map(|block| match block {
        Block::Assistant { doc, rewound } => Some((doc.source.clone(), *rewound)),
        _ => None,
    }) {
        if block.0 == "answer 1" {
            first_rewound = Some(block.1);
        }
        if block.0 == "answer 2" {
            second_rewound = Some(block.1);
        }
    }
    assert_eq!(first_rewound, Some(false));
    assert_eq!(second_rewound, Some(true));
    assert!(model.blocks().iter().any(|block| matches!(
        block,
        Block::Notice { text, .. } if text.contains("Rewound to checkpoint 1")
    )));
}

#[test]
fn virtual_list_visible_range_and_anchor() {
    let mut list = VirtualList::new(30.0);
    list.set_len(10_000);
    for index in 0..80 {
        list.measure(index, 700.0, 30.0);
    }
    let range = list.visible_range(700.0, 900.0, 600.0);
    assert!(range.start <= 30, "start {}", range.start);
    assert!(range.end >= 50, "end {}", range.end);
    assert!(range.laid_out <= 25, "laid out {}", range.laid_out);
    assert_eq!(range.total_height, 300_000.0);

    let scroll = 1234.0;
    let anchor = list.anchor_at(700.0, scroll);
    assert_eq!(list.scroll_for_anchor(700.0, anchor), scroll);
    let adjusted = list.measure_anchored(10, 700.0, 230.0, scroll);
    assert_eq!(adjusted, scroll + 200.0);

    let max_scroll = list.max_scroll(700.0, 600.0);
    list.set_scroll_offset(max_scroll);
    list.update_stickiness(700.0, 600.0);
    assert!(list.stick_to_bottom());
    list.set_len(10_001);
    assert_eq!(list.scroll_after_append(700.0, 600.0), 299_630.0);
}

fn md_shape(doc: &forge_ui::transcript::MdDoc) -> String {
    let mut out = String::new();
    for block in &doc.blocks {
        match block {
            MdBlock::Paragraph(inline) => {
                out.push_str("paragraph:");
                for span in inline {
                    out.push_str(&format!(
                        " [{}strong={} emphasis={} code={} link={:?}]",
                        span.text, span.strong, span.emphasis, span.code, span.link
                    ));
                }
                out.push('\n');
            }
            MdBlock::Heading { level, inline } => {
                out.push_str(&format!("heading{}: {}\n", level, inline[0].text));
            }
            MdBlock::Code {
                language,
                code,
                highlighted,
            } => {
                out.push_str(&format!(
                    "code: lang={:?} lines={} plain={}\n",
                    language,
                    code.lines().count(),
                    highlighted.plain
                ));
            }
            MdBlock::List { start, items } => {
                out.push_str(&format!("list: start={:?} items={}\n", start, items.len()));
            }
            MdBlock::Quote(blocks) => out.push_str(&format!("quote: blocks={}\n", blocks.len())),
            MdBlock::Table(table) => out.push_str(&format!(
                "table: columns={} rows={}\n",
                table.head.len(),
                table.rows.len()
            )),
            MdBlock::Rule => out.push_str("rule\n"),
        }
    }
    out
}

#[test]
fn markdown_snapshot_headings_lists_code_tables() {
    let doc = forge_ui::transcript::MdDoc::parse(
        "# Title\n\nText with *emphasis*, **strong** and `inline` code.\n\n- one\n- two\n\n```rust\nfn main() { println!(\"hi\"); }\n```\n\n| A | B |\n|---|---|\n| 1 | 2 |\n",
    );
    insta::assert_snapshot!(md_shape(&doc));
}

#[test]
fn markdown_snapshot_links_and_quotes() {
    let doc = forge_ui::transcript::MdDoc::parse(
        "> quoted text\n\nSee [Forge](https://example.com) and [file](file:///tmp/x).\n",
    );
    insta::assert_snapshot!(md_shape(&doc));
}

#[test]
fn markdown_links_only_http_https() {
    assert!(is_clickable_link("https://example.com"));
    assert!(is_clickable_link("http://example.com"));
    assert!(!is_clickable_link("file:///tmp/x"));
    assert!(!is_clickable_link("javascript:alert(1)"));
    assert!(!is_clickable_link("ftp://example.com"));
}

#[test]
fn highlight_rust_tokens() {
    let highlighted = highlight("rust", "fn main() {\n    let answer = 42;\n}\n");
    assert!(!highlighted.plain, "rust grammar should highlight");
    let has_keyword = highlighted
        .lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .any(|span| span.token == SyntaxToken::Keyword);
    let has_number = highlighted
        .lines
        .iter()
        .flat_map(|line| line.spans.iter())
        .any(|span| span.token == SyntaxToken::Number);
    assert!(has_keyword, "no keyword in {highlighted:?}");
    assert!(has_number, "no number in {highlighted:?}");
}

#[test]
fn unknown_language_is_plain() {
    let highlighted = highlight("made-up-language", "fn main() {}\n");
    assert!(highlighted.plain);
    assert_eq!(highlighted.lines.len(), 1);
}

fn model_10k() -> TranscriptModel {
    let mut model = TranscriptModel::default();
    for index in 0..10_000 {
        model.apply_agent(&turn_started(index + 1, index as u32 + 1, AgentMode::Build));
        model.apply_agent(&completed(index + 1));
    }
    model
}

fn frame_once(
    ctx: &Context,
    model: &mut TranscriptModel,
    list: &mut VirtualList,
    time: f64,
) -> forge_ui::transcript::TranscriptOutput {
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
        time: Some(time),
        ..Default::default()
    };
    let theme = Theme::forge_dark();
    let mut output = None;
    let mut full = ctx.run_ui(input, |ui| {
        output = Some(show_transcript(ui, model, list, &theme));
    });
    let pixels_per_point = full.pixels_per_point;
    let primitives = ctx.tessellate(full.shapes, pixels_per_point);
    full.textures_delta.clear();
    drop(primitives);
    output.expect("transcript frame")
}

#[test]
fn transcript_10k_lays_out_only_visible_blocks() {
    let ctx = Context::default();
    Theme::install_fonts(&ctx);
    Theme::forge_dark().apply(&ctx);
    let mut model = model_10k();
    let mut list = VirtualList::new(30.0);
    let first = frame_once(&ctx, &mut model, &mut list, 0.0);
    let second = frame_once(&ctx, &mut model, &mut list, 0.05);
    assert!(
        first.laid_out_blocks <= 40,
        "first frame laid out {}",
        first.laid_out_blocks
    );
    assert!(
        second.laid_out_blocks <= 40,
        "second frame laid out {}",
        second.laid_out_blocks
    );
}

#[test]
#[ignore = "performance acceptance test: run with cargo nextest run -p forge-ui transcript_10k_frame_budget --run-ignored only --release"]
fn transcript_10k_frame_budget() {
    let ctx = Context::default();
    Theme::install_fonts(&ctx);
    Theme::forge_dark().apply(&ctx);
    let mut model = model_10k();
    let mut list = VirtualList::new(30.0);
    for frame in 0..5 {
        frame_once(&ctx, &mut model, &mut list, frame as f64 * 0.016);
    }
    let mut samples = Vec::new();
    let positions = [0.0, 150_000.0, 299_000.0];
    for round in 0..300 {
        list.set_stick_to_bottom(false);
        list.set_scroll_offset(positions[round % positions.len()]);
        let start = Instant::now();
        frame_once(&ctx, &mut model, &mut list, round as f64 * 0.016);
        samples.push(start.elapsed());
    }
    samples.sort();
    let percentile = |p: usize| samples[samples.len() * p / 100];
    let p95 = percentile(95);
    let p99 = percentile(99);
    eprintln!(
        "transcript 10k headless frame+tessellation over top/middle/bottom: p95={p95:?} p99={p99:?} samples=300"
    );
    assert!(p99 <= Duration::from_millis(16), "p99 {p99:?}");
    assert!(p95 <= Duration::from_millis(8), "p95 {p95:?}");
}

fn painted_texts(shape: &egui::epaint::Shape, out: &mut Vec<(String, Rect)>) {
    match shape {
        egui::epaint::Shape::Text(text) => out.push((
            text.galley.text().to_owned(),
            text.galley.rect.translate(text.pos.to_vec2()),
        )),
        egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| painted_texts(s, out)),
        _ => {}
    }
}

#[test]
fn expanded_tool_row_keeps_the_title_apart_from_its_status() {
    let mut model = TranscriptModel::default();
    model.apply_agent(&turn_started(1, 1, AgentMode::Build));
    assert!(model.apply_engine_at(
        &EngineEvent::ToolCallStarted {
            id: "list".to_owned(),
            name: "Listed .".to_owned(),
            input_summary: ToolSummary::truncate(""),
        },
        100,
    ));
    assert!(model.apply_engine_at(
        &EngineEvent::ToolCallEnded {
            id: "list".to_owned(),
            is_error: false,
            output_summary: Some(ToolSummary::truncate("done")),
        },
        200,
    ));
    model.apply_agent(&completed(1));
    for block in model.blocks_mut() {
        if let Block::ToolGroup { group, .. } = block {
            group.expanded = true;
        }
    }

    let ctx = Context::default();
    Theme::install_fonts(&ctx);
    let theme = Theme::forge_dark();
    theme.apply(&ctx);
    let mut list = VirtualList::new(30.0);
    let mut texts = Vec::new();
    for frame in 0..3 {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            time: Some(frame as f64 * 0.05),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| {
            show_transcript(ui, &mut model, &mut list, &theme);
        });
        full.textures_delta.clear();
        texts.clear();
        for clipped in &full.shapes {
            painted_texts(&clipped.shape, &mut texts);
        }
    }
    let find = |needle: &str| {
        texts
            .iter()
            .find(|(text, _)| text == needle)
            .map(|(_, rect)| *rect)
            .unwrap_or_else(|| panic!("no `{needle}` painted: {texts:?}"))
    };
    let title = find("Listed .");
    let status = find("done");
    let same_line = title.top() < status.bottom() && status.top() < title.bottom();
    assert!(
        !same_line || status.left() - title.right() >= theme.space.s6,
        "title {title:?} and status {status:?} need a visible gap"
    );
}

#[test]
fn a_tool_call_that_has_not_ended_reads_running() {
    let mut model = TranscriptModel::default();
    model.apply_agent(&turn_started(1, 1, AgentMode::Build));
    assert!(model.apply_engine_at(
        &EngineEvent::ToolCallStarted {
            id: "build".to_owned(),
            name: "cargo build".to_owned(),
            input_summary: ToolSummary::truncate(""),
        },
        100,
    ));
    for block in model.blocks_mut() {
        if let Block::ToolGroup { group, .. } = block {
            group.expanded = true;
        }
    }

    let ctx = Context::default();
    Theme::install_fonts(&ctx);
    let theme = Theme::forge_dark();
    theme.apply(&ctx);
    let mut list = VirtualList::new(30.0);
    let mut texts = Vec::new();
    for frame in 0..3 {
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            time: Some(frame as f64 * 0.05),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input, |ui| {
            show_transcript(ui, &mut model, &mut list, &theme);
        });
        full.textures_delta.clear();
        texts.clear();
        for clipped in &full.shapes {
            painted_texts(&clipped.shape, &mut texts);
        }
    }
    let painted: Vec<&str> = texts.iter().map(|(text, _)| text.as_str()).collect();
    assert!(
        painted.contains(&"cargo build"),
        "no title painted: {painted:?}"
    );
    assert!(
        painted.contains(&"running"),
        "no running status: {painted:?}"
    );
    assert!(
        !painted.contains(&"done"),
        "an open call reads done: {painted:?}"
    );
}

fn long_session_state() -> forge_ui::agent::state::AgentState {
    use forge_core::agent::{SessionRow, SessionSettings, SessionStatus};
    use forge_core::{ProjectId, Session, SessionId};

    let now = forge_core::now_ms();
    let id = SessionId(1);
    let mut state = forge_ui::agent::state::AgentState {
        sessions: vec![SessionRow {
            session: Session {
                id,
                project: ProjectId(1),
                title: "s1".to_owned(),
                created_at_ms: now,
            },
            status: SessionStatus::Idle,
            last_active_ms: now,
            checkpoint: None,
            settings: SessionSettings::default(),
        }],
        selected: Some(id),
        ..Default::default()
    };
    let listing = (0..40)
        .map(|line| format!("crates/forge-ui/src/file_{line}.rs"))
        .collect::<Vec<_>>()
        .join("\n");
    let model = &mut state.ui_for(id).model;
    for turn in 1..=6 {
        model.apply_agent(&turn_started(turn, turn as u32, AgentMode::Build));
        model.apply_engine_at(
            &EngineEvent::TextFinal {
                text: format!("Here is the listing:\n\n```text\n{listing}\n```\n\nDone."),
            },
            turn * 100,
        );
        model.apply_agent(&completed(turn));
        model.apply_agent(&AgentEvent::CheckpointCreated {
            n: turn as u32,
            tracked: true,
        });
    }
    state
}

#[test]
fn ide_agent_transcript_scrolls_up_with_the_wheel() {
    use egui::{Event, MouseWheelUnit, TouchPhase};
    use forge_core::SessionId;
    use forge_ui::agent::state::AgentState;
    use forge_ui::drive::{FnUi, HeadlessWindow};
    use forge_ui::ide::right::{RightTab, show_right_panel};
    use std::cell::RefCell;
    use std::rc::Rc;

    let theme = Theme::forge_dark();
    let ctx = Context::default();
    Theme::install_fonts(&ctx);
    theme.apply(&ctx);
    let state = Rc::new(RefCell::new(long_session_state()));
    let shown = state.clone();
    let mut window = HeadlessWindow::new(
        ctx,
        FnUi::new(move |ui| {
            let rect = ui.max_rect();
            let mut tab = RightTab::Agent;
            show_right_panel(ui, &theme, rect, &mut tab, &mut shown.borrow_mut(), false);
        }),
        vec2(430.0, 800.0),
    );
    let offset = |state: &Rc<RefCell<AgentState>>| {
        state.borrow_mut().ui_for(SessionId(1)).list.scroll_offset()
    };
    window.frame(Vec::new());
    state
        .borrow_mut()
        .ui_for(SessionId(1))
        .list
        .set_stick_to_bottom(true);
    for _ in 0..8 {
        window.frame(Vec::new());
    }
    let bottom = offset(&state);
    assert!(bottom > 500.0, "the transcript must overflow, got {bottom}");

    window.frame(vec![Event::PointerMoved(egui::pos2(215.0, 300.0))]);
    window.frame(vec![Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: vec2(0.0, 1.0),
        phase: TouchPhase::Move,
        source: egui::MouseWheelSource::Unknown,
        modifiers: egui::Modifiers::NONE,
    }]);
    for _ in 0..30 {
        window.frame(Vec::new());
    }
    let after = offset(&state);
    assert!(
        after < bottom - 20.0,
        "one wheel notch up did not scroll: {bottom} -> {after}"
    );
}
