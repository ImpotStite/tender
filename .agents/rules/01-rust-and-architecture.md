# Rule 01 — Rust & Architecture

## Hard Rules
1. **Zero compiler or Clippy warnings:** Every change must pass `cargo clippy --all-targets -- -D warnings` and `cargo fmt --check`.
2. **No unapproved dependencies:** Do not add crates to [`Cargo.toml`](../../Cargo.toml) unless explicitly requested or justified by a clear requirement. Reuse existing crates (`crossterm`, `ratatui`, `reqwest`, `serde_json`, `time`, `tokio`, `unicode-width`) and internal helpers first.
3. **Do not bloat giant files:** [`src/app.rs`](../../src/app.rs), [`src/app/input.rs`](../../src/app/input.rs), [`src/ui.rs`](../../src/ui.rs), and [`src/ui/overlays.rs`](../../src/ui/overlays.rs) are already large. Extract new cohesive helpers or submodules under `src/app/` or `src/ui/` instead of piling unrelated logic into those files.
4. **UTF-8 & display-width safety:** Never slice `&str` at raw byte offsets without guaranteeing char boundaries (`char_indices`, `is_char_boundary`), and use `unicode-width` / [`src/text.rs`](../../src/text.rs) helpers for terminal column math.
5. **Cross-platform parity:** CI runs on `ubuntu-latest`, `windows-latest`, and `macos-latest` ([`.github/workflows/ci.yml`](../../.github/workflows/ci.yml)). Guard OS-specific code cleanly with `#[cfg(windows)]` / `#[cfg(not(windows))]` and avoid shell-invocation shortcuts when a direct OS/Rust API exists.

## Style & Maintainability
- Prefer small, single-purpose functions with early returns and shallow nesting.
- Unify similar command/menu/variant branches through tables or shared helpers rather than duplicated `match` arms.
- Preserve existing comments and docstrings unrelated to your diff.
