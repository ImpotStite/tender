# Rule 04 — Git & Workflow Discipline

## Hard Rules
1. **Never develop directly on `main`:** Always work in a dedicated T3 Code worktree or feature branch (`feat/<topic>`, `fix/<topic>`, `refactor/<topic>`, `chore/<topic>`, `docs/<topic>`).
2. **One thread = one scoped deliverable:** Avoid multi-purpose mega-threads or >500-line mixed diffs. Finish, verify, commit, and settle before starting unrelated work.
3. **Never push, force-push, or rewrite shared history unasked:** Only push to `origin` or merge into `main` when explicitly instructed by the user.
4. **Line endings stay consistent:** [`.gitattributes`](../../.gitattributes) enforces `LF` for code/markdown/workflows and `CRLF` for `*.ps1`. Do not override this per-file.
5. **Keep local artifacts out of Git:** Never force-add `config.json`, `.env`, `history/`, `shots/`, `captures/`, or `target/`.

## Commit Hygiene
- Write concise imperative commit subjects summarizing the *what* and *why* (e.g., `Fix @file completion when cursor sits mid-token`).
- Stage only files belonging to the task; run `git status --short` and `git diff --stat` before committing.

## Parallel Agent Coordination & Visibility
1. **Check active work before editing shared core files:** Before modifying [`src/app.rs`](../../src/app.rs), [`src/ui.rs`](../../src/ui.rs), [`src/history.rs`](../../src/history.rs), or [`Cargo.toml`](../../Cargo.toml), inspect what other agents are currently working on:
   - T3 Code threads: `t3_thread_list` (and `t3_thread_read` for any active/unsettled thread in the same area).
   - Worktrees & branches: `git worktree list` / `t3_worktree_list`.
   - Open PRs & issues: `pull_request_list` and `list_issues`.
2. **Respect file ownership:** If another active thread or open PR already touches the same large file, warn the user or wait/coordinate rather than creating overlapping conflicts. Prefer splitting independent work into separate submodules.
3. **Do not use `BACKLOG.md` as a live lock file across parallel worktrees:** Track live in-progress status via T3 Code threads, linked issues, or Draft PRs (`link_pull_request` / `link_issue`). Update [`BACKLOG.md`](../tasks/BACKLOG.md) only when landing/merging into `main`.
4. **Multi-agent plans:** For large coordinated batches across several modules at once, prefer `/teamwork` (shared swarm board) rather than ad-hoc independent threads editing overlapping code.
