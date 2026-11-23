# Workflow — Release Checklist

Run this checklist only when preparing a version bump or release tag.

1. **Ensure `main` is up to date and clean:** `git status -sb` shows no stray files.
2. **Bump version:** Update `version` in [`Cargo.toml`](../../Cargo.toml) (and verify [`README.md`](../../README.md) model/feature notes match reality).
3. **Full CI parity pass:**
   ```powershell
   pwsh -NoProfile -Command "cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test --locked"
   ```
4. **Verify release binary & CLI smoke checks:**
   ```powershell
   cargo build --release
   .\target\release\tender.exe --version
   .\target\release\tender.exe --help
   ```
5. **Refresh screenshots (if UI changed):**
   - Run `.\shots\capture-wezterm.ps1 -Scene welcome -OutPath docs\screenshots\welcome.png` (and `conversation`) only if visual updates are intended for `docs/screenshots/`.
6. **Commit & tag** only when the user explicitly approved. Do not push tags unasked.
