# Project Backlog

Keep each item small enough for **one T3 Code thread / one branch**. Move items to **Done** (with commit/PR ref) or delete them once merged.

Do **not** treat this file as a lock. Live status = T3 threads, worktrees, Draft PRs. Update checkboxes here only after the change is on `main`.

## Active Roadmap

See [`../../PLAN.md`](../../PLAN.md). Nothing of the harness is in the tree yet (`src/main.rs` has no `proxy` / `harness` module). Next executable PLAN work is **Vague 0A** (capture real `opencode serve` fixtures). Do not start Vague 1 lots before that.

Recommended order on `main`:

1. Optional maintainability below (splits / temp-dir helper) if you want a smaller Vague 2 blast radius.
2. Vague 0A fixtures, then 0B frozen types.
3. Vague 1 lots in parallel, then **1F** seam tests, then Vague 2 **sequentially** (2A1 → 2A2 → 2A3 → 2B).

## Next (Maintainability & Test Hygiene)

These help agents **before** they touch `app.rs` / `ui.rs` for Agent mode. They are not blockers for Vague 0A.

- [ ] **Narrow-viewport `TestBackend` suite:** `draw_guard` already runs when `width < 40` or `height < 14` ([`src/ui.rs`](../../src/ui.rs)). Encode that, then `40x14`, `70x20`, and `104x36` (snapshot default). A raw `24x8` test of the full layout is the wrong target.
- [ ] **Unique temp-dir helper:** Tests currently use `std::env::temp_dir().join(format!("tender-…-{}", std::process::id()))` in [`src/history.rs`](../../src/history.rs), [`src/files.rs`](../../src/files.rs), [`src/app.rs`](../../src/app.rs), [`src/cli.rs`](../../src/cli.rs). Replace with a shared atomic counter so parallel tests in one process cannot collide.
- [ ] **Split the four large files before Vague 2:** `src/app.rs` ~89 KB, `src/ui.rs` ~59 KB, `src/app/input.rs` ~57 KB, `src/ui/overlays.rs` ~56 KB. Extract cohesive pieces (clipboard/URL helpers, transcript cache, header, a single overlay module per modal). Do **not** mix this refactor with Agent wiring.

## Later / Ideas

- [ ] Shared `CARGO_TARGET_DIR` / `sccache` for multi-worktree Windows builds.
- [ ] Optional GitHub Release workflow for cross-OS binaries.
- [ ] **ACP adapter (`src/harness/acp.rs`)** only after the OpenCode MVP has been used for real. Trait `HarnessClient` is the extension point (PLAN Vague 4).
