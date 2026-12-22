# Validation and known limits

Automated checks, live observations and open limits. Evidence for earlier versions is in their Git tags.

The [P1 certification matrix](certification.md) maps each launch-critical area to its fixture, real-app, installed-package and live evidence, including the gaps. Screen reader acceptance is in the [accessibility checklist](accessibility.md).

## Automated

- Rust tests, linting, formatting, the daemon smoke test over IPC, and documentation and version checks run in CI. See the [development guide](development.md#checks).
- **Permissions.** A matrix checks every access profile against read, write, command, destructive command and `git push`, for both classic and Code Mode calls.
- **Auto.** Deterministic rule tests for Parallel, Collaborative and Compete. The Windows daemon smoke test also drives the quota ranking across two accounts of the same provider: more remaining quota, an earlier weekly reset or more weekly headroom each win in every priority, equal or missing data keeps the current account, and only Save quota trades providers at an equal model tier. It also verifies the downgrade consent end to end: with only a weaker model left and the account that could serve the task out of quota, the question names the blocked provider and when its quota resets, and the turn continues only on an explicit answer. Unit tests cover the OpenCode emergency chain: the catalogue maps real names and reasoning variants, subscription models come first and console-credit ones never enter Auto, Go metres map to contract windows, a pinned model is the only one used, and a missing tier goes up before down. Cross-provider quota comparisons pair windows by duration.
- **Auto recovery.** A Windows daemon smoke test with offline Codex verifies model and effort on the native wire, quota cooldown across a crash, and one native continuation in the project folder. A later restart preserves the completed turn and its effects.
- **Automatic corrections.** Unit tests cover the opt-in, the excluded routes, one promotion per turn, excluded and paused models, an exhausted account and a refused stronger model. Only a structured failure of the same check counts, never text in its output.
- **Memory and issues.** Folder notes cover nesting, siblings, spaces, sentence punctuation, follow-ups, edits, deletion, links and junctions, `..` and native resume. Issue tests cover accepted and refused references, pull requests, partial GraphQL errors, workspace mismatch, long and hostile text, and the external-data marking for the whole conversation.
- **Autonomy.** Fixtures for CRLF and Git filters, concurrent checkpoints, exact and undoable restore, Rewind refusals, and memory held after untrusted content.
- **Handoff.** Constraints and decisions survive two compactions on all core agents and APIs.
- **Plugins.** Manifest validation, refusal of undeclared capabilities, re-approval when permissions grow, and panel fetches refused for IP addresses and `localhost` names.

## Desktop client

- **Unit tests** (Vitest) for the sync cache (snapshots, event order, deduplication, reconnection), the transcript model, attention and recovery rules, sidebar ordering, Orchestra plan edits, plugin theme filtering and both language catalogs.
- **Browser tests** (Playwright) drive the client against the real debug service with offline CLI fixtures: streaming and Stop, approvals and native questions (a secret answer is kept nowhere), quota resume, rewind, projects and conversations, accounts (an API key never reaches the page or any file of the service), Orchestra from questions to the team result and resume after a crash, settings, MCP, skills, a plugin panel confined to its sandbox, `/every`, task branches with Publish and Undo changes. Axe accessibility checks run on each surface; the gallery has keyboard, 150 % text and screenshot checks.
- **Long transcripts.** The 5,000-message fixture checks first paint, mounting, typing and frame gaps separately. Every message stays in the DOM for search and selection. Windows UI Automation reaches the first and last fixture messages. Text inside an off-screen message can be absent from the accessibility tree.
- **Real app** over WebDriver. The shell starts the bundled service, relays events and restarts it after a crash. Reopening the shell restores the last conversation in its project and shows the partial reply once. A sandboxed plugin panel cannot call the shell.
- **Security review** of the panels, the plugin protocol and the shell by a review agent; findings fixed before release. Not an independent audit.

## Local performance measurements

The [development probe](development.md#local-builds-and-performance) uses an isolated SQLite fixture and a debug build on Windows. The same probe was run against the beta.3 implementation and again after the refactor on 21 December 2026. Each cell shows the median of three warm passes. The prompt measurement includes reading the messages. The ranking measurement covers ten local decisions with 2,000 observations already recorded.

| Operation | Beta.3 | After refactoring |
| --- | ---: | ---: |
| Read 5,000 messages and replay 100 events | 78.62 ms | 5.07 ms |
| Prepare a prompt | 277.63 ms | 29.12 ms |
| Compare two models ten times | 49.84 ms | 0.13 ms |

These timings exclude model inference, network latency and rendering. The first call after opening or resetting the Intelligence registry still loads it from SQLite. The first database open after upgrading also builds indexes for the session list and Orchestra recovery.

Three runs of the separate Edge fixture with 5,000 messages took 126–712 ms to show the newest messages and 8.59–9.19 s to mount the entire conversation. The 95th percentile ranged from 17 to 33 ms for frame gaps and 11 to 27 ms for keydown to the next animation callback. The callback uses the current clock because a frame timestamp can precede the key event. Earlier typing measurements used the frame timestamp and are unsuitable for comparison. On Windows, UI Automation found the first and last markers, but missed the off-screen middle marker.

For incremental Rust checks, two isolated source trees shared a Cargo target directory. Each tree had its own warmup with the original 60-character limit in `turns.rs` (`title_of`). Changing the limit to 61, 62 and 63 in succession gave a median `cargo check -p lumen-daemon` time of 2.48 s on beta.3 and 2.24 s after the refactor. Cargo rechecked only the coordinator and daemon for each edit. The repository keeps the 60-character limit.

Repeating the same sequence with `cargo build -p lumen-core` gave 6.52, 7.61 and 7.04 s on beta.3 and 3.36, 3.44 and 3.42 s after the refactor. The median fell from 7.04 to 3.42 s. These incremental library timings exclude linking the daemon, compiling third-party dependencies from scratch and packaging the desktop app.

## Worktree and Publish

- **Rust end-to-end test** with a temporary repository, a bare remote and a fake `gh`. It covers branch creation, the commit of uncommitted work, copying `.env` but not `node_modules`, the automatic commit, the push, `gh pr create` and Undo changes.
- **Correction loop.** Failed logs and owner reviews reach the correction request, untrusted reviewers are ignored, green checks mark the pull request ready without merging it, and a correction without a commit stops the loop, as does a branch that someone else moved on GitHub. Merge merges only the head commit that was checked (`--match-head-commit`), refuses a pull request that changed since, keeps it ready when GitHub refuses, falls back to auto-merge under branch protection and never merges twice.
- **Live run** on a disposable private GitHub repository with Claude Code. Worktree, commit, Publish, green CI and merge all worked. The run found and fixed three bugs: a line-ending commit, a premature `gh pr merge --auto`, and a missing Claude session.

## Current release evidence

- **1.0.0-beta.5 (22 Dec 2026).** Windows pre-release checks passed 593 Rust workspace tests (18 ignored), nine desktop tests, 153 Vitest tests, 122 functional browser tests, the transcript benchmark, the service smoke test and the real desktop app over WebDriver. Browser tests drive offline agents through a check that keeps failing and compare the model and reasoning actually passed to the CLI: escalation off, on by reasoning, on by model, on Codex, after a manual pick, with a check nothing fixes, with a refused check, with a stronger model the account refuses, and with Stop followed by a restart. One of them combines an imported issue, folder notes, the repeated failure and a memory proposal that waits for confirmation, also in the next reply. Agent reviews of the change and of its fixes preceded the release; the defects confirmed against the code were fixed with regression tests. Reading a public GitHub issue through the real GitHub CLI worked. Linear was tested only with simulated responses. No paid inference was run, so the benefit of the escalation on real tasks is unmeasured.
- **1.0.0-beta.4.** Windows pre-release checks on the refactor passed 578 Rust workspace tests, nine desktop tests, 152 Vitest tests, 109 functional browser tests and the separate transcript benchmark. The real desktop app recovered after a daemon crash. The service smoke test passed on rerun after one restart timeout. The online catalog check used public metadata. No paid inference or live purchase was required. See the [performance results](#local-performance-measurements).
- **1.0.0-beta.3.** The [previous release](https://github.com/Andrea17982/Lumen/releases/tag/v1.0.0-beta.3) introduced Lumen Intelligence. Its tagged documentation preserves the original permissions and validation scope.

- **1.0.0-beta.2 (17 Dec 2026).** A full audit of the service, client and harness (eight parallel reviews, each finding checked against the code; four reviews of the fixes) preceded the release. On Windows: Rust workspace tests (543 run, 17 ignored, including new regression tests for restricted-profile MCP startup, destructive-command spellings, the audit-log crash, plugin `localhost.` URLs and routine overflow), Clippy with warnings denied, formatting, the daemon smoke test, docs/version checks, typecheck, 149 Vitest tests (new CRLF streaming test) and the Playwright UI suites (100 passed; the 8 gallery screenshot comparisons also differ on this machine without the changes). CI and the release-builds workflow repeat the checks and the installed-package lifecycle on Windows, macOS and Linux. No live provider turn, login or payment was tested for this release.
- **1.0.0-beta.1 (16 Dec 2026).** Windows checks passed the full Rust workspace tests, Clippy, formatting, the daemon smoke test (now including Antigravity catalog, read-only turn, quota stop and Stop with owned children) and docs/version checks; the web job passed typecheck, 144 Vitest tests and the Playwright UI suites; real WebDriver app tests passed. The release-builds workflow packages Windows, macOS and Linux installers and runs the installed-package lifecycle job (install, fixture worktree turn, reopen, reinstall/upgrade, reopen) on all three OSes. See the [P1 certification matrix](certification.md) for the per-area evidence and explicit gaps (no live Claude/Codex turns in this pass, no Polar test-mode purchases at release time, NVDA/Narrator acceptance pending owner). No live login or payment was tested for this release.

- **Polar sandbox acceptance (17 Dec 2026, post-release check).** A local debug daemon built with the compile-time sandbox override (PR #101) and isolated data directories passed: annual (€10) and lifetime (€19) purchases with Stripe's test card, UI activation with Pro on, hint only and persistence across restart, the 4-PC activation limit (5th refused via API and app), pre-authenticated Customer Portal deactivation (key granted, app reports detached), lifetime refund with benefit revocation (key revoked, Pro off), and subscription refund + subscription revoke (a refund alone leaves Pro on; revoking cancels and revokes the key, Pro off). The rescheduled subscription period rolled over to 17 Dec 2027 and the app still verified Pro; no separate renewal order/invoice appeared in the sandbox order list within ~6 minutes. Production Polar onboarding, account review and a live paid purchase remain owner actions. Full evidence in [Certification](certification.md#lumen-pro-sandbox-acceptance-17-dec-2026).

## Previous release evidence

- **0.27.0.** Windows checks on the feature branches passed 524 Rust tests (17 ignored), 144 Vitest tests and eight targeted Playwright tests for guided sign-in, setup and repair using offline CLI fixtures. The real WebView2 app restored a masked OpenCode sign-in and removed the field after cancellation. A separate metadata-only Codex catalog check returned GPT-6.3 Astra. No live login or payment was tested.

- **0.26.0 checks.** Workspace tests (lumen-core 478 passed on Windows), Clippy, formatting, the daemon smoke test, documentation and version checks, 141 Vitest tests and 97 Playwright tests passed before the tag. The daemon-crash test failed once in the full Playwright run on a loaded machine (connection timeout) and passed alone, as in 0.25.
- **0.26.0 live alpha test.** On an isolated data folder, Claude Code, Codex, Antigravity, OpenCode and Ollama each held three or more multi-message conversations, mostly in Auto. An Orchestra run shared four subtasks among Claude Code, Codex and Antigravity and finished all four. Its result passed the project's 25 tests. The fixes in this release come from that run and were checked again live, except the change to work in the project folder, which the daemon smoke test and the browser tests cover with fixtures. Cursor, Factory Droid and the APIs were not tested (no sign-in, installation or keys).
- **Antigravity read-only.** A live read-only turn answered after the graph server and its prompt hint were removed; the same task failed before the change. One repetition, so the result is descriptive.
- **Codex Read only on Windows.** A shell blocked by Codex's sandbox (`Access is denied`) was seen once in a December benchmark. Offline, without the model, `codex sandbox` 0.167 with Lumen's settings (read-only, `windows.sandbox="unelevated"`, a separate `CODEX_HOME`, with and without a separate user profile, on another drive) read files and ran `git` and `rg`. A live Read only turn has not been repeated.
- **Context bounds.** The 12,000-character shared-MCP bound and the cache-hit snapshot are covered by deterministic tests. Code Mode keeps full results in turn-local documents.

## December 2026 quality and Auto checks

Measured 15/12/2026 on the isolated benchmark (`tests/manual/bench/run.mjs`, daemon built from `e54121e`, dedicated homes, no live data); full tables are kept with the project's private benchmark notes. Claude Code and Codex were not run live: no dedicated bench sign-in exists for Claude, and Codex had its weekly quota exhausted until 19/12 and no bench home; those cells are not verifiable and the historical results below still apply.

- **Native CLI parity, OpenCode.** Five fixed prompts (graph read-only, rename, failing log/test, follow-up resume, instruction files), three repetitions per arm: 30/30 correct in both native OpenCode and Lumen. Lumen used more tool calls on four of five prompts (for example rename 27.3 vs 7.7) and was faster only on the graph prompt; same model, effort and user profile. A duplicate tool-activity bug in Lumen's OpenCode ACP transcript was fixed (PR #94) with tests; no answer was lost.
- **Native CLI parity, Antigravity.** Same five prompts. Rename 3/3 both (native 43.3 tool calls, 373 s; Lumen 58.0, 311 s), log/test 3/3 both (42.7 vs 51.3; 196 vs 262 s), resume 3/3 both (32.7 vs 42.7; 73 vs 103 s). Read-only graph (native 0/3, Lumen 2/3) and instructions (native 0/3, Lumen 3/3): native `agy --mode plan` auto-denies `run_command` in headless mode and returns no output, while Lumen's Read-only prompt directs the agent to built-in tools. Two agy 1.5.31 Windows traps (relative `read_file` rejected; pathless `rg` waits on stdin) are mitigated in Lumen's prompt (PR #95), after which Lumen rename is 3/3; global instruction files (`GEMINI.md`, `AGENTS.md`) are mirrored into isolated homes (PR #93). One Lumen graph repetition lost its check after 620 s.
- **Code Mode per adapter.** OpenCode with Code Mode always on was measured and rejected (below). Antigravity, Cursor CLI and Factory Droid do not support Code Mode and keep classic tools; the corrected sentence is in [Providers](providers.md#code-mode). Claude Code and Codex live runs are not verifiable in this round; historical results above apply.
- **Auto calibration, five unseen cases.** Three repetitions each for fixed L0, Auto Balanced and Auto Best quality on OpenCode Go (research, local bug, multi-file edit, simple question, two-turn follow-up): 45/45 correct in every arm. Simple cases chose Claude Haiku medium/low and were faster with fewer tools than fixed DeepSeek max (simple question 10.1 s / 4.7 tools vs 17.8 s / 10.3); the local bug chose Qwen4 Max high and kept success but took 2.6x wall time and more than 2x context and tools; the multi-file edit chose DeepSeek low (Balanced) or high (Best quality) and was slower; the follow-up changed model between turns and succeeded 3/3. Overall context +26.6% (Auto) / +24.6% (Best quality), tool calls +8.1% / +24.8%, wall time +39.9% / +52.4%, with no success gain. The quota snapshot was identical before and after every cell and did not distinguish consumption; Auto never switched provider on these tasks. No router change was shipped; the results are a calibration baseline.

## Measured changes

Each efficiency change is measured live before and after on the same tasks, with hidden checks the agent cannot see. Since 0.25 a change ships when it cuts weighted tokens by at least 10% or tool calls by at least 15% without losing a correct answer; candidates rejected under the stricter earlier gate were measured again. Rows with one or two repetitions per cell are descriptive, not statistical. Rejected candidates are kept here so they are not retried blind.

### Everything on against everything off

Before 0.25 shipped, the same daemon was run with every adopted saving switched off (no MCP projection, no shell-output filter, no incremental or main-content Moli observations, Code Mode, lean replies, repository context and compact command output off) and with all of them on. Six tasks (code graph, rename, stale result, long session, browser, large MCP result), up to two repetitions, arms alternated.

| Agent | Correct, off → on | Tokens | Tool calls | Repetitions |
| --- | --- | --- | --- | --- |
| Claude Code | 10/12 → 12/12 | weighted −18% | +12% | 2 on every task |
| Codex | 6/6 → 6/6 | input −24% | −27% | 2 on one task, 1 on four; the large MCP result not measured |
| OpenCode | 12/12 → 12/12 | context −34% | −30% | 2 on every task |
| Antigravity | 7/7 → 6/7 | input −35% | −8% | 2 on one task, 1 on five |

Claude Code gained the two answers it could not give without the MCP projection. Its extra tool calls come from the browser task, where main-content observations are smaller and more numerous and halve the tokens. The one answer lost on Antigravity is a rename it left undone; it completed the same rename in the other repetition, which ran out of quota at the end and is not counted. Codex asked for approval of the imported MCP server in both arms, which the bench does not answer, and Codex and Antigravity ran out of quota during the second repetition.

### Adopted

| Change | Result |
| --- | --- |
| Code Mode, Automatic, gpt-oss 20B local, 50 paired runs | 45 → 50 successes, none lost. Many-call edits: tokens −45%, round-trips −42%. [Results](https://github.com/Andrea17982/Lumen/blob/v0.13.0/reports/bench/2026-11-23/summary.md) |
| Code Mode, Automatic, Claude Code (Haiku), 18 paired runs | 14 → 16 correct. Uncached tokens −56% overall, −81% on large reads. [Results](https://github.com/Andrea17982/Lumen/blob/v0.13.0/reports/bench/2026-11-23/summary.md#t3--cli-in-automatico) |
| Code Mode, Always, Claude Code, large results | Uncached tokens −90%, answers 1/3 → 2/3. [Results](https://github.com/Andrea17982/Lumen/blob/v0.13.0/reports/bench/2026-11-22/summary.md) |
| Compact verification output for Codex corrections, 2 paired tasks | Input tokens outside cache −79.7%, 11/11 acceptance checks in both arms. [Method](https://github.com/Andrea17982/Lumen/releases/tag/v0.13.0) |
| Lean replies (rules condensed from Chisle), 9 pairs on three tasks | 9/9 → 9/9 correct. OpenCode and Antigravity: reply text −36% (−39%, −34%), fewer tool calls and shorter wall time in all 6 pairs; the final wording rerun on OpenCode gave 3/3 correct, reply text −43%, tool calls 93 → 81. Claude Code (Sonnet): reply text −22%, output tokens −23%, tool calls 7 → 6, wall time −22%. One repetition per cell. |
| Incremental Moli observations and click diagnostics, 12 paired runs on a multi-step browser task | 2/6 → 6/6 correct (Antigravity 0/2 → 2/2, Claude Code 0/2 → 2/2, Codex 2/2 → 2/2). Observation bytes −49% on Antigravity, −85% on Claude Code, −65% on Codex; tool calls −22% and wall time −54% on Antigravity. Claude weighted tokens +3.6%. Two repetitions per cell; OpenCode not measured (its catalogue does not load in the isolated bench profile). |
| Compact command output (RTK OSS 1.3.0) for Claude Code in Autopilot, 3 repetitions on three tasks | 9/9 → 9/9 correct. Tool calls −15.2% (95% CI −27.1% to −2.3%), −20.0% on the two shell-heavy tasks; weighted tokens −10.7% (CI −22.7% to +3.6%, not proven); wall time −2.6%. |
| Structured MCP results shown as a projection (0.21) | Bytes reaching the model −99.7% on a 376 KB result; 7/7 → 7/7 correct with the error signal kept. Claude weighted tokens −43%, OpenCode context −55%, Antigravity input −22%. Codex not measured (no credit). |
| Main content for Moli pages (0.25), 16 paired runs on a browser task with long navigation | 8/8 → 8/8 correct. Weighted tokens −15% on Claude Code and −29% on Codex, OpenCode context −27%, Antigravity input −48%; Claude Code tool calls −31%. Rejected in Round 3 for lack of a quality gain; adopted under the 0.25 gate (−10% tokens or −15% tool calls, no correct answer lost). |

### Rejected or not proven

| Candidate | Why it did not ship |
| --- | --- |
| Code Mode for Codex | 18/18 → 14/18 correct with more tokens: Codex keeps direct tools. |
| Lean replies for Codex | 6/6 → 6/6 correct over two repetitions, but input tokens −1.9%, tool calls 32 → 41 and wall time +8%; reply text −13% came mostly from one cell. Codex turns leave the rules out. |
| Code Mode always on | No configuration passed the gate; Automatic stays the default. Qwen3-Coder 30B gained on repeated edits, lost on log filtering and never called `llm()`. |
| Line-range reads with a read ledger | 0 calls to the new read tool in 18 live cells: the CLIs kept their own readers, so no saving could be attributed. |
| Dedicated review package | Round 3: 2/2 → 2/2, wall time +14.5%, reviewer input −4.3%. Retested in 0.25 with three writer/reviewer pairs: Codex → Claude Code tokens −16.8% and tool calls −29.2%, but Claude Code → Codex tool calls +15.4% and Antigravity → Codex tokens +29.2%. Not consistent across providers. |
| Context compiler (deduplicated history) | Antigravity input +3.0%, wall time +33.0%; the handoff cell could not run (quota). |
| RTK for Codex and OpenCode | Codex: input +0.7%, tool calls −3.3%, wall time +32%. OpenCode: context −7.6% (CI −24.7% to +15.2%), tool calls +17.1%. All correct; no saving. |
| context-mode (hooks that divert large reads into a sandbox) | OpenCode: context +15.2% (95% CI +1.3% to +32.3%), tool calls +24.9% (CI +3.0% to +56.0%). Claude Code: weighted tokens +37.7% (CI +23.3% to +54.2%). Codex not run. Licence (ELv2) also incompatible with bundling. |
| Graphiti as project memory (facts with validity windows) | On a task where facts changed over time: 0/2 correct against 2/2; up to 129 tool calls. About 4,700 LLM input tokens per fact written, and it needs an extra LLM, a graph database and Python. |
| Memory ranked by relevance and age | Retested in 0.25 on two memory tasks: tokens −6% to −46%, but Claude Code 1/4 → 0/4 correct (a global preference with no words in common with the request was dropped), and tool calls +25% to +400% elsewhere as agents searched the files instead. |
| Repair journal (the earlier fix shown again when a check fails the same way) | 0.25, a task whose check fails twice: all correct; tool calls Codex -7.7%, OpenCode +12.2%, Antigravity -14.5%. Below the gate; not measurable on Claude Code in the benchmark. |
| Large tool results kept as documents (context-mode idea), OpenCode | 12/12 → 12/12 correct on four tasks, 3 repetitions; context -9.7% (95% CI -21.1% to +2.0%), tool calls +2.3%, wall time +23.3%. Missed both efficiency thresholds and slowed down; not adopted. |
| Compaction handoff (keep requests and changed files across compaction), OpenCode long task | 3/3 → 2/3 correct; context +8.9% (CI +1.2% to +18.6%), tool calls +91.3%, wall time +71.3%. Lost an answer and cost more; not adopted. |
| Native memory validity windows (replaced facts dropped, file-backed facts marked), OpenCode and Antigravity memory tasks | Quality 12/12 → 12/12 with no new stale-fact errors; context -1.1% (OpenCode) and input -6.4% (Antigravity), tool calls -50% OpenCode and 0% Antigravity. The memory gate requires -30% prompt tokens, so not adopted. |
| Code Mode always on for OpenCode (rename, log filtering, large MCP JSON) | 9/9 → 8/9 correct: the log task lost the exact fix, the large MCP JSON task raised context +28.7% and tool calls 11.3 → 29.7; overall context +6.6%, tool calls +18.1%, wall time -10.0%. Not adopted. |
| RTK 1.3.0 for Antigravity, project plugin | Rename and log/test tasks, 3 repetitions: 6/6 → 6/6 correct; exposed input -5.8% (CI -26.1% to +18.6%), tool calls +3.0%, wall time +35.3% (CI +13.3% to +60.7%). RTK compressed commands (0.5-4.2k bytes per cell) but added overhead; not adopted. |

## Known limits

- **Platforms.** Interactive desktop acceptance has been recorded on Windows x64; macOS and Linux packages are built and passed the installed-package lifecycle in CI (virtual display on Linux) but a manual interactive walkthrough there is recommended. See [certification](certification.md) and [releases](release-notes/README.md).
- **Screen readers.** The transcript is checked through UI Automation; the full NVDA and Narrator pass is prepared in the [accessibility checklist](accessibility.md) and is waiting for the owner's results.
- **Live coverage.** The multi-account, CLI-version, quota and restart matrix remains uncertified. The current multi-turn continuity checks are single runs, not statistical certification.
- **Integrations.** Portability is limited to the documented subset ([Providers](providers.md#shared-integrations)). Cursor runs in Autopilot only. Droid has no Ask first. API adapters buffer responses and are not Orchestra workers.
- **Memory and schedules.** Facts come from model replies and can echo untrusted content. Routine end dates use UTC. The Orchestra time limit counts active time only.
- **Graph.** Pattern-based. Arbitrary aliases, dynamic paths and Godot UIDs are not resolved.
- **Code Mode scope.** Available for Claude Code, Codex, OpenCode, Ollama's measured families and the API adapters; Antigravity, Cursor CLI and Factory Droid keep classic tools.
- **Antigravity headless.** Native `agy --mode plan` auto-denies shell commands and returns no output for read-only tasks that try them; Lumen's Read-only prompt directs the agent to built-in tools. Headless agy rejects relative file paths and can wait on stdin for a pathless `rg`; Lumen adds prompt guidance (PR #95).
- **Measured savings.** The Anthropic prompt cache and the shell-output filter are covered by deterministic tests; a live measurement of token savings is still to do. No language-server navigation tool ships in this version.
- **Moli.** Results vary by site; there is no Canvas/WebGL parity.
- **Sign-in.** Claude Code's one-year sign-in was verified once with a real account on Windows (sign-in, keychain, expiry date, a conversation). On macOS and Linux its hidden terminal runs in CI with an offline `claude setup-token`: link, code, token, a failed save, Cancel and the end of the CLI's child processes. A real sign-in there has not been tried. Whether every agent now stays signed in for 30 days is being measured with `logins.log`.
- **Security.** Autopilot has full OS-user access, the database is not encrypted, and packages are not code-signed (updates are signed; macOS is ad-hoc signed, not notarized). See [Security](../SECURITY.md).
