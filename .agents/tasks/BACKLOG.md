# Project Backlog

Keep each item small enough for **one T3 Code thread / one branch**. Move items to **Done** (with commit/PR ref) or delete them once merged.

## Active / Pending Review
- [ ] Review & merge `chore/workflow-setup` into `main` (and push) so new worktrees inherit `AGENTS.md`, `.gitattributes`, and `.agents/`.
- [ ] Review & merge `fix/pending-improvements` (`0adcd8a`) into `main` (CI `fmt`/`clippy`, API timeouts, URL safety, `@file` deduplication, markdown/table/search folds).

## Next (High-Value Workflow & Maintainability)
- [ ] **Narrow-viewport `TestBackend` regression suite:** Encode `24x8`, `40x10`, `70x20` layout assertions in [`src/ui.rs`](../../src/ui.rs) / [`src/snapshot.rs`](../../src/snapshot.rs) so narrow-screen regressions are caught automatically by `cargo test`.
- [ ] **Unique temp-dir helper for tests:** Replace PID-only `std::env::temp_dir().join(format!("tender-...-{}", std::process::id()))` across tests with a shared atomic counter helper so parallel tests never collide on the same temp folder.
- [ ] **Incremental split of [`src/app.rs`](../../src/app.rs) (~88 KB) & [`src/ui.rs`](../../src/ui.rs) (~55 KB):** Extract cohesive sub-responsibilities (e.g., URL/clipboard helpers, transcript cache, header rendering) into submodules to shrink agent context reads.

## Later / Ideas
- [ ] Shared `CARGO_TARGET_DIR` / `sccache` setup guide for fast multi-worktree builds on Windows.
- [ ] Optional GitHub Release workflow in `.github/workflows/` for cross-OS binaries.
