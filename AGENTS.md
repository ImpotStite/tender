# AGENTS.md

Guidelines for working effectively on **Tender** (`fortytwo-chat`), an unofficial Rust TUI & CLI client for the FortyTwo Network API.

## Structured Playbooks & Rules (`.agents/`)

Read the matching guide in [`.agents/`](.agents/README.md) before starting work:

| Task / Area | Read First |
| :--- | :--- |
| Overview & index | [`.agents/README.md`](.agents/README.md) |
| Active multi-agent roadmap | [`PLAN.md`](PLAN.md) |
| Rust code, modularity, UTF-8, cross-OS | [`.agents/rules/01-rust-and-architecture.md`](.agents/rules/01-rust-and-architecture.md) |
| TUI layout, `TestBackend`, snapshots | [`.agents/rules/02-tui-and-rendering.md`](.agents/rules/02-tui-and-rendering.md) |
| API, `@file` mentions, `history/`, secrets | [`.agents/rules/03-api-files-history.md`](.agents/rules/03-api-files-history.md) |
| Git branches, worktrees, commits | [`.agents/rules/04-git-and-workflow.md`](.agents/rules/04-git-and-workflow.md) |
| CI parity & Windows test sandbox | [`.agents/rules/05-testing-and-ci.md`](.agents/rules/05-testing-and-ci.md) |
| End-to-end feature / fix loop | [`.agents/workflows/feature-or-fix.md`](.agents/workflows/feature-or-fix.md) |
| Fast TUI visual iteration | [`.agents/workflows/ui-iteration.md`](.agents/workflows/ui-iteration.md) |
| Version bump & release | [`.agents/workflows/release-checklist.md`](.agents/workflows/release-checklist.md) |
| Prioritized work queue & templates | [`.agents/tasks/BACKLOG.md`](.agents/tasks/BACKLOG.md), [`PLAN_TEMPLATE.md`](.agents/tasks/PLAN_TEMPLATE.md), [`REVIEW_CHECKLIST.md`](.agents/tasks/REVIEW_CHECKLIST.md) |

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

## Non-Negotiable Rules Summary

- **Work on branches/worktrees, not `main`:** Keep `main` clean; one task per thread/branch.
- **Check parallel agents first:** Inspect `t3_thread_list`, `git worktree list`, and `pull_request_list` before editing shared core files (`src/app.rs`, `src/ui.rs`, `src/history.rs`).
- **Keep large files modular:** Prefer extracting helpers into `src/app/*` and `src/ui/*` rather than growing [`src/app.rs`](src/app.rs) or [`src/ui.rs`](src/ui.rs).
- **Iterate fast on TUI:** Prefer `TestBackend` unit tests and `--preview` / `shots/capture-wezterm.ps1 -Profile debug`; reserve `release` LTO builds and `docs/screenshots/*` updates for explicit requests.
- **Protect secrets & line endings:** `.gitattributes` enforces `LF` for source/docs and `CRLF` for `*.ps1`; never commit `config.json`, `.env`, `history/`, `shots/`, or `captures/`.
