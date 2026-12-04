# KiroCrew as a reference — research, 2026-12-04

Source: `G:\KiroCrew\KiroCrew` (github.com/kirodotdev/KiroCrew), **Apache-2.0** with a NOTICE file. Unlike TreeBoss (PolyForm Shield), Forge may study it and port designs; any file whose design or logic follows KiroCrew closely keeps the Apache licence notice and a NOTICE credit. Forge still writes its own Rust (hard rule 5); KiroCrew is Python (asyncio gateway) + React dashboard + Electron, with one 291-line PyO3 crate (credential-redaction prefilter).

## Plugin system ("Apps")

- One manifest, `app.json`: `name`, `version` (semver), `displayName`, `description`, `minKiroCrewVersion`, an integer **seam level** for the host API, optional `signer`/`signature` (detached, over the security-relevant fields), `permissions`, `setup`, `dependencies`, `platform`. Unknown fields survive a round-trip. Reference: `docs/app-kit/manifest-reference.md`.
- Contributions: agents, skills, MCP servers, crons, `agentTools` (tools proxied to the app's own HTTP route, schema-checked, redacted, capped at 60k chars, 30 s default timeout), a backend process, UI pages, and many declarative `contributes.*` points (commands, panel tabs, message actions, composer actions, link previews, memory providers, notification channels, artifact publish providers).
- Permissions: every SDK object exists only if its permission is declared and the owner granted it (`apps/context.py`). An update that adds a permission is held until the owner approves it; the rest keeps working. Frozen command catalogs for `gh`/`aws` (the token never reaches the app).
- Trust: third-party apps off by default; level-triggered revocation (an unreadable policy means deny; a 15 s watch stops apps no longer admitted); Ed25519 signature checked before load; registry = pinned git commits.
- Install: fetch manifest, check policy/platform/version, clone, build, run `setup.onInstall`, copy (no symlinks), register; update = the same transaction with rollback.
- Runtime: in-process Python hooks (full privilege — the main weakness), or a backend child process reverse-proxied with HMAC + nonce-signed requests, or MCP servers. UI is an ES module inside the dashboard's own origin (weak); link previews run in opaque-origin sandboxed iframes (good).
- Also: Agent Plugins (agent-plugins.org: `plugin.json` + `skills/` + `mcp.json`), skills (`SKILL.md` with frontmatter, per-folder consent for repo skills), script hooks on lifecycle events (PreToolUse, PostToolUse, Stop… 30 s timeout, own process group), a converter for foreign plugin formats that runs no foreign code.
- No SEO, analytics or marketing plugins exist in the repo.

## Features worth bringing to Forge (behaviour, not code)

1. **Work ledger + acceptance check** (`work_ledger*.py`, `docs/work-ledger.md`): a worker's "done" is only a claim until a pass/fail verdict against the item's acceptance condition; three failures reject the item; concurrency cap per goal. Maps onto Hydra lead/heads.
2. **Worktree rules** (`crewmate_worktree.py`, `subagent_worktree.py`): clean worktrees are removed, dirty ones kept, never force-removed; branch always kept.
3. **Memory-aware concurrency** (`subagent_cost.py`, `adaptive/`): how many heads to run, from learned memory per agent; durable queue with leases (`taskq/`).
4. **Session ledger** (goal, phase, next step kept through compaction) and session control (steer, fork, hand off).
5. **Monitor loops with a wake judge** (`monitoring/`): watch PRs/CI without tokens until something changes — fits Automations.
6. **Browser recordings and turn replay**, element annotation in Preview.
7. **Context breakdown** per turn and a per-session crew log (tool totals, cost, approvals).
8. **Best-of-N** in worktrees with a comparison table; **LLM council** (multi-vendor vote/review).
9. **Memory and lessons** per repo, with decay, dedupe and propose-only consolidation; "crystallize" a session into a skill.
10. **Rewind, fork with merge-back, broadcast** to several sessions.

Also noted: PreToolUse gate with a ceiling the agent cannot weaken, secrets vault with `secret://` references and a mediated secrets server, hash-chained security event log, scripted test model for token-free tests.
