# P1 certification matrix

Last updated: 16 December 2026. Scope: Lumen **1.0.0-beta.1** on Windows x64 (primary), plus macOS and Linux packages built from the same tag. This page records what was executed, how, and what remains unverified. It is not an independent security audit; the design rules and limits are in [Validation](validation.md), [Security](../SECURITY.md) and [Architecture](architecture.md).

## How evidence is produced

- **Offline fixtures.** The daemon and desktop tests run against offline CLI command scripts in `tests/fixtures/cli` (Claude Code, Codex, Antigravity, OpenCode, Cursor, plus API and MCP fixtures). They never reach a provider. Fixture tests are deterministic and run in CI on Windows (`cargo test`, `node tests/daemon-smoke.mjs`, `npx playwright test`, `node tests/app/*.mjs`) and on Linux/macOS where applicable.
- **Real app (debug shell).** `npx tauri build --debug --no-bundle --features webdriver` plus `tests/app/desktop.mjs` and `tests/app/transcript-uia.mjs` drive the actual Tauri shell over WebDriver with an isolated data folder (`LUMEN_TEST_DATA_DIR`).
- **Installed package lifecycle.** The `release-builds` workflow builds the real release packages (NSIS installer/portable ZIP, macOS DMG, Linux .deb) and runs `tests/package-lifecycle.mjs` in the `lifecycle` job on each OS: it installs the package, launches the installed shell, runs a fixture turn in a task worktree, closes and reopens the shell, reinstalls the package over the previous installation, reopens again and checks the conversation, worktree and single recorded effect survived.
- **Live evidence.** Targeted provider runs are listed in [Validation](validation.md). On 16 December 2026 metadata probes on the development Windows machine reported: Claude Code 2.1.348, Codex CLI 0.177.4, Antigravity `agy` 1.5.31, OpenCode 2.5.1. Cursor CLI, Factory Droid and Ollama were not installed on that machine. No provider account was modified by these probes and no live turn was run for this certification pass.

## P1 matrix

Legend: **Fixture** = offline fixture/integration test passed in CI or locally on Windows; **Real app** = debug shell over WebDriver; **Package** = installed release package; **Live** = real provider run recorded in [Validation](validation.md); **Not verified** = no evidence in this pass (explicit owner/CI action needed).

| P1 area | Fixture coverage | Real app / package | Live evidence | Status / open gaps |
| --- | --- | --- | --- | --- |
| **Official CLI login** | `tests/ui/guided-login.spec.ts` (Droid receives only the official `/login`; OpenCode key is write-only and never echoed); `tests/ui/maintenance.spec.ts` (sign in without a terminal and show CLI); `tests/ui/accounts.spec.ts` (failed check reads "Could not check", never signed out; API key never reaches page/files); `tests/ui/welcome.spec.ts` (CLI sign-in status step); Rust `signin`/`login_check` tests | `desktop.mjs` resumes a masked OpenCode sign-in and clears it on cancel | Historical Windows live sign-in of Claude Code's official `setup-token` (Validation); no new live sign-in was run on 16 Dec | Fixture + real-app pass. Live guided sign-ins for Codex/Antigravity/OpenCode and a fresh Claude sign-in are **not verified in this pass** (owner accounts/CLI homes unavailable). |
| **Catalog & models** | Rust `catalog.rs` (`antigravity_catalog_only_exposes_google_models`, OpenCode/Cursor parsers); `tests/ui/conversation.spec.ts` (model search/select); `tests/ui/model-refresh.spec.ts`; `tests/daemon-smoke.mjs` (Antigravity catalog keeps only Gemini and its efforts; Auto selects a sufficient model from another catalog) | `desktop.mjs` (Auto fixture turn) | Antigravity 1.5.31 and OpenCode 2.5.1 live runs in the December benchmark (Validation) | Fixture pass. Live catalog probes for Claude/Codex/API accounts were not re-run (Codex quota exhausted; no dedicated Claude bench home); historical results in Validation apply. |
| **Permissions** | Rust `api_tools::permission_matrix_has_no_superfluous_or_missing_prompts`, `code_mode::scripts_follow_the_same_permission_matrix`, `interactions::auto_mode_answers_questions_but_never_permissions`, `browser::permissions_and_urls`, `browser::broker_scopes_permissions_cancellation_and_auth`, `plugins` permission lifecycle, `adapter_contract` matrix; `tests/ui/attention.spec.ts` (approve/reject once, Codex stop, secret answer not echoed, Read only offers edits once); `tests/ui/accounts.spec.ts` (API key write-only, Auto budget); `tests/ui/settings.spec.ts` (plugin panel sandbox); `tests/daemon-smoke.mjs` (Ask first excludes project `.claude/settings.json` rules/hooks, denies child subagent requests, IPC boundary rejects processes started by the service) | `desktop.mjs` (plugin panel cannot call shell IPC) | Historical live runs where available (Validation) | Fixture + real app pass; no open permission-bypass issue on the tracker on 16 Dec 2026. Not an independent audit. |
| **Quota** | `tests/daemon-smoke.mjs` (quota ranking across two accounts, downgrade consent naming blocked provider/reset, quota stop keeps partial work and continues on an equivalent model elsewhere without replay, OpenCode Go emergency chain, Claude spend wording, new Antigravity quota fixture with provider reset parsed from the error); Rust `limits` tests; `tests/ui/attention.spec.ts` (quota stop in Italian with Continue elsewhere) | `desktop.mjs` crash/single effect; package lifecycle (fixture turn in worktree) | OpenCode and Antigravity live benchmark (15 Dec 2026, Validation); Codex account was out of quota during this pass (not used) | Fixture pass. Live quota behavior for Claude/Codex is **not verified in this pass**; see Validation for prior evidence. |
| **Stop** | `tests/daemon-smoke.mjs` (Stop keeps partial reply, does not start queued work, terminates owned children, follow-up preserves the single effect; Antigravity Stop ends CLI + owned child and keeps streamed text); `tests/ui/conversation.spec.ts` (Stop cancels and daemon reports stopped); Rust `providers::turn_end_and_stop_leave_no_orphaned_descendants`, `proc` timeout/cancel tests, `projecttools` check cancellation | `desktop.mjs` kills the service mid-turn: shell restarts, partial reply appears once, turn is interrupted, descendants stopped | — | Fixture + real app pass. |
| **Daemon crash / restart** | `tests/daemon-smoke.mjs` (hard crash cleans owned descendants and preserves unrelated processes; command receipt survives restart; Auto resumes same model/folder after quota + crash without replay); `tests/ui/daemon.spec.ts` (crash mid-stream keeps partial reply once and shows Interrupted); `tests/ui/orchestra.spec.ts` (Orchestra run interrupted by restart resumes keeping finished work) | `desktop.mjs` (daemon killed by `taskkill`; shell restarts bundled service, partial reply once, follow-up works in same worktree) | — | Fixture + real app pass. |
| **Pending questions** | `tests/daemon-smoke.mjs` (Codex Autopilot waits for structured answer then completes; Autopilot `DECISION` pending question answered; Ask first questions wait for the user); `tests/ui/attention.spec.ts` (native question answered and agent continues; Codex Autopilot waits for interactive choice; six questions in a row keep conversation visible; secret answer stored nowhere); Rust `interactions` tests | `desktop.mjs` (fixture turn) | — | Fixture + real app pass. |
| **Resume / continuation** | `tests/daemon-smoke.mjs` (follow-up after Stop resumes native session without replaying the effect; quota reset resume; Auto resumes after crash; `DAEMON_RESUME_FIXTURE`); `tests/ui/attention.spec.ts` (quota stop resumes once on request; scheduled resume can be cancelled; rewind returns prompt to composer); Rust `quota_resume::restore_cancels_a_schedule_if_conversation_permissions_changed`; `orchestra` resume tests | `desktop.mjs` (reopen restores conversation/partial output, follow-up in same worktree leaves one effect); `tests/package-lifecycle.mjs` (follow-up after reopen and after reinstall preserves the single effect) | — | Fixture + real app pass; package lifecycle result recorded below. |
| **Handoff / compaction** | Rust `handoff_corpus.rs` (`decisions_and_constraints_survive_compaction_and_handoff_to_every_adapter` across Claude, Codex, Antigravity, OpenCode and the three APIs; `every_adapter_frames_the_prompt_text_verbatim`); `workstate` decisions survive restart/compaction/rewind without elevating permissions; `tests/daemon-smoke.mjs` (compact verification evidence survives repair, independent review and account handoff; Claude -> Codex -> OpenCode shared history with graph server and untouched `LUMEN.md`) | `desktop.mjs` (follow-up after daemon restart) | — | Fixture pass. Handoff is covered by deterministic tests for all seven adapters; no live multi-provider handoff was re-run for this pass. |
| **Full chat / worktree lifecycle on packaged app** | `tests/ui/worktree.spec.ts` (task bar, Publish explanation, Discard keeps files, PR waits for user merge); `tests/ui/orchestra.spec.ts`; `tests/app/desktop.mjs` (task worktree, crash, reopen, follow-up, single effect) | `tests/package-lifecycle.mjs` via the `lifecycle` job in release builds: install package, launch installed shell + bundled service, fixture turn in `feat-packaged` task worktree, close/reopen, reinstall/upgrade, reopen, verify conversation/worktree/single effect | — | See installed-package results below. |
| **Install / upgrade / reopen** | — | Same `lifecycle` job on Windows, macOS and Linux packages | — | See installed-package results below. |

## Installed-package lifecycle results

_Filled from the `release-builds` workflow `lifecycle` job for the PR that adds this page; update if the package job is re-run._

| OS | Package tested | Steps executed | Result |
| --- | --- | --- | --- |
| Windows x64 | `Lumen_*_x64-setup.exe` (NSIS, silent `/S /D=...`) | install -> launch installed shell + bundled service -> fixture turn in task worktree -> close/reopen -> reinstall over existing -> reopen -> verify data | Pending CI and local run |
| macOS universal | `Lumen_*_macos-universal.dmg` | attach DMG -> copy `Lumen.app` -> launch -> fixture turn -> reopen -> replace app with same DMG -> reopen -> verify data | Pending CI run |
| Linux x64 | `Lumen_*_linux-amd64.deb` | `apt-get install` package -> launch under `xvfb-run` + `dbus-run-session` -> fixture turn -> reopen -> reinstall/upgrade -> reopen -> verify data | Pending CI run |

Note: macOS and Linux packages are built and exercised in GitHub Actions (this repository was developed on Windows). A real interactive GUI walkthrough on macOS/Linux remains recommended before the owner announces those builds widely.

## Not verified / owner actions

| Item | Why | What is needed |
| --- | --- | --- |
| Live Claude Code / Codex turns and quota | No dedicated bench login for Claude; Codex weekly quota exhausted (resets 19 Dec); fixtures and historical runs listed in Validation | Owner runs with connected accounts after reset, or the next benchmark round |
| Polar store test mode (purchase, activation, renewal, refund, revoke) | No Polar account/products exist on this machine; owner manages store accounts/payments | Owner creates the two products and supplies repository `vars`/test credentials; real test-mode run is then possible |
| macOS / Linux interactive use | CI lifecycle runs headless/virtual display only | Manual smoke on macOS/Linux hardware |
| Screen reader acceptance (NVDA / Narrator) | Requires a person listening to the real app | Follow [Accessibility checklist](accessibility.md) and record results |
| Code signing / notarization | Builds are unsigned except ad-hoc macOS identity | Certificate/notarization accounts are owner decisions |
| Package upgrade from a **different** prior version | Only one release version exists at this pass; the lifecycle test reinstalls the same package over itself | Run `package-lifecycle.mjs` with previous + next package once two versions exist |

## Open data-loss / replay / permission-bypass issues

- Open issues on `Andrea17982/Lumen`: **0** at 16 December 2026 (checked with `gh issue list --state open`).
- No open data-loss, replay or permission-bypass finding from the ECC reviews on the Pro readiness and docs PRs; findings raised during review were fixed and covered by tests (store URL validation, buy button gating by licence state, test-harness store isolation).
- PR #92 (unrelated guided-tour feature) remains open with red CI and is not part of this release.
- Known limits remain as documented in [Validation](validation.md#known-limits) (for example: Autopilot is not an OS sandbox; native CLIs in Autopilot run their own tools while Lumen logs them; database/ignored/external files are not rolled back).

## Reproduce

```sh
# Rust workspace, fixtures, docs/version checks and UI suites (CI: ci.yml)
cargo test --manifest-path src-tauri/Cargo.toml --workspace --locked
node tests/daemon-smoke.mjs            # Windows: needs tests/fixtures/cli and built lumen-daemon
npx playwright test
node tests/app/desktop.mjs             # Windows, debug build with --features webdriver
node tests/package-lifecycle.mjs release   # on each OS after release-builds packaging
```
