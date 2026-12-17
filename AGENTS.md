# AGENTS.md

Guidelines for working effectively on **Tender** (`fortytwo-chat`), an unofficial Rust TUI & CLI client for the Fortytwo Network API.

## Structured Playbooks & Rules (`.agents/`)

Read [`.agents/README.md`](.agents/README.md), then **only** the files that match the task. Do not load the whole tree.

| If the task is… | Read |
| :--- | :--- |
| Any code change | Matching rule in [`.agents/rules/`](.agents/rules) (`01` Rust, `02` TUI, `03` API/files/history, `04` git, `05` CI) |
| Feature or bugfix | [`.agents/workflows/feature-or-fix.md`](.agents/workflows/feature-or-fix.md) |
| TUI layout / markdown / overlays | [`.agents/rules/02-tui-and-rendering.md`](.agents/rules/02-tui-and-rendering.md), [`.agents/workflows/ui-iteration.md`](.agents/workflows/ui-iteration.md) |
| Version bump / tag | [`.agents/workflows/release-checklist.md`](.agents/workflows/release-checklist.md) |
| Picking work | [`.agents/tasks/BACKLOG.md`](.agents/tasks/BACKLOG.md) |
| Agent harness, proxy, OpenCode, or parallel fan-out | [`.agents/workflows/multi-agent.md`](.agents/workflows/multi-agent.md) |
| Large change to `src/app.rs` / `src/ui.rs` / >2 modules | [`.agents/tasks/PLAN_TEMPLATE.md`](.agents/tasks/PLAN_TEMPLATE.md) |
| Before commit or PR | [`.agents/tasks/REVIEW_CHECKLIST.md`](.agents/tasks/REVIEW_CHECKLIST.md) |
| Tighten verbose prose or code (`debloat`) | [`.agents/skills/debloat/SKILL.md`](.agents/skills/debloat/SKILL.md) |

## Architecture & Module Map

Library modules ([`src/lib.rs`](src/lib.rs)): `api`, `app`, `cli`, `files`, `harness`, `history`, `proxy`, `runtime`, `snapshot`, `text`, `theme`, `ui`. Integration tests live in [`tests/`](tests).

- [`src/main.rs`](src/main.rs): Binary entrypoint, CLI dispatch, and main Ratatui/Crossterm event loop.
- [`src/app.rs`](src/app.rs): Core `App` state, `FoldKey` (`Code`, `Reasoning`, `Tool`, `Diff`), `COMMANDS` (fixed length 29), session lifecycle, URL opening, unit tests.
  - `src/app/commands.rs`: Slash-command parsing (`/model`, `/effort`, `/workspace`, `/open`, `/fork`, `/export`, …). In Chat, `/undo` and `/fork` are local conversation ops. In Agent mode they go through the harness.
  - `src/app/input.rs`: Keyboard/mouse, selection, paste, `@` / `/` completion.
  - `src/app/palette.rs`: Action palette and conversation search navigation.
  - `src/app/stream.rs`: Prompt submission, message queue, SSE drain into `chat_rx`. `transcript()` sends `role` + `content` only (no reasoning replay).
  - `src/app/agent.rs`, `src/app/handoff.rs`: Agent session lifecycle and `/handoff`.
- [`src/ui.rs`](src/ui.rs): Main layout, transcript cache (`cache_width` / `cache_stable`), scrollbar, `HELP_KEYS` (length 22), render tests. `draw_guard` if width < 40 or height < 14.
  - `src/ui/overlays.rs`: Help, setup, model/effort/theme menus, session picker, palette. Draw order: help, palette, session picker, stats, choice, setup, then question and permission modals.
  - `src/ui/agent.rs`, `src/ui/agent_overlays.rs`: Agent cards, diffs, and permission/question modals.
  - `src/ui/markdown.rs` & `src/ui/markdown/{code,inline,latex}.rs`: Markdown, code folding, links, tables, LaTeX.
- [`src/api.rs`](src/api.rs): OpenAI-compatible HTTP/SSE client. Outbound `reasoning_effort` is already top-level. Usage is `prompt_tokens` / `completion_tokens` / `prompt_tokens_details.cached_tokens`. Rates and context windows follow the published catalog (Qwen4 and DeepSeek `1_048_576`, Nemotron `262_144`, per-model output caps).
- [`src/cli.rs`](src/cli.rs) & `src/cli/{answer,commands,agent}.rs`: Non-TUI modes (`--cli`, `--once`, `--agent --once`, `--check`).
- [`src/proxy.rs`](src/proxy.rs): Loopback proxy. OpenCode authenticates with an ephemeral local token. The Fortytwo API key is added only on the upstream request.
- [`src/harness/`](src/harness): OpenCode process, isolated config, and HTTP/SSE client. Wire fixtures match OpenCode 1.19.5. Contract changes to [`src/harness/types.rs`](src/harness/types.rs) are their own PR.
- [`src/files.rs`](src/files.rs): Workspace index via `git ls-files --exclude-standard` with `SKIP_DIRS` walk fallback, `@file` expansion, jail tests.
- [`src/history.rs`](src/history.rs): JSON conversations under `history/`, `config.json` merge-patch (`save_settings`).
- [`src/snapshot.rs`](src/snapshot.rs): `TestBackend` scenes (`--snapshot`, `--preview` currently `welcome` \| `conversation`).
- [`src/text.rs`](src/text.rs), [`src/theme.rs`](src/theme.rs), [`src/runtime.rs`](src/runtime.rs): Wrapping/cursor math, themes, Tokio runtime (`enable_all()` on a 2-worker builder).

## Verification Commands (CI Parity)

Match [`.github/workflows/ci.yml`](.github/workflows/ci.yml) after the **final** edit:

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
```

> **Windows sandbox note:** Some tests create folders via `std::env::temp_dir()` using `tender-…-{pid}` names. If the sandbox makes `%TEMP%` read-only (`os error 5`), point `TEMP` and `TMP` to a writable folder inside `target/` (for example `target\test-tmp`) and delete it afterward.

## Non-Negotiable Rules Summary

- **Work on branches/worktrees, not `main`:** One task per thread/branch. Commit only when the user asks, otherwise hand back `git diff --stat` and the CI commands you ran.
- **Check parallel agents first:** `t3_thread_list`, `t3_worktree_list` / `git worktree list`, `pull_request_list` before editing shared files (`src/app.rs`, `src/ui.rs`, `src/history.rs`, `Cargo.toml`, `.agents/README.md`).
- **Harness contracts stay frozen in passing:** Changes to [`src/harness/types.rs`](src/harness/types.rs) go through a dedicated contract PR. See [`.agents/workflows/multi-agent.md`](.agents/workflows/multi-agent.md).
- **Keep large files modular:** Prefer `src/app/*` and `src/ui/*` rather than growing [`src/app.rs`](src/app.rs), [`src/app/input.rs`](src/app/input.rs), [`src/ui.rs`](src/ui.rs), or [`src/ui/overlays.rs`](src/ui/overlays.rs).
- **Iterate fast on TUI:** `TestBackend` and `--preview` / `shots/capture-wezterm.ps1 -Profile debug`. Reserve `release` LTO and `docs/screenshots/*` for explicit requests.
- **Protect secrets & line endings:** `.gitattributes` enforces `LF` for source/docs and `CRLF` for `*.ps1`. Never commit `config.json`, `.env`, `history/`, `shots/`, or `captures/`.
