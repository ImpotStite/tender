# Rule 04 — Git & Workflow Discipline

## Hard Rules
1. **Never develop directly on `main`:** Always work in a dedicated T3 Code worktree or feature branch (`feat/<topic>`, `fix/<topic>`, `refactor/<topic>`, `chore/<topic>`, `docs/<topic>`).
2. **One thread = one scoped deliverable:** Avoid multi-purpose mega-threads or >500-line mixed diffs. Finish, verify, and hand back (commit only if the user asked) before starting unrelated work.
3. **Never push, force-push, or rewrite shared history unasked:** Only push to `origin` or merge into `main` when explicitly instructed by the user.
4. **Line endings stay consistent:** [`.gitattributes`](../../.gitattributes) enforces `LF` for code/markdown/workflows and `CRLF` for `*.ps1`. Do not override this per-file.
5. **Keep local artifacts out of Git:** Never force-add `config.json`, `.env`, `history/`, `shots/`, `captures/`, or `target/`.

## Commit Hygiene
- Write concise imperative commit subjects summarizing the *what* and *why* (e.g., `Fix @file completion when cursor sits mid-token`).
- Stage only files belonging to the task; run `git status --short` and `git diff --stat` before committing.

## Parallel Agent Coordination & Visibility
Full runbook: [`../workflows/multi-agent.md`](../workflows/multi-agent.md). Short form:

1. **Check active work before editing shared files:** [`src/app.rs`](../../src/app.rs), [`src/ui.rs`](../../src/ui.rs), [`src/history.rs`](../../src/history.rs), [`Cargo.toml`](../../Cargo.toml), [`.agents/README.md`](../README.md). Inspect:
   - T3 Code threads: `t3_thread_list` (and `t3_thread_read` for any active/unsettled thread in the same area).
   - Worktrees & branches: `git worktree list` / `t3_worktree_list`.
   - Open PRs & issues: `pull_request_list` and `list_issues`.
2. **Respect file ownership:** If another active thread or Draft PR already touches the same file, warn the user. Do not take a "slice". PLAN lots have exclusive file lists; `src/harness/types.rs` (once it exists) is read-only outside a `chore/contract-*` PR.
3. **Do not use `BACKLOG.md` as a live lock file:** Status lives in the thread, the Draft PR, and `PLAN.md` checkboxes **on `main` after merge**. Update [`BACKLOG.md`](../tasks/BACKLOG.md) only when landing into `main`.
4. **The user merges to `main`.** Open Draft PRs early. Do not merge, force-push, or rebase someone else's lot unasked.
5. **Commit only when the user asks.** Handoff is `git diff --stat` plus the CI commands you ran.
