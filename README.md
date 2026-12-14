<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.svg">
    <img src="docs/images/hero.svg" width="880" alt="lumen. Another AI subscription hub. This one comes with style and an automatic mode.">
  </picture>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/releases/latest"><strong>Download</strong></a> ·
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

I built Lumen because I was tired of juggling Claude, ChatGPT and other apps on the same project: switching app every time a quota ran out, carrying context across sessions, choosing models and reasoning, budgeting tokens. Lumen does that part, so I can get on with the work.

It's free, MIT licensed and still in alpha. Try it, fork it, open an issue or send a pull request.

## What it does

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/auto-dark.svg">
  <img src="docs/images/auto.svg" width="880" alt="Auto picks an agent, model and reasoning for each request: Claude Code, Codex, Antigravity, OpenCode, Cursor, Factory Droid or Ollama">
</picture>

- **Picks the agent, and learns your taste.** Auto chooses an available agent, model and reasoning, shows its choice before starting, and learns from the ones you change. When a quota runs out, another agent picks up where it left off.
- **Asks the way you want.** Read only, approve edits as they come, or Autopilot.
- **Splits big tasks by itself.** At Best quality, Orchestra plans a large task with one model and shares it among your agents, across subscriptions, once you approve the plan.
- **One project memory.** Every agent reads the project's decisions from `LUMEN.md`.
- **Keeps working in the background**, from the notification area if you want it there.
- **Keeps tool output readable.** Long passing build and test logs shrink to their signal; failures, machine formats and the full log in `.lumen/spill/` stay intact.

### Measured before it shipped

| | |
| --- | --- |
| **Code Mode** | Groups many tool calls into one script, after Anthropic's experimental approach. Automatic by default. |
| **Lean replies** | Short answers and small changes, with rules condensed from [Chisle](https://github.com/JayPokale/Chisle). On for every agent except Codex. |
| **Compact command output** | Claude Code's shell commands in Autopilot go through the bundled [RTK](https://github.com/rtk-ai/rtk): about 15% fewer tool calls, every answer still correct. |
| **[Moli](https://github.com/lexmount/moli) browser** | A page's main content, dialogs included, and after a click only what changed. |
| **Large MCP results** | Big JSON reaches the model as a short projection, with the full result one read away. |

All together, on six tasks against Lumen with every saving off: **18% to 35% fewer tokens** on each of the four agents, **about 30% fewer tool calls** on Codex and OpenCode, and Claude Code answered **12 of 12** instead of 10 of 12. Tried and left out: Code Mode for Codex, a review package, ranked memory, a repair journal, [context-mode](https://github.com/mksglu/context-mode) and [Graphiti](https://github.com/getzep/graphiti). [All the numbers](docs/validation.md#measured-changes).

<img src="docs/images/settings.png" alt="Lumen settings with Lean replies and Code Mode">

## Download

**[Lumen 0.27.0](https://github.com/Andrea17982/Lumen/releases/tag/v0.27.0)** for Windows x64 (setup and portable), macOS universal and Linux x64 (Debian and Ubuntu), with SHA-256 checksums. Windows may warn about unsigned packages. To build it yourself, see the [development guide](docs/development.md).

## Good to know

Autopilot gives agents broad access to your machine and is not a sandbox. Each CLI signs in on its own; Lumen keeps only API keys and Claude Code's one-year sign-in, in the system keychain. [Validation](docs/validation.md) · [Security](SECURITY.md)

## How it's made

The code, tests and docs are written by Claude Code under my direction; the product decisions are mine. That's a disclosure, not a security audit.

Thanks to **Theo / pingdotgg, T3 Tools Inc. and the T3 Code contributors**: Lumen adapts parts of T3 Code's design ([sources and changes](src-tauri/resources/legal/t3code/ADAPTATIONS.md)). Thanks also to **Jay Pokale** for [Chisle](https://github.com/JayPokale/Chisle), to the **[RTK](https://github.com/rtk-ai/rtk) authors**, whose Apache-2.0 edition Lumen bundles, and to **[Moli](https://github.com/lexmount/moli)**, the bundled browser. [Licenses](THIRD_PARTY_NOTICES.md). No endorsement is implied.

Bugs and ideas go in [Issues](https://github.com/Andrea17982/Lumen/issues). If you want to support it there's [PayPal](https://www.paypal.com/cgi-bin/webscr?cmd=_donations&business=andreanastrobusiness1999%40gmail.com&currency_code=EUR&item_name=Support%20Lumen); it doesn't unlock anything. — Andrea

<sub>MIT © 2026 Andrea17982. Not affiliated with Anthropic, OpenAI, Google or the other providers named here.</sub>
