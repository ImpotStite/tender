# Changelog

## 0.1.2

- Fix Linux and macOS builds (`crossterm::ansi_support` is Windows-only)

## 0.1.1

- macOS binaries for Apple Silicon and Intel
- Dropped old FortyTwo config-folder and `FORTYTWO_DIR` compatibility aliases

## 0.1.0

First release of Tender, an unofficial terminal client for the FortyTwo Network API.

- Full-screen TUI and CLI (`--cli`, `--once`, `--check`)
- First-launch menu for the API key and endpoint
- Engine as the default theme, with Monad, Tokyo Night, Catppuccin Mocha, Nord, and Gruvbox Dark
- Live SSE streaming, reasoning, session history, and cost estimates
- Windows, Linux, and macOS binaries on GitHub Releases
