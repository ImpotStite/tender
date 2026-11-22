# Tender

[![Release](https://img.shields.io/github/v/release/ImpotStite/tender)](https://github.com/ImpotStite/tender/releases)
[![CI](https://github.com/ImpotStite/tender/actions/workflows/ci.yml/badge.svg)](https://github.com/ImpotStite/tender/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-2021%2B-orange.svg)](https://www.rust-lang.org/)

An unofficial terminal client, TUI and CLI, for the FortyTwo Network API (OpenAI-compatible).

Tender is not affiliated with FortyTwo Network.

![Welcome screen](docs/screenshots/welcome.png)

![Conversation](docs/screenshots/conversation.png)

---

## Features

- **TUI** built with [Ratatui](https://github.com/ratatui/ratatui) and [Crossterm](https://github.com/crossterm-rs/crossterm). Engine is the default theme. Also available: Monad, Tokyo Night, Catppuccin Mocha, Nord, and Gruvbox Dark. Inline Markdown for headings, lists, tables, code blocks, and math.
- **Live SSE streaming** with token rate, time to first token, and usage stats for input, output, and cached tokens.
- **Reasoning model support**: show or hide `<think>` blocks and reasoning fields with `/reasoning`. Reasoning is saved with each conversation.
- **Context and cost estimates**: tracks each model's published context window and up to 235,929 output tokens (`1,048,576` context for `deepseek/deepseek-v4.1-flash-1017` at `$0.30 / $0.014 / $1.20` per 1M input/cached/output; `262,144` for `qwen/qwen3.8-27b` at the active temporary 80% promo `$0.085 / $0.017 / $0.51` vs `$0.425 / $0.085 / $2.55` catalog, `nvidia/nemotron-3.5-super-vl` at `$0.15 / $0.015 / $0.45`, and `:free` at `$0`).
- **Workspace `@file` mentions**: type `@` in the TUI input to autocomplete and attach files from the current workspace directly into your prompt (configurable via `/workspace`).
- **Conversation history** saved as JSON under `history/`. Resume with `/open`, `/title`, `/fork`, and `/export`.
- **CLI modes**: interactive `--cli`, one-shot `--once`, and `--check`.

---

## Quick start

### Requirements

- [Rust and Cargo](https://rustup.rs/) (Rust 2021 edition or later).
- A FortyTwo Network API key.
- A modern terminal with ANSI and UTF-8 support, such as Windows Terminal, WezTerm, Alacritty, Kitty, or iTerm2.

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
```

The binary is named `tender`.

---

## Configuration

No API key is bundled with the source. Set one through the first-launch menu, or with `FORTYTWO_API_KEY`. See `config.example.json` for the saved settings shape.

| Variable / file | Description |
| :--- | :--- |
| `FORTYTWO_API_KEY` | API key. Overrides the key saved from the first-launch menu. |
| `FORTYTWO_BASE_URL` | API endpoint. Overrides the saved endpoint. Defaults to `https://api.fortytwo.network/v1`. |
| `TENDER_DIR` | Root folder for `history/` and `config.json`. |
| `config.json` | Stores preferences, the API key, the endpoint, the global system prompt, and the TUI draft. |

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
| <kbd>Ctrl</kbd>+<kbd>O</kbd> or <kbd>←</kbd> (empty input) | Open saved conversations. |
| <kbd>Ctrl</kbd>+<kbd>F</kbd> | Search the conversation. |
| <kbd>Ctrl</kbd>+<kbd>Y</kbd> | Copy the latest response. |
| <kbd>Ctrl</kbd>+<kbd>T</kbd> | Toggle reasoning visibility. |
| <kbd>F2</kbd> | Open usage and cost stats (`Ctrl+S` is unused so it cannot freeze the terminal). |
| <kbd>F1</kbd> or <kbd>?</kbd> (empty input) | Open help. |
| <kbd>Ctrl</kbd>+<kbd>C</kbd> | Quit and restore the terminal. |

---

## Commands

Commands work in both the TUI and CLI:

| Command | Action |
| :--- | :--- |
| `/help` | Show help and available commands. |
| `/system [text]` | View or set the global default system prompt (`/system reset` restores the built-in default). |
| `/open <n>` | Resume conversation number `n`. |
| `/delete <n>` | Permanently delete conversation number `n` from history. |
| `/export [n]` | Export the current conversation, or conversation `n`, as Markdown. |
| `/new` | Start a new conversation; the previous one remains saved. |
| `/reasoning` | Toggle reasoning visibility. |
| `/effort [level]` | Set the effort level. In the TUI, omitting the level opens a selection menu. |
| `/max-tokens <n>` | Set the response token limit, from `1` to `235929`. |
| `/model [id]` | Choose a model. In the TUI, omitting the ID opens the selection menu and refreshes the list. |
| `/theme [name]` | Choose a theme. In the TUI, omitting the name opens a selection menu. |
| `/title <text>` | Rename the current conversation. |
| `/fork` | Create a branch from the current conversation. |
| `/undo` | Undo the last turn. In the TUI, the prompt is restored to the input. |
| `/copy [code]` | Copy the latest response, or only its last code block. |
| `/search <text>` | Search the conversation. In the TUI, `Ctrl+F` opens the same tool. |
| `/cost` | Show session token usage and estimated cost. In the TUI, `F2` opens the stats panel. |
| `/sessions` | Open the visual session manager, or list conversations in the CLI. |
| `/palette` | Open the TUI action palette (`Ctrl+P`). |
| `/workspace [path]` | Show or set the folder used by `@file` mentions (`/workspace reset` restores the launch folder). |
| `/setup` | Open the API key and endpoint menu. It also appears the first time Tender starts. |
| `/quit` | Quit the application. |

The previous French command spellings remain accepted as compatibility aliases.

---

## Tests

```bash
cargo test
```

---

## License

MIT. See [LICENSE](LICENSE).
