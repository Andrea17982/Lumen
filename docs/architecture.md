# Architecture

The local daemon owns storage, accounts, process and API execution, permissions, routing and cancellation. The React desktop client renders state and sends commands through the Tauri shell over authenticated local IPC.

## Crates

| Crate | Role |
| --- | --- |
| `lumen-core` | Coordinates turns, provider connections, permissions and the commands below. |
| `lumen-models` | Shared types, activity merging and the 16 KiB activity projection. |
| `lumen-storage` | SQLite schema, migrations, transcript paging, journal replay and persistence. |
| `lumen-providers` | Request and response formats for the three official API protocols. |
| `lumen-intelligence` | Public metadata feeds, evidence and model comparisons. The daemon owns the registry and checks account permissions. |
| `lumen-orchestra` | Task scheduling, quotas and account selection. |
| `lumen-worktree` | Git operations, private indexes and child process ownership. |
| `lumen-code-mode` | QuickJS runtime and sandbox. The host supplies the permitted tools. |
| `lumen-browser` | Screen capture and image handling. The Moli broker stays in the daemon. |
| `lumen-daemon` | Service entry point. Also runs as helpers for agent CLIs: `--lumen-code-mcp`, `--lumen-browser-mcp`, `--lumen-plugin-mcp`, `--lumen-graph-mcp`, `--lumen-gatekeeper-mcp`, `--lumen-native-account-mcp` and `--lumen-shared-stdio` (plus `--lumen-group-guard` and `--lumen-owned-child` on Unix). |
| `lumen-ipc` | Local transport, peer authentication, protocol and build checks. |
| `lumen-commands` | Typed command boundary. |
| `lumen-gatekeeper` | Native approval broker for Claude and Codex, with protocol fixtures. |

## `lumen-core` modules

| Module | Responsibility |
| --- | --- |
| `turns.rs`, `router.rs`, `classify.rs` | Direct/Auto/review lifecycle, routing, classification |
| `intelligence/mod.rs`, `intelligence/rank.rs` | Observed provider models, task outcomes, candidate comparisons, exclusions and recent decisions |
| `intelligence/bench.rs` | Synthetic tests and deterministic scoring |
| `intelligence/repair.rs` | Opt-in single promotion after a repeated check failure |
| `memory.rs` | Global, project and folder notes for full prompts and native resume |
| `issues.rs` | Read-only GitHub and Linear issue previews, untrusted-issue marking |
| `personal.rs` | The user's Auto choices by kind and difficulty of request, recency-weighted preferences, global across projects |
| `native_claude.rs`, `approvals_codex.rs` | Native Claude stream; Codex app-server |
| `opencode.rs`, `opencode_acp.rs`, `cursor.rs`, `droid.rs` | OpenCode catalogs and ACP; Cursor and Factory Droid headless runners |
| `api.rs`, `api_tools.rs` | Keychain and reservations; cache usage and pricing; host file/command tools |
| `approvals.rs`, `interactions.rs` | Scoped approvals, questions, activity and child streams |
| `capability_catalog.rs`, `integrations.rs`, `native_mcp.rs`, `shared_tools.rs` | Adapter contract, integration discovery, account gateway, shared MCP client |
| `providers.rs`, `catalog.rs`, `proc.rs` | CLI launch, isolation, metadata, process-tree cancellation |
| `orchestra.rs` | Task graph, worker worktrees, caps, integration, recovery |
| `browser.rs`, `ollama.rs`, `ollama_agent.rs` | Moli broker and MCP proxy; Ollama discovery and tool loop |
| `store.rs`, `workstate.rs` | Persistence hooks and durable task ledger |
| `context.rs`, `codegraph.rs`, `graph_mcp.rs`, `impact.rs` | Context and the lean-replies rules, pattern graph, pre/post-edit impact |
| `diagnostics.rs`, `validation.rs`, `shellfilter.rs`, `projecttools.rs` | LSP diagnostics, project checks, compact tool output |
| `autonomy.rs` | Action classes, audit log, restore safety, untrusted-content gating |
| `workspace.rs`, `review.rs` | Folder changes and diffs |
| `task_worktree.rs`, `pr_watch.rs` | The worktree of a task on a named branch or pull request, Publish/Discard, follow-up of published pull requests |
| `code_mode.rs`, `code_mcp.rs`, `rlm.rs` | Code Mode: turn-local JavaScript, its MCP helper, nested `llm()` queries |
| `plugins.rs` | Plugin manifests, declared permissions, plugin MCP servers |
| `quota_resume.rs`, `routines.rs`, `command_receipts.rs` | One continuation after a quota reset or on an equivalent model elsewhere, recurring tasks, command receipts |
| `connectors.rs`, `repomap.rs`, `layers.rs`, `media.rs`, `screens.rs` | MCP user input, repository symbol map, cross-layer change review, response links and images, screenshots |
| `execution.rs` | Content-free timing, phase and cache-ratio snapshots |
| `settings.rs`, `host.rs`, `usage.rs`, `limits.rs` | Preferences, event journal, quota observation |
| `signin.rs`, `pty.rs`, `claude_token.rs` | Terminal-free CLI sign-in (a hidden pseudo-terminal for `claude setup-token`); Claude Code's one-year sign-in in the OS keychain |
| `login_check.rs` | Sign-in status from each CLI's own words, one check per account at a time, `logins.log` |
| `repair.rs` | Repair Lumen (database check and backup, stale turns, leftover task folders) |
| `compact_shell.rs` | Claude Code in Autopilot: the bundled RTK OSS edition as a Bash `PreToolUse` hook (`--settings`), PATH and a private savings history |
| `license.rs` | Lumen Pro licence: activation, validation and deactivation with Polar's public licence endpoints, the key in the OS keychain, a daily check with 14 days offline. `SHIPPED` is on in the 1.0 beta; the store opens when build-time Polar store identifiers and purchase URL are configured (empty in the beta: activation says "not on sale yet" and no purchase button is shown) |
| `adapter_contract.rs` | What each adapter declares it supports, the source for execution decisions and the settings matrix |
| `mcp_projection.rs`, `shared_http.rs` | Projection of large JSON MCP results; the official Streamable HTTP MCP client |
| `message_queue.rs`, `onboarding.rs` | Messages queued while a turn runs; first-launch setup and tour state |
| `assets.rs`, `export.rs` | Godot `res://` integrity check (read only); plain-text conversation export |
| `chat_search.rs`, `usage_history.rs`, `markdown_export.rs`, `remote.rs` | Lumen Pro: search across chats, usage and quota history, Markdown/PDF export, the remote control capability boundary |
| `metadata_windows.rs`, `latency_probe.rs` | Windows Job Object process lifetime; metadata-only CLI probe |
| `compete_corpus.rs`, `handoff_corpus.rs`, `code_mode_bench.rs`, `test_support.rs` | Offline Compete and handoff corpora, Code Mode benchmark, test helpers |

## Turn lifecycle

1. Validate the session, folder, model and permissions, then persist the request.
2. Acquire a job slot and, for writes, the canonical-workspace lock.
3. Build a native continuation, or the bounded replay that is actually needed. Resolve Auto when selected; Auto at Best quality turns a complex request into an Orchestra run.
4. Register the invocation's Moli capability and environment, then launch the CLI, the API loop or the Ollama loop. Prompts go to stdin and are never assembled into shell strings.
5. Normalize text, questions, child agents, browser activity and images. Text deltas are coalesced at 24 ms.
6. Persist checkpoints, run any review, integration or validation, then record the final state. A provider "done" does not certify the task.

Replay guard: a missing native session or a quota error may fall back once, and only before any observed work. Tools, thinking, input and unknown activity all block replay.

Native continuations send only the new request plus the Lumen context that changed: project notes, and check evidence for the current chat and workspace. A switch to another account uses a full bounded handoff and never reuses another account's session ID.

## Lumen Intelligence

The daemon observes model IDs as connected account catalogs refresh. It records outcomes locally by provider and model, with request category, difficulty and reasoning effort. The registry in SQLite retains up to 2,000 samples and 80 recent decisions. Manual preferences remain in the separate personalization system. The client can inspect the registry, exclude promotions, clear the registry and request a feed update through authenticated IPC.

The comparison runs within an eligible account. It checks effort and capability floors, then compares local outcomes from the last 30 days for the same task category, difficulty and reasoning effort. Verified outcomes use Wilson intervals to account for sample size. The adoption strategy sets the sample threshold and the required gain on external scores. Coding scores cover Git, edits, reviews and refactors. Questions and research use the general intelligence index. API price comparisons use the configured rates for the original model and check both input and output ceilings for alternatives.

The background worker checks for due work once per minute. Online metadata updates and synthetic test calls have independent opt-ins. The [metadata sources](providers.md#optional-online-data) receive fixed HTTPS catalog requests with no redirects or proxies. The daemon bounds each response to 24 MiB, extracts selected fields, caches them in memory and replaces `intelligence-feeds-v1.json` atomically. Failed downloads leave the previous source data available until expiry. Automatic retries wait 30 minutes after failure. Model selection reads cached data without waiting for outbound requests.

Synthetic tests share the inference concurrency limit. The daemon reserves the daily allowance in SQLite before starting an invocation. A fixed prompt and expected JSON results allow local scoring without executing the response. API billing uses a separate [reservation path](providers.md#official-apis-and-budget) that rechecks settings and alternative-model pricing before spending.

## Persistence

- The app identifier is `io.github.andrea17982.lumen`.
- `lumen.db` (SQLite, WAL) is opened **only by the daemon**, under one OS file lock per data directory. It holds sessions, messages and activity, account metadata (never tokens), projects and task state.
- Older schemas upgrade in place, and a newer schema is refused. Back up the data directory before upgrading.
- `settings.json` and `usage.json` are written atomically (a temporary file, then a rename). An unreadable `settings.json` is kept as `settings.json.damaged` and defaults are used; an unreadable `usage.json` is read as empty and rewritten by the next usage refresh.
- Run events reach SQLite before any client. Snapshots carry sequence numbers, so clients can deduplicate streamed events against them. An event that cannot be stored is still delivered, followed by `lumen:resync`.
- `service.log` holds the service's error output for its latest start. The app shows its last lines when the service exits while starting.
- `backups/` holds the newest five database copies (`VACUUM INTO`) made by Repair Lumen. `backups/update/` holds the copy made before an update; the shell prunes older ones at startup, never the one `update.json` names. `update.json` records the version the last update replaced, for going back; a failed update puts the previous record back. `backups/kept/` holds a newer database that a Go back replaced.
- Tool output over 16 KiB reaches clients truncated, with a `detail` digest. `activity_detail(id, message, digest)` fetches the full text. The store keeps tool output and diffs up to 1 MiB per step; longer output is cut once, with a visible marker, before it is stored or sent. One message keeps up to 8 MiB of such output; later steps in it keep their first 16,000 characters.
- A shared MCP tool result whose text is JSON over 8 KiB is shown as a projection: every key, array lengths with their first items, error and warning fields in full, and the array items that report an error. The full text stays in the project spill (`.lumen/spill/`) for the stdio relay and Lumen's own loops, or in a turn-local document in Code Mode. Results marked `isError`, non-JSON text and projections that would save less than 30% are left as they are. Remaining shared MCP text is bounded to a 12,000-character head and tail with a visible marker; Code Mode and RLM are exempt and keep the full result for explicit `context.get`, `slice` or `grep` reads. The execution snapshot also exposes `cacheHitRatio` when the provider reports cached and total input tokens.
- Projects are containers that do not depend on folders. Checkpoints use a private Git index.

## Command receipts

Mutating commands carry a UUID: `create_session`, `send_message`, `cancel_run`, `answer_question`, `gatekeeper_decide`, `resume_at_reset`, `continue_elsewhere`, and Orchestra answer, approve, cancel, resume and raise.

- The daemon commits a claim before dispatch and the reply before delivery.
- After a transport failure a client retries once with the same UUID. The same UUID with different arguments is rejected.
- An interrupted claim is left uncertain and never replayed. This is not exactly-once execution for opaque tools.

## Crash, quota and process ownership

- A client crash does not stop the daemon.
- A daemon crash or reboot marks unfinished work as interrupted. Partial output stays in the journal, and the work needs an explicit Resume. Nothing is resubmitted automatically.
- Scheduled quota continuations survive restarts. They are revalidated, and consumed before being submitted.
- On Windows, a kill-on-close Job Object owns all descendants. On Unix, each command gets a private process group with a supervisor tied to the daemon's lifetime.
- Cleanup never searches processes by name or trusts a stale PID. An ambiguous live process blocks Resume until it is reviewed.

## Local security boundary

- On Windows the transport is a named pipe. Remote clients are rejected, and client and server compare process-token SIDs.
- On Unix it is a private socket directory with peer UID checks.
- The handshake checks the protocol version and the daemon binary's SHA-256. This is a compatibility check, not protection against a malicious process running as the same user.
- Each command has a reply deadline: 3 minutes, or 15 minutes for checks, Publish, installs, sign-in and Orchestra. A receipted command that times out is reported as unconfirmed, never retried.
- Repair may end a service that does not answer: only the process serving this data directory's pipe, after a polite stop, and only if its executable is `lumen-daemon`.
- There is no TCP listener. Invocation-scoped loopback MCP brokers (Moli, Code Mode) use random capabilities passed through environment variables, never through prompts or files.

## Daemon CLI

```powershell
.\lumen-daemon.exe --status
.\lumen-daemon.exe --prepare-update   # refuses connected clients or active/scheduled work
.\lumen-daemon.exe --shutdown         # cancels active work; waiting quota intentions survive
```

`--data-dir <dir>` sets a separate data root and `--resources <dir>` an explicit resource root. Never overwrite the daemon binary while it is running. Packaging follows Tauri's [sidecar contract](https://v2.tauri.app/develop/sidecar/).

The local-service parts are adapted from T3 Code; see [credits](../src-tauri/resources/legal/t3code/ADAPTATIONS.md).
