# The 3D LOD index ("fog of war" for agents)

The user's own idea, worked out with the creator of TreeBoss and Strux: a faster, cheaper replacement for CodeGraph and its SQLite storage. This is milestone M16; it plugs in behind the `Index` trait and must beat CodeGraph in `docs/BENCHMARK.md` before it becomes the default.

## Goals (from the user)
- Give the agent **exactly what it needs in one go**: far fewer tokens (target ≈ 3× fewer than today) with result quality at least as good as CodeGraph.
- **No hard per-query token budget.** Under-fetching causes retries that cost more; the aim is the right result first time.
- Combine **structure, meaning, and time/attention** as axes; **level-of-detail zoom**; **session memory**.
- Fast: native Rust, in-process with the daemon, always in sync.

## The model
Every code element (repo → package → module → file → type → function → block) is a node placed in a 3D space:

| Axis | Meaning | Source |
|---|---|---|
| **X — structure** | Where it sits in the code graph: containment, imports, calls, inheritance. Nearby = tightly coupled. | tree-sitter parse + resolved references |
| **Y — meaning** | What it's about: names, docs, identifiers, optional local embeddings. Nearby = semantically similar. | lexical features (+ optional small local embedding model) |
| **Z — time/attention** | How recently and how often it was changed, read or discussed in this project and this session. | git history, file watcher, session events |

**Levels of detail (LOD)** per node:
- **L0** name + kind + location (a few tokens)
- **L1** signature / exported surface (types, params, returns, doc first line)
- **L2** summary of behaviour + callers/callees list
- **L3** full source of the node

**Fog of war.** A query starts from a *focus* (the task, the files/symbols mentioned, the session's recent focus). The engine returns a **view**: L3 for the focus, L2 for its immediate neighbours, L1 for the next ring, L0 for what is far but relevant, and nothing for the fog. Distance combines the three axes with weights tuned by the benchmark. Moving focus ("go to `PaymentService`") reveals new areas; previously revealed areas stay revealed for the session (session memory), so the agent never re-reads what it has already seen.

**Explore tool for agents:** `index3d_view(focus, intent)` returns one compact, structured view (paths + line numbers, LOD-annotated) plus a short "also nearby" list the agent can expand with `index3d_expand(node, lod)`.

## Storage
- In-memory spatial structure (e.g. an R*-tree or grid over the three axes) + per-node LOD payloads stored in a memory-mapped, append-only file per repo under `.forge/index/`.
- Incremental updates from the file watcher: re-parse changed files only; recompute affected edges; refresh Z from events.
- Decide the backing store during M16 by measuring: custom mmap file vs `redb` vs SQLite/Turso. Speed of `view` and update latency are what matter.

## Open questions to settle in M16 (ask the user)
- Embeddings for Y: lexical only, or an optional small local model?
- How much session memory persists across sessions (per project? per branch?).
- Weighting presets per task type (bug fix vs. new feature vs. question).
