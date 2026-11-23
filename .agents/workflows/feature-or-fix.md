# Workflow — Feature or Bugfix

Use this standard loop for every scoped task.

## 1. Scope & Plan
- Check [`../tasks/BACKLOG.md`](../tasks/BACKLOG.md) or the user prompt to isolate **one** clear deliverable.
- Confirm you are on a dedicated branch or T3 Code worktree (not `main`).
- Check parallel activity (`t3_thread_list`, `git worktree list`, `pull_request_list`) so you do not overlap with another active agent on shared files (`src/app.rs`, `src/ui.rs`, `src/history.rs`).
- For changes touching [`src/app.rs`](../../src/app.rs), [`src/ui.rs`](../../src/ui.rs), or >2 modules, fill out [`../tasks/PLAN_TEMPLATE.md`](../tasks/PLAN_TEMPLATE.md) (in your notes or `/plan` mode) before editing.

## 2. Targeted Exploration
- Locate exact symbols with `rg -n` / search before reading files.
- Read only the relevant line ranges and the existing unit tests in the same module.

## 3. Implement + Test Together
- Write or update a minimal failing test (unit test or `TestBackend` render test) when fixing a bug.
- Implement the fix/feature following [`../rules/01-rust-and-architecture.md`](../rules/01-rust-and-architecture.md) through [`03-api-files-history.md`](../rules/03-api-files-history.md).

## 4. Verify (CI Parity)
Run in one pass after your final edit:
```powershell
pwsh -NoProfile -Command "cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --locked"
```

## 5. Self-Review & Handoff
- Walk through [`../tasks/REVIEW_CHECKLIST.md`](../tasks/REVIEW_CHECKLIST.md).
- Inspect `git status --short` and `git diff --stat`.
- Commit cleanly on your branch (or hand back with exact verified test counts and file links).
