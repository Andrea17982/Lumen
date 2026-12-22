<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/hero-dark.svg">
    <img src="docs/images/hero.svg" width="880" alt="lumen. Another AI subscription hub. This one comes with style and an automatic mode.">
  </picture>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/releases/tag/v1.0.0-beta.5"><strong>Download the 1.0 beta</strong></a> ·
    <a href="https://andrea17982.github.io/Lumen/">Website</a> ·
    <a href="docs/README.md">Docs</a> ·
    <a href="README.it.md">Italiano</a>
  </p>
  <p>
    <a href="https://github.com/Andrea17982/Lumen/actions/workflows/ci.yml"><img src="https://github.com/Andrea17982/Lumen/actions/workflows/ci.yml/badge.svg" alt="Build and tests"></a>
    <a href="https://github.com/Andrea17982/Lumen/releases/tag/v1.0.0-beta.5"><img src="https://img.shields.io/badge/version-1.0.0--beta.5-orange" alt="Version 1.0.0-beta.5"></a>
    <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT license"></a>
  </p>
  <p><strong>1.0 public beta · Free core, MIT licensed · Lumen Pro prepared, not on sale yet</strong></p>
  <a href="https://www.youtube.com/watch?v=Wvwkt5OkNfc" title="Watch the 90-second Lumen demo on YouTube">
    <img src="docs/images/demo-video.jpg" width="880" alt="Lumen demo video: One prompt. Every agent you already pay for. Claude Code, Codex, Antigravity and OpenCode around the composer">
  </a>
  <p><a href="https://www.youtube.com/watch?v=Wvwkt5OkNfc"><strong>▶ Watch the 90-second demo on YouTube</strong></a> · <a href="https://www.youtube.com/shorts/EZxHwSh4i3E">45-second short</a></p>
</div>

**Lumen is a local desktop app that puts your AI coding agents to work together.** You already pay for Claude Code, Codex, Antigravity, OpenCode, Cursor CLI, Factory Droid or Ollama: Lumen gives them one project, one memory and one place to work, and adds the official Anthropic, OpenAI and Google APIs when you want them. Auto picks the agent, model and reasoning for each request, keeps going when a subscription runs out, and keeps big work recoverable.

**Lumen 1.0 is in public beta** (`1.0.0-beta.5`). It is a real release with a complete changelog and installers, but still beta software: keep backups and report bugs. The core is free and MIT licensed. **Lumen Pro is built in and visible, but there is no way to buy it in this beta**: the store opens later (10 €/year or 19 € once, 4 PCs), and the pricing, legal terms and activation screen are already prepared.

> Lumen is an independent project. It is **not affiliated with, endorsed by or sponsored by Anthropic, OpenAI, Google, Cursor, Factory or any other provider named here**. Claude, Claude Code, ChatGPT, Codex, Gemini, Antigravity, OpenCode, Cursor and Factory Droid are trademarks of their respective owners.

**New in beta 5.** Turn a GitHub or Linear issue into a [task draft](docs/product.md#turn-an-issue-into-a-task), and keep [notes for a single folder](docs/product.md#memory-recipes-recurring-tasks) next to the project ones. When the same check keeps failing, Auto can use more reasoning or a stronger model once, [if you enable it](docs/providers.md#automatic-corrections). The composer lists exact Claude versions.

**[Lumen Intelligence](docs/providers.md#lumen-intelligence).** Auto compares models in your connected account using local outcomes for each type of work. For example, a new model can take over edits while reviews stay with the previous one. Open **Settings → General → Lumen Intelligence** to inspect proposals and exclusions. Online prices, external benchmarks, synthetic test calls and switching API models at public rates are opt-in.

## Three reasons to use Lumen

1. **One prompt, every agent.** Auto chooses an available agent, model and reasoning for each request, shows its choice before starting and learns from the ones you change. When a quota runs out, another agent picks up where it left off.
2. **Big work, verified and recoverable.** At Best quality, Orchestra plans a large task and shares it among your agents across subscriptions. Checks run after edits, failed checks go back to the writer, and checkpoints, worktrees and audit logs keep Stop, quota stops, crashes and handovers recoverable — never replayed.
3. **Local, private, yours.** Your projects, conversations and keys stay on your computer. There is no Lumen cloud, no telemetry and no inference proxy: each CLI keeps its own login, API keys and Claude Code's one-year sign-in live in the OS keychain, and Moli browses locally.

Everything else: one project memory in `LUMEN.md` with optional folder notes, issue import from GitHub and Linear, Read only / File edits / Ask first / Autopilot profiles, parallel workers and Publish PR, compact command output (RTK for Claude Code), Code Mode, Moli browser, recurring tasks and checks.

## Free vs Pro

| | Free | Pro |
| --- | --- | --- |
| Core Lumen: agents, Auto routing, Orchestra, memory, checks, worktrees, Moli, Code Mode | Yes | Yes |
| Search across all chats and projects | — | Yes |
| Usage and quota history by account, agent and project | — | Yes |
| Export conversations and projects to Markdown and PDF | — | Yes |
| Remote control over a private LAN/VPN (TLS PWA, controlled access) | — | Yes |
| Licence | MIT, free | **10 €/year** or **19 € once**, up to 4 PCs |

Pro features are licensed locally by the daemon with a key verified against Polar (the Merchant of Record) and covered by the [EULA](docs/legal/eula.md), [Privacy Notice](docs/legal/privacy.md) and [Refund Policy](docs/legal/refund.md) (also in [Italiano](docs/legal/eula.it.md)). **In this 1.0 beta Pro is not on sale yet and there is no purchase link**; the app shows its beta screen and will refuse activation with "not on sale yet". Prices and terms are ready for when sales open.

## Install

**[Lumen 1.0.0-beta.5](https://github.com/Andrea17982/Lumen/releases/tag/v1.0.0-beta.5)** — complete changelog in [docs/release-notes/1.0.0-beta.5.md](docs/release-notes/1.0.0-beta.5.md).

- **Windows x64 (primary):** `Lumen_1.0.0-beta.5_x64-setup.exe` (NSIS, per-user) or the portable ZIP. Windows may warn about unsigned packages.
- **macOS (Apple silicon only):** `Lumen_1.0.0-beta.5_macos-arm64.dmg`. Intel Macs are no longer supported.
- **Linux x64:** `Lumen_1.0.0-beta.5_linux-amd64.deb` (Debian/Ubuntu).
- Compare downloads with `SHA256SUMS.txt` in the release assets. To build from source, see the [development guide](docs/development.md).

Install the official CLIs you use (Claude Code, Codex, Antigravity, OpenCode, Cursor CLI, Factory Droid, Ollama) and sign in from Lumen or their own terminal. **Back up your Lumen data folder before beta updates.** Beta software may change or break; fixes arrive through signed updates when available, otherwise download the next release.

## Good to know

Autopilot gives agents broad access to your machine and is not an OS sandbox. Read the [Security notes](SECURITY.md) and [Validation and known limits](docs/validation.md). Lumen never sees provider credentials beyond the OS keychain and never runs a network proxy; see the [Privacy Notice](docs/legal/privacy.md) for the exact network requests Lumen makes (licence checks, update checks, Moli pages and the providers you choose).

## How it's made

I use Claude Code and Codex to develop Lumen, write tests and maintain the documentation. I make the product and release decisions and manage the accounts. That's a disclosure, not a security audit. Bug reports and ideas: [Issues](https://github.com/Andrea17982/Lumen/issues). If you want to support development there is [PayPal](https://www.paypal.com/cgi-bin/webscr?cmd=_donations&business=andreanastrobusiness1999%40gmail.com&currency_code=EUR&item_name=Support%20Lumen); it does not unlock Pro or anything else.

Thanks to **Theo / pingdotgg, T3 Tools Inc. and the T3 Code contributors**: Lumen adapts parts of T3 Code's design ([sources and changes](src-tauri/resources/legal/t3code/ADAPTATIONS.md)). Thanks also to **Jay Pokale** for [Chisle](https://github.com/JayPokale/Chisle), to the **[RTK](https://github.com/rtk-ai/rtk) authors**, whose Apache-2.0 edition Lumen bundles, and to **[Moli](https://github.com/lexmount/moli)**, the bundled browser. [Licenses](THIRD_PARTY_NOTICES.md). No endorsement is implied.

<sub>MIT © 2026 Andrea17982. Lumen is not affiliated with Anthropic, OpenAI, Google or the other providers named here.</sub>
