# Workflow — Fast TUI Iteration

Avoid rebuilding `release` (`lto = "thin"`, `codegen-units = 1` in [`Cargo.toml`](../../Cargo.toml)) during UI tweaking. Follow this tiered loop:

## Tier 1 — Sub-second: `TestBackend` Unit Tests
- Add or run targeted tests in [`src/ui.rs`](../../src/ui.rs) or [`src/snapshot.rs`](../../src/snapshot.rs):
  ```powershell
  cargo test --locked ui::tests::
  ```
- Assert exact rendered text, styles, wrapping, alignment, and absence of panics at narrow sizes (`24x8`, `40x10`, `70x20`).

## Tier 2 — Fast Live Preview (Debug Binary)
- Build debug once and preview a built-in scene:
  ```powershell
  cargo run -- --preview welcome
  cargo run -- --preview conversation
  ```
- Press `Esc` or `q` to close early (`TENDER_PREVIEW_MS` controls duration).

## Tier 3 — WezTerm PNG Capture (Debug Profile)
- When you need to inspect real terminal fonts/colors/ligatures in WezTerm without waiting for LTO:
  ```powershell
  cargo build
  .\shots\capture-wezterm.ps1 -Scene conversation -OutPath captures\check.png -Profile debug
  ```

## Tier 4 — Final Release / Docs Screenshots (Only When Requested)
- Rebuild `cargo build --release` and capture with `-Profile release` (default) only before a release or when explicitly refreshing `docs/screenshots/*`.
