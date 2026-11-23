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
