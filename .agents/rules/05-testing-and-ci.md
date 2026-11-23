# Rule 05 — Testing & CI Parity

## Required Checks Before Any Handoff
Every code change must pass the exact three gates defined in [`.github/workflows/ci.yml`](../../.github/workflows/ci.yml):

```powershell
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --locked
```

On Windows PowerShell 5.1 (where `&&` is unsupported), either chain with `pwsh -NoProfile -Command "..."` or check `$LASTEXITCODE` between commands.

## Hard Rules
1. **Never relax or skip tests to pass CI:** Do not mark failing tests `#[ignore]`, loosen assertions, or swallow errors. Fix the root cause.
2. **Isolate filesystem tests:** Tests must never touch the developer's real `config.json` or `history/`. Use unique temporary directories under `std::env::temp_dir()` and clean them up at the end of the test.
3. **Windows sandbox `%TEMP%` workaround:** If an agent sandbox sets `%TEMP%` to a non-writable folder (`os error 5` / Access Denied during `cargo test`), run tests with `TEMP` and `TMP` temporarily pointed to `target\test-tmp` inside the workspace and delete `target\test-tmp` immediately after.
4. **Verify after the final edit:** Never report checks as passing if you edited any file afterward.
