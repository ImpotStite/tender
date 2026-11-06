# Tender

An unofficial terminal client, TUI and CLI, for the FortyTwo Network API (OpenAI-compatible).

Tender is not affiliated with FortyTwo Network.

![Welcome screen](docs/screenshots/welcome.png)

![Conversation](docs/screenshots/conversation.png)

---

## Features

- **TUI** built with [Ratatui](https://github.com/ratatui/ratatui) and [Crossterm](https://github.com/crossterm-rs/crossterm). Engine is the default theme. Also available: Monad, Tokyo Night, Catppuccin Mocha, Nord, and Gruvbox Dark. Inline Markdown for headings, lists, tables, code blocks, and math.
- **Live SSE streaming** with token rate, time to first token, and usage stats for input, output, and cached tokens.
- **Reasoning model support**: show or hide `<think>` blocks and reasoning fields with `/reasoning`. Reasoning is saved with each conversation.
- **Context and cost estimates**: a 262,144-token context window and up to 235,929 output tokens, based on the published Qwen3.8-27B catalog. Cost estimates use its published rates: $0.425 per million input tokens, $0.085 for cached input, and $2.55 for output.
- **Conversation history** saved as JSON under `history/`. Resume with `/open`, `/title`, `/fork`, and `/export`.
- **CLI modes**: interactive `--cli`, one-shot `--once`, and `--check`.

---

## Quick start

### Requirements

- [Rust and Cargo](https://rustup.rs/) (Rust 2021 edition or later).
- A FortyTwo Network API key.
- A modern terminal with ANSI and UTF-8 support, such as Windows Terminal, WezTerm, Alacritty, Kitty, or iTerm2.

### Install

Download a Windows or Linux binary from the [GitHub Releases](https://github.com/ImpotStite/tender/releases) page, or build from source:

    cargo install --path .
    tender --version

### Build and run

    cargo run --release

On first launch, Tender asks for your API key and endpoint. Both are stored locally in `config.json`. You can change them later with `/setup`.

    cargo run --release -- --cli
    cargo run --release -- --check
    cargo run --release -- --once "Explain the Fermi paradox briefly"
    git diff | cargo run --release -- --once "Write a concise commit message"

The binary is named `tender`.

---

## Configuration

No API key is bundled with the source. Set one through the first-launch menu, or with `FORTYTWO_API_KEY`. See `config.example.json` for the saved settings shape.

| Variable / file | Description |
| :--- | :--- |
| FORTYTWO_API_KEY | API key. Overrides the key saved from the first-launch menu. |
| FORTYTWO_BASE_URL | API endpoint. Overrides the saved endpoint. Defaults to `https://api.fortytwo.network/v1`. |
| TENDER_DIR | Root folder for `history/` and `config.json`. |
| FORTYTWO_ENGINE_DIR | Compatibility alias for `TENDER_DIR`. |
| FORTYTWO_DIR | Older compatibility alias for `TENDER_DIR`. |
| config.json | Stores preferences, the API key, the endpoint, the global system prompt, and the TUI draft. |

Default data location:

- While developing with Cargo (`target/debug` or `target/release`): the project folder.
- Installed or standalone binary: `%APPDATA%\tender` on Windows, `$XDG_CONFIG_HOME/tender` or `~/.config/tender` elsewhere.

Previous `fortytwo-engine` or `fortytwo` config folders are renamed to `tender` on the first run. A previous `historique/` folder is renamed to `history/`.

---

## TUI keyboard shortcuts

- **Enter**: send a message, or queue it while a response is streaming.
- **Ctrl+J** or **Ctrl+Enter**: insert a newline.
- **Esc**: stop generation and clear the queue, or clear the input.
- **Page Up / Page Down**: scroll the conversation.
- **Up / Down**: recall previous messages when the input is empty.
- **Tab**: complete a command that starts with `/`.
- **Ctrl+P**: open the action palette.
- **Ctrl+O** or **Left** on an empty input: open saved conversations.
- **Ctrl+F**: search the conversation.
- **Ctrl+Y**: copy the latest response.
- **Ctrl+T**: toggle reasoning visibility.
- **F2**: open usage and cost stats. Ctrl+S is unused so it cannot freeze the terminal.
- **F1** or **?** on an empty input: open help.
- **Ctrl+C**: quit and restore the terminal.

---

## Commands

Commands work in both the TUI and CLI:

| Command | Action |
| :--- | :--- |
| /help | Show help and available commands. |
| /system [text] | View or set the global default system prompt (`/system reset` restores the built-in default). |
| /history | List saved conversations with dates and message counts. |
| /open <n> | Resume conversation number n. |
| /delete <n> | Permanently delete conversation number n from history. |
| /export [n] | Export the current conversation, or conversation n, as Markdown. |
| /new | Start a new conversation; the previous one remains saved. |
| /reasoning | Toggle reasoning visibility. |
| /effort [level] | Set the effort level. In the TUI, omitting the level opens a selection menu. |
| /max-tokens <n> | Set the response token limit, from 1 to 235929. |
| /models | List available models. |
| /model [id] | Switch models. In the TUI, omitting the ID opens a selection menu. |
| /theme [name] | Choose a theme. In the TUI, omitting the name opens a selection menu. |
| /title <text> | Rename the current conversation. |
| /fork | Create a branch from the current conversation. |
| /undo | Undo the last turn. In the TUI, the prompt is restored to the input. |
| /copy [code] | Copy the latest response, or only its last code block. |
| /search <text> | Search the conversation. In the TUI, Ctrl+F opens the same tool. |
| /cost | Show session token usage and estimated cost. In the TUI, F2 opens the stats panel. |
| /sessions | Open the visual session manager, or list conversations in the CLI. |
| /palette | Open the TUI action palette (Ctrl+P). |
| /setup | Open the API key and endpoint menu. It also appears the first time Tender starts. |
| /quit | Quit the application. |

The previous French command spellings remain accepted as compatibility aliases.

---

## Tests

    cargo test

---

## License

MIT. See [LICENSE](LICENSE).
