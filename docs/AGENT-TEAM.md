# The agent team

The main Claude Code session is the **Lead**: **Claude Opus 5.5, effort high**. It plans with the architect, splits work into slices, delegates, reviews and merges. It keeps its own context for coordination and doesn't write large features itself.

Subagents live in `.claude/agents/` (Markdown with YAML frontmatter; `model`, `effort`, `tools` and `isolation: worktree` are set per role). Model aliases (`opus`, `sonnet`, `haiku`) resolve to the current 5.5 models.

| Role | Model · effort | Isolation | Use it for |
|---|---|---|---|
| `architect` | Opus · high | — | Plan every milestone and every cross-crate change before code. |
| `rust-implementer` | Sonnet · medium | worktree | Non-UI slices: daemon, engines, storage, git, MCP, browser, index, SEO, automations. |
| `ui-builder` | Sonnet · high | worktree | egui screens and widgets that must match the canvases. |
| `test-engineer` | Sonnet · medium | worktree | Tests for each slice; a failing test for every bug. |
| `reviewer` | Opus · high | read-only | Independent review before every merge. Never reviews its own work. |
| `security-auditor` | Opus · high | read-only | Processes, ProcessFence, MCP, IPC, Vault, remote access, browser sign-ins, deploy steps. |
| `debugger` | Opus · high | worktree | Root cause of failures, crashes, flaky tests. |
| `local-first-guard` | Sonnet · low | read-only | Nothing on C:, no network without consent — after every milestone. |
| `ci-release` | Sonnet · medium | — | CI, cargo-deny, Velopack packaging, release checklist. |
| `perf-bench` | Sonnet · high | — | Budgets, profiling, the code-index benchmark. |
| `researcher` | Haiku · low | read-only | Look up crate APIs, CLI flags, formats — instead of guessing. |
| `docs-keeper` | Haiku · medium | — | ROADMAP ticks, CHANGELOG, DECISIONS, READMEs. |

Optional: for the hardest design work (M16, the 3D index), the Lead may run the `architect` with `model: fable` if the user's plan includes it.

## The loop for each milestone

1. **Plan** — `architect` writes `docs/plans/Mx-*.md` (slices with file ownership so parallel work doesn't collide). Lead checks it against the ROADMAP criteria; asks the user about any product question.
2. **Research** — `researcher` confirms every external API the plan relies on (versions, flags).
3. **Build** — up to 3–4 slices in parallel: `rust-implementer` / `ui-builder`, each in its own worktree.
4. **Test** — `test-engineer` per slice; `perf-bench` where a budget applies.
5. **Review** — `reviewer` on the combined diff; `security-auditor` when the milestone touches a trust boundary; `local-first-guard` always.
6. **Fix** — findings go back to the slice owner (or `debugger` for root-cause work). Re-review until clean.
7. **Merge & record** — Lead merges; `docs-keeper` updates ROADMAP/CHANGELOG/DECISIONS; Lead tells the user what to try.

Rules for the Lead:
- Give every subagent a self-contained brief: goal, files it owns, acceptance criteria, commands to run, what to report. Subagents don't see the conversation.
- Never let a subagent review its own work.
- Prefer scripts and tests over agent judgement wherever possible.
- Stop and ask the user before: installing anything outside `G:\Forge`, pushing/tagging, changing a product decision.
