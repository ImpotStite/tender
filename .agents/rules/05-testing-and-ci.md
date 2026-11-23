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
2. **Isolate filesystem tests:** Tests must never touch the developer's real `config.json` or `history/`. [`history::base_dir()`](../../src/history.rs) already redirects to `temp_dir()/tender-test-{pid}` under `cfg!(test)`. Other modules still join `tender-…-{pid}` under `temp_dir()` (see `src/files.rs`, `src/app.rs`, `src/cli.rs`). Until a shared atomic counter helper exists, keep those names unique per test and clean the folder up. There is **no** `tests/` directory on `main` yet; PLAN lot 1F creates `tests/seams.rs`. Do not dump integration tests into `src/api.rs` to avoid that path.
3. **Windows sandbox `%TEMP%` workaround:** If an agent sandbox sets `%TEMP%` to a non-writable folder (`os error 5` / Access Denied during `cargo test`), run tests with `TEMP` and `TMP` temporarily pointed to `target\test-tmp` inside the workspace and delete `target\test-tmp` immediately after.
4. **Verify after the final edit:** Never report checks as passing if you edited any file afterward.
