# Rule 03 — API, Files & History Safety

## Hard Rules
1. **Never expose secrets or user data:** Never read, print, test against, or commit `config.json`, `.env`, or `history/` from the local workspace. Use [`config.example.json`](../../config.example.json) as the schema reference.
2. **Enforce workspace containment for `@file` mentions:** Changes to [`src/files.rs`](../../src/files.rs) must preserve path-traversal guards (rejecting paths outside the active workspace, handling NUL bytes, and respecting `.gitignore` via `git ls-files` when available).
3. **Safe external URL handling:** Any URL passed to OS open handlers ([`src/app.rs`](../../src/app.rs)) must be strictly validated (`http://` / `https://` only, no control chars or shell metacharacters).
4. **Preserve history backward compatibility:** [`src/history.rs`](../../src/history.rs) reads user-saved JSON sessions. New fields must default gracefully when loading older conversation files, and writes must remain atomic (temp file + rename/replace).
5. **Bounded network calls:** HTTP and SSE operations in [`src/api.rs`](../../src/api.rs) must enforce explicit timeouts (`connect_timeout`, request/stream idle timeouts) and produce user-readable errors without leaking credentials.
