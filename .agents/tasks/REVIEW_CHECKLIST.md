# Pre-Commit / Pre-PR Review Checklist

- [ ] **Scope:** Changes match one task (or one PLAN lot's exclusive files). No leftover debug. No drive-by edit of `src/harness/types.rs` / `Cargo.toml` / `.agents/README.md`.
- [ ] **Rust & Clippy:** `cargo fmt --check` and `cargo clippy --all-targets -- -D warnings` pass with zero warnings.
- [ ] **Tests:** `cargo test --locked` passes after the **final** edit (no skipped/relaxed assertions).
- [ ] **Cross-platform:** Windows/Unix paths, `#[cfg(windows)]`, LF/CRLF (`.gitattributes`: LF for source, CRLF for `*.ps1`).
- [ ] **TUI safety:** Terminal restore guards intact. `draw_guard` still covers `width < 40` / `height < 14`. New folds do not panic on the `FoldKey` match in `src/app/input.rs`.
- [ ] **Security & privacy:** No API keys, `config.json`, `.env`, `history/`, `shots/`, or `captures/` staged. Proxy/harness work does not write `FORTYTWO_API_KEY` into `opencode.json`.
- [ ] **Git hygiene:** Feature branch/worktree (not `main`). Clean `git diff --stat`. Commit only if the user asked.
- [ ] **Parallel:** You checked threads / worktrees / PRs if you touched a shared core file.
