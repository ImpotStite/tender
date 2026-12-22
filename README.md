# Tender

[![Release](https://img.shields.io/github/v/release/ImpotStite/tender)](https://github.com/ImpotStite/tender/releases)
[![CI](https://github.com/ImpotStite/tender/actions/workflows/ci.yml/badge.svg)](https://github.com/ImpotStite/tender/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-2021%2B-orange.svg)](https://www.rust-lang.org/)

An unofficial terminal client, TUI and CLI, for the Fortytwo Network API (OpenAI-compatible).

Tender is not affiliated with Fortytwo Network.

![Welcome screen](docs/screenshots/welcome.png)

![Conversation](docs/screenshots/conversation.png)

---

## Features

- **TUI** built with [Ratatui](https://github.com/ratatui/ratatui) and [Crossterm](https://github.com/crossterm-rs/crossterm). Engine is the default theme. Also available: Monad, Tokyo Night, Catppuccin Mocha, Nord, and Gruvbox Dark. Inline Markdown for headings, lists, tables, collapsible code blocks (with 5-line syntax preview), and math.
- **Live SSE streaming** with token rate, time to first token, and usage stats for input, output, and cached tokens.
- **Agent Mode by default (via OpenCode)**: starts in Agent `Build` mode when `opencode` is available (falling back cleanly to standalone **Chat** otherwise), and lets you switch anytime between **Agent** (`Build` / `Plan`) and **Chat** (`/agent off` or `/chat`) with automatic context carry-over, live tool cards, collapsible file diffs, subagent indicators, context occupancy gauge, interactive permission/question modals, `/handoff`, and Markdown export (`<details>`).
- **API key isolation for Agent Mode**: OpenCode never sees your real `FORTYTWO_API_KEY`. It receives an ephemeral per-launch local token pointing to Tender's loopback proxy (`127.0.0.1`), which normalizes reasoning parameters, injects your real API key upstream, and computes billed Fortytwo costs.
- **Reasoning model support**: show or hide `<think>` blocks and reasoning fields with `/reasoning`. Reasoning is saved with each conversation.
- **Context and cost estimates**: Laser Blue `fortytwo/laser-blue` has a 1,048,576 context and a 262,144 output cap, at 50% off (`$0.113 / $0.002 / $0.45` per 1M input/cached/output, catalog `$0.225 / $0.004 / $0.90`). DeepSeek V4.1 Flash 1214 `deepseek/deepseek-v4.1-flash-1214` has the same limits at `$0.15 / $0.003 / $0.60` (and `1017` redirects to it). Qwen4 `qwen/qwen4-35b-a3b` has a 1,048,576 context and a 131,072 output cap, at 80% off (`$0.012 / $0.0006 / $0.072`, catalog `$0.06 / $0.003 / $0.36`). A `:free` id stays at `$0` and keeps its base model's window. Web search adds `$0.008` per charged search in Chat/CLI estimates.
- **Workspace `@file` mentions**: type `@` in the TUI input to autocomplete and attach files from the current workspace directly into your prompt (configurable via `/workspace`).
- **Conversation history** saved as JSON under `history/`. Resume with `/open`, `/title`, `/fork`, and `/export`.
- **CLI modes**: interactive `--cli`, one-shot `--once`, one-shot agent `--agent --once`, and `--check`.

---

## Quick start

### Requirements

- [Rust and Cargo](https://rustup.rs/) (Rust 2021 edition or later).
- A Fortytwo Network API key.
- A modern terminal with ANSI and UTF-8 support, such as Windows Terminal, WezTerm, Alacritty, Kitty, or iTerm2.
- *(Optional, Agent Mode only)* [OpenCode](https://opencode.ai/) CLI on `PATH` (or configured via `opencode_path` in `config.json`). Direct Chat mode, `--cli`, and `--once` work standalone without OpenCode.

### Install

Download a Windows, Linux, or macOS binary from the [GitHub Releases](https://github.com/ImpotStite/tender/releases) page, or build from source:

```bash
cargo install --path .
tender --version
```

### Build and run

```bash
cargo run --release
```

On first launch, Tender asks for your API key and endpoint. Both are stored locally in `config.json`. You can change them later with `/setup`.

```bash
cargo run --release -- --cli
cargo run --release -- --check
cargo run --release -- --once "Explain the Fermi paradox briefly"
git diff | cargo run --release -- --once "Write a concise commit message"
cargo run --release -- --agent --once "Inspect src/ and summarize test coverage"
cargo run --release -- --agent --once --allow-edits "Fix the compiler warning in src/lib.rs"
```

The binary is named `tender`.

---

## Configuration

No API key is bundled with the source. Set one through the first-launch menu, or with `FORTYTWO_API_KEY`. See `config.example.json` for the saved settings shape.

| Variable / file | Description |
| :--- | :--- |
| `FORTYTWO_API_KEY` | API key. Overrides the key saved from the first-launch menu. |
| `FORTYTWO_BASE_URL` | API endpoint. Overrides the saved endpoint. Defaults to `https://api.fortytwo.network/v1`. |
| `TENDER_DIR` | Root folder for `history/`, isolated `harness/`, and `config.json`. |
| `config.json` | Stores preferences, the API key, the endpoint, the global system prompt, the TUI draft, and optional Agent settings (`opencode_path`, `permission_policy`, `model_overrides`, `mcp`). |

Default data location:

- While developing with Cargo (`target/debug` or `target/release`): the project folder.
- Installed or standalone binary: `%APPDATA%\tender` on Windows, `$XDG_CONFIG_HOME/tender` or `~/.config/tender` elsewhere.

---

## TUI keyboard shortcuts

| Shortcut | Action |
| :--- | :--- |
| <kbd>Enter</kbd> | Send a message, or queue it while a response is streaming. |
| <kbd>Ctrl</kbd>+<kbd>Enter</kbd> | Insert a newline. |
| <kbd>Esc</kbd> | Stop generation and clear the queue, or clear the input. |
| <kbd>Page Up</kbd> / <kbd>Page Down</kbd> | Scroll the conversation. |
| <kbd>↑</kbd> / <kbd>↓</kbd> | Recall previous messages when the input is empty. |
| <kbd>Tab</kbd> | Complete a command starting with `/` or a file mention starting with `@`. |
| <kbd>Ctrl</kbd>+<kbd>P</kbd> | Open the action palette. |
| <kbd>Ctrl</kbd>+<kbd>O</kbd> or <kbd>←</kbd> (empty input) | Open saved conversations or Agent sessions. |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search the conversation. |
| <kbd>Ctrl</kbd>+<kbd>Y</kbd> | Copy the latest response. |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | Toggle reasoning visibility. |
| <kbd>F2</kbd> | Open usage and cost stats (`Ctrl+S` is unused so it cannot freeze the terminal). |
| <kbd>F1</kbd> or <kbd>?</kbd> (empty input) | Open help. |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Quit and restore the terminal. |
| <kbd>y</kbd> / <kbd>a</kbd> / <kbd>n</kbd> (permission modal) | Approve once, always allow in session, or deny tool permission. |

---

## Commands

Commands work in the TUI (Chat commands also work in `--cli`):

| Command | Action |
| :--- | :--- |
| `/help` | Show help and available commands. |
| `/agent [build\|plan\|off]` | Switch Agent mode (`build` or `plan`), or return to standalone Chat (`off`); passing text runs an initial prompt. |
| `/build` | Switch Agent mode to `Build` (full agent with configured permission policy). |
| `/plan` | Switch Agent mode to read-only `Plan`. |
| `/chat` | Return to direct Chat mode while preserving context. |
| `/permissions [strict\|ask\|auto]` | Open the interactive Agent permission policy menu or set it directly (default `ask`; saved to `config.json`). |
| `/harness [status\|logs\|restart]` | Show OpenCode harness state/session, tail logs, or restart the process. |
| `/handoff [goal]` | Summarize the current Agent session (goal, diffs, tool calls) into a fresh Agent session. |
| `/system [text]` | View or set the global default system prompt (`/system reset` restores the built-in default). |
| `/open <n>` | Resume conversation or Agent session number `n`. |
| `/delete <n>` | Permanently delete conversation or Agent session number `n`. |
| `/export [n]` | Export the current conversation (with Agent tool/diff `<details>` in Agent mode), or conversation `n`, as Markdown. |
| `/new` | Start a new conversation or Agent session; previous ones remain saved. |
| `/reasoning` | Toggle reasoning visibility. |
| `/effort [level]` | Set the effort level. In the TUI, omitting the level opens a selection menu. |
| `/max-tokens <n>` | Set the response token limit, from `1` to `262144`. Each request is clamped to the active model's published output cap. |
| `/model [id]` | Choose a model. In the TUI, omitting the ID opens the selection menu and refreshes the list. |
| `/theme [name]` | Choose a theme. In the TUI, omitting the name opens a selection menu. |
| `/title <text>` | Rename the current conversation. |
| `/fork` | Create a branch from the current conversation or Agent session. |
| `/undo` | Undo/revert the last turn. In the TUI, the prompt is restored to the input. |
| `/copy [code]` | Copy the latest response, or only its last code block. |
| `/search <text>` | Search the conversation. In the TUI, `Ctrl+F` opens the same tool. |
| `/cost` | Show session token usage and estimated cost. In the TUI, `F2` opens the stats panel. |
| `/sessions` | Open the visual session manager, or list conversations in the CLI. |
| `/palette` | Open the TUI action palette (`Ctrl+P`). |
| `/workspace [path]` | Show or set the folder used by `@file` mentions (`/workspace reset` restores the launch folder). |
| `/setup` | Open the API key and endpoint menu. It also appears the first time Tender starts. |
| `/quit` | Quit the application. |

---

## Tests

```bash
cargo test --locked
```

---

## License

MIT. See [LICENSE](LICENSE).
