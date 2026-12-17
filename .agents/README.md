# `.agents/` — Structured Workflow & Rules

This directory complements [`../AGENTS.md`](../AGENTS.md) with focused rules, repeatable workflows, and planning templates for **Tender** (`fortytwo-chat`).

> **Rule of thumb for agents:** Read [`../AGENTS.md`](../AGENTS.md) first, then open only the rule or workflow file relevant to your task. For harness, proxy, or OpenCode work, also open [`workflows/multi-agent.md`](workflows/multi-agent.md).

## Directory Map

### Rules (`.agents/rules/`)
- [`01-rust-and-architecture.md`](rules/01-rust-and-architecture.md) — Code style, modularity thresholds, dependency policy, UTF-8 & cross-platform safety.
- [`02-tui-and-rendering.md`](rules/02-tui-and-rendering.md) — Ratatui `TestBackend`, terminal restoration, layout edge cases, and preview/screenshot discipline.
- [`03-api-files-history.md`](rules/03-api-files-history.md) — Secrets/PII boundaries, workspace `@file` sandboxing, history persistence, and HTTP/SSE resilience.
- [`04-git-and-workflow.md`](rules/04-git-and-workflow.md) — Branching, T3 Code worktrees, line endings, commit hygiene, and PR boundaries.
- [`05-testing-and-ci.md`](rules/05-testing-and-ci.md) — CI parity gates, Windows sandbox `%TEMP%` handling, and test isolation rules.

### Workflows (`.agents/workflows/`)
- [`feature-or-fix.md`](workflows/feature-or-fix.md) — Standard end-to-end execution loop for features and bugfixes.
- [`ui-iteration.md`](workflows/ui-iteration.md) — Fast TUI visual feedback loop without unnecessary `release` LTO rebuilds.
- [`release-checklist.md`](workflows/release-checklist.md) — Pre-release verification, version bump, and screenshot refresh steps.
- [`multi-agent.md`](workflows/multi-agent.md) - Draft PRs, frozen `src/harness/types.rs`, and collision checks for harness or proxy work. Skip for ordinary chat-TUI fixes.

### Work Structuring (`.agents/tasks/`)
- [`BACKLOG.md`](tasks/BACKLOG.md) — Prioritized work queue (Active / Next / Later) to keep threads scoped to one deliverable.
- [`PLAN_TEMPLATE.md`](tasks/PLAN_TEMPLATE.md) — Lightweight spec template before editing large modules (`src/app.rs`, `src/ui.rs`).
- [`REVIEW_CHECKLIST.md`](tasks/REVIEW_CHECKLIST.md) — Self-review checklist before committing or opening a PR.

### Skills (`.agents/skills/`)
- [`debloat/SKILL.md`](skills/debloat/SKILL.md) — Scoped tightening pass for bloated prose or code while preserving meaning and behavior (upstream: [`LilMGenius/paperthin`](https://github.com/LilMGenius/paperthin), MIT; auto-discovered by compatible agent harnesses).
