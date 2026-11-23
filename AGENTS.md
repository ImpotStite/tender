# AGENTS.md

Guidelines for working effectively on **Tender** (`fortytwo-chat`), an unofficial Rust TUI & CLI client for the FortyTwo Network API.

## Architecture & Module Map

- [`src/main.rs`](src/main.rs): Binary entrypoint, CLI dispatch, and main Ratatui/Crossterm event loop.
- [`src/app.rs`](src/app.rs): Core `App` state, session lifecycle, URL opening, and unit tests.
  - `src/app/commands.rs`: Slash-command parsing and execution (`/model`, `/effort`, `/workspace`, `/open`, `/fork`, `/export`, etc.).
  - `src/app/input.rs`: Keyboard/mouse input handling, selection, paste, and `@` / `/` completion.
  - `src/app/palette.rs`: Action palette and conversation search navigation.
  - `src/app/stream.rs`: Prompt submission, message queue, and SSE stream draining.
- [`src/ui.rs`](src/ui.rs): Main layout, transcript cache, scrollbar, and render tests.
  - `src/ui/overlays.rs`: Help, setup, model/effort/theme menus, session picker, and palette overlays.
  - `src/ui/markdown.rs` & `src/ui/markdown/{code,inline,latex}.rs`: Markdown, code block folding/highlighting, inline links, tables, and LaTeX math rendering.
- [`src/api.rs`](src/api.rs): OpenAI-compatible HTTP/SSE client, model catalog rates, and context limits.
- [`src/cli.rs`](src/cli.rs) & `src/cli/{answer,commands}.rs`: Non-TUI modes (`--cli`, `--once`, `--check`).
- [`src/files.rs`](src/files.rs): Workspace file indexing (`git ls-files` fallback walk) and `@file` attachment expansion.
- [`src/history.rs`](src/history.rs): JSON conversation persistence under `history/` and `config.json` settings.
- [`src/snapshot.rs`](src/snapshot.rs): Deterministic `TestBackend` scenes (`--snapshot`, `--preview <scene>`).
- [`src/text.rs`](src/text.rs), [`src/theme.rs`](src/theme.rs), [`src/runtime.rs`](src/runtime.rs): Wrapping/cursor math, themes, and Tokio runtime helper.

## Verification Commands (CI Parity)

Match [`.github/workflows/ci.yml`](.github/workflows/ci.yml) before finishing any change:

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
```

> **Windows sandbox note:** Some tests create temporary folders via `std::env::temp_dir()`. If an agent sandbox makes `%TEMP%` read-only (`os error 5`), point `TEMP` and `TMP` to a writable folder inside `target/` (for example `target\test-tmp`) for the test run and clean it up afterward.

## TUI Iteration & Visual Checks

1. **Fastest loop (<1s):** Write or run `ratatui::backend::TestBackend` unit tests (see `src/ui.rs` and `src/snapshot.rs`) for layout, wrapping, tables, and overlays.
2. **Quick terminal preview:** Build debug and run `cargo run -- --preview welcome` (or `conversation`).
3. **WezTerm PNG capture:** Use `shots/capture-wezterm.ps1 -Scene <scene> -OutPath <png> -Profile debug` during iteration so you do not pay `release` LTO (`lto = "thin"` in `Cargo.toml`) on every tweak.
4. **Release / README screenshots:** Only rebuild `release` or update `docs/screenshots/*` when explicitly requested.

## Git & Workspace Hygiene

- Work in feature branches or T3 Code worktrees; keep `main` clean.
- `.gitattributes` enforces `LF` for source files and `CRLF` for `*.ps1` on Windows.
- Never commit local secrets or user data (`config.json`, `.env`, `history/`, `shots/`, `captures/`).
