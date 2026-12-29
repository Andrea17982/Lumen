<div align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/readme/title-dark.svg">
    <img src="docs/readme/title.svg" width="880" alt="Lumen">
  </picture>
  <p><a href="https://github.com/Andrea17982/Lumen/releases/latest">Download beta</a> · <a href="https://andrea17982.github.io/Lumen/">Website</a> · <a href="docs/README.md">Docs</a> · <a href="README.it.md">Italiano</a></p>
</div>

**Lumen** is a desktop app for working on one codebase with several AI coding agents. Start a review with Claude Code, make a change with Codex and check the diff in the same conversation. You choose the agent or let Auto propose a model and reasoning effort.

<p align="center">
  <a href="https://www.youtube.com/watch?v=Wvwkt5OkNfc"><img src="docs/images/demo-video.jpg" width="880" alt="Play the Lumen demo on YouTube"></a>
</p>

[Watch the 90-second demo](https://www.youtube.com/watch?v=Wvwkt5OkNfc) · [Build from source](docs/development.md) · [Known limits](docs/validation.md)

## Get started

1. [Download the beta](https://github.com/Andrea17982/Lumen/releases/latest) for Windows x64, macOS on Apple silicon or Linux x64 (Debian and Ubuntu).
2. Open a repository. In **Settings → Accounts**, connect a CLI, add an API key or choose a model already installed in Ollama.
3. Start in **Read only**. Try a question you can verify against the project.

> Where does the app save my settings? Show me the code that writes them and the test that covers it. If there’s no test, say so.

Switch to **Ask first** to review actions as you work. Put the project’s test command and coding conventions in `LUMEN.md` so they follow you across chats.

## Working with agents

| Goal | How |
| --- | --- |
| Pick a model | Select an account in the composer, then a model and a reasoning level when supported. |
| Manage quota | Auto considers task difficulty and available quota. OpenCode and UnleashedAPI can step in when Claude and ChatGPT are unavailable. Configure **Only for emergencies** per provider. |
| Start from an issue | Open **More actions → Import issues**. Preview up to five GitHub or Linear issues before adding them to your draft. |
| Split a large change | With **Best quality**, Auto can assign separate Git worktrees to [Orchestra](docs/product.md) workers and check the integrated result. |

[Supported providers](docs/providers.md) include Claude Code, Codex, Antigravity, OpenCode, Cursor CLI, Factory Droid, Ollama, UnleashedAPI and the Anthropic, OpenAI and Google APIs. Permissions and available tools vary by provider.

## Data and access

Lumen stores conversations locally. The provider you select receives the context needed for the request. Your provider’s plan or API charges apply. **Autopilot** grants broad access to your computer. Read the [security guide](SECURITY.md) before enabling it.

Back up your data before upgrading. See [release notes](docs/release-notes/README.md) for changes and installation details. The [MIT core](LICENSE) is free. Pro is visible in the beta and is not on sale yet.

[Credits](THIRD_PARTY_NOTICES.md) · [T3 Code adaptations](src-tauri/resources/legal/t3code/ADAPTATIONS.md) · [Privacy](docs/legal/privacy.md)
