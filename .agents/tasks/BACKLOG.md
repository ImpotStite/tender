# Project Backlog

Keep each item small enough for **one T3 Code thread / one branch**. Move items to **Done** (with commit/PR ref) or delete them once merged.

Do **not** treat this file as a lock. Live status = T3 threads, worktrees, Draft PRs. Update checkboxes here only after the change is on `main`.

## Shipped

Agent mode, the loopback proxy, and the OpenCode harness are on `main` (Tender 1.2.0). Do not restart that work.

## Next (Maintainability & Test Hygiene)

- [ ] **Unique temp-dir helper:** Tests currently use `std::env::temp_dir().join(format!("tender-…-{}", std::process::id()))` in [`src/history.rs`](../../src/history.rs), [`src/files.rs`](../../src/files.rs), [`src/app.rs`](../../src/app.rs), [`src/cli.rs`](../../src/cli.rs). Replace with a shared atomic counter so parallel tests in one process cannot collide.
- [ ] **Split the four large files:** `src/app.rs`, `src/ui.rs`, `src/app/input.rs`, `src/ui/overlays.rs`. Extract cohesive pieces (clipboard/URL helpers, transcript cache, header, a single overlay module per modal).

## Later / Ideas

- [ ] Shared `CARGO_TARGET_DIR` / `sccache` for multi-worktree Windows builds.
- [ ] **ACP adapter (`src/harness/acp.rs`)** only after the OpenCode MVP has been used for real. Trait `HarnessClient` is the extension point.
