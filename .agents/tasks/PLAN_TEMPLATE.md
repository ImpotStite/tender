# Plan Template

Copy or fill this structure before implementing non-trivial changes.

## Goal
- What user-facing or internal problem does this solve?

## Non-Goals
- What is explicitly out of scope for this branch/thread?

## Files & Modules Affected
- List exact files/functions to modify (keep scope tight).
- If this is a [`PLAN.md`](../../PLAN.md) lot, paste the **exclusive file list** and confirm you will not edit `src/harness/types.rs` (after Vague 0) except via a `chore/contract-*` PR.

## Parallel check
- Unsettled threads (`t3_thread_list`), worktrees (`t3_worktree_list`), open PRs (`pull_request_list`):
- Overlap on `src/app.rs` / `src/ui.rs` / `src/history.rs` / `Cargo.toml` / `.agents/README.md`?

## Edge Cases & Platform Risks
- Windows vs macOS/Linux (paths, key events, line endings, process kill / Job Object)?
- UTF-8 / `draw_guard` (`width < 40` or `height < 14`) / streaming mid-turn / `cache_stable`?
- `config.json` merge (`save_settings`) and older `history/*.json` (unknown keys already ignored)?
- Chat-only facts: `/undo` and `/fork` are local today; `transcript()` does not replay reasoning.

## Verification Plan
- Unit / `TestBackend` tests to add or update:
- CI parity: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`
- Visual check? (`--preview welcome|conversation` / `capture-wezterm.ps1 -Profile debug` / none)
- Commit? Only if the user asked. Otherwise handoff diff + commands run.
