# M2 engine CLI notes

Measured on Windows 11 in `G:\Forge\.tmp\m2-research\` on 2026-12-02/03. Fixture paths below are relative to `crates/forge-engines/tests/fixtures/`. The raw probes were scrubbed before copying: the local user profile path is `C:\Users\USER` in fixtures. Session ids were kept because they are required to test resume parsing.

## Detection summary

| Engine | Installed | Version | Resolved executable | Binary form |
| --- | --- | --- | --- | --- |
| Claude Code | yes | `2.1.280 (Claude Code)` | `C:\Users\USER\.local\bin\claude.exe` first on PATH; a second copy exists under the user's nvm tree | native PE x86-64 executable, not a `.cmd`/`.ps1` shim and not a Node script |
| Codex | yes | `codex-cli 0.165.0` | `C:\Users\USER\AppData\Local\Programs\OpenAI\Codex\bin\codex.exe` | native PE x86-64 executable |
| Cursor CLI | no | — | neither `cursor-agent` nor `cursor` resolved on PATH | — |
| `agent` | yes, but out of scope | `grok 1.0.70` | `C:\Users\USER\.grok\bin\agent.exe` | this is Grok's CLI, not Cursor's `cursor-agent` |
| OpenCode | yes | `opencode v2.2.5` | `C:\Users\USER\AppData\Local\Author Software\nvm\installs\v22.21.1\node_modules\@opencode\cli\bin\opencode.exe` | native PE x86-64 executable installed through npm/nvm |

Do not search only for extensionless names with `where.exe`: the actual files are `.exe`, but Git Bash resolves them without the extension.

## Claude Code (`claude`)

Docs: CLI reference <https://code.claude.com/docs/en/cli-reference>, headless mode <https://code.claude.com/docs/en/headless>, environment variables <https://code.claude.com/docs/en/env-vars>, authentication <https://code.claude.com/docs/en/authentication>.

### Invocation shapes

Headless stream turn:

```bash
claude -p --output-format stream-json --verbose \
  --model claude-haiku-4-5-20251001 --effort low \
  --strict-mcp-config --tools="" \
  "Reply with exactly: pong"
```

Read-only / plan mode:

```bash
claude -p --output-format stream-json --verbose \
  --permission-mode plan --tools="Read,Glob,Grep" \
  "Inspect the repository and report a plan only"
```

The `plan` choice is one of `--permission-mode`'s help values (`acceptEdits`, `auto`, `bypassPermissions`, `manual`, `dontAsk`, `plan`). In a probe, `permissionMode:"plan"` appeared in the init event and `--tools=""` produced an empty tool list.

Resume:

```bash
claude -p --output-format stream-json --verbose --resume <session-id> \
  "Reply with exactly: pong again"
```

Measured: the resumed fixture kept the original UUID session id (`a135bf96-024b-4046-8add-853292194bac`) and returned `pong-again` in the final result. `--continue` resumes the most recent conversation in the current directory. `--fork-session` can be added when a resume should fork instead of continuing the same id.

Model/effort:

- `--model <model>` accepts an alias such as `opus`/`sonnet` or a full model name.
- `--effort <level>` accepts `low`, `medium`, `high`, `xhigh`, `max` in this build.
- `--fallback-model <model>` enables fallback models.

Prompt passing:

- The reliable measured form is a positional argv prompt after `-p`.
- A raw stdin-only probe did not behave as a plain prompt substitute in this version. Structured stdin is a separate mode: `--input-format stream-json` with `--output-format stream-json`.
- Windows command lines have a practical upper length around 32767 UTF-16 characters. Long prompts should not be put in argv without a fallback design; Forge needs either the structured stdin input mode or a bounded prompt plus file references.

### Stream format

Every line is one JSON object. Important top-level types measured in `claude/ping.ndjson`, `claude/read-tool.ndjson`, and `claude/resume.ndjson`:

- `system/init`: first line. Carries `session_id`, `cwd`, `tools`, `mcp_servers`, `model`, `permissionMode`, `slash_commands`, `agents`, `skills`, plugin metadata, `claude_code_version`, and `powershell_path`.
- `system/status`: status transitions such as `requesting`.
- `system/thinking_tokens`: estimated thinking-token counters during a turn.
- `stream_event`: wraps Anthropic API stream events in `.event`: `message_start`, `content_block_start`, `content_block_delta`, `content_block_stop`, `message_delta`, `message_stop`.
- `assistant`: assembled assistant message snapshots. Text content is in `.message.content[]`; tool invocation is a content block with `type:"tool_use"`, `id`, `name`, and `input`.
- `user`: tool result messages. The fixture has `.message.content[]` containing `type:"tool_result"`, `tool_use_id`, and text content; `.tool_use_result` carries structured file output for `Read`.
- `rate_limit_event`: plan/rate-limit information.
- `result`: terminal event. Carries `result` (final answer), `is_error`, `subtype`, `stop_reason`, `session_id`, `num_turns`, `total_cost_usd`, aggregate `usage`, per-model `modelUsage`, timing fields, `permission_denials`, and `terminal_reason`.

Minimal examples from fixtures:

```json
{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"pong"}},"session_id":"a135bf96-024b-4046-8add-853292194bac"}
```

```json
{"type":"assistant","message":{"role":"assistant","content":[{"type":"tool_use","id":"toolu_01RqmqQZZeEMW3QxJXWHT99a","name":"Read","input":{"file_path":"G:\\Forge\\.tmp\\m2-research\\claude\\hello.txt"}}]},"session_id":"a135bf96-024b-4046-8add-853292194bac"}
```

```json
{"type":"rate_limit_event","rate_limit_info":{"status":"allowed","rateLimitType":"five_hour","unifiedWindows":{"five_hour":{"utilization":0.08,"resetsAt":1796266200},"seven_day":{"utilization":0.01,"resetsAt":1796418000}}},"session_id":"a135bf96-024b-4046-8add-853292194bac"}
```

```json
{"type":"result","subtype":"success","result":"pong","session_id":"a135bf96-024b-4046-8add-853292194bac","total_cost_usd":0.003844,"usage":{"input_tokens":3624,"output_tokens":44},"modelUsage":{"claude-haiku-4-5-20251001":{"costUSD":0.003844}}}
```

Field map:

| Need | Field |
| --- | --- |
| session id | top-level `session_id` on essentially every event; first seen in `system/init` |
| assistant deltas | `stream_event.event.delta.text` for `content_block_delta` with `delta.type:"text_delta"` |
| assembled assistant text/tool calls | `assistant.message.content[]` |
| tool result | `user.message.content[]` entries with `type:"tool_result"`; structured result in top-level `tool_use_result` |
| final answer | `result.result` |
| usage | `result.usage`; per-message usage also exists in `assistant.message.usage` |
| cost | `result.total_cost_usd`, plus `result.modelUsage.<model>.costUSD` |
| errors | `result.is_error`, `result.subtype`, `result.api_error_status`, `permission_denials`; startup flag errors go to stderr |
| plan usage | `rate_limit_event.rate_limit_info.unifiedWindows` (`five_hour`, `seven_day`) with utilization and reset times |

Privacy/security observation: an unrestricted first probe exposed the user's configured MCP servers, plugin names, skills, agents, and profile paths in the `system/init` event. `--strict-mcp-config` reduced `mcp_servers` to empty in the clean fixtures, and `--tools=""` produced an empty tool list, but plugin metadata and built-in slash-command names still appeared. `--bare` is documented as the recommended scripted mode, but in this build it deliberately does not read OAuth/keychain credentials; it only uses `ANTHROPIC_API_KEY`/`apiKeyHelper` or third-party provider credentials. That makes `--bare` unsuitable when Forge must reuse a subscription login. `--restricted` is a better candidate to test for subscription-auth runs: it removes code-running tools unless `--tools` names them, ignores user/project/local settings, confines file tools to working directories, refuses `bypassPermissions`, and can combine with `--strict-mcp-config`.

Exit/interrupt behavior:

- The docs say `-p` exits 0 on success and non-zero when the run fails. Successful fixture runs returned normally with a terminal `result` event.
- A `claude -p` process can remain alive after the model turn if background work is still running. Docs: it waits for background commands/subagents/watches, normally bounded by a 10-minute idle cap controlled by `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS`.
- Measured Windows process tree for a Bash tool call: `claude.exe` spawned Git Bash (`bash.exe`), which spawned a second bash and `sleep.exe`; several `conhost.exe ... 0x4` processes existed in the wider tree. Killing only the parent PID with `taskkill /PID <pid>` left the bash tree alive. `taskkill /T /F /PID <pid>` was required to kill the tree. This matches upstream Claude Code issues about missing Job Object/tree cleanup (<https://github.com/anthropics/claude-code/issues/57740>, <https://github.com/anthropics/claude-code/issues/109388>). Forge must own a job object or another tree-kill mechanism.

Relevant environment variables:

- `ANTHROPIC_API_KEY`, `ANTHROPIC_AUTH_TOKEN` for API/proxy auth. OAuth/keychain are used in normal mode.
- `CLAUDE_CODE_USE_BEDROCK`, `CLAUDE_CODE_USE_VERTEX`, `CLAUDE_CODE_USE_FOUNDRY` select third-party providers.
- `CLAUDE_CONFIG_DIR` changes the config root.
- `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1` disables update checks and other background traffic, but also disables auto-updates.
- `NO_COLOR=1` disables color. The fixtures were run with `NO_COLOR=1`, `TERM=dumb`, `CI=1`; `CI` is a conservative harness setting, not a documented Claude-specific switch.
- `CLAUDE_CODE_PRINT_BG_WAIT_CEILING_MS` controls print-mode waiting for background work.

## Codex (`codex`)

Docs: non-interactive mode <https://learn.chatgpt.com/docs/non-interactive-mode>, CLI reference <https://learn.chatgpt.com/docs/cli/reference.md>, developer commands <https://learn.chatgpt.com/docs/developer-commands>, environment variables <https://learn.chatgpt.com/docs/config-file/environment-variables>, config basics <https://learn.chatgpt.com/docs/config-file/config-basic>.

### Invocation shapes

Headless stream turn:

```bash
codex exec --json --skip-git-repo-check \
  --sandbox read-only \
  -m gpt-5.6-luna -c model_reasoning_effort='"low"' \
  "Reply with exactly: pong"
```

In the successful Windows fixture the user-config-independent probe also used `--ignore-user-config --ignore-rules` and an explicit `-c windows.sandbox='"elevated"'` because plain Windows `read-only` policy initially rejected even simple PowerShell reads. Treat that config override as a local workaround under investigation, not a desired Forge default.

Read-only mode: `--sandbox read-only`; this is the documented default for `codex exec`. Values are `read-only`, `workspace-write`, `danger-full-access`. Approval bypass is `--dangerously-bypass-approvals-and-sandbox` and must not be used by Forge. `--approve-for-me` routes approvals through automatic review with a workspace-write sandbox; it is not read-only.

Resume:

```bash
codex exec resume --json --last "Reply with exactly: pong again"
codex exec resume --json <thread-id> "Reply with exactly: pong again"
```

Measured: `codex exec resume --last` resumed thread `01a238d2-aa4a-74c0-8cf9-739ac5b82c3f`; the emitted `thread.started` line repeats the same thread id. `--last` is cwd-filtered by default; `--all` disables that filter.

Model/effort:

- `-m, --model <MODEL>`.
- `-c model_reasoning_effort='"low"'` is a TOML config override; quoting matters because `-c` values are parsed as TOML.
- `codex debug models` on this install listed `gpt-reserve`, `gpt-6-luna`, `gpt-5.6-terra`, `gpt-5.6-luna`, and `codex-auto-review`. The user's config used `gpt-6-luna` with high effort; the fixtures used `gpt-5.6-luna` with low effort.

Prompt passing:

- Positional `[PROMPT]` is the normal form.
- If omitted or `-`, stdin is read. If both a prompt argument and piped stdin exist, the prompt is the instruction and stdin is appended as a `<stdin>` block.
- The stderr line `Reading additional input from stdin...` appeared in the ping/read-tool fixtures because the harness redirected stdin; it is not itself an error.

### Stream format

With `--json`, stdout is newline-delimited JSON. Measured types in `codex/ping.ndjson` and `codex/read-tool.ndjson`:

- `thread.started`: first line, `.thread_id` is the session/thread id.
- `turn.started`: turn boundary.
- `item.started`: work item begins. For shell work, `.item.type:"command_execution"`, with `command`, empty `aggregated_output`, `exit_code:null`, `status:"in_progress"`.
- `item.completed`: item result. For shell work, `aggregated_output`, integer `exit_code`, `status:"completed"`. For final text, `.item.type:"agent_message"` and `.item.text`.
- `turn.completed`: final usage counters.

Examples:

```json
{"type":"thread.started","thread_id":"01a238d2-aa4a-74c0-8cf9-739ac5b82c3f"}
```

```json
{"type":"item.started","item":{"id":"item_0","type":"command_execution","command":"\"C:\\WINDOWS\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -Command \"Get-Content -Raw -LiteralPath .\\hello.txt\"","aggregated_output":"","exit_code":null,"status":"in_progress"}}
```

```json
{"type":"item.completed","item":{"id":"item_0","type":"command_execution","aggregated_output":"hello world\n\r\n","exit_code":0,"status":"completed"}}
```

```json
{"type":"item.completed","item":{"id":"item_1","type":"agent_message","text":"pong"}}
```

```json
{"type":"turn.completed","usage":{"input_tokens":16771,"cached_input_tokens":10496,"cache_write_input_tokens":0,"output_tokens":5,"reasoning_output_tokens":0}}
```

Field map:

| Need | Field |
| --- | --- |
| session id | `thread.started.thread_id`; not repeated on later events |
| assistant final text | `item.completed.item.text` where `item.type == "agent_message"` |
| tool start/result | `item.started`/`item.completed` with `item.type:"command_execution"` |
| usage | `turn.completed.usage` (`input_tokens`, `cached_input_tokens`, `cache_write_input_tokens`, `output_tokens`, `reasoning_output_tokens`) |
| cost USD | not present in the measured JSONL stream |
| errors | no structured error event appeared in successful fixtures; startup/log warnings are stderr |

Plan usage: no headless plan-quota source was found. `/usage` and `/status` are interactive TUI commands, and the usage dashboard is web-based. The stream exposes token counts but no cost or remaining quota. This is a product gap for parity with Claude.

Environment/config:

- `CODEX_HOME` defaults to `~/.codex` and holds config, auth, logs, sessions, skills, standalone packages.
- `CODEX_SQLITE_HOME` can separate SQLite state.
- `CODEX_API_KEY` for non-interactive API-key auth; `CODEX_ACCESS_TOKEN` for trusted automation; `OPENAI_API_KEY` is also recognized by auth checks.
- `--color never` is available; `NO_COLOR` is considered by Codex's doctor/color logic.
- Config layering is documented as CLI flags/`-c`, project `.codex/config.toml` for trusted projects, profile config, user config, cloud defaults, system config, built-ins.

Windows child processes and kill behavior:

- Measured tree: `codex.exe` spawned `codex-code-mode-host.exe` and `codex-command-runner-0.165.0.exe`. The command runner used named pipes (`\\.\pipe\codex-runner-...-in/out`) and spawned PowerShell. The actual model-generated command was wrapped as `powershell.exe -NoProfile -Command "try { [Console]::OutputEncoding=... } catch {}\n powershell.exe -Command Start-Sleep ..."`, creating nested PowerShell processes.
- The measured kill test with tree termination removed the Codex command tree. Upstream Codex merged a Windows Job Object/tree-termination change in PR <https://github.com/openai/codex/pull/34624>; the PR description says cancellation kills the tree while normal exit can preserve descendants. Forge should still test normal versus interrupted completion explicitly rather than assuming every descendant is in a job.
- Known upstream Windows sandbox issues are relevant: <https://github.com/openai/codex/issues/42172> and <https://github.com/openai/codex/issues/44839>. On this machine, `read-only` plus default Windows policy initially rejected PowerShell commands with `rejected: blocked by policy`; using the user's elevated Windows sandbox configuration allowed the measured read-only command fixture to complete.

## OpenCode (`opencode`)

Docs: CLI commands <https://opencode.ai/docs/cli/commands>, agents <https://opencode.ai/docs/agents/>, permissions <https://opencode.ai/docs/permissions/>, config <https://opencode.ai/docs/config/>, troubleshooting <https://opencode.ai/docs/troubleshooting/>.

### Invocation shapes

Headless stream turn:

```bash
opencode run --standalone --format json \
  --model opencode/nemotron-3.5-lightning-free --auto \
  "Reply with exactly: pong"
```

`--standalone` is important for containment: it runs a private server child instead of connecting to the user's background service.

Read-only / plan mode:

```bash
opencode run --standalone --format json --agent plan \
  --model opencode/nemotron-3.5-lightning-free \
  "Inspect the repository and report a plan only"
```

The built-in `plan` primary agent explores and plans without editing normal project files. OpenCode permissions are ordered `action/resource/effect` rules; if no rule matches, the default is `ask`. Do not combine read-only operation with `--auto` unless Forge has explicitly written deny rules for edits/shell. `--auto` auto-approves permissions that are not explicitly denied.

Resume:

```bash
opencode run --standalone --format json --session <session-id> --auto \
  "Reply with exactly: pong again"
opencode run --standalone --format json --continue --auto \
  "Reply with exactly: pong again"
```

Measured: `--session ses_dc72e71d0ffeOGH2yFbbtDfsQb` and `--continue` both worked in probes; the fixture uses the explicit session id. `--fork` can fork before continuing.

Model:

- `--model provider/model#variant` (the `#variant` suffix is optional in practice).
- `opencode models` on this install listed free models including `opencode/nemotron-3.5-lightning-free`, `opencode/deepseek-v4.1-flash-free`, `opencode/flint-40b-free`, `opencode/hy4-flash-free`, `opencode/iceman-free`, and others, plus `opencode-go/*` models.

Prompt passing: positional `[message...]`; multiple message argv words are joined by the CLI. No stdin prompt mode was identified in `opencode run --help`.

### Stream format

With `--format json`, stdout is newline-delimited JSON. Measured types in `opencode/ping.ndjson` and `opencode/read-tool.ndjson`:

- `step_start`: model step begins. Top-level `sessionID`; `.part.type:"step-start"`, message/part ids, snapshot hash.
- `tool_use`: completed tool invocation only in the measured stream. `.part.type:"tool"`, `.part.id` is the call id, `.part.tool` is the tool name, `.part.state.input` is input, `.part.state.output` is captured output, `.part.state.status:"completed"`, and `.part.state.time` has start/end milliseconds.
- `text`: final/assistant text chunk. `.part.text` carries text; `.part.time` has start/end.
- `step_finish`: step end. `.part.reason` (`stop` or `tool-calls` in probes), `.part.cost`, `.part.tokens.input/output/reasoning/cache.read/cache.write`.

Examples:

```json
{"type":"step_start","timestamp":1796249588221,"sessionID":"ses_dc72e71d0ffeOGH2yFbbtDfsQb","part":{"type":"step-start","messageID":"msg_238d18f590011jyS90HN0B3YOW"}}
```

```json
{"type":"text","timestamp":1796249588482,"sessionID":"ses_dc72e71d0ffeOGH2yFbbtDfsQb","part":{"type":"text","text":"pong"}}
```

```json
{"type":"tool_use","sessionID":"ses_dc72e2dc2ffeZqjjjjcHDfRX6l","part":{"type":"tool","id":"call-8bfcecf1-f972-4d8d-8dbb-3373b840c0ea","tool":"read","state":{"status":"completed","input":{"path":"G:\\Forge\\.tmp\\m2-research\\opencode\\hello.txt"},"output":"Read file ..."}}}
```

```json
{"type":"step_finish","sessionID":"ses_dc72e71d0ffeOGH2yFbbtDfsQb","part":{"type":"step-finish","reason":"stop","cost":0,"tokens":{"input":12683,"output":4,"reasoning":40,"cache":{"read":0,"write":0}}}}
```

Field map:

| Need | Field |
| --- | --- |
| session id | top-level `sessionID` on every event |
| assistant text | `text` event `.part.text` |
| tool result | `tool_use` event `.part.tool`, `.part.state.input`, `.part.state.output` |
| final answer | concatenate/choose the final `text` parts before terminal `step_finish` with `reason:"stop"` |
| usage | `step_finish.part.tokens` |
| cost | `step_finish.part.cost` |
| errors | no error event was measured in successful fixtures |

Usage/plan information: `opencode stats` supports `--days`, `--tools`, `--models`, `--project`, and `--json`. It reports OpenCode session token usage and cost statistics, not provider-account quota. Provider plan/rate-limit headroom belongs to the backing provider or OpenCode Go, depending on auth.

Environment/config:

- `OPENCODE_CONFIG` and `OPENCODE_CONFIG_DIR` control config locations; user config normally lives under `~/.config/opencode/` and Windows machine-wide config under `%ProgramData%\opencode`.
- `OPENCODE_API_KEY` can authenticate OpenCode's own provider; providers otherwise use their own env keys or stored auth.
- Logs are under `~/.local/share/opencode/log/opencode.log` in the default install layout.
- OTLP telemetry export is off unless `OTEL_EXPORTER_OTLP_ENDPOINT` is set.
- `--print-logs` writes logs to stderr; with `--standalone`, server logs require this flag. Fixtures were cleaner without it.

Windows child processes and kill behavior:

- Measured tree for `opencode run --standalone`: parent `opencode.exe run ...` spawned child `opencode.exe serve --stdio --port 0`; the server child spawned a `conhost.exe 0x4`, Git Bash for the shell tool, another console host, and `sleep.exe`.
- After killing the parent in the probe, `sleep.exe` remained alive as an orphan. The child server/bash parent chain disappeared but the lowest command process did not. Forge must use a job object or explicit tree kill, not just terminate the immediate child.

## Cross-engine comparison

| Concern | Claude Code | Codex | Cursor CLI | OpenCode |
| --- | --- | --- | --- | --- |
| installed here | yes, 2.1.280 | yes, 0.165.0 | no | yes, 2.2.5 |
| headless command | `claude -p` | `codex exec` | unknown | `opencode run` |
| NDJSON flag | `--output-format stream-json --verbose` | `--json` | unknown | `--format json` |
| session id field | `session_id` on every event | `thread.started.thread_id` only | unknown | `sessionID` on every event |
| resume | `--resume <uuid>` / `--continue` | `codex exec resume <id>` / `--last` | unknown | `--session <id>` / `--continue` |
| read-only posture | `--permission-mode plan`, plus careful tool restrictions | `--sandbox read-only` (Windows policy issues observed) | unknown | `--agent plan` plus permission rules |
| model flag | `--model`; effort `--effort` | `-m/--model`; effort via `-c model_reasoning_effort` | unknown | `--model provider/model[#variant]` |
| usage in stream | yes: result usage plus per-model usage | yes: token usage only | unknown | yes: step token usage |
| cost in stream | yes: `total_cost_usd`, per-model `costUSD` | no measured cost field | unknown | yes: `step_finish.part.cost` |
| plan/quota exposure | `rate_limit_event` with five-hour/seven-day utilization and reset times | no headless source found; TUI/web only | unknown | `opencode stats` for historical usage/cost, not account quota |
| child process shape | Git Bash/tool children; bare parent kill orphans tree | host + command runner over named pipes + PowerShell; job-object support upstream | unknown | `serve --stdio` child server + shell children; orphaned leaf observed |
| measured stderr in fixtures | empty | non-empty warning about PowerShell shell snapshots | — | empty |

## Open questions and risks

1. Cursor CLI is not installed. Ask the user whether to install `cursor-agent` before doing equivalent probes; do not install it silently.
2. Claude structured stdin (`--input-format stream-json`) needs a dedicated probe before Forge uses it for long prompts or multi-turn interactive input. Raw stdin-only did not substitute cleanly for a positional prompt in this build.
3. Claude's safest scripted posture is unresolved for subscription auth: `--bare` skips OAuth/keychain by design, while normal mode loads user/project customizations. `--restricted` looks promising but was not fixture-tested here.
4. Claude tool-use events may include large opaque `signature` strings for thinking blocks. They are structurally part of provider messages but useless for a UI; decide whether Forge stores, forwards, or drops them.
5. Codex Windows `read-only` sandbox policy initially blocked simple PowerShell commands. The successful fixture used an explicit elevated Windows sandbox configuration. This needs a security review and a reproducible probe before becoming a Forge default.
6. Codex exposes tokens but neither USD cost nor plan quota in the exec stream. If usage parity is required, investigate local rollout/session files or documented app-server APIs, but do not scrape unstable internals without a fallback.
7. Codex job-object behavior needs separate normal-exit versus cancel tests. Upstream says cancellation kills the tree but normal exit may preserve descendants.
8. OpenCode emits only completed `tool_use` states in these fixtures. If in-progress tool UI is required, verify whether another event/verbosity mode exists or whether Forge must infer progress from step boundaries.
9. All three installed engines are native executables, so bundled-JS inspection for `detached`, `windowsHide`, or `CREATE_NEW_CONSOLE` was not applicable. Console hosts were nevertheless observed around tool children on Windows.
10. The fixtures use real session ids and local scratch paths. They are intentionally small; parser tests should treat unknown extra fields as forward-compatible because all three vendors add fields frequently.

## Fixture inventory

Claude:

- `claude/ping.ndjson` — basic `pong` turn, 16 events, includes `rate_limit_event` and final `result`.
- `claude/read-tool.ndjson` — one `Read` tool call for `hello.txt`, 45 events.
- `claude/resume.ndjson` — resume of the ping session, 17 events.
- No stderr files: measured stderr was empty.

Codex:

- `codex/ping.ndjson` + `codex/ping.stderr.txt` — basic `pong` turn, 4 events; stderr contains stdin and PowerShell snapshot warnings.
- `codex/read-tool.ndjson` + `codex/read-tool.stderr.txt` — one PowerShell `Get-Content` command item, 6 events.
- `codex/resume.ndjson` + `codex/resume.stderr.txt` — `--last` resume, 4 events.

OpenCode:

- `opencode/ping.ndjson` — basic `pong` turn, 3 events.
- `opencode/read-tool.ndjson` — one completed `read` tool event and final text, 6 events.
- `opencode/resume.ndjson` — explicit `--session` resume, 3 events.
- No stderr files: measured stderr was empty.

## M4 MCP attach probes (2026-12-03, claude 2.1.280, codex 0.165.0, opencode 2.2.5)

Probe outputs are in `G:\Forge\.tmp\m4-probes\` on the dev PC. These probes used help output and configuration-listing commands only, never a real model turn; the one additional runtime observation below came from inspecting the M6 executable run after the fact.

- **F1 claude — syntax verified, approval behaviour unverified.** `claude --help` says `--mcp-config <configs...>` accepts "JSON files or strings (space-separated)", `--allowedTools` is "comma or space-separated", and `--strict-mcp-config` exists. Because `--mcp-config` is variadic, Forge must pass the inline JSON as one `--mcp-config=<json>` argv item; passing it as a separate argv before a subcommand consumed the following words as more configs in the probe. Forge passes one comma-separated `--allowedTools=mcp__forge__<tool>[,..]` value containing exactly the tools in the turn scope. The M6 executable-run transcript showed the additive inline Forge server loading and exposed `mcp__forge__codegraph_explore`, confirming that server/tool-name form in a real headless turn. No real turn has yet proven that `--allowedTools` suppresses the MCP approval prompt; the ignored `live_claude_lead_can_call_forge_mcp_tool` test is the intended proof. `--strict-mcp-config` is not used because the Forge server is intentionally additive to the user's own MCP configuration.
- **F2 codex — key mechanism verified, live approval unverified.** `codex mcp list -c 'mcp_servers.forge.command="C:/Forge/forge.exe"' -c 'mcp_servers.forge.args=[...]' -c 'mcp_servers.forge.tool_timeout_sec=600' -c 'mcp_servers.forge.enabled_tools=[...]' -c 'mcp_servers.forge.tools.<tool>.approval_mode="approve"'` exited 0 and listed `forge` as enabled with the exact command/args. An invalid `approval_mode` value is rejected with the enum error `expected one of auto, prompt, writes, approve`, proving these dotted keys are parsed rather than ignored. Forge therefore emits scoped `enabled_tools` plus per-tool `approval_mode="approve"` entries (`approve` means pre-approved/run without asking, counterintuitively), never a server-wide default approval mode or global `approval_policy`. Whether `codex exec` honours those entries without prompting in a real MCP turn remains **unverified** without a live turn. Forge uses TOML basic strings with escaped backslashes rather than literal strings because basic strings can also represent apostrophes.
- **F3 opencode — schema verified, env override not confirmed.** `opencode mcp add forge -- G:\Forge\forge.exe mcp-serve` in a scratch project wrote the v2 schema `{"mcp":{"servers":{"forge":{"type":"local","command":[...]}}}}` (`opencode.json` under `m4-probes/ocproj`). OpenCode v2 documents ordered `permissions` entries shaped `{action,resource,effect}` and documents MCP permission actions as the normalized `<server>_<tool>` name with resource `*`; Forge emits one `{action:"forge_<tool>",resource:"*",effect:"allow"}` entry per scoped tool. Upstream docs/issues name `OPENCODE_CONFIG_CONTENT` as inline config. However, on this opencode 2.2.5 install a syntactically valid `OPENCODE_CONFIG_CONTENT` value did not appear in `opencode debug config` and `opencode mcp list` still printed "No MCP servers configured"; even `OPENCODE_CONFIG=<scratch file>` did not appear in `debug config`. Therefore the environment-variable attach and these inline permissions are implemented as the documented mechanism but are **unverified on this install** (code comment in `forge-engines/src/registry.rs`). Headless permission behaviour for MCP tools is likewise unverified.
- **F8 recipe model ids.** `models.rs` and `claude --help` support the Claude aliases `opus`, `sonnet`, and `haiku`; `claude --help` measures efforts `low medium high xhigh max`. `codex debug models` on this install listed only `gpt-reserve`, `gpt-6-luna`, `gpt-5.6-terra`, `gpt-5.6-luna`, and `codex-auto-review`; **`gpt-5.5` is not in the installed catalog**. The M4 recipe keeps `gpt-5.5` because the approved plan names it, with a code comment pointing here; this must be revisited before live pair turns.
