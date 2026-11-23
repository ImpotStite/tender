# Workflow - Multi-Agent Coordination

Use this when the task is a [`PLAN.md`](../../PLAN.md) lot, a contract change, or any work that could collide with another thread. Ordinary single-file fixes still follow [`feature-or-fix.md`](feature-or-fix.md).

## Current tree (do not invent modules)

As of the docs hardening (2026-11-23), Tender is a **chat TUI/CLI only**:

- [`src/main.rs`](../../src/main.rs) modules: `api`, `app`, `cli`, `files`, `history`, `runtime`, `snapshot`, `text`, `theme`, `ui`. There is **no** `proxy`, `harness`, or `tests/` crate directory.
- [`Cargo.toml`](../../Cargo.toml) has `serde_json` but **no** `serde` derive crate. Tokio features are `macros`, `rt-multi-thread`, `signal`, `sync`, `time` (no `net` / `process` / `io-util` yet). [`src/runtime.rs`](../../src/runtime.rs) already calls `enable_all()` on the builder.
- [`FoldKey`](../../src/app.rs) is `Code(usize, usize)` only. [`COMMANDS`](../../src/app.rs) is a fixed `[(&str, &str); 22]`. [`HELP_KEYS`](../../src/ui.rs) is `[(&str, &str); 18]`.
- [`App::drain`](../../src/app.rs) reads `rx` and `chat_rx` only. `Drop` aborts `chat_job` and `models_job` only.
- `/undo` truncates the last local user turn and restores the prompt ([`src/app/commands.rs`](../../src/app/commands.rs)). `/fork` clones the JSON `Conversation`. Neither talks to OpenCode.
- Chat requests already send top-level `reasoning_effort` ([`src/api.rs`](../../src/api.rs) `run_chat`). SSE usage is `prompt_tokens`, `completion_tokens`, and `prompt_tokens_details.cached_tokens`. Assistant replay via `transcript()` sends `content` only, never `reasoning`.

Vague 0 is what introduces harness modules. Until it lands on `main`, do not write `src/proxy.rs` / `src/harness/*` as if they existed.

## Before editing

1. Confirm you are **not on `main`**. One lot, one branch, one T3 thread.
2. Inspect live work, not [`BACKLOG.md`](../tasks/BACKLOG.md):
   - `t3_thread_list` (unsettled / running)
   - `t3_worktree_list` / `git worktree list`
   - `pull_request_list`
3. If another thread or Draft PR already owns a file in your lot, **stop and tell the user**. Do not "just take a slice".
4. Read the lot in [`PLAN.md`](../../PLAN.md) plus this file. Do not read every `.agents/rules/*` file unless the lot needs it.

## File ownership

- Edit **only** the exclusive files of your lot. Shared contracts live in `src/harness/types.rs` (after Vague 0) and must not be "fixed in passing".
- If a frozen signature is wrong, do **not** work around it with `serde_json::Value`, extra headers, or a private copy of the type. Open a **contract PR** (see below) and wait.
- [`BACKLOG.md`](../tasks/BACKLOG.md) is not a lock file. Do not flip checkboxes there from a worktree. Status is the thread, the Draft PR, and `PLAN.md` checkboxes on `main` after merge.

## Draft PRs and merge

- Open a **Draft** PR as soon as the branch has a compiling stub or the first real commit. Link it to the thread.
- CI must match [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml): `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`.
- **The user merges to `main`.** Agents do not merge, force-push, or rebase other lots unless the user says so.
- Vague 1 lots may land independently because their files are disjoint. **Lot 1F** (seam tests) is the gate before Vague 2. Do not start 2A while 1F is red.
- Rebase onto `main` when Vague 0 or a contract PR lands, before you call the lot done.

## Frozen contracts (`src/harness/types.rs` and friends)

After Vague 0 is on `main`:

1. Lots 1A–1E treat `src/harness/types.rs`, public `src/proxy.rs` types, and the `src/ui/agent*.rs` function signatures as **read-only**.
2. A needed breaking change is its own branch `chore/contract-<topic>` that **only** touches contract files (and their unit tests / fixtures). Description must name every lot that has to rebase.
3. No lot implements the new field until that contract PR is on `main`.
4. Fixtures under `tests/fixtures/` are part of the contract. Do not "improve" captured OpenCode payloads to match your parser. Change the parser or open a contract PR that replaces the fixture with a newly captured trace.

## Blocked lot

If you cannot finish without a file you do not own:

- Say which symbol, which owner lot, and what you tried.
- Leave the branch compiling (stub `todo!` / empty `Ok` only if Vague 0 already allowed that stub).
- Do not silently expand scope into `src/app.rs`, `src/ui.rs`, `Cargo.toml`, or `src/harness/types.rs`.

## Integrator (1F, then Vague 2)

- Lot **1F** owns `tests/seams.rs` (and only that file, plus tiny helpers under `tests/common/` if needed). It does not rewrite lots 1A–1E.
- Vague 2 is sequential: **2A1 → 2A2 → 2A3 → 2B**, same agent or a hand-off, never two agents on `src/app.rs` / `src/ui.rs` at once.
- 2B starts only after 2A3 is on `main` (or on the same branch if the user asked for one integrator branch).

## Commits

Commit only when the user asks. Otherwise hand back `git diff --stat`, the files you touched, and the CI commands you actually ran.
