<div align="center">
  <img src="src/brand/app-icon.svg" width="76" height="76" alt="Lumen">
  <h1>Lumen</h1>
  <p><strong>Another AI subscription hub. This one comes with style and an automatic mode.</strong></p>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/releases/latest">Download</a> ·
    <a href="docs/README.md">Docs</a> ·
    <a href="README.it.md">Italiano</a>
  </p>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/actions/workflows/ci.yml"><img src="https://github.com/Andrea17982/Lumen/actions/workflows/ci.yml/badge.svg" alt="Build and tests"></a>
    <a href="https://github.com/Andrea17982/Lumen/releases"><img src="https://img.shields.io/github/v/release/Andrea17982/Lumen" alt="Latest release"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
  </p>
</div>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/conversation-dark.png">
  <img src="docs/images/conversation.png" alt="Lumen with a finished task: the request, the steps folded into one line, and the answer with what changed and what was checked">
</picture>

I built Lumen because I was tired of juggling Claude, ChatGPT and other apps for the same project. Every time I ran out of tokens, I had to switch apps, configure another agent and carry the context across sessions. I wanted to spend less time choosing models and reasoning settings, budgeting tokens and worrying about burning through my quota when context wasn't cached.

Lumen is free, MIT licensed and still in alpha. Try it, fork it, open an issue or send a pull request.

## What it does

- **Picks an agent for you, and learns your taste.** Lumen chooses an available agent, model and reasoning for your request and shows its choice first: keep it or pick another. It learns from your picks, so the next proposal for the same kind of request matches what you prefer. When a quota runs out, another agent can pick up where it left off.
- **Lets you choose how agents get permission.** Use read-only access, approve edits as they come up, or enable Autopilot.
- **Splits large tasks with Orchestra, by itself.** With Auto at Best quality, a big task with several parts is planned by one model and shared among your agents, including across subscriptions, once you approve the plan.
- **Shares project memory.** Agents read decisions from `LUMEN.md` so the project has one place for shared context.
- **Keeps work running in the background.** You can choose whether Lumen stays in the notification area after you close the window.
- **Keeps tool output readable.** Long successful build and test logs are compacted to their signal; failures, machine formats and the full log in `.lumen/spill/` are untouched.

**Built in, and measured before it shipped** ([numbers](docs/validation.md#measured-changes)):

- **Code Mode** (Automatic by default) groups many tool calls into one script, drawing on Anthropic's experimental approach.
- **Lean replies**, on by default for every agent except Codex, gives the same rules for short answers and small changes, condensed from [Chisle](https://github.com/JayPokale/Chisle).
- **Compact command output**, on by default for Claude Code in Autopilot, runs its shell commands through the bundled [RTK](https://github.com/rtk-ai/rtk): about 15% fewer tool calls, every answer still correct.
- **The [Moli](https://github.com/lexmount/moli) browser** returns a page's main content (dialogs and alerts included) and, after a click, only what changed.
- **Large JSON results** from MCP tools reach the model as a short projection, with the full result one read away.

All together, on six tasks against Lumen with every saving off: 18% to 35% fewer tokens on each of the four agents, about 30% fewer tool calls on Codex and OpenCode, and Claude Code answered 12 of 12 instead of 10 of 12.

Tried and left out, with the numbers in the same page: Code Mode for Codex, a review package, ranked memory, a repair journal, [context-mode](https://github.com/mksglu/context-mode) and [Graphiti](https://github.com/getzep/graphiti).

<img src="docs/images/settings.png" alt="Lumen settings with Lean replies and Code Mode">

<img src="docs/images/accounts.png" alt="Lumen provider account settings">

## Download

See the [0.25.0 release](https://github.com/Andrea17982/Lumen/releases/tag/v0.25.0) for available packages and SHA-256 checksums. The release targets Windows x64 setup and portable, macOS universal, and Linux x64 (Debian and Ubuntu). Windows may warn about unsigned packages.

## Build from source

See the [development guide](docs/development.md) for prerequisites, builds and tests.

## Good to know

Autopilot gives agents broad access to your machine and is not a sandbox. Each CLI signs in on its own; Lumen keeps only API keys and Claude Code's one-year sign-in, in the system keychain. [Validation](docs/validation.md) · [Security](SECURITY.md)

## How it's made

The code, tests and docs are written by Claude Code under my direction; the product decisions are mine. That's a disclosure, not a security audit.

Thanks to **Theo / pingdotgg, T3 Tools Inc. and the T3 Code contributors**: Lumen adapts parts of T3 Code's design ([sources and changes](src-tauri/resources/legal/t3code/ADAPTATIONS.md)). Thanks also to **Jay Pokale** for [Chisle](https://github.com/JayPokale/Chisle), whose rules Lean replies condenses, to the **[RTK](https://github.com/rtk-ai/rtk) authors**, whose Apache-2.0 edition Lumen bundles for compact command output, and to **[Moli](https://github.com/lexmount/moli)**, the bundled browser. [Licenses](THIRD_PARTY_NOTICES.md). No endorsement is implied.

Bugs and ideas go in [Issues](https://github.com/Andrea17982/Lumen/issues). If you want to support it there's [PayPal](https://www.paypal.com/cgi-bin/webscr?cmd=_donations&business=andreanastrobusiness1999%40gmail.com&currency_code=EUR&item_name=Support%20Lumen); it doesn't unlock anything. — Andrea

MIT © 2026 Andrea17982. Not affiliated with Anthropic, OpenAI, Google or the other providers named here.
