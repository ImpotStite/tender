# Pre-Commit / Pre-PR Review Checklist

- [ ] **Scope:** Changes match one single task; no unrelated edits or leftover debug code.
- [ ] **Rust & Clippy:** `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` pass with zero warnings.
- [ ] **Tests:** `cargo test --locked` passes completely after the final edit (no skipped/relaxed assertions).
- [ ] **Cross-platform:** Windows/Unix path handling, `#[cfg(windows)]` guards, and LF/CRLF rules respected.
- [ ] **TUI safety:** Terminal restore guards intact; narrow terminal sizes handled without panics.
- [ ] **Security & privacy:** No API keys, `config.json`, `.env`, `history/`, `shots/`, or `captures/` staged.
- [ ] **Git hygiene:** On a feature branch/worktree (not `main`), clean `git diff --stat`.
