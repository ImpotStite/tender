# Rule 02 — TUI & Rendering

## Hard Rules
1. **Terminal safety first:** Never bypass or break the RAII terminal restore guards (`Restore` in [`src/main.rs`](../../src/main.rs), `PreviewRestore` in [`src/snapshot.rs`](../../src/snapshot.rs)). Raw mode, mouse capture, and bracketed paste must always be restored on exit or error.
2. **Test layout in memory first:** Any change to layout, wrapping, markdown rendering, scrolling, selection, or overlays must include or update `ratatui::backend::TestBackend` unit tests (see [`src/ui.rs`](../../src/ui.rs) and [`src/snapshot.rs`](../../src/snapshot.rs)).
3. **Protect narrow & edge terminal sizes:** [`src/ui.rs`](../../src/ui.rs) `draw()` calls `draw_guard` when `width < 40` or `height < 14`, so `24x8` never reaches the full layout. Test both: the guard itself, then layout at `40x14` (first unguarded size), `70x20`, and `104x36` (snapshot default). Widget-only tests (future `src/ui/agent.rs`) may use 60 / 120 cols without going through `ui::draw`.
4. **Keep animations deterministic for snapshots:** Respect `ui::freeze_anim(...)` so snapshot/preview outputs remain reproducible.
5. **No unrequested screenshot churn:** Do not modify [`docs/screenshots/`](../../docs/screenshots) or run heavy `release` LTO builds unless the task explicitly calls for a README/visual refresh.

## Performance & Responsiveness
- Keep the event loop non-blocking: network I/O runs on Tokio tasks and feeds `App` through channels (`src/app/stream.rs`).
- Respect transcript render caching (`cache_width`, `stable_message_count` in [`src/ui.rs`](../../src/ui.rs))—do not force full transcript re-renders on every frame tick when only streaming or scrolling changes.
