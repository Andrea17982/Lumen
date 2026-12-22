# How Lumen works

Lumen runs your request on the agents you have connected and reports only what it actually observed. This page covers the behavior. Providers and permissions are in [Providers](providers.md); internals are in [Architecture](architecture.md).

## First launch

On a new installation Lumen opens a guided setup. Every step can be skipped.

1. **Welcome.**
2. **Appearance.** Language, Ink or Satin, and light, dark or system theme. A live preview shows the result.
3. **Agents.** Lumen finds the installed CLIs and shows each account as ready, not connected or missing. Lumen guides you through the official CLI sign-in without opening a terminal. OpenCode uses the Go key for new connections. Claude Code stays signed in for a year, and the account shows until when. A failed check reads as "Could not check", never as signed out. See [Providers](providers.md).
4. **Project.** Choose the folder you want to work in.
5. **Summary.** It lists what is ready and what is still missing. Auto stays the default.

A quick tour can follow: New task, projects, the composer, the agent and access menus, Stop, the task bar and Maintenance. The window dims except for the control each step is about, and a card beside it explains the step. With no conversation open, the tour shows an example one.

The service stores whether you finished or skipped each part. **Settings › General** opens the setup or the tour again. An existing installation that updates gets a small invitation instead of the full screen.

## Lumen Intelligence

For a fresh Auto request, the standard router selects an account and a baseline model. Intelligence compares other models in that account before personal preferences and quota balancing. Explicit choices, short continuations, emergency pins and Direct keep their existing behavior. Orchestra still uses its own worker assignments.

- **Evidence.** A rolling window of 30 days separates Git, review, refactoring, editing, research, questions and other work. Project checks contribute to success estimates for comparable difficulty and reasoning effort. A returned answer alone counts as a completion. Median writer time and reported API costs per completed task can break ties after eight completions. History records changes to proposals, even if you later choose another model.
- **Adoption.** Balanced requires at least eight checked outcomes per model and separated Wilson intervals for a local quality improvement, or a gain of five points on the relevant external index. Conservative uses twelve outcomes or eight index points with a passing synthetic check. Experimental uses five outcomes or three points and can use a synthetic win within a tier. A clear local regression vetoes an external improvement. Sparse evidence leaves the standard version preference in place.
- **Control.** Save quota avoids promotions across subscription tiers. A candidate below the retained difficulty still requires confirmation. You can exclude a promotion in General settings. [Sources, budgets and limits](providers.md#lumen-intelligence) explain what gets downloaded, tested and charged.

## Modes

- **Direct.** You pick a provider and model. Lumen never overrides that choice, even when the request mentions architecture or security.
- **Auto** (the default). Lumen classifies the task with a small model, falling back to keyword heuristics, and picks a model from the connected catalogs. A short continuation such as "procedi" reuses the previous rating. A new task gets a fresh rating. Every priority balances accounts of the same provider that offer the selected model and effort. With fresh, comparable quota data, Auto compares the fraction of time until reset against the fraction of quota remaining, starting with the tightest window. If the available model is weaker than the conversation's retained difficulty, Auto asks before using it and, when that is a quota trade, names the account that could serve the task and when its quota resets; an explicit provider or model choice is never questioned. When every Claude and ChatGPT account is unavailable, Auto continues on OpenCode ([details](providers.md#accounts)). Missing or stale quota data never counts as exhaustion.
  - **Your choice first.** Before a request runs, Auto shows the model and reasoning it chose. Choose **Use this**, or **Choose another model** to pick an account, model and effort in the composer, the same picker as after a quota stop. Nothing is sent until you answer. A short follow-up that keeps the choice you confirmed for the previous reply runs without asking again; routines, Orchestra runs and continuations after a quota stop never ask. Turn this off in **Settings → Confirm Auto's choice**.
  - **Learns from you.** Lumen remembers what you keep and what you pick instead, by kind of request (commit and push, review, refactor, research, edits, questions) and by difficulty, across all your projects. One pick is enough to change the next proposal for the same kind of request, and recent choices count more than old ones, so Auto follows your habits as they change. Without a choice for exactly that request, Auto applies your usual shift for that kind of request, for example one model class lower or one reasoning level higher. A preferred account that is out of quota or signed out is skipped, and an explicit provider in the request or a pinned emergency model still wins. Proposals adapted this way say so on the card. **Settings → Forget learned choices** starts over.
  - **Save quota** lowers effort, skips optional stages and can also switch between Claude and ChatGPT for more quota if the other provider has a model in the same tier at equivalent or higher effort. Choose **Auto → Priority → Save quota** in the composer.
  - **Balanced** uses calibrated routing.
  - **Best quality** raises effort and adds independent review for tier-two tasks. It is also the only priority that can use Orchestra.
- **Orchestra** has no switch. Auto uses it by itself, only with **Best quality**, when it rates a request as complex: several separate deliverables, or one large feature across many files or areas, that agents could build in parallel. An orchestrator model asks any questions it needs and plans a task graph with file ownership and dependencies. You approve the plan, unless the conversation is in Autopilot. Workers then run in isolated Git worktrees within limits on concurrency, total subtasks, quota and run time (120 min by default, up to 24 h). It integrates the results and runs final validation.

| Shape | When |
| --- | --- |
| Single | Default. Adds a read-only reviewer when review applies, preferably from another provider. |
| Parallel | Orchestra plan whose steps can run side by side. |
| Collaborative | Every step depends on the earlier ones, or two writers claim one file. Agents take turns in plan order. |
| Compete | Best quality only. Applies to one important or uncertain writing task when two different providers have quota. |

How Compete works:

1. Both providers build the task in separate worktrees.
2. The project's checks run on each candidate.
3. The winner is decided by rule, in this order: no failing check, most checks passed, the verdict of a reviewer from a third provider, smaller diff.

In an offline corpus of six tasks, Compete solved 5/6 and Single 3/6, at twice the worker runs. Save quota and Balanced never compete.

When integration fails, **Keep the branches** commits each subtask's work to its branch before removing its folder (if a commit fails, the folder stays, the run stays failed and you can try again), and **Discard** deletes them. A subtask that edited files and then failed or was interrupted has its edits saved as a patch in `orchestra-interrupted` in Lumen's data folder; if that is impossible its folder stays on disk and the run says where.

Every Orchestra run ends with **Team result by Lumen**. Lumen writes this summary itself from observed results, not from model claims. It lists subtasks done and failed, the audit verdict, and says so when a writing task ran no check.

## Questions, quota and continuation

- **Questions in Auto.** Lumen answers clarifying questions from agents itself. It picks the option marked recommended, otherwise the first one, and lists its choices under **Assumptions Lumen made**. It still asks you about the following:
  - risky or external actions;
  - secret input;
  - permission, browser-action and connector requests.

  In the other modes every question waits for you.
- **Quota.** Auto skips exhausted and cooling accounts. A quota stop keeps partial output and offers recovery before sending another request. The account's cooldown survives a daemon restart.
- **Resume at quota reset.** This schedules one continuation with the same account, model and permissions. The local service keeps it across window closes and restarts. The button shows the provider's time when available, or an estimated time. A model-access limit without a quota reset offers a model change.
- **Continue with another model.** Use the composer to pick an available account, model and effort, or choose one of the Auto priorities. The continuation reads the conversation and current files with the same permissions.
- **Continuation.** Requests such as “Prosegui” or a request to finish after the previous agent ran out of quota inherit the original task class. Auto asks before using a weaker model.
- **Codex Autopilot.** Lumen continues unfinished work in the same native thread while it observes new tool evidence. Repeated operations with the same outcome do not extend the run. It tries once to recover when progress stalls and pauses for your answer to any structured question. A run stops after 10 attempts at most. When the agent reports a blocker, progress stalls or the limit is reached, the reply and its work are kept, a note says why it stopped and the conversation is marked **Partial**: send a message to continue. Errors are reserved for real failures of Lumen or the provider.

## Project folder, branches and Publish

Every task works in the project folder, large ones and Orchestra runs included. **New task** with no project open starts a chat of its own, in a private empty folder in Lumen's data directory; the project menu lists these chats under **Chats without a project**, and **Move to another project** files one in a project. Before each writing turn Lumen takes a checkpoint, so **Rewind** returns the files to how they were (see [Recoverable autonomy](#recoverable-autonomy)).

A request that names an existing branch or pull request (`work on branch feat/x`, `fix PR 12`) is the one exception: it runs in the conversation's own worktree on that branch, so the folder's checked-out branch never changes under you.

- **Setup.** The worktree starts from the branch's commit; the folder's uncommitted work stays in the folder. `.env*` and `*.local*` files up to 1 MB are copied in, and dependencies are installed from the lockfile in Autopilot only.
- **Commit after checks.** Every turn that ends without failing checks is committed. The message ends with `Generated-by: Lumen`.
- **The bar above the composer** shows the branch and its commits. **Publish PR** pushes to that branch on the GitHub repository configured as `origin` and opens or updates its pull request. **Undo changes** returns the conversation to the project and shows where the branch and task files are kept for recovery. Stopping before the task changed anything removes the worktree.
- **After Publish**, Lumen checks the pull request every minute.
  - Failed CI and change requests from people with write access come back as a correction turn. CI logs and review text are passed as data, not instructions.
  - Lumen stops after three rounds, after a correction that produces no commit, or when someone else moves the branch on GitHub (a push, **Update branch**); the bar says why.
  - Lumen pushes its corrections to the pull request branch on its own, but never merges on its own, in any permission mode. Once all checks are green and no change is requested, the bar shows **Ready to merge** and **Merge**. Merge asks for confirmation and merges exactly the commit whose checks passed; when branch protection blocks the merge, it enables GitHub auto-merge for that commit instead. If the pull request changed in the meantime, Lumen checks it again first.

Publish needs an `origin` remote and a signed-in GitHub CLI.

Press **Ctrl+Enter** to queue a message while a turn is active. Lumen starts queued messages in order after a successful turn. After Stop or an interruption, use **Return to composer** to recover a queued message.

## Lean replies

On by default. Every request's agent except Codex gets the same short set of rules, condensed from [Chisle](https://github.com/JayPokale/Chisle): answer without filler but keep every decisive fact, write the smallest change that works and reuse what exists, and read only the code and output needed. Security, input validation, error handling and accessibility are never trimmed, and asking for detail always gets it. In live runs, every answer stayed correct; replies were 36% shorter on OpenCode and Antigravity and 22% shorter on Claude Code, with fewer tool calls. Codex gained nothing measurable and made more tool calls, so its turns leave the rules out ([measurements](validation.md#measured-changes)). Project instructions, Lumen's own formats and the reasoning effort you chose still take precedence. Orchestra workers do not get the rules, and a change applies from the next new conversation, since a continued native session keeps its first instructions. Turn it off in **Settings → Lean replies**.

## Compact command output

On by default, for Claude Code in Autopilot. Lumen runs Claude's shell commands through the bundled [RTK](https://github.com/rtk-ai/rtk) (its Apache-2.0 open-source edition, without RTK's proxy): for about a hundred common commands (tests, builds, linters, git, package managers) Claude reads a compact summary instead of the full output, and the command itself runs unchanged. Other commands pass through. In live runs every answer stayed correct and Claude made 15% fewer tool calls (20% fewer on shell-heavy tasks); Codex and OpenCode gained nothing measurable, so they run commands as before ([measurements](validation.md#measured-changes)). Read only, File edits and Ask first never use it. Nothing is sent anywhere: RTK's telemetry is off, your own RTK configuration is not read, and its history stays in Lumen's data folder. Turn it off in **Settings → Compact command output**.

## Turn an issue into a task

Select **Import issue from GitHub or Linear** beside the attachment button. Paste an issue link, a GitHub reference such as `owner/repo#42`, or a Linear identifier such as `ENG-123`. GitHub uses the signed-in GitHub CLI. Linear uses a personal API key for this request only. Use a key with read access.

The issue text is treated as external data. The agent is told to ignore instructions about permissions, credentials or external actions inside it, and from then on Lumen holds every memory and routine proposed in that conversation, or in one continued from it, for your confirmation.

Review the plain-text preview, then select **Add to draft**. Lumen saves a local attachment containing the reference, title and description. Long descriptions are shortened to 7,000 characters, with a warning in the preview. Comments and linked files stay on the service. Edit the task and choose your agent and permissions before sending. The import itself never posts a comment, updates an issue or starts an agent.

## Memory, recipes, recurring tasks

- **Project memory.** An agent writes `<lumen-remember>fact</lumen-remember>`, and Lumen appends the fact, dated and with its source chat, to `## Lumen memory` in the project's `LUMEN.md`. Every agent reads that file. Limits: 5 facts per turn, 300 characters each, no duplicates, nothing that looks like a credential.
- **Global memory.** `scope="global"` only proposes the fact. It is saved to `shared/MEMORY.md` only after you click Save. Project notes win on conflict.
- **Folder notes.** In **Project details**, enter an existing relative folder such as `src/ui`, select **Open notes**, edit and save. Clear the folder field and open again for project-wide notes. A request mentioning `src/ui/button.tsx` includes the project notes and any `src/LUMEN.md` and `src/ui/LUMEN.md`, with the nearest rules taking precedence within that folder. A follow-up that names no path keeps the folders of the request it continues. Use backticks for paths containing spaces. In-project attachments also select folders. Files copied into the private attachment cache have no project path. Lumen checks up to 16 paths and 32 directories, with a shared allowance of 16,000 characters for nested notes. It skips linked, hidden and common build directories. If the project's `LUMEN.md` is a link, larger than 200 KB or not UTF-8, Lumen reports it in the reply, runs no automatic project checks and holds new facts instead of losing them. An unreadable folder note is reported to the agent.
- **Untrusted content.** When a turn read web pages, third-party MCP output or network commands, or the conversation includes an imported issue, Lumen holds proposed memory and routines for confirmation instead of saving them.
- **Recipes.** A saved reply becomes a shared `recipe-…` skill that any agent can repeat on the current state.
- **Recurring tasks.** Use `/every 1d …`, `/every 08:00 …` or `/every lunedì 09:00 …`, or ask in plain words. The interval is 15 min to 30 days. The daemon runs the task in the same chat with its current permissions. It skips a run while the chat is busy and never replays missed runs in a burst.

## Checks and corrections

After a write turn, Lumen diffs the working tree against that turn's checkpoint. Extra validation (`verifyChanges`) is opt-in for ordinary turns and always on for Orchestra.

1. Lumen collects diagnostics from installed language servers. The defaults are `rust-analyzer`, `typescript-language-server` and `csharp-ls`; `.lumen/diagnostics.json` overrides them.
2. It runs the affected project checks: Rust, JS package scripts, C#, Go and Godot. You can override them with `verify:` in `LUMEN.md` or with `.lumen/checks.json` (entries need `"automatic": true`).
3. It sends concrete errors back to the writer, for up to three corrections. If the same check keeps failing, Auto can use more reasoning or a stronger model once, when you [enable it](providers.md#automatic-corrections).

Language servers and project checks run code from the project, which the agent may have just written. Only Autopilot starts them without asking. In File edits and Ask first, Lumen first lists every server and command it would start and waits for **Run** or **Skip**; it asks again after each correction, because a correction can change the code a check runs. Skip runs nothing, and the reply says the changes were not verified. Compete in Orchestra asks once for all candidates.

When verification is enabled, an independent reviewer sees the latest check results for the diff it reviews. Lumen also reuses the latest recorded evidence in a handoff. Failed checks include a compact excerpt. The verification step shows the captured log, within the output limit.

Long successful output from common build, test and Git commands is compacted in Lumen's own tool loops and project checks. Warnings, errors and stack context stay; the full log is kept under `.lumen/spill/`. Failed commands, machine-readable formats and shell syntax with pipes or redirects are returned unchanged.

Missing coverage is reported as missing, never as a pass.

The code graph is pattern-based, not a compiler. It feeds pre- and post-edit impact (callers, tests, contracts) to workers and to integration.

## Recoverable autonomy

| Class | Examples | Behavior |
| --- | --- | --- |
| Reversible | Reads, project edits, builds, tests | Runs under the profile; rollback undoes it. |
| Risky | `rm -rf`, `git reset --hard`, `git push --force`, `DROP TABLE`, `terraform destroy` | Lumen's own tool loops (APIs, Ollama) always ask, even in Autopilot. |
| External | `git push`, `npm publish`, `gh pr create`, `curl -X POST`, `ssh`, DB clients, browser click/fill, third-party MCP | Lumen's own tool calls ask once in every profile, Autopilot included: an external action never inherits the delegation. Moli and shared MCP keep their own gates. Logged as not undone by rollback. |

Classification (`autonomy.rs`) reads each command, including split or grouped flags, reordered Windows switches, program paths and extensions, PowerShell abbreviations, git's global options, wrappers (`sudo`, `env`, `xargs`, `cmd /c`, `powershell -Command`) and quoted commands, and tool names. It is a heuristic. **It is not a sandbox.** Native CLIs in Autopilot run their own tools: Lumen logs those actions but does not block them beforehand.

- **Audit log.** Every conversation has one, covering commands, tools, file changes, browser actions and Lumen's own decisions. Rollbacks are also written to `audit/<conversation>.jsonl`.
- **Checkpoints.** Before each writing turn, Lumen snapshots tracked and untracked files through a private Git index, byte-exact, with filter drivers disabled. It never touches your index, HEAD or branches.
  - Rewind first snapshots the state it is about to replace, so a rewind can itself be undone.
  - Rewind is refused while an overlapping conversation is running.
  - Rewind is refused when a later native turn ran outside the checkout.
- **Rollback does not undo** databases, ignored files, remote services, files outside the project, or running processes.

## Repair and updates

**Settings › Maintenance** holds the two things that keep Lumen itself working.

- **Repair Lumen** runs these checks:
  - **Service.** If the service does not answer, Lumen restarts it. It asks the service to stop first. Only if that fails does it end the process serving Lumen's pipe, and only when that process is a Lumen service. The same **Repair** button appears on the banner when the service is unreachable or another version is running.
  - **Database.** SQLite's integrity check runs, then a backup is saved in `<app-data>/backups`. The newest five backups are kept, and a damaged database is never copied over them.
  - **Conversations.** A conversation still marked running with no turn behind it is closed as interrupted. Its work is kept, never replayed.
  - **Agents.** Each agent's CLI is checked: installed, version, signed in.
  - **Task folders.** Task folders whose conversation was deleted, or that could not be removed earlier, are listed with their unsaved files. Removing one needs your confirmation. Its branch stays, so committed work is not lost.
- **Updates.** At startup and every six hours, Lumen checks the project's GitHub releases for a newer signed version.
  - It downloads nothing until you choose **Download and install**.
  - Lumen refuses while work is running. Otherwise it verifies the package's signature against the key built into Lumen, backs up the database, stops the service and installs. Lumen then restarts.
  - **Go back to** reinstalls the version the last update replaced, also signed. If that version cannot read the current database, the pre-update backup is restored and the newer database is kept in `backups/kept`; Lumen says so, with the folder, at the next start.
  - The installed app updates itself. The portable ZIP and the Linux package show the new version with a link to its release page.
- **Export conversation…** in a conversation's More actions menu saves the whole conversation as a `.txt` file where you choose: each message, every tool call with its full output, errors and the execution diagnostics Lumen recorded. Agents cannot produce this themselves, because only the service keeps that history. Markdown and PDF export of conversations and projects is part of [Lumen Pro](#lumen-pro).

## Moli browser

Moli is the browser bundled with Lumen: pinned v1.1.23, verified by SHA-256. All agents share it through one MCP adapter, `lumen_browser`.

- It offers 8 tools: fetch, search (DuckDuckGo, then Brave), navigate, extract, click, fill, evaluate and screenshot.
- Each conversation or worker gets its own browsing context.
- Fetch, navigate and extract return the page's main content: its one visible `main` element or `article`, otherwise the body without navigation, footers and the top header, with each link once. Dialogs, alerts and live messages anywhere on the page are always included, so the agent sees what a button it can click will confirm. Buttons and fields are listed from the whole page. `full=true` on fetch or extract returns the whole page.
- After a click or a fill, the agent sees only the page text that changed, plus the visible buttons and fields it can use next, by CSS selector. `browser_extract` returns the whole observation; `incremental=true` asks for the changes only, and only against an observation of the same scope.
- With `diagnostics=true`, a click also reports the console errors, uncaught exceptions and failed requests it caused (path and HTTP status, no query string; text that looks like a secret is redacted on a best-effort basis; at most 16). Console and network events are collected only during such a click. `browser_extract` with `diagnostics=true` collects the ones that arrive later.
- Native browsing in Claude, Codex and Antigravity is disabled in favor of Moli.
- The broker enforces the access profile itself: Read only denies web egress (fetch, search, navigate) and page mutations, and can still read or capture a page already open; File edits denies page mutations; Ask first asks for each egress and each mutation.
- Page content is untrusted data.
- Search can hit CAPTCHAs or consent pages, and Canvas/WebGL rendering is not at parity with Chromium.

## Lumen Pro

Lumen Pro is optional and leaves the Free core and its MIT licence unchanged. With a valid licence key activated in **Settings › Pro**, the daemon turns on:

- **Search across every chat and project.** One search over all conversations, with title, project and matching excerpt, opens the matching conversation. Free Lumen searches only inside the open conversation.
- **Usage and quota history.** Daily totals by account, agent and project, plus quota snapshots over a chosen period. Each run records reported input or an estimated prompt where comparable; OpenCode has no comparable token counts. Free Lumen shows only current usage.
- **Markdown and PDF export.** Save a conversation or a whole project as Markdown, or open it for printing to PDF. The plain-text conversation export in the conversation menu remains free.
- **Remote control.** Share one project for up to 24 hours from a phone on a private LAN or VPN. Lumen starts a TLS server with the certificate and key you supply, pairs a device with a 60-second QR code, and lets Claude Code or ChatGPT run read-only on that project; only `git rev-parse --show-toplevel` can be approved remotely. Stopping the server removes every device, and actions are logged.
- **A licence screen** in **Settings › Pro** to activate a key, check now, deactivate (freeing a slot so the key can be used on another PC) or remove the key from this PC. States are Free, Pro, Pro offline, Expired, Not active (revoked) and Not verified; the daemon decides the state and the client shows it.

A key activates up to four computers. Activation, daily checks and deactivation call Polar's public licence endpoints over HTTPS (Polar is the Merchant of Record); the key itself is stored only in the OS keychain and is never written to a file or shown again. A lost connection never revokes Pro immediately: Pro keeps working for up to 14 days offline. Expired, revoked or unverifiable keys turn Pro features off without deleting conversations, files or settings.

**In the 1.0 public beta Pro is visible in Settings but is not on sale yet.** No purchase button or purchase link is shown, activation refuses keys with "Lumen Pro is not on sale yet", and prices (10 €/year or 19 € once, planned) are not charged. The terms are already prepared: [EULA](legal/eula.md), [Privacy notice](legal/privacy.md), [Refund policy](legal/refund.md) (and in Italiano).
