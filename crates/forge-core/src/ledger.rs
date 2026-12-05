use serde::{Deserialize, Serialize};

use crate::ipc_session::TranscriptTurn;
use crate::{SessionId, UnixMs};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    pub goal: String,
    pub phase: String,
    #[serde(default)]
    pub phase_reason: Option<String>,
    pub next: String,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub questions: Vec<String>,
    #[serde(default)]
    pub files: Vec<String>,
    #[serde(default)]
    pub tried: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerView {
    pub session: SessionId,
    pub rev: u64,
    pub updated_ms: UnixMs,
    pub ledger: Ledger,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerPatch {
    #[serde(default)]
    pub goal: Option<String>,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub next: Option<String>,
    #[serde(default)]
    pub add_decisions: Vec<String>,
    #[serde(default)]
    pub add_questions: Vec<String>,
    #[serde(default)]
    pub resolve_questions: Vec<u32>,
    #[serde(default)]
    pub files: Option<Vec<String>>,
    #[serde(default)]
    pub add_tried: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LedgerLimits;

impl LedgerLimits {
    pub const GOAL: usize = 300;
    pub const PHASE: usize = 40;
    pub const REASON: usize = 200;
    pub const NEXT: usize = 300;
    pub const ITEM: usize = 200;
    pub const DECISIONS: usize = 30;
    pub const QUESTIONS: usize = 20;
    pub const FILES: usize = 30;
    pub const TRIED: usize = 20;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LedgerError {
    #[error("a phase change needs a reason")]
    PhaseNeedsReason,
    #[error("no open question #{0}")]
    QuestionNotFound(u32),
    #[error("{field} is at most {max} characters")]
    TooLong { field: &'static str, max: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "seed", rename_all = "snake_case")]
pub enum SeedKind {
    Handoff { from: SessionId, title: String },
    Fork { from: SessionId },
    Compact { epoch_turn: u32 },
}

const SEED_MAX_BYTES: usize = 6_000;
const LINE_MAX_BYTES: usize = 160;
const SEED_TURNS: usize = 3;
const SEED_BRIEF_BYTES: usize = 1_500;
const SEED_FILES_BYTES: usize = 600;
const SEED_TITLE_CHARS: usize = 80;
const SEED_PROMPT_CHARS: usize = 200;
const SEED_ANSWER_CHARS: usize = 300;
const NOT_SET: &str = "(not set)";

fn one_line(text: &str) -> String {
    let spaced: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut_chars(text: &str, max: usize) -> String {
    let line = one_line(text);
    if line.chars().count() <= max {
        return line;
    }
    let keep: String = line.chars().take(max.saturating_sub(1)).collect();
    format!("{}\u{2026}", keep.trim_end())
}

fn cut_marked(text: &str, max: usize) -> String {
    let line = one_line(text);
    if line.chars().count() <= max {
        return line;
    }
    let keep: String = line.chars().take(max).collect();
    format!("{}\u{2026} (cut)", keep.trim_end())
}

fn cut_bytes(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_string();
    }
    let mut end = max.saturating_sub('\u{2026}'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\u{2026}", &text[..end])
}

fn checked(text: &str, field: &'static str, max: usize) -> Result<String, LedgerError> {
    let line = one_line(text);
    if line.chars().count() > max {
        return Err(LedgerError::TooLong { field, max });
    }
    Ok(line)
}

fn clamp_list(list: &mut Vec<String>, cap: usize) -> u32 {
    for item in list.iter_mut() {
        *item = cut_chars(item, LedgerLimits::ITEM);
    }
    list.retain(|item| !item.is_empty());
    let extra = list.len().saturating_sub(cap);
    list.drain(..extra);
    u32::try_from(extra).unwrap_or(u32::MAX)
}

fn add_bounded(
    list: &mut Vec<String>,
    items: &[String],
    field: &'static str,
    cap: usize,
) -> Result<u32, LedgerError> {
    for item in items {
        let line = checked(item, field, LedgerLimits::ITEM)?;
        if !line.is_empty() {
            list.push(line);
        }
    }
    Ok(clamp_list(list, cap))
}

impl Ledger {
    pub fn apply(&mut self, patch: &LedgerPatch) -> Result<u32, LedgerError> {
        let mut next = self.clone();
        let dropped = next.apply_in_place(patch)?;
        *self = next;
        Ok(dropped)
    }

    fn apply_in_place(&mut self, patch: &LedgerPatch) -> Result<u32, LedgerError> {
        let mut dropped = 0;
        if let Some(goal) = &patch.goal {
            self.goal = checked(goal, "goal", LedgerLimits::GOAL)?;
        }
        if let Some(next) = &patch.next {
            self.next = checked(next, "next", LedgerLimits::NEXT)?;
        }
        let reason = match &patch.reason {
            Some(reason) => Some(checked(reason, "reason", LedgerLimits::REASON)?),
            None => None,
        }
        .filter(|reason| !reason.is_empty());
        match &patch.phase {
            Some(phase) => {
                let phase = checked(phase, "phase", LedgerLimits::PHASE)?;
                if phase != self.phase {
                    if !self.phase.is_empty() && reason.is_none() {
                        return Err(LedgerError::PhaseNeedsReason);
                    }
                    self.phase = phase;
                    self.phase_reason = reason;
                } else if reason.is_some() {
                    self.phase_reason = reason;
                }
            }
            None => {
                if reason.is_some() {
                    self.phase_reason = reason;
                }
            }
        }
        let mut resolved = patch.resolve_questions.clone();
        resolved.sort_unstable();
        resolved.dedup();
        for number in &resolved {
            let found = usize::try_from(*number)
                .ok()
                .is_some_and(|n| n >= 1 && n <= self.questions.len());
            if !found {
                return Err(LedgerError::QuestionNotFound(*number));
            }
        }
        for number in resolved.iter().rev() {
            if let Ok(index) = usize::try_from(*number) {
                self.questions.remove(index - 1);
            }
        }
        dropped += add_bounded(
            &mut self.decisions,
            &patch.add_decisions,
            "decision",
            LedgerLimits::DECISIONS,
        )?;
        dropped += add_bounded(
            &mut self.questions,
            &patch.add_questions,
            "question",
            LedgerLimits::QUESTIONS,
        )?;
        if let Some(files) = &patch.files {
            let mut list = Vec::new();
            dropped += add_bounded(&mut list, files, "file", LedgerLimits::FILES)?;
            self.files = list;
        }
        dropped += add_bounded(
            &mut self.tried,
            &patch.add_tried,
            "tried",
            LedgerLimits::TRIED,
        )?;
        Ok(dropped)
    }

    pub fn clamp(&mut self) {
        self.goal = cut_chars(&self.goal, LedgerLimits::GOAL);
        self.phase = cut_chars(&self.phase, LedgerLimits::PHASE);
        self.next = cut_chars(&self.next, LedgerLimits::NEXT);
        self.phase_reason = self
            .phase_reason
            .as_deref()
            .map(|r| cut_chars(r, LedgerLimits::REASON))
            .filter(|r| !r.is_empty());
        clamp_list(&mut self.decisions, LedgerLimits::DECISIONS);
        clamp_list(&mut self.questions, LedgerLimits::QUESTIONS);
        clamp_list(&mut self.files, LedgerLimits::FILES);
        clamp_list(&mut self.tried, LedgerLimits::TRIED);
    }
}

fn or_not_set(text: &str) -> &str {
    if text.is_empty() { NOT_SET } else { text }
}

fn ago(now_ms: UnixMs, then_ms: UnixMs) -> String {
    let seconds = now_ms.saturating_sub(then_ms).max(0) / 1_000;
    match seconds {
        0..=59 => "just now".to_string(),
        60..=3_599 => format!("{}m ago", seconds / 60),
        3_600..=86_399 => format!("{}h ago", seconds / 3_600),
        _ => format!("{}d ago", seconds / 86_400),
    }
}

fn clamped(view: &LedgerView) -> Ledger {
    let mut ledger = view.ledger.clone();
    ledger.clamp();
    ledger
}

pub fn render_ledger(view: &LedgerView, now_ms: UnixMs) -> String {
    let ledger = clamped(view);
    let mut out = format!(
        "ledger \u{b7} session #{} \u{b7} rev {} \u{b7} updated {}\ngoal: {}\n",
        view.session.0,
        view.rev,
        ago(now_ms, view.updated_ms),
        or_not_set(&ledger.goal),
    );
    out.push_str(&format!("phase: {}", or_not_set(&ledger.phase)));
    if let Some(reason) = &ledger.phase_reason {
        out.push_str(&format!(" (\"{reason}\")"));
    }
    out.push_str(&format!("\nnext: {}\n", or_not_set(&ledger.next)));
    for (title, items) in [
        ("decisions", &ledger.decisions),
        ("questions", &ledger.questions),
    ] {
        if !items.is_empty() {
            out.push_str(&format!("{title}:\n"));
            for (index, item) in items.iter().enumerate() {
                out.push_str(&format!("  {}. {item}\n", index + 1));
            }
        }
    }
    if !ledger.files.is_empty() {
        out.push_str(&format!("files: {}\n", ledger.files.join(", ")));
    }
    if !ledger.tried.is_empty() {
        out.push_str("tried:\n");
        for (index, item) in ledger.tried.iter().enumerate() {
            out.push_str(&format!("  {}. {item}\n", index + 1));
        }
    }
    out.truncate(out.trim_end().len());
    out
}

pub fn ledger_line(view: &LedgerView) -> String {
    let ledger = clamped(view);
    let line = format!(
        "ledger rev {} \u{b7} {} \u{b7} next: {}",
        view.rev,
        or_not_set(&ledger.phase),
        or_not_set(&ledger.next),
    );
    cut_bytes(&line, LINE_MAX_BYTES)
}

fn seed_header(kind: &SeedKind) -> String {
    match kind {
        SeedKind::Handoff { from, title } => format!(
            "[forge] hand-off from session #{} \"{}\". You start fresh; this is what it knew.",
            from.0,
            cut_chars(title, SEED_TITLE_CHARS),
        ),
        SeedKind::Fork { from } => format!(
            "[forge] this session is a fork of session #{}. You start fresh; this is what it knew.",
            from.0,
        ),
        SeedKind::Compact { epoch_turn } => format!(
            "[forge] this session was compacted: the engine conversation restarted at turn {epoch_turn}.",
        ),
    }
}

fn seed_footer(kind: &SeedKind) -> String {
    let keep = "Keep this ledger current with session.ledger.patch.";
    match kind {
        SeedKind::Handoff { from, .. } | SeedKind::Fork { from } => format!(
            "{keep} Read session #{0} only if this is not enough: forge_read(\"session.transcript\", {{\"session\": {0}}}).",
            from.0,
        ),
        SeedKind::Compact { .. } => keep.to_string(),
    }
}

struct Budget(usize);

impl Budget {
    fn take(&mut self, line: &str) -> bool {
        let cost = line.len() + 1;
        if cost > self.0 {
            return false;
        }
        self.0 -= cost;
        true
    }
}

fn fit_section(budget: &mut Budget, out: &mut Vec<String>, title: &str, items: Vec<String>) {
    if items.is_empty() || !budget.take(title) {
        return;
    }
    out.push(title.to_string());
    let total = items.len();
    let mut shown = 0;
    for item in items {
        if !budget.take(&item) {
            break;
        }
        out.push(item);
        shown += 1;
    }
    if shown < total {
        out.push(format!("- ({} more cut)", total - shown));
    }
}

pub fn seed_text(
    kind: &SeedKind,
    ledger: Option<&LedgerView>,
    last_turns: &[TranscriptTurn],
    brief: Option<&str>,
) -> String {
    let header = seed_header(kind);
    let footer = seed_footer(kind);
    let brief_line = brief
        .map(|b| cut_bytes(&one_line(b), SEED_BRIEF_BYTES))
        .filter(|b| !b.is_empty())
        .map(|b| format!("brief: {b}"));
    let mut core = Vec::new();
    let mut decisions = Vec::new();
    let mut questions = Vec::new();
    let mut files = Vec::new();
    match ledger {
        Some(view) => {
            let ledger = clamped(view);
            core.push(format!("ledger rev {}", view.rev));
            core.push(format!("goal: {}", or_not_set(&ledger.goal)));
            core.push(format!("phase: {}", or_not_set(&ledger.phase)));
            core.push(format!("next: {}", or_not_set(&ledger.next)));
            decisions = ledger.decisions.iter().map(|d| format!("- {d}")).collect();
            questions = ledger.questions.iter().map(|q| format!("- {q}")).collect();
            if !ledger.files.is_empty() {
                let line = format!("files: {}", ledger.files.join(", "));
                files.push(cut_bytes(&line, SEED_FILES_BYTES));
            }
        }
        None => core
            .push("no ledger was kept; the brief and the last turns are all there is".to_string()),
    }
    let turns: Vec<String> = last_turns
        .iter()
        .skip(last_turns.len().saturating_sub(SEED_TURNS))
        .map(|turn| {
            format!(
                "- turn {} \u{b7} you: {} \u{b7} answer: {}",
                turn.n,
                cut_marked(&turn.prompt, SEED_PROMPT_CHARS),
                cut_marked(&turn.answer, SEED_ANSWER_CHARS),
            )
        })
        .collect();
    let mut budget = Budget(SEED_MAX_BYTES);
    budget.take(&header);
    for line in core.iter().chain(brief_line.iter()).chain([&footer]) {
        budget.take(line);
    }
    let mut lines = vec![header];
    lines.extend(core);
    fit_section(&mut budget, &mut lines, "decisions:", decisions);
    fit_section(&mut budget, &mut lines, "questions:", questions);
    lines.extend(files.into_iter().filter(|f| budget.take(f)));
    fit_section(&mut budget, &mut lines, "last turns:", turns);
    lines.extend(brief_line);
    lines.push(footer);
    cut_bytes(&lines.join("\n"), SEED_MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::AgentMode;

    fn sample_view() -> LedgerView {
        LedgerView {
            session: SessionId(42),
            rev: 7,
            updated_ms: 1_000_000,
            ledger: Ledger {
                goal: "Make the terminal keep focus after Enter".into(),
                phase: "implementing".into(),
                phase_reason: Some("plan approved by the user".into()),
                next: "run cargo nextest -p forge-ui terminal".into(),
                decisions: vec!["keep focus in TerminalView::show, not in Shell".into()],
                questions: vec!["should Esc release focus?".into()],
                files: vec![
                    "crates/forge-ui/src/ide/terminal_view.rs".into(),
                    "crates/forge-ui/tests/terminal.rs".into(),
                ],
                tried: vec!["request_focus in shell.rs - lost on tab switch".into()],
            },
        }
    }

    fn sample_turn(n: u32, prompt: &str, answer: &str) -> TranscriptTurn {
        TranscriptTurn {
            n,
            mode: AgentMode::Build,
            engine: "claude".into(),
            prompt: prompt.into(),
            answer: answer.into(),
            tools: Vec::new(),
            outcome: None,
            input_tokens: None,
            output_tokens: None,
            started_ms: 0,
        }
    }

    fn handoff_kind() -> SeedKind {
        SeedKind::Handoff {
            from: SessionId(42),
            title: "Make the terminal keep focus".into(),
        }
    }

    #[test]
    fn phase_change_needs_a_reason() {
        let mut ledger = sample_view().ledger;
        let before = ledger.clone();
        let patch = LedgerPatch {
            phase: Some("testing".into()),
            next: Some("changed too".into()),
            ..LedgerPatch::default()
        };
        assert_eq!(ledger.apply(&patch), Err(LedgerError::PhaseNeedsReason));
        assert_eq!(ledger, before);
        let blank = LedgerPatch {
            reason: Some("   ".into()),
            ..patch.clone()
        };
        assert_eq!(ledger.apply(&blank), Err(LedgerError::PhaseNeedsReason));
        let ok = LedgerPatch {
            reason: Some("fix done".into()),
            ..patch
        };
        assert_eq!(ledger.apply(&ok), Ok(0));
        assert_eq!(ledger.phase, "testing");
        assert_eq!(ledger.phase_reason.as_deref(), Some("fix done"));
        assert_eq!(ledger.next, "changed too");
        let same = LedgerPatch {
            phase: Some("testing".into()),
            ..LedgerPatch::default()
        };
        assert_eq!(ledger.apply(&same), Ok(0));
        let mut fresh = Ledger::default();
        let first = LedgerPatch {
            phase: Some("planning".into()),
            ..LedgerPatch::default()
        };
        assert_eq!(fresh.apply(&first), Ok(0));
        assert_eq!(fresh.phase, "planning");
    }

    #[test]
    fn apply_adds_resolves_and_drops_oldest_past_the_bounds() {
        let mut ledger = Ledger {
            questions: vec!["a".into(), "b".into(), "c".into()],
            ..Ledger::default()
        };
        let resolve = LedgerPatch {
            resolve_questions: vec![2, 2],
            add_questions: vec!["d".into()],
            ..LedgerPatch::default()
        };
        assert_eq!(ledger.apply(&resolve), Ok(0));
        assert_eq!(ledger.questions, ["a", "c", "d"]);
        let missing = LedgerPatch {
            resolve_questions: vec![1, 9],
            add_decisions: vec!["kept out".into()],
            ..LedgerPatch::default()
        };
        assert_eq!(
            ledger.apply(&missing),
            Err(LedgerError::QuestionNotFound(9))
        );
        assert_eq!(ledger.questions, ["a", "c", "d"]);
        assert!(ledger.decisions.is_empty());
        let zero = LedgerPatch {
            resolve_questions: vec![0],
            ..LedgerPatch::default()
        };
        assert_eq!(ledger.apply(&zero), Err(LedgerError::QuestionNotFound(0)));

        let many = |prefix: &str, n: usize| -> Vec<String> {
            (0..n).map(|i| format!("{prefix} {i}")).collect()
        };
        let overflow = LedgerPatch {
            add_decisions: many("decision", 33),
            add_questions: many("question", 20),
            files: Some(many("file", 32)),
            add_tried: many("tried", 21),
            ..LedgerPatch::default()
        };
        assert_eq!(ledger.apply(&overflow), Ok(3 + 3 + 2 + 1));
        assert_eq!(ledger.decisions.len(), LedgerLimits::DECISIONS);
        assert_eq!(
            ledger.decisions.first().map(String::as_str),
            Some("decision 3")
        );
        assert_eq!(ledger.questions.len(), LedgerLimits::QUESTIONS);
        assert_eq!(
            ledger.questions.last().map(String::as_str),
            Some("question 19")
        );
        assert_eq!(ledger.files.len(), LedgerLimits::FILES);
        assert_eq!(ledger.files.first().map(String::as_str), Some("file 2"));
        assert_eq!(ledger.tried.len(), LedgerLimits::TRIED);
        assert_eq!(ledger.tried.first().map(String::as_str), Some("tried 1"));

        let long = LedgerPatch {
            goal: Some("g".repeat(LedgerLimits::GOAL + 1)),
            ..LedgerPatch::default()
        };
        assert_eq!(
            ledger.apply(&long),
            Err(LedgerError::TooLong {
                field: "goal",
                max: LedgerLimits::GOAL
            })
        );
        let long_item = LedgerPatch {
            add_tried: vec!["t".repeat(LedgerLimits::ITEM + 1)],
            ..LedgerPatch::default()
        };
        assert_eq!(
            ledger.apply(&long_item),
            Err(LedgerError::TooLong {
                field: "tried",
                max: LedgerLimits::ITEM
            })
        );
    }

    #[test]
    fn clamp_on_read_cuts_planted_long_fields() {
        let mut ledger = Ledger {
            goal: "g".repeat(5_000),
            phase: "p\nq".repeat(100),
            phase_reason: Some("r".repeat(900)),
            next: "n".repeat(900),
            decisions: (0..60)
                .map(|i| format!("{i} {}", "d".repeat(900)))
                .collect(),
            questions: vec!["line one\nline two\u{1b}[31m".into(); 40],
            files: (0..50).map(|i| format!("f{i}")).collect(),
            tried: vec!["  ".into(), "kept".into()],
        };
        ledger.clamp();
        assert_eq!(ledger.goal.chars().count(), LedgerLimits::GOAL);
        assert!(ledger.phase.chars().count() <= LedgerLimits::PHASE);
        assert_eq!(
            ledger.phase_reason.as_deref().map(|r| r.chars().count()),
            Some(LedgerLimits::REASON)
        );
        assert_eq!(ledger.next.chars().count(), LedgerLimits::NEXT);
        assert_eq!(ledger.decisions.len(), LedgerLimits::DECISIONS);
        assert!(ledger.decisions[0].starts_with("30 "));
        assert!(
            ledger
                .decisions
                .iter()
                .all(|d| d.chars().count() <= LedgerLimits::ITEM)
        );
        assert_eq!(ledger.questions.len(), LedgerLimits::QUESTIONS);
        assert!(
            ledger
                .questions
                .iter()
                .all(|q| !q.contains('\n') && !q.contains('\u{1b}'))
        );
        assert_eq!(ledger.files.len(), LedgerLimits::FILES);
        assert_eq!(ledger.files[0], "f20");
        assert_eq!(ledger.tried, ["kept"]);
    }

    #[test]
    fn seed_text_fits_6000_bytes_and_says_when_there_is_no_ledger() {
        let turns = [
            sample_turn(7, "older", "older answer"),
            sample_turn(
                8,
                "add a test for Enter",
                &format!("Added terminal_keeps_focus {}", "x".repeat(400)),
            ),
        ];
        let with_ledger = seed_text(
            &handoff_kind(),
            Some(&sample_view()),
            &turns,
            Some("finish: write the tests"),
        );
        insta::assert_snapshot!("seed_handoff_with_ledger", with_ledger);
        let none = seed_text(
            &SeedKind::Fork {
                from: SessionId(42),
            },
            None,
            &turns[1..],
            None,
        );
        insta::assert_snapshot!("seed_fork_without_ledger", none);
        assert!(none.contains("no ledger was kept; the brief and the last turns are all there is"));
        let compact = seed_text(
            &SeedKind::Compact { epoch_turn: 9 },
            Some(&sample_view()),
            &[],
            None,
        );
        insta::assert_snapshot!("seed_compact", compact);

        let mut huge = sample_view();
        huge.ledger.goal = "g".repeat(9_000);
        huge.ledger.decisions = vec!["d".repeat(900); 60];
        huge.ledger.questions = vec!["q\u{e9}".repeat(900); 60];
        huge.ledger.files = vec!["file/path.rs".into(); 90];
        let big_turns: Vec<_> = (0..10)
            .map(|n| sample_turn(n, &"p".repeat(5_000), &"a".repeat(9_000)))
            .collect();
        let brief = "b\u{e9}".repeat(9_000);
        let big = seed_text(
            &SeedKind::Handoff {
                from: SessionId(42),
                title: "t".repeat(900),
            },
            Some(&huge),
            &big_turns,
            Some(&brief),
        );
        assert!(big.len() <= 6_000, "{} bytes", big.len());
        assert!(big.contains("more cut"));
        assert!(big.ends_with(r#"{"session": 42})."#));
    }

    #[test]
    fn render_ledger() {
        let view = sample_view();
        let now = view.updated_ms + 3 * 60_000 + 5_000;
        insta::assert_snapshot!("render_ledger", super::render_ledger(&view, now));
        let mut empty = sample_view();
        empty.ledger = Ledger::default();
        insta::assert_snapshot!(
            "render_ledger_empty",
            super::render_ledger(&empty, view.updated_ms)
        );
        assert!(ago(10_000, 20_000).starts_with("just now"));
        assert_eq!(ago(2 * 3_600_000, 0), "2h ago");
        assert_eq!(ago(3 * 86_400_000, 0), "3d ago");
    }

    #[test]
    fn ledger_line_fits_160_bytes() {
        let view = sample_view();
        assert_eq!(
            ledger_line(&view),
            "ledger rev 7 \u{b7} implementing \u{b7} next: run cargo nextest -p forge-ui terminal"
        );
        let mut long = sample_view();
        long.ledger.next = "n\u{e9}".repeat(400);
        long.ledger.phase = "p".repeat(500);
        let line = ledger_line(&long);
        assert!(line.len() <= LINE_MAX_BYTES, "{} bytes", line.len());
        assert!(line.ends_with('\u{2026}'));
        long.ledger = Ledger::default();
        assert!(ledger_line(&long).contains(NOT_SET));
    }

    #[test]
    fn ledger_patch_fields_may_be_left_out() {
        let patch: LedgerPatch =
            serde_json::from_str(r#"{"goal":"ship N0"}"#).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            patch,
            LedgerPatch {
                goal: Some("ship N0".into()),
                ..LedgerPatch::default()
            }
        );
        let ledger: Ledger = serde_json::from_str(r#"{"goal":"g","phase":"p","next":"n"}"#)
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(ledger.decisions.is_empty() && ledger.phase_reason.is_none());
    }
}
