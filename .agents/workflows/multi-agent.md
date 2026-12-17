# Workflow - Multi-Agent Coordination

Use this when work could collide with another thread, or when changing the harness contract. Ordinary single-file fixes still follow [`feature-or-fix.md`](feature-or-fix.md).

## Current tree

The OpenCode harness and the loopback proxy are on `main`:

- [`src/lib.rs`](../../src/lib.rs) modules include `api`, `app`, `cli`, `files`, `harness`, `history`, `proxy`, `runtime`, `snapshot`, `text`, `theme`, `ui`.
- Integration tests live in [`tests/`](../../tests).
- Chat still sends top-level `reasoning_effort`. SSE usage is `prompt_tokens`, `completion_tokens`, and `prompt_tokens_details.cached_tokens`. `transcript()` replays `content` only.
- In Chat, `/undo` and `/fork` are local conversation operations. In Agent mode they go through the harness.

## Before editing

1. Confirm you are **not on `main`**. One task, one branch, one T3 thread.
2. Inspect live work, not [`BACKLOG.md`](../tasks/BACKLOG.md):
   - `t3_thread_list` (unsettled / running)
   - `t3_worktree_list` / `git worktree list`
   - `pull_request_list`
3. If another thread or Draft PR already owns a file you need, **stop and tell the user**.

## File ownership

- Do not edit `src/harness/types.rs` in passing. A breaking contract change is its own branch `chore/contract-<topic>` that only touches the contract, its unit tests, and fixtures.
- Fixtures under `tests/fixtures/` stay captured OpenCode payloads. Do not edit them to match a parser. Change the parser, or replace the fixture with a newly captured trace in a contract PR.
- [`BACKLOG.md`](../tasks/BACKLOG.md) is not a lock file. Do not flip checkboxes there from a worktree. Update it only when the change lands on `main`.

## Draft PRs and merge

- Open a **Draft** PR as soon as the branch has a compiling change. Link it to the thread.
- CI must match [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml): `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`.
- **The user merges to `main`.** Agents do not merge, force-push, or rebase other work unless the user says so.
- Never two agents on `src/app.rs` / `src/ui.rs` at once.

## Commits

Commit only when the user asks. Otherwise hand back `git diff --stat`, the files you touched, and the CI commands you actually ran.
