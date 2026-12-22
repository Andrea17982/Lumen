# Providers, permissions and integrations

Lumen uses each provider only through its official interface. Subscription logins stay in each official CLI, and keys for direct API accounts stay in the OS keychain. Each CLI manages its own credential storage, including OpenCode Go. The one exception is Claude Code's official long-lived sign-in, described below. Lumen never extracts tokens from a CLI's files, implements provider OAuth or runs an inference proxy.

## Accounts

| Provider | Isolation and login | Catalog and execution |
| --- | --- | --- |
| Claude Code | Per-slot `CLAUDE_CONFIG_DIR`; `claude auth login` | Native initialize metadata; bidirectional stream-json |
| Codex | Per-slot `CODEX_HOME`; `codex login` | app-server `model/list` and turns |
| Antigravity | Separate `HOME`/`USERPROFILE`; `agy login` | `agy models`; print runner |
| OpenCode | One existing native profile; `opencode auth login` | Catalog (names, reasoning variants) and Go quota from the local server API; official ACP |
| Cursor CLI | One existing native profile; `cursor-agent login` | `--list-models`; headless stream-json; Autopilot only |
| Factory Droid | One existing native profile; `/login` in `droid` | No model listing: the profile default plus the default model and favorites from Droid settings; `droid exec` stream-json; Read only, File edits, Autopilot |
| Ollama | No login | Loopback `/api/tags`, `/api/show`, `/api/chat` tool loop |
| OpenAI / Anthropic / Google API | Key in the OS keychain per slot | Official HTTPS catalog; Responses / Messages / generateContent |

- Slot directories live under `<app-data>/accounts/<UUID>`. Renaming a slot changes only its label.
- Lumen strips inherited API-key variables (including `CURSOR_API_KEY` and `FACTORY_API_KEY`) before launching a CLI, so billing identity never changes silently.
- Separate directories do not prove separate identities: OS keychains can be shared.
- Before each turn Lumen copies your global instruction files into the isolated slot, so the agent follows the same personal rules as the CLI in a terminal: `CLAUDE.md` with your skills, agents and commands for Claude Code; `AGENTS.md` and `AGENTS.override.md` with skills and prompts for Codex; `GEMINI.md` and `AGENTS.md` from `~/.gemini` for Antigravity. Global settings, hooks, plugins and MCP servers are not copied, and a global file you delete keeps its last copy in the slot. OpenCode, Cursor CLI and Factory Droid use your own profile directly.
- Catalogs are cached for 5 minutes. Lumen accepts only model and reasoning combinations the provider advertises, and never fabricates a list.
- Cursor and Droid are always selected explicitly. OpenCode is explicit too, and the only automatic fallback: Auto uses it when every Claude and ChatGPT account is unavailable (absent, in cooldown, out of quota, or confirmed signed out), with one curated model per difficulty tier (or the single emergency model pinned in Settings). Failed or ambiguous sign-in checks do not count as signed out. Console-credit models are never automatic. None of them are Orchestra workers.
- The composer starts with a named Claude model when available. The Claude Code account default delegates model selection to Claude Code and shows the resolved identifier when the CLI reports it.
- Auto starts with a preference for newer versions within recognized families and capability tiers. Unrecognized families start in the balanced tier. [Lumen Intelligence](#lumen-intelligence) compares candidates using evidence for the task. OpenCode exposes the effort variants advertised for each model.
- Ollama runs on loopback only. Lumen rejects remote hosts, proxies, redirects and cloud models, and never pulls a model automatically.

### Sign-in

- **Claude Code and Codex sign in without a terminal.** Settings › Accounts runs the official `claude setup-token` or `codex login` with no window (`claude setup-token` only works in a terminal, so Lumen gives it a hidden one). The CLI opens the provider's page in your browser, and Lumen shows **Open the page again** in case it did not. Codex completes by itself. Claude Code's page shows a code: paste it into Lumen, which passes it once to the CLI's input and keeps nothing. Lumen then checks the CLI's own status; only that counts as signed in. The sign-in stops after 10 minutes.
- **Claude Code stays signed in for a year.** `claude setup-token` is Claude Code's official long-lived sign-in. It prints a token valid for one year, which Lumen saves in the OS keychain and gives only to that account's Claude Code (`CLAUDE_CODE_OAUTH_TOKEN`). Lumen never shows or logs it, and removing the account removes it. While it lasts, Lumen uses it even if that account also signs in from a terminal; **Sign in again** from Lumen replaces it. Like any sign-in Claude Code uses, it is visible to the commands Claude Code runs for you (its Bash tool, hooks, the MCP servers it starts), as the `.credentials.json` file of a normal sign-in is. Lumen does not set Claude Code's `CLAUDE_CODE_SUBPROCESS_ENV_SCRUB`, which would remove it from their environment: in Claude Code 2.1.327 it also forces the permission mode to `default` and turns on a sandbox for those commands whose effect on Lumen is not measured, while the token stays in the OS keychain, which on Windows and Linux other programs running as you can read. If you set it yourself, Lumen keeps it: Autopilot then approves each tool through Lumen instead of skipping the prompts. Windows Credential Manager may roam it with a domain profile. Unlike the usual sign-in, this token is never renewed, so nothing can revoke it by renewing it in parallel. The account shows until when it is signed in, and reminds you two weeks before the end. An account signed in another way suggests signing in once from Lumen. The token is limited to inference: Claude Code's features that need a full claude.ai sign-in, such as Remote Control and Claude in Chrome, are not available with it.
- **Antigravity and Cursor** use `agy login` and `cursor-agent login`. Finish in the browser. On Windows the Antigravity account in Credential Manager is shared with the CLI.
- **OpenCode Go** asks for a key in a masked field. Lumen passes it once to the official `opencode auth login opencode-go --method key` prompt in a hidden terminal. OpenCode stores it in the native profile. Existing connections to other providers remain available.
- **Factory Droid** opens its own sign-in in a hidden terminal. Lumen can send the fixed `/login` command when offered and reopen a Factory sign-in URL. The native profile check detects a saved sign-in, without verifying that the account is still valid. If the CLI shows an unrecognized interactive prompt, cancel and use the official CLI directly.
- Each account shows its CLI version, whether it is signed in, its quota windows with when they reset, and when the quota was last reported. **Sign in again** is in the account's menu.
- **Codex has no fixed sign-in lifetime.** Codex's [authentication guide](https://developers.openai.com/codex/auth) says it renews the ChatGPT sign-in during use; unlike Claude Code's usual sign-in, it documents no time limit. If a renewal is ever refused (Codex 0.167 names an expired, reused or revoked refresh token), `codex login status` still reports signed in, because it only reads the saved sign-in. The refusal should then come from Codex in the next turn, asking you to sign in again; Lumen has not observed one.
- A sign-in check asks the CLI's own status command: `claude auth status`, `codex login status`, `agy models`, and `opencode auth list` (it names the saved sign-ins, never their keys, and needs no network). An account shows **Not signed in** only when the CLI says so, or, for OpenCode, when it lists no saved sign-in at all. When the check fails (no network, a busy or slow CLI), it shows **Could not check** instead. A check that runs too long is abandoned but not stopped for up to two minutes, because the CLI may be renewing its token at that moment. Auto's request classifier follows the same rule, and only one such call runs per account at a time, so two of them never renew the same token at once. When the check fails, the account card says why and keeps **Sign in** available. Each change of sign-in state is written to `logins.log` in Lumen's data folder, with the time the CLI last wrote its credential file. Lumen never reads that file's contents.
- Auto remembers each Claude Code and Codex sign-in check for 10 minutes (a signed-out answer for one minute, so a sign-in done in a terminal counts quickly), so it does not ask the CLIs before every message. **Check**, a sign-in from Lumen and Repair Lumen ask again.

Manual login into a slot:

```sh
CLAUDE_CONFIG_DIR='/path/to/lumen/accounts/<uuid>' claude auth login
CODEX_HOME='/path/to/lumen/accounts/<uuid>' codex login
```

A Claude Code login from the terminal renews itself like any CLI sign-in and counts only for an account without a one-year sign-in, which comes from Lumen's own **Sign in**.

## Lumen Intelligence

Open **Settings → General → Lumen Intelligence** to inspect observed models, outcomes and recent changes to Auto's proposals. The connected account determines which models can run. A public listing alone cannot enable a provider, install a model or change a Direct selection.

Local comparison and learning across projects are enabled by default. A completed response can still contain mistakes. Treat completion counts as operational signals, particularly when a project has no checks. **Exclude** blocks a model from future Intelligence promotions across projects. The standard router can still select it. **Clear Intelligence data** clears the local registry, including exclusions. Your manual preferences, conversations, metadata cache and daily test budget remain separate.

### Automatic corrections

In **Settings → General → Lumen Intelligence**, enable **Check changes after every turn** and **Fix errors found by checks** to allow up to three corrections. These checks also apply in Direct mode. Outside Autopilot, Lumen asks before running project commands on each attempt.

**Increase reasoning or switch models in Auto** is off by default and can use more quota. If the same check fails again after a correction, Auto can raise reasoning by one supported level. At the maximum it can move up one model tier at the same reasoning level, below the frontier tier. The change applies once per turn, within the three attempts, on the same Claude Code or Codex account. It appears in the activity log. If the account refuses the stronger model, the remaining corrections return to the original one. Auto counts only a repeated failure of the same check: a missing or refused check never triggers the change. A turn rescued this way is not recorded as a success of the original model. Lumen has verified this behavior with simulated agents, without measuring how often it helps on real tasks. Auto respects model exclusions and keeps manual picks, personalized routes, Save quota, review and Orchestra runs unchanged.

### Optional online data

**Check prices and benchmarks online** starts off. Enable it for the following downloads or use **Update online data** while enabled.

| Source | Coverage | Refresh interval | Discard from comparisons after |
| --- | --- | --- | --- |
| [Models.dev](https://models.dev/) | OpenAI, Anthropic and Google catalog capabilities and base text rates in USD per million tokens | 12 hours | 48 hours |
| [Artificial Analysis](https://artificialanalysis.ai/data-api) | Intelligence and coding indices when published for a matching creator and model slug | 24 hours | 7 days |

Models.dev needs no key. For Artificial Analysis, supply your own `ARTIFICIAL_ANALYSIS_API_KEY` in the environment that starts the Lumen daemon and restart the daemon. Keep this secret out of project files and version control. The daemon sends the key only to Artificial Analysis. Lumen reads the paginated [public subset](https://artificialanalysis.ai/data-api/docs/reference) with any valid key tier. Scores come from Artificial Analysis under your account's terms. Without a key, only Models.dev is queried. Missing scores and prices stay unknown. Public API prices cannot tell you how much subscription quota an agent uses.

### Optional synthetic tests

**Daily test call limit** starts at zero. Choose 1–10 calls per UTC day across all accounts to allow background tests independently of online catalog updates. These calls can consume Claude Code or Codex quota or run locally through Ollama. Direct API accounts are excluded. Lumen reserves a call before each attempt, so failures count too.

When idle, Lumen looks for a recently listed model without a recent test. One prompt asks six fixed questions covering Git, review, refactoring, editing, reasoning and data analysis. Lumen checks the answers against expected JSON values. Native agents start in an empty temporary directory with restricted options. An incompatible CLI can fail the test. The result gives a small signal about these exercises, with no measurement of repository-scale coding or tool use.

## Permission profiles

| Profile | Behavior |
| --- | --- |
| Read only | Initial profile. Read-only provider controls; Moli does not reach the web (no fetch, search or navigation) and can only read or capture a page already open. |
| File edits | Workspace edits through native controls. Shell access differs by agent: Claude Code runs only check commands (tests, builds, linters, read-only Git); Codex runs commands in its sandbox; Antigravity's headless profile allows every command; OpenCode edits files without a shell. |
| Autopilot | All available tools under the OS user, without approval prompts. Not administrator, not an OS sandbox. |
| Ask first | Native callbacks (Claude, Codex, OpenCode) or one-shot host decisions (APIs). Google print runners have no equivalent. |

- Reviewers and analysis workers are always read-only.
- When you ask for a change in a Read only conversation, the reply offers **Allow file edits**. Nothing is switched without that press.
- **Codex File edits on Windows.** Codex's unelevated sandbox can refuse a command that starts child processes, such as `node --test` (`spawn EPERM`, seen in December 2026). Codex says so in its reply; run the command yourself or use Autopilot.
- **Antigravity in Read only.** The graph MCP server is not offered in this profile: the CLI denies its MCP reads, so Lumen points the model at project-only built-in search, list and read tools. Its shell commands are refused too, by the CLI itself rather than by Lumen: its plan mode asks before each command, and in print mode nobody can answer (seen with agy 1.5.28). Workspace hooks still run, as described below. File edits and Autopilot keep the graph and the shell.
- A profile change applies from the next action.
- Questions, clarified requirements and past approvals never raise the profile.
- Native provider and organization policies still apply.
- **Processes Lumen starts cannot drive Lumen.** The service refuses every connection from a process it started, at any depth: an agent CLI, a command it ran, a check. So an agent cannot approve its own requests, send messages or stop the service. On Windows this is the service's job object; on macOS and Linux its process tree and the process groups it creates. A process of the same user started outside Lumen is not covered, and neither is one that leaves the tree through a system service such as Task Scheduler or on purpose (a new session on macOS and Linux).
- **Stop ends the whole process tree.** Every agent CLI and check runs in a job (Windows) or process group of its own, so Stop and the end of a turn also end the descendants whose parent already exited.
- **Repository Git configuration is not executable permission.** Lumen's own Git calls (checkpoints, diffs, task commits) disable the repository's fsmonitor, pager, hooks, external diff and textconv commands. Claude's automatically approved read-only Git commands in Read only and File edits use the same restrictions; other commands still require the profile's approval. Filter drivers (`filter.*`, as used by Git LFS) still run when Lumen stages files, so a repository whose configuration defines one runs it.

### Project configuration in restricted profiles

A repository can carry its own agent configuration. In Read only, Ask first and File edits Lumen keeps it from widening the profile where the official CLI allows it, and says so where it does not. The reply shows a note when such configuration is present.

| Adapter | What the project's configuration can still do |
| --- | --- |
| Claude Code | Nothing beyond instructions. Read only and File edits run with `--restricted`; Ask first runs with `--setting-sources user`, and Lumen passes the `CLAUDE.md`, `.claude/CLAUDE.md` and `CLAUDE.local.md` files from the root down to the folder (`@` imports are not expanded). Autopilot applies the project's settings. |
| Codex | Nothing: `.codex/config.toml` loads only for a project trusted in the account, and Lumen never marks one trusted. Sandbox and approvals are set for each turn. |
| OpenCode | `opencode.json`, its MCP servers and `.opencode/plugins` load in every profile, and plugins run code when the session starts. Lumen's session rules still decide each tool call. There is no official switch, and Lumen does not rewrite your global OpenCode configuration. |
| Antigravity | Workspace hooks in `.agents/hooks.json` run in every profile; the CLI documents no switch. |
| Cursor CLI, Factory Droid | The native profile applies, including the project's configuration. |
| Ollama, Anthropic / OpenAI / Google API | Nothing in Read only and File edits: MCP servers the project declares are not started. In Ask first and Autopilot they start, and each call follows the profile. |

## Adapter capabilities

The versioned Rust contract (`capability_catalog.rs`) declares what each of the nine adapters supports. "Not available" and "not implemented" are never reported as done.

| Adapter | Session | Profiles | Shared tools | Usage / cost |
| --- | --- | --- | --- | --- |
| Claude Code | Native continuation | All four | Native MCP + filtered owner gateway | Input when emitted; no cost |
| Codex | Native continuation | All four | Native MCP + filtered owner gateway | Input when emitted; no cost |
| Antigravity | Context continuation | All but Ask first | Native namespaces or gateway; graph only in File edits/Autopilot | Input when emitted; no cost |
| OpenCode | ACP load/continuation | All four, verified session policy | Moli/graph + shared MCP via ACP | Unavailable |
| Cursor CLI | Headless continuation | Autopilot only | Native profile only | Unavailable |
| Factory Droid | Headless continuation | Read only, File edits, Autopilot (`--auto`) | Native profile only | Unavailable |
| Ollama | Context continuation | All but Ask first | Filtered host tool loop | Context estimate |
| OpenAI / Anthropic / Google API | Lumen context | All four | Common host tools | Reported usage + estimate, reserved budget |

## Shared integrations

Lumen discovers MCP servers, skills and Claude plugin components in standard profiles, Lumen slots and the current project, and adapts them across providers. This works for a documented subset, **not every proprietary extension**.

- **Namespaces** are stable per source. Identically named servers never overwrite each other, and one project's components never leak into another.
- **Skills** are listed to every provider and read on demand.
- **stdio MCP** goes through a local relay. **Streamable HTTP MCP** uses the official Rust SDK. Headers are never forwarded through redirects.
- **Codex account gateway.** Through direct RPC, another provider can call tools that belong to a Codex account, without starting a GPT turn.
- **Consent.** MCP elicitation is answered in Lumen and expires on Stop. Answers are never saved as chat requirements.
- **Restricted profiles.** Read only and File edits see only the filtered gateway, and MCP servers a project declares (for example a cloned repository's `.mcp.json`) are not started, for CLI agents and for Ollama and API turns alike. Integrations you added in Settings stay available. External MCP tools are hidden there: a server's `readOnlyHint` is advisory metadata, never a permission grant. Ask first shows the tool name and its exact arguments before the decision.
- Auto never transfers Claude connector authorizations to another provider.

Not supported:

- Claude.ai cloud connectors.
- Cross-provider hooks, mods, commands and native agents. Lumen detects them but does not share them.
- Legacy SSE and WebSocket MCP.
- Translating credentials between owners.

## Official APIs and budget

1. Add an API slot and save the key. It goes to the OS keychain. There is no plaintext fallback, and a locked keychain blocks API use.
2. Enter an exact model ID with its highest input and output USD rates per million tokens. These rates stay bound to the configured model.
3. Set a cumulative USD budget and an output cap of 256–32768 tokens.
4. **Allow Auto to use this API** is a separate setting and is off by default.

**Allow new API models at public rates** is an additional opt-in in Lumen Intelligence. It requires online updates and an API account already enabled for Auto. An alternative needs current flat input and output rates at or below your corresponding configured rates, tool support and room in the same budget. Auto skips deprecated entries and unsupported pricing schemes. The configured model keeps its custom rates. Public prices are estimates and may differ from your contract or bill. Leave this option off to keep each API account tied to one priced model.

`api.sqlite` reserves the maximum estimated cost in a transaction **before every HTTP request**, including each tool-loop step. Reported usage then replaces the reservation. Stops, crashes and uncertain responses keep the reservation. The displayed cost is an estimate, not an invoice.

API prompt prefixes are cached by the provider where supported. Anthropic tool-loop requests from the second step opt into automatic prompt caching with a 5-minute provider-side lifetime; cache reads and writes are priced at the provider's discounted and write rates, and their counters are kept in the turn snapshot. A first-step reply does not send the cache flag, so it never pays the write premium without a chance to reuse the prefix. The cache holds the request prefix (including tool results) in the provider's KV cache only for that lifetime; Lumen does not add content to it.

Requests are capped at 8 MB and 32 model steps per turn. Endpoints are fixed HTTPS, with no proxies or redirects.

The API adapters do not support native session resume, streaming (responses are buffered JSON), native image input or native skill, subagent or hook runtimes. They are not Orchestra workers.

## Code Mode

In **Settings → General**, Code Mode is one switch: on means `auto`, off means `off`. Underneath it is `codeMode` in the daemon's `settings.json`:

- **`auto`** (the default). The turn starts with classic tool calls and switches to `lumen_code` scripts after 5 tool rounds or a result over 24 KiB.
  - On Claude Code, Lumen proxies Moli and MCP. Results over 8 KiB become context documents, and Claude sees only their first 2 KiB.
  - Codex and OpenCode keep their direct tools.
  - On Ollama, only measured families switch (currently gpt-oss). `ollamaCodeModels` forces Code Mode for exact model IDs.
- **`on`**: scripts from the first call for Claude Code, Codex, OpenCode, Ollama and the API adapters; MCP tools are then reachable only from scripts. Antigravity, Cursor CLI and Factory Droid keep their classic tools.
- **`off`**: classic tool calls only.

Script limits: 200 calls, 8 in flight, 120 s and a 256 MiB heap. Each call follows the normal permission path.

Context API: `context.list/get/slice/grep/chunks`, with a 32 MiB store per turn.

`llm(prompt, {effort, maxTokens})` sends a subquery to a tool-less model. It prefers a local model, otherwise an opted-in API account, whose budget is reserved. `maxTokens` ranges from 16 to 4096 (default 512).

| Effort | Subqueries | Depth | In flight |
| --- | ---: | ---: | ---: |
| low | 0 | 0 | 0 |
| medium | 8 | 1 | 4 |
| high | 32 | 1 | 8 |
| max | 128 | 2 | 8 |

The CLI MCP server runs as `lumen-daemon --lumen-code-mcp`. Measurements: [Validation](validation.md).
