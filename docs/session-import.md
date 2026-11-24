# Session import (experimental)

**Status: partially working, unreleased.** Lives on branch `feat/session-import` (worktree `../Lumen-session-import`, based on `e940abe`, uncommitted at hand-off). Another agent will refine it; this page is the hand-off.

## What it does

The download button at the top of the sidebar opens *Import sessions*. Lumen scans the AI apps on this computer, shows sessions, projects and already-imported counts per app and account, and **Import all** copies them into Lumen. Source files are only read; SQLite databases are opened read-only.

| Source | Read from | Imported |
| --- | --- | --- |
| Claude Code desktop app | `%LOCALAPPDATA%\Claude-Data\*\claude-code-sessions\<account>\<org>\local_*.json` (also MSIX `Packages\Claude_*` and `%APPDATA%\Claude`) | Title, folder, archived flag, CLI session id. One folder per signed-in account |
| Claude Code transcripts | `$CLAUDE_CONFIG_DIR` or `~/.claude/projects/<slug>/<id>.jsonl` | User and assistant text. Transcripts the desktop app does not list appear as *Claude Code CLI* |
| ChatGPT / Codex desktop app | `$CODEX_HOME` or `~/.codex/state_<N>.sqlite` (highest N) | Threads, title/name, folder, pin, archived flag, account id, projects with their first root |
| Codex history | `thread_history_<N>.sqlite` (`thread_items`), falling back to `sessions/**/rollout-*.jsonl` | User and agent messages |

Mapping: a ChatGPT project becomes a Lumen project with the same name (created even when empty); otherwise the session's folder is the project, and a Claude worktree (`.claude/worktrees/…`) belongs to its repository. The sidebar shows conversations nested under collapsible projects (`SessionList` `groups`), most recently active first, then *No project*.

Continuing: when Lumen has a Claude or Codex account, the original transcript is copied into that account's CLI home (`accounts/<id>/projects/<slug>/` or `accounts/<id>/sessions/…`) and a `native` activity is added to the last assistant message, so the next turn resumes with `claude --resume` / `codex resume`. Without one, or without a transcript, Lumen replays the imported history. On the developer machine 90% of the first 100 imported sessions resumed natively.

Re-import: `session-imports.json` in the Lumen data folder maps each source (`claude:<id>`, `codex:<id>`) to its Lumen session, a fingerprint and the imported message count. Unchanged sessions are skipped; changed ones are refreshed in place unless the user has already continued them in Lumen.

Skipped on purpose: Codex sub-agent, guardian-review and `codex exec` threads (hidden in the ChatGPT sidebar), Codex threads that Codex itself imported from Claude Code (`external_agent_session_imports.json`), and sessions with no conversation text. Cloud-only chats (chatgpt.com, claude.ai) are not on disk and cannot be imported.

## Code

- `src-tauri/crates/lumen-core/src/session_import.rs`: discovery, parsing, import, commands `scan_external_sessions` and `import_external_sessions { includeArchived }`, unit tests, and an ignored test that imports **this computer's real data** into a throwaway store: `cargo test -p lumen-core --lib session_import -- --ignored --nocapture`.
- `store.rs` `import_session`: one transaction per conversation.
- `lib.rs`: module and two dispatch entries (the only overlap with the Code Mode branch).
- `src/components/ImportSessions.tsx`, `Sidebar.tsx` (project groups), `App.tsx` (button; `refresh` now loads every page of sessions so groups are complete).

## Known gaps

- Only message text is imported: no tool calls, reasoning, file changes, images or attachments. Consecutive messages of the same role are merged into one; message timestamps are synthetic.
- Accounts are labelled by a short internal id (`Claude · 60c9cb70`, `ChatGPT · 82e3e643`): emails are not stored locally. They should be renameable.
- Archived sessions (optional) are imported as normal conversations; Lumen has no archive. Codex sidebar sections, project order and Claude desktop pins are not mapped.
- Native resume uses a **copy**: work continued in Lumen and in the original app diverge. A session running in another app is imported as a snapshot; a thread whose database is busy may be skipped until the next import.
- No *remove imported sessions* command. A reset currently means deleting the sessions listed in `session-imports.json`, their projects, and the file.
- The sources are undocumented app formats (`state_<N>`, `thread_history_<N>`, `local_*.json` fields) and can change with any app update; parsers ignore what they do not recognise rather than fail.
- Loading every session at start-up may be slow with thousands of conversations.
- Verified by Rust unit tests, the real-data test (159 imported, 0 failures) and frontend tests; the owner tried it in a portable build and found it partially working. Not covered by the native GUI harness.

[Features](features.md) · [Roadmap 1.0](roadmap-1.0.md)
