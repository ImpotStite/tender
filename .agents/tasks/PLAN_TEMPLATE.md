# Plan Template

Copy or fill this structure before implementing non-trivial changes.

## Goal
- What user-facing or internal problem does this solve?

## Non-Goals
- What is explicitly out of scope for this branch/thread?

## Files & Modules Affected
- List exact files/functions to modify (keep scope tight).

## Edge Cases & Platform Risks
- Windows vs macOS/Linux differences (paths, key events, line endings)?
- UTF-8 / narrow terminal (`24x8`, `40x10`) / streaming mid-turn behavior?
- Backward compatibility with existing `config.json` or `history/*.json`?

## Verification Plan
- Unit / `TestBackend` tests to add or update:
- CI parity command: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`
- Visual check needed? (`--preview` / `capture-wezterm.ps1 -Profile debug` / none)
