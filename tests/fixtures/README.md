# OpenCode 1.19.5 Captured Fixtures (PLAN Gate 0A)

Real JSON and SSE traces captured against **`opencode 1.19.5`** (`opencode --version`) running `opencode serve --hostname 127.0.0.1 --port <free_port> --pure`.
All payloads under `tests/fixtures/opencode/` are untouched responses from the server.

## Observed Process & Isolation Notes (Lot 1B)

- **Port binding:** Passing `--port 0` causes `opencode serve` to fall back to port `4096`. Lot 1B must allocate a free `127.0.0.1:<port>` first (or parse the `opencode server listening on http://127.0.0.1:<port>` line from stdout).
- **Config & data isolation:** Setting `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, and `XDG_STATE_HOME` cleanly isolates OpenCode from `~/.config/opencode/` on both Windows and Unix. Config is loaded from `<XDG_CONFIG_HOME>/opencode/opencode.json`.
- **Windows pipe deadlock pitfall:** `opencode serve` writes structured logs continuously to stdout/stderr. `HarnessProcess` must drain stdout/stderr asynchronously from spawn time into a ring buffer; leaving the pipe unread will block the child.
- **Snapshot startup overhead:** Non-git directories skip git snapshot overhead. In git repos, `opencode` clones/tracks snapshots under `<XDG_DATA_HOME>/opencode/snapshot/`.

## Observed HTTP REST & SSE Routes (Lot 1C)

Verified against OpenCode OpenAPI `3.1.0` (`GET /doc`) and live calls:

| Method | Route | Success Status | Response / Notes |
| :--- | :--- | :--- | :--- |
| `GET` | `/global/health` | `200` | `{"healthy":true,"version":"1.19.5"}` |
| `GET` | `/event` | `200` (`text/event-stream`) | SSE stream emitting `data: {"id":"evt_...","type":"...","properties":{...}}` |
| `GET` | `/session` | `200` | `Session[]` |
| `POST` | `/session` | `200` | `Session` (optional body `{"title": "..."}`) |
| `GET` | `/session/{sessionID}` | `200` / `404` | `Session` or `NotFoundError` |
| `DELETE` | `/session/{sessionID}` | `200` | `true` |
| `GET` | `/session/{sessionID}/message` | `200` | `{"info": Message, "parts": Part[]}[]` |
| `POST` | `/session/{sessionID}/prompt_async` | `204` / `400` | Preferred non-blocking prompt dispatch for SSE streaming (`{"parts":[{"type":"text","text":...}], "model":{"providerID":...,"modelID":...}, "agent"?, "variant"?, "system"?}`) |
| `POST` | `/session/{sessionID}/message` | `200` / `400` | Synchronous prompt call returning `{"info": AssistantMessage, "parts": Part[]}` |
| `POST` | `/session/{sessionID}/abort` | `200` | `true` |
| `POST` | `/session/{sessionID}/revert` | `200` | `Session` (body `{"messageID": "...", "partID"?: "..."}`) |
| `POST` | `/session/{sessionID}/fork` | `200` | `Session` (body `{"messageID"?: "..."}`) |
| `GET` | `/session/{sessionID}/diff` | `200` | `SnapshotFileDiff[]` |
| `GET` | `/permission` | `200` | `PermissionRequest[]` |
| `POST` | `/permission/{requestID}/reply` | `200` | `true` (body `{"reply":"once"|"always"|"reject","message"?:string}`) |
| `GET` | `/question` | `200` | `QuestionRequest[]` |
| `POST` | `/question/{requestID}/reply` | `200` | `true` (body `{"answers":[[string,...],...]}`) |
| `POST` | `/question/{requestID}/reject` | `200` | `true` |

## Observed SSE & Wire Behavior (Lot 1C)

- **Text & reasoning streaming:** `message.part.updated` initializes a `Part` (`id`, `type`: `"text"` | `"reasoning"` | `"tool"` | `"step-start"` | `"step-finish"` | ...). Subsequent `message.part.delta` events carry `{sessionID, messageID, partID, field: "text", delta}` without repeating the part `type`, so the client must map `partID -> part.type` to route deltas to `TextDelta` vs `ReasoningDelta`.
- **Tool parts:** `message.part.updated` with `part.type == "tool"` emits full state snapshots (`state.status`: `"pending"` | `"running"` | `"completed"` | `"error"`). For `edit` tools, `state.metadata.diff` and `state.metadata.filediff` contain the unified diff.
- **Permissions & questions:** `permission.asked` and `question.asked` carry `id` (`per_...` / `que_...`) and `sessionID`. For `edit` permissions, `metadata.filepath` and `metadata.diff` are populated.
- **Noisy/background events:** `/event` also emits `server.connected`, `server.heartbeat`, `plugin.added`, `catalog.updated`, `integration.updated`, `reference.updated`, `file.edited`, and `file.watcher.updated`. Unknown or unhandled event types must be ignored without failing the stream.
- **Error envelope:** 4xx responses return `{"name":"NotFoundError"|"BadRequest"|...,"data":{"message":"...",...}}`.

## Observed `opencode.json` & Outbound OpenAI Traffic (Lots 1A & 1B)

- **Provider config:** `"npm": "@ai-sdk/openai-compatible"`, `"options": {"baseURL": "http://127.0.0.1:<port>/v1", "apiKey": "<local_token>"}` (never store `FORTYTWO_API_KEY` in `opencode.json`).
- **Models & variants:** `"interleaved": {"field": "reasoning_content"}` and `"variants": {"<effort>": {"reasoningEffort": "<effort>"}}` cause OpenCode to send top-level `"reasoning_effort": "<effort>"`, `"stream": true`, `"stream_options": {"include_usage": true}`, and `"Authorization: Bearer <local_token>"` on `/v1/chat/completions`.
- **Compaction schema (`additionalProperties: false`):** Only `"auto"`, `"prune"`, `"tail_turns"`, `"preserve_recent_tokens"`, and `"reserved"` are accepted under top-level `"compaction"`.
- **Permission config:** Top-level `"permission"` accepts `"ask" | "allow" | "deny"` or a map of tool rules (`read`, `edit`, `glob`, `grep`, `list`, `bash`, `task`, `question`, etc.).

## Captured Fixture Inventory (`tests/fixtures/opencode/`)

| File | Route / Source | Purpose |
| :--- | :--- | :--- |
| `health.json` | `GET /global/health` | Version & health check (`1.19.5`) |
| `session_create.json` | `POST /session` | Created session payload |
| `session_list.json` | `GET /session` | Session list array |
| `messages_after_text.json` | `GET /session/{id}/message` | User + Assistant (`step-start`, `reasoning`, `text`, `step-finish`) |
| `messages_after_tool.json` | `GET /session/{id}/message` | Multi-step `read` + `edit` (with `metadata.diff` / `filediff`) + final text |
| `messages_after_question.json` | `GET /session/{id}/message` | `question` tool call + reply continuation |
| `permission_list.json` | `GET /permission` | Pending `edit` `PermissionRequest` with diff metadata |
| `permission_reply.json` | `POST /permission/{id}/reply` | Boolean confirmation (`true`) |
| `question_list.json` | `GET /question` | Pending `QuestionRequest` with options |
| `question_reply.json` | `POST /question/{id}/reply` | Boolean confirmation (`true`) |
| `session_fork.json` | `POST /session/{id}/fork` | Forked `Session` payload |
| `session_revert.json` | `POST /session/{id}/revert` | Session with populated `revert` state |
| `session_abort.json` | `POST /session/{id}/abort` | Boolean confirmation (`true`) |
| `session_diff.json` | `GET /session/{id}/diff` | Empty diff array response (`[]`) |
| `error_404.json` | `GET /session/{missing}` | `NotFoundError` payload |
| `error_400.json` | `POST /session/{id}/prompt_async` | `BadRequest` validation error payload |
| `sse_stream.txt` | `GET /event` | Raw 201-event SSE trace covering text, reasoning, tools, permission, question, fork, delete |
