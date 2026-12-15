# Manual efficiency benchmark

Opt-in, never in CI. It measures Lumen against the native CLI on the same task, model and effort, with hidden verification and a resumable campaign state.

## Safety rules

- The **live Lumen data dir is never opened**. The Lumen arm copies `lumen.db` and `usage.json` into a private directory under the OS temp root (`%TEMP%\lumen-bench-work\<campaign>\data\`) and runs the daemon there.
- **Credentials are never copied.** Claude Code and Codex rotate their refresh token on renewal, so a copy that renews revokes the original and signs the owner out of Lumen. Each of them uses a dedicated bench home (`%LOCALAPPDATA%\lumen-bench\homes\<claude|codex>`, or `LUMEN_BENCH_HOMES`, `LUMEN_BENCH_CLAUDE_HOME`, `LUMEN_BENCH_CODEX_HOME`), signed in once by the owner with the official CLI. A live Lumen account folder is refused. Native arms run in that home; the Lumen arm links its account folder to it with a junction. Claude Code writes no session transcript through a junction, so `--resume` follow-ups start a new session in Lumen-arm cells.
- The **live Claude home (`~/.claude`) is never used**: on this machine its `settings.json` routes `ANTHROPIC_BASE_URL` and `apiKeyHelper` to OpenCode.
- Antigravity keeps its sign-in in the OS keychain, shared by every folder; its arms copy only the `.gemini` settings, with Lumen's MCP entries stripped in the native arm.
- Task definitions and hidden checks live in `notes/bench-tasks/` (private, gitignored). The agent's worktree is checked out at the pinned base SHA and does not contain them; worktrees, copied homes and artifacts are under the OS temp root, not inside the product repository. This is not a cryptographic sandbox: the agent runs under the user's OS account and could locate the repository from the linked worktree. Run only agents you trust, as with any Autopilot turn.
- A quota error pauses only that provider. `PAUSE.md` and `RESUME.md` are written under `notes/bench-results/<campaign>/`.

## Commands

```sh
# what would run, no quota used
node tests/manual/bench/run.mjs --campaign wp0 --dry-run

# one provider, stage A screening
node tests/manual/bench/run.mjs --campaign wp0 --stage a --provider opencode --yes

# resume: skips done cells, respects paused providers
node tests/manual/bench/run.mjs --campaign wp0 --resume --yes

# a provider paused on quota
node tests/manual/bench/run.mjs --campaign wp0 --unpause claude
node tests/manual/bench/run.mjs --campaign wp0 --resume --provider claude --yes

node tests/manual/bench/stats.mjs wp0
node tests/manual/bench/cleanup.mjs wp0
```

`--yes` is required for a real run; without it every invocation is a dry run. Failed and timeout cells are kept as evidence and skipped by a later `--resume`; use a new `--rep` (or `--retry-failed`) to try again. `--reps <n>` overrides the stage's repetition count. `LUMEN_BENCH_DAEMON` points the Lumen arm at a specific built daemon, so a baseline and a feature build can be compared without switching branches. `--cleanup` removes the campaign's copies, worktrees and artifacts (under the OS temp root) when the run finishes.

## Budget (2026-12-01)

| Provider | Model | Max runs | Note |
| --- | --- | ---: | --- |
| Claude | `claude-sonnet-5-5` | 4 | 8% weekly left; seven-day 93% used on 2026-12-01; stop on the first rate limit |
| OpenCode | `opencode-go/deepseek-v4.1-flash` | 36 | shares quota with the current session |
| Antigravity | `gemini-4-hydrogen` | 24 | Google AI Pro |
| Ollama | largest local model | 16 | no quota, slower |
| Codex | `gpt-6.2-sol` | 24 | weekly quota restored on 2026-12-03 |
| APIs | — | 0 live | no keys |

Stage A uses 2 repetitions (1 for Claude), one effort, and is descriptive. Stage B uses 3 repetitions and two efforts; only Stage B can decide an option.

## Arms

- `N`: native CLI, clean home, no Lumen.
- `L0`: Lumen with `repoContext=true` and `leanReplies=false`.
- `L0-G`: Lumen with `repoContext=false` (isolates the graph, no extra arm).
- `V`: Lumen with `verifyChanges=true` (WP9 measurement).
- `L1`: `L0` with `leanReplies=true` (the lean rules). Opt-in: it runs only when named with `--arm L1` or `--arms L0,L1`, so resuming an older campaign never spends quota on it. Each Lumen row also records `answer_chars`, the length of every assistant reply in the session, the one size measure all providers expose; it is empty when a turn timed out or failed.

Opt-in arms added for the quality and Auto measurements (December 2026), each named with `--arm` or `--arms`:

- `AUTO`, `AUTOQ`: Auto at Balanced or Best quality instead of a fixed provider. The copied data dir keeps only the cell's account and its partner (OpenCode with Antigravity), every other account is deleted from the copy, and `confirmAuto` is off, as if the user always pressed Use. The row's `routing` records the verdict, the plan, the models and the providers Auto used.
- `CMON`: Code Mode on (`codeMode: "on"`).
- `RTK`: also for Antigravity, through the project plugin `rtk init --agent antigravity` writes.
- `NV`: memory tasks with facts that carry a validity window (replaced facts left out, file-backed facts marked when the file changed later).
- `I1`, `I2`: OpenCode plugins from the private tools folder (large tool results kept out of the context; the user's requests carried across a compaction).

Native arms resume the same session for multi-turn tasks (`opencode run --session`, `agy --conversation`), so a task with `turns` no longer needs `lumenOnly`. The Antigravity native arm passes the effort as the model variant `agy models` lists (`gemini-4-hydrogen-xhigh`), as Lumen does.

## Ceiling analysis

`node tests/manual/bench/ceiling.mjs --provider all` copies native transcripts and the OpenCode SQLite store into a temporary directory under the OS temp root, aggregates sizes by origin, prints no content, and deletes the copies. It uses Node 24's `node:sqlite` for OpenCode.

## State

- `notes/bench-results/<campaign>/state.json`: budget and cell status.
- `notes/bench-results/<campaign>/runs.jsonl`: append-only evidence, one line per attempt.
- `notes/bench-results/<campaign>/RESUME.md`: where we stopped and how to resume.
- `notes/bench-results/<campaign>/PAUSE.md`: why a provider is paused.
- `%TEMP%\lumen-bench-work\<campaign>\` (worktrees: `%TEMP%\lumen-bench-worktrees\<campaign>\`): artifacts, copied homes, copied data dirs and worktrees. `cleanup.mjs` removes them.

A `done` cell is never rerun. An interrupted cell is `abandoned`: the worktree is reset from the pinned SHA and a new repetition is used. The benchmark worktrees are disposable; a product turn is never replayed.

## Task definitions

`notes/bench-tasks/README.md` documents the schema. Current slice: two Lumen tasks (N1 truth and N2 rename) to exercise the harness; N3/N4 and the other repositories are added before Stage A is declared complete.

Review cells set `autoReview: true`. The Lumen arm copies the reader and the partner account (Claude for a Codex writer, GPT otherwise) into the isolated data dir; `parseLumen` records the reviewer provider and model, and the `reviewAllOf` check reads the review notes. Setup steps may use `fixture` to copy a directory from `tests/fixtures/bench/` into the worktree.
