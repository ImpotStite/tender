# Rule 01 — Rust & Architecture

## Hard Rules
1. **Zero compiler or Clippy warnings:** Every change must pass `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check`.
2. **No unapproved dependencies:** Do not add crates to [`Cargo.toml`](../../Cargo.toml) unless explicitly requested or justified by a clear requirement. Reuse existing crates (`crossterm`, `ratatui`, `reqwest`, `serde_json`, `time`, `tokio`, `unicode-width`) and internal helpers first. Today there is **no** `serde` derive crate; adding `serde` + `ignore` + extra Tokio features (`net`, `io-util`, `process`) is reserved for [`PLAN.md`](../../PLAN.md) Vague 0, which also owns `Cargo.lock`.
3. **Do not bloat giant files:** Approximate sizes on disk: [`src/app.rs`](../../src/app.rs) ~89 KB, [`src/ui.rs`](../../src/ui.rs) ~59 KB, [`src/app/input.rs`](../../src/app/input.rs) ~57 KB, [`src/ui/overlays.rs`](../../src/ui/overlays.rs) ~56 KB. Extract new cohesive helpers under `src/app/` or `src/ui/` instead of growing those four.
4. **UTF-8 & display-width safety:** Never slice `&str` at raw byte offsets without guaranteeing char boundaries (`char_indices`, `is_char_boundary`), and use `unicode-width` / [`src/text.rs`](../../src/text.rs) helpers for terminal column math.
5. **Cross-platform parity:** CI runs on `ubuntu-latest`, `windows-latest`, and `macos-latest` ([`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)). Guard OS-specific code cleanly with `#[cfg(windows)]` / `#[cfg(not(windows))]` and avoid shell-invocation shortcuts when a direct OS/Rust API exists.

## Style & Maintainability
- Prefer small, single-purpose functions with early returns and shallow nesting.
- Unify similar command/menu/variant branches through tables or shared helpers rather than duplicated `match` arms.
- Preserve existing comments and docstrings unrelated to your diff.
