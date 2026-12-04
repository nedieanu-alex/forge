# Agent Client Protocol (ACP) for Forge engines — research, 2026-12-04

Why: the engine list was hard-coded (`EngineKind`, 7 kinds). The user: "if the agents were hardcoded, big no." Devin and OpenCode on the user's PC both run `<cli> acp`, an ACP server over stdio.

## Verified on this PC (probe: `initialize` then `session/new`, no prompt sent)

- **Framing:** JSON-RPC 2.0, one JSON object per line on stdin/stdout. The client must keep reading **stderr** too: Devin writes enough to stderr that an undrained pipe blocks it and `initialize` never answers.
- **`initialize`** params `{protocolVersion: 1, clientCapabilities: {fs: {readTextFile, writeTextFile}, terminal: false}, clientInfo: {name, version}}`. Both reply `protocolVersion: 1`, `agentCapabilities` (`loadSession: true`, `promptCapabilities`, `mcpCapabilities`, `sessionCapabilities`), `authMethods`, `agentInfo {name, version}` (OpenCode).
- **`session/new`** params `{cwd: <absolute>, mcpServers: []}` → `{sessionId, configOptions: [...]}` (Devin also sends legacy `modes`). Each config option: `{id, name, category, type: "select", currentValue, options: [{value, name, description?}]}`.
  - OpenCode 2.2.5: `model` (category `model`, 41 options such as `opencode-go/gpt-6-luna`), `effort` (category `thought_level`: low, medium, high, xhigh, max, default), `mode` (category `mode`: build, plan — OpenCode's agents).
  - Devin 3000.x: `mode` (accept-edits "Code", smart, ask, plan, bypass), `model` (121, e.g. `claude-opus-5-5-medium` "Claude Opus 5.5"), `thought_level` (medium, high, max), `speed` (category `model_config`: standard, ultrafast).
- After `session/new`, OpenCode sends `session/update` with `sessionUpdate: "available_commands_update"`. Devin sends `_cognition.ai/*` notifications (ignore unknown methods) and starts the user's own MCP servers from its config.
- Devin's `acp` takes `--process-model daemon|in-process`, `--model`, `--agent-type`. OpenCode's `acp` takes `--login`.

## From the spec and registry (agentclientprotocol.com, read 2026-12-04)

- `session/prompt {sessionId, prompt: [ContentBlock]}` → `{stopReason}`: end_turn, max_tokens, max_turn_requests, refusal, cancelled.
- `session/update` variants: agent_message_chunk, agent_thought_chunk, tool_call, tool_call_update, plan, current_mode_update, available_commands_update, config_option_update, usage_update.
- `session/cancel` is a notification; pending `session/request_permission` calls must then be answered `{outcome: "cancelled"}`.
- `session/request_permission {sessionId, toolCall, options: [{optionId, name, kind}]}`; kind ∈ allow_once, allow_always, reject_once, reject_always; answer `{outcome: {outcome: "selected", optionId}}`.
- `session/set_config_option` sets a config option (spec v1 says clients should use `configOptions`; `modes` is legacy). `session/load` needs `loadSession`.
- Confirmed against the spec (file-system, session-config-options, initialization, prompt-turn, tool-calls, session-setup pages, read 2026-12-04):
  - `fs/read_text_file {sessionId, path (absolute), line?, limit?}` → `{content}`. `fs/write_text_file {sessionId, path, content}` → `{}`; the client creates the file when missing. Agents call them only when the client advertised them.
  - `session/set_config_option {sessionId, configId, value}` → `{configOptions: [full list]}`. `config_option_update` also carries the full list. Option categories: `mode`, `model`, `model_config`, `speed`, `thought_level`, `_custom`; `options` may be flat or grouped `{group, name, options}`.
  - `usage_update {used, size, cost?: {amount, currency}}`: context-window tokens and optional cost; no input/output split.
  - `authMethods[]`: `{id, name, description?}` (type `agent`, default) or `{type: "terminal", id, name, args, env}`. Auth required is JSON-RPC error `-32000`. Forge never calls `authenticate`.
  - `session/load {sessionId, cwd, mcpServers}`: the agent replays the whole history as `session/update` (including `user_message_chunk`) and answers only after the replay; drop every update that arrives before the reply. Reply `{}` with optional `configOptions`.
  - `tool_call {toolCallId, title, name?, kind, status, content[], locations[{path, line?}], rawInput?, rawOutput?}`; updates send only changed fields, `content` replaces. `kind` ∈ read, edit, delete, move, search, execute, think, fetch, switch_mode, other. `status` ∈ pending, in_progress, completed, failed. Content items: `{type: "content", content: ContentBlock}`, `{type: "diff", path, oldText?, newText}`, `{type: "terminal", terminalId}`.
  - `session/request_permission {sessionId, toolCall, options: [{optionId, name, kind}]}` → `{outcome: {outcome: "selected", optionId}}` or `{outcome: {outcome: "cancelled"}}`.
  - `agent_message_chunk {messageId?, content: {type: "text", text}}`. After `session/cancel` the agent answers the prompt with `stopReason: "cancelled"`.
- Rust crate `agent-client-protocol` 5.6.1, Apache-2.0 (client side behind features `process`, `stdio`).
- **Registry:** `https://cdn.agentclientprotocol.com/registry/v1/latest/registry.json` → `{version, agents: [...], extensions: []}`, 46 agents. Entry: `id, name, version, description, repository?, website?, license, icon, distribution: {binary: {"windows-x86_64": {archive, cmd, args, sha256?}, ...}, npx: {package, args?, env?}, uvx: {...}}`. Devin: binary `./bin\devin.exe` args `acp`. OpenCode: `./opencode.exe acp`. Cursor: `./dist-package\cursor-agent.cmd acp`. Gemini CLI: npx `@google/gemini-cli --acp`. Claude Code and Codex: npx adapters (`@agentclientprotocol/claude-agent-acp`, `@agentclientprotocol/codex-acp`), which need Node.
- TreeBoss and Strux: no public material on how they discover agents.

## What Forge should do

- One generic ACP engine driven by our own small client (tokio process, line JSON, stdout and stderr both drained, hidden console as D-no-console). Native adapters stay for Claude Code and Codex.
- Agents = the registry (a pinned copy shipped with Forge, refreshed behind the "Update model lists" switch) matched against PATH by each binary entry's `cmd` file name, plus agents the user adds by command. npx/uvx-only agents show as "not installed" (Forge never runs npx on its own).
- Picker: the agent's `configOptions` by category — `model` (searchable list), `thought_level` (effort chips), `mode` (the agent's modes/agents), other selects as extra rows. Options are read by starting a session once per agent (cached; refreshed on picker open) and re-read on `config_option_update`.
