---
name: delete-comment
description: Apply Forge's comment rule (D144) to a path. Delete tautology, excuse and stale comments, move decision records to docs/DECISIONS.md, list hacks in the current plan, and lower the comment ratchet. Use when the user types /delete-comment <path>, or before merging code that added comments.
---

# /delete-comment <path>

Sweep every comment in `<path>` (a file or folder of `.rs` files; default `crates/`) and apply the user's comment rule (D144). Comments on broken or unfinished code make later sessions build on it, so a comment must earn its place.

## 1. Find the comments

List every `//`, `///` and `//!` line with the code line after it, for example `rg -n -A1 '^\s*//' <path> -g '*.rs'`. Skip files with uncommitted edits from another session (`git -C G:\Forge status --short`), and list them at the end instead.

## 2. Put each comment in one category and act on it

| Category | What it looks like | Action |
|---|---|---|
| **Tautology** | Repeats what the name, the type or the next line already says ("The head id.", "Number of rows.", "Draw the panel."). | Delete. |
| **Excuse** | Lets a hack or an unfinished piece slide: "for now", "not built yet", "until X lands", "later", "workaround", "reserved for a future…", "unverified", "currently reports none". | Delete, and add a row (where, hack, fix) under **Comment sweep: hacks to fix** in the current milestone plan (`docs/plans/M7.5-stabilize.md`, or the plan of the milestone in progress). |
| **Stale** | Names code, slices, milestones or behaviour that no longer exist ("S2's service owns…", "only No project works today"). Check the code before deciding. | Delete. If part of the comment is still true and non-obvious, keep only that part. |
| **Decision record** | An important, non-obvious why: a trade-off, a measured bug, a platform limit, a security choice. | Move the substance into `docs/DECISIONS.md`: append to the D-row it belongs to, or add a new row with the next free number (check the main checkout too, numbers can be taken there). In the code, leave at most a one-line pointer (`// D62`, `/// D137`), and only where the code would mislead without it. |

Always keep:
- `// SAFETY:` comments on `unsafe` blocks and `unsafe impl`, and the justification next to an `#[allow(...)]`.
- Doc comments on public items that say something the name and types don't: units, ordering ("oldest first"), what `None` means, invariants, side effects, errors.
- clap doc comments on `Parser`/`Subcommand`/`Args`/`ValueEnum` items. They are the `--help` text.
- Doc comments that a `macro_rules!` pattern requires. Removing them breaks the build; change the macro instead.
- Test comments that explain why an assertion holds.

Never write a new comment that explains away broken code. Fix the code, or list the hack in the plan.

## 3. Edit

Use targeted edits that delete lines (CLAUDE rule 6). Never regenerate a file. Then run `cargo fmt` to drop the blank lines left at the top of files.

## 4. Prove it

- `cargo fmt --check`
- `cargo clippy --workspace --all-targets -- -D warnings`
- `cargo nextest run -p forge-paths -E 'binary(comment_ratchet)'`. A lower count rewrites `.comment-baseline.json`: commit that file with the sweep. A higher count fails the test.
- The tests of any crate whose code changed beyond comment removal (`cargo nextest run -p <crate>`), not the whole workspace.

## 5. Report

Report the comment lines before and after (per crate, from `.comment-baseline.json`), the new D-rows, the hack rows, and the files that were skipped.
